//! HLS (m3u8) video downloads (IDM-style video grabbing).
//!
//! Fetches the playlist, follows a master playlist to its highest-bandwidth
//! media playlist, downloads every segment (4 at a time), decrypts AES-128
//! encrypted segments, prepends the fMP4 init section (`#EXT-X-MAP`) and
//! concatenates everything in playlist order into one playable file.
//!
//! These details are what make the saved file play: without the init section
//! an fMP4 (`.mp4`) download is a bare run of `moof` fragments that no player
//! accepts, and without AES-128 decryption an encrypted TS playlist yields
//! ciphertext named `.ts`. Both used to look like "corrupt" files.

use crate::state::DownloadRec;
use crate::state::Status;
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::watch;

/// Outcome of an HLS download, mirroring the segmented engine's.
pub enum HlsOutcome {
    Complete { total: u64 },
    Cancelled,
    Failed(String),
}

/// One media segment in playlist order.
#[derive(Clone)]
struct Segment {
    url: String,
    /// `(length, offset)` from `#EXT-X-BYTERANGE`, when present.
    range: Option<(u64, u64)>,
    /// Active `#EXT-X-KEY` (AES-128) for this segment, if any.
    key: Option<Arc<KeyInfo>>,
    /// Media sequence number, used to derive the IV when none is given.
    seq: u64,
    /// `#EXTINF` duration in seconds (or `#EXT-X-TARGETDURATION` as a
    /// fallback), used to estimate the total download size.
    duration: f64,
}

/// Parsed `#EXT-X-KEY` for an AES-128 segment.
#[derive(Clone)]
struct KeyInfo {
    uri: String,
    iv: Option<[u8; 16]>,
}

/// AES-128 key cache shared by the segment workers.
type KeyCache = Arc<tokio::sync::Mutex<HashMap<String, Arc<Vec<u8>>>>>;

enum KeyState {
    None,
    Aes128(Arc<KeyInfo>),
    Unsupported(String),
}

/// A media playlist reduced to what the downloader needs.
struct MediaPlaylist {
    segments: Vec<Segment>,
    /// fMP4 init section URL + optional byte range.
    init: Option<(String, Option<(u64, u64)>)>,
}

/// Run an HLS download for `rec` (URL must point at an .m3u8 playlist).
/// The assembled file is written to `rec.save_path`; segments are fetched
/// concurrently, decrypted when needed, and appended in order.
pub async fn run_hls(
    state: Arc<tokio::sync::Mutex<crate::state::State>>,
    mut rec: DownloadRec,
    limiter: Arc<crate::limiter::SpeedLimiter>,
    quota: Option<Arc<crate::limiter::QuotaTracker>>,
    mut cancel: watch::Receiver<bool>,
    ui: Option<Arc<dyn crate::ui::ProgressSink>>,
    referer: Option<String>,
    auth: Option<(String, String)>,
) -> (DownloadRec, HlsOutcome) {
    let settings = { state.lock().await.settings.clone() };
    let base_url = match url::Url::parse(&rec.url) {
        Ok(u) => u,
        Err(_) => {
            rec.status = Status::Failed;
            rec.last_error = Some("invalid URL".into());
            let msg = rec.last_error.clone().unwrap_or_default();
            return (rec, HlsOutcome::Failed(msg));
        }
    };
    let client = match crate::http::make_client(&settings, &base_url) {
        Ok(c) => c,
        Err(e) => {
            rec.status = Status::Failed;
            rec.last_error = Some(format!("client build failed: {e:#}"));
            let msg = rec.last_error.clone().unwrap_or_default();
            return (rec, HlsOutcome::Failed(msg));
        }
    };
    let auth_hdr = auth.clone();
    let referer_hdr = referer.clone();

    // 1. Fetch the playlist.
    let playlist_text = match fetch_text(&client, &rec.url, &auth_hdr, &referer_hdr).await {
        Ok(t) => t,
        Err(e) => {
            rec.status = Status::Failed;
            rec.last_error = Some(format!("playlist fetch failed: {e:#}"));
            let msg = rec.last_error.clone().unwrap_or_default();
            return (rec, HlsOutcome::Failed(msg));
        }
    };

    // 2. Master playlist -> pick the highest-bandwidth variant (and capture the
    //    separate audio rendition URL when the stream uses one).
    let (playlist_url, playlist_text, audio_url, variant_bw) =
        match pick_variant(&client, &rec.url, &playlist_text, &auth_hdr, &referer_hdr).await {
            Ok(v) => v,
            Err(e) => {
                rec.status = Status::Failed;
                rec.last_error = Some(format!("{e:#}"));
                let msg = rec.last_error.clone().unwrap_or_default();
                return (rec, HlsOutcome::Failed(msg));
            }
        };

    // 3. Parse the media playlist into ordered segments, the fMP4 init
    //    section (EXT-X-MAP) and any per-segment AES-128 keys.
    let media = match MediaPlaylist::parse(&playlist_url, &playlist_text) {
        Ok(m) => m,
        Err(e) => {
            rec.status = Status::Failed;
            rec.last_error = Some(format!("{e:#}"));
            let msg = rec.last_error.clone().unwrap_or_default();
            return (rec, HlsOutcome::Failed(msg));
        }
    };
    if media.segments.is_empty() {
        rec.status = Status::Failed;
        rec.last_error = Some(
            "no media segments found in playlist (live streams are not supported)".into(),
        );
        let msg = rec.last_error.clone().unwrap_or_default();
        return (rec, HlsOutcome::Failed(msg));
    }

    // Estimate the total transfer so progress can show a percentage: an HLS
    // stream has no Content-Length for the whole file, so use the media
    // seconds × the variant's bandwidth (plus a ~128 kbps guess for a
    // separate audio rendition). The estimate is refined from measured
    // bytes as segments land (below).
    let dur_sum: f64 = media.segments.iter().map(|s| s.duration).sum();
    let audio_est = if audio_url.is_some() {
        estimate_total_bytes(dur_sum, 128_000)
    } else {
        0
    };
    let est_total = estimate_total_bytes(dur_sum, variant_bw).saturating_add(audio_est);
    if let Some(u) = &ui {
        u.begin();
        if est_total > 0 {
            u.set_total(est_total);
        }
    }

    // 4. Download segments concurrently into ordered part files. The fMP4
    //    init section is written as part 0 so the assembled file is a
    //    self-contained MP4 from its very first byte.
    let out_path = rec.save_path.clone();
    if let Some(parent) = out_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let part_dir = settings.temp_path.join(format!("d{}_hls", rec.id));
    let _ = std::fs::create_dir_all(&part_dir);
    let init_part = part_dir.join("seg_000000.init");

    let mut total: u64 = 0;
    let key_cache: KeyCache = Arc::new(tokio::sync::Mutex::new(HashMap::new()));

    if let Some((init_url, init_range)) = media.init.clone() {
        match fetch_bytes(&client, &init_url, init_range, &auth_hdr, &referer_hdr).await {
            Ok(bytes) => {
                if std::fs::write(&init_part, &bytes).is_ok() {
                    total += bytes.len() as u64;
                }
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&part_dir);
                rec.status = Status::Failed;
                rec.last_error = Some(format!("init segment download failed: {e:#}"));
                let msg = rec.last_error.clone().unwrap_or_default();
                return (rec, HlsOutcome::Failed(msg));
            }
        }
    }

    let seg_count = media.segments.len();
    let mut done_seg: usize = 0;
    let mut last_est = est_total;
    const WAVE: usize = 4;
    let mut idx = 0usize;
    while idx < seg_count {
        if cancel.borrow().to_owned() {
            rec.status = Status::Paused;
            rec.last_error = None;
            let _ = std::fs::remove_dir_all(&part_dir);
            return (rec, HlsOutcome::Cancelled);
        }
        if let Some(q) = &quota {
            if q.tripped() {
                rec.status = Status::Paused;
                rec.last_error = Some("Download limits exceeded!".into());
                let _ = std::fs::remove_dir_all(&part_dir);
                return (rec, HlsOutcome::Cancelled);
            }
        }
        let wave: Vec<Segment> = media.segments[idx..(idx + WAVE).min(seg_count)].to_vec();
        let mut joins = Vec::new();
        for (k, seg) in wave.into_iter().enumerate() {
            let client = client.clone();
            let limiter = limiter.clone();
            let part = part_dir.join(format!("seg_{:06}.part", idx + k + 1));
            let a = auth_hdr.clone();
            let r = referer_hdr.clone();
            let key_cache = Arc::clone(&key_cache);
            joins.push(tokio::spawn(async move {
                fetch_and_write_segment(&client, &seg, &part, &limiter, &a, &r, &key_cache).await
            }));
        }
        for j in joins {
            let sz = match j.await {
                Ok(Ok(sz)) => {
                    total += sz;
                    sz
                }
                Ok(Err(e)) => {
                    let _ = std::fs::remove_dir_all(&part_dir);
                    rec.status = Status::Failed;
                    rec.last_error = Some(format!("segment download failed: {e:#}"));
                    let msg = rec.last_error.clone().unwrap_or_default();
                    return (rec, HlsOutcome::Failed(msg));
                }
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&part_dir);
                    rec.status = Status::Failed;
                    rec.last_error = Some(format!("segment worker panicked: {e}"));
                    let msg = rec.last_error.clone().unwrap_or_default();
                    return (rec, HlsOutcome::Failed(msg));
                }
            };
            done_seg += 1;
            if let Some(u) = &ui {
                // `on_bytes` is incremental: report this segment's size,
                // not the running total.
                u.on_bytes(sz);
                // Refine the total estimate from measured bytes: average
                // segment size × segment count (+ the audio guess), clamped
                // so the percentage never runs ahead of downloaded bytes.
                let est = ((total as f64 / done_seg as f64) * seg_count as f64) as u64
                    + audio_est;
                let est = est.max(total);
                if est != last_est {
                    last_est = est;
                    u.set_total(est);
                }
            }
        }
        idx += WAVE;
    }


    // 5. Assemble init + all parts into one track file.
    let assembled = part_dir.join(if media.init.is_some() {
        "assembled.mp4"
    } else {
        "assembled.ts"
    });
    let mut out = match tokio::fs::File::create(&assembled).await {
        Ok(f) => f,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&part_dir);
            rec.status = Status::Failed;
            rec.last_error = Some(format!("cannot create output: {e}"));
            let msg = rec.last_error.clone().unwrap_or_default();
            return (rec, HlsOutcome::Failed(msg));
        }
    };
    use tokio::io::AsyncWriteExt;
    if media.init.is_some() {
        if let Ok(bytes) = tokio::fs::read(&init_part).await {
            if let Err(e) = out.write_all(&bytes).await {
                let _ = std::fs::remove_dir_all(&part_dir);
                rec.status = Status::Failed;
                rec.last_error = Some(format!("write failed during assembly: {e}"));
                let msg = rec.last_error.clone().unwrap_or_default();
                return (rec, HlsOutcome::Failed(msg));
            }
        }
    }
    for i in 0..seg_count {
        let part = part_dir.join(format!("seg_{:06}.part", i + 1));
        match tokio::fs::read(&part).await {
            Ok(bytes) => {
                if let Err(e) = out.write_all(&bytes).await {
                    let _ = std::fs::remove_dir_all(&part_dir);
                    rec.status = Status::Failed;
                    rec.last_error = Some(format!("write failed during assembly: {e}"));
                    let msg = rec.last_error.clone().unwrap_or_default();
                    return (rec, HlsOutcome::Failed(msg));
                }
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&part_dir);
                rec.status = Status::Failed;
                rec.last_error = Some(format!("missing segment part: {e}"));
                let msg = rec.last_error.clone().unwrap_or_default();
                return (rec, HlsOutcome::Failed(msg));
            }
        }
    }
    let _ = out.flush().await;
    let _ = out.sync_all().await;
    drop(out);

    // 6. Mux the separate audio track and remux to a standard MP4 when FFmpeg
    //    is available. The video variant is silent (sound is a separate
    //    rendition) and a raw TS / bare video-only fMP4 often "cannot render",
    //    so this step is what makes the saved file playable with audio.
    let ffmpeg = crate::mux::find_ffmpeg(&settings.ffmpeg_path);
    let muxed = part_dir.join("muxed.mp4");
    let mut produced = false;
    if let Some(ff) = &ffmpeg {
        if let Some(aurl) = &audio_url {
            let audio_tmp = part_dir.join("audio");
            if let Ok(na) = download_playlist_to_file(
                &client,
                aurl,
                &audio_tmp,
                &auth_hdr,
                &referer_hdr,
                &limiter,
                &cancel,
                ui.as_ref(),
            )
            .await
            {
                total += na;
                produced = crate::mux::mux_av(ff, &assembled, &audio_tmp, &muxed);
            }
        }
        if !produced {
            produced = crate::mux::remux(ff, &assembled, &muxed);
        }
    }
    let final_path = if produced {
        rec.save_path.with_extension("mp4")
    } else {
        rec.save_path.clone()
    };
    let source = if produced { &muxed } else { &assembled };
    if let Some(parent) = final_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::remove_file(&final_path);
    if let Err(e) = std::fs::copy(source, &final_path) {
        let _ = std::fs::remove_dir_all(&part_dir);
        rec.status = Status::Failed;
        rec.last_error = Some(format!("write failed: {e}"));
        let msg = rec.last_error.clone().unwrap_or_default();
        return (rec, HlsOutcome::Failed(msg));
    }
    if audio_url.is_some() && !produced {
        crate::logfile::log(
            "HLS",
            "video saved without audio: install FFmpeg to merge the separate audio track",
        );
    }
    let _ = std::fs::remove_dir_all(&part_dir);
    let _ = done_seg;

    rec.save_path = final_path;
    let final_size = std::fs::metadata(&rec.save_path).map(|m| m.len()).unwrap_or(total);
    rec.file_size = final_size;
    rec.status = Status::Complete;
    rec.last_error = None;
    (rec, HlsOutcome::Complete { total: final_size })
}


impl MediaPlaylist {
    /// Parse a media playlist into ordered segments, reading the fMP4 init
    /// section (`#EXT-X-MAP`), the byte ranges (`#EXT-X-BYTERANGE`) and the
    /// AES-128 keys (`#EXT-X-KEY`). Returns an error for encryption schemes we
    /// cannot decrypt (SAMPLE-AES / DRM) instead of writing a corrupt file.
    fn parse(base_url: &str, text: &str) -> Result<Self> {
        let base = url::Url::parse(base_url).context("bad playlist URL")?;
        let mut segments: Vec<Segment> = Vec::new();
        let mut init: Option<(String, Option<(u64, u64)>)> = None;
        let mut key = KeyState::None;
        let mut media_seq: u64 = 0;
        let mut pending_range: Option<(u64, u64)> = None;
        // Running offset for `#EXT-X-BYTERANGE` without an explicit `@offset`.
        let mut next_range_offset: u64 = 0;
        // `#EXTINF` for the next segment URI, and `#EXT-X-TARGETDURATION` as
        // the fallback when a segment has no `#EXTINF` of its own.
        let mut pending_duration: f64 = 0.0;
        let mut target_duration: f64 = 0.0;

        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
                media_seq = rest.trim().parse().unwrap_or(0);
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
                let attrs = parse_attribute_list(rest);
                let method = attrs.get("METHOD").cloned().unwrap_or_default();
                if method.eq_ignore_ascii_case("NONE") {
                    key = KeyState::None;
                } else if method.eq_ignore_ascii_case("AES-128") {
                    let keyformat = attrs.get("KEYFORMAT").cloned().unwrap_or_default();
                    if !keyformat.is_empty() && !keyformat.eq_ignore_ascii_case("identity") {
                        key = KeyState::Unsupported(format!("key format {keyformat}"));
                    } else if let Some(uri) = attrs.get("URI").cloned() {
                        let uri = base.join(&uri).map(|u| u.to_string()).unwrap_or(uri);
                        let iv = attrs.get("IV").and_then(|v| parse_hex_iv(v));
                        key = KeyState::Aes128(Arc::new(KeyInfo { uri, iv }));
                    } else {
                        key = KeyState::Unsupported("AES-128 key without URI".into());
                    }
                } else {
                    key = KeyState::Unsupported(format!("METHOD={method}"));
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
                let attrs = parse_attribute_list(rest);
                if let Some(uri) = attrs.get("URI").cloned() {
                    let uri = base.join(&uri).map(|u| u.to_string()).unwrap_or(uri);
                    let range = attrs
                        .get("BYTERANGE")
                        .and_then(|v| parse_byte_range(v, 0));
                    init = Some((uri, range));
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
                if let Some((len, off)) = parse_byte_range_explicit(rest.trim()) {
                    let offset = off.unwrap_or(next_range_offset);
                    pending_range = Some((len, offset));
                    next_range_offset = offset + len;
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXTINF:") {
                // `#EXTINF:<secs>[,<title>]` — only the duration matters here.
                pending_duration = rest
                    .split(',')
                    .next()
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .unwrap_or(0.0);
                continue;
            }
            if let Some(rest) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
                target_duration = rest.trim().parse::<f64>().unwrap_or(0.0);
                continue;
            }
            if line.starts_with('#') {
                continue;
            }
            // Media segment URI.
            let url = base
                .join(line)
                .map(|u| u.to_string())
                .unwrap_or_else(|_| line.to_string());
            let seg_key = match &key {
                KeyState::None => None,
                KeyState::Aes128(k) => Some(Arc::clone(k)),
                KeyState::Unsupported(reason) => {
                    return Err(anyhow!(
                        "playlist is protected with unsupported encryption ({reason}); \
                         it cannot be decrypted"
                    ));
                }
            };
            let range = pending_range.take();
            if range.is_none() {
                next_range_offset = 0;
            }
            let seq = media_seq + segments.len() as u64;
            let duration = if pending_duration > 0.0 {
                pending_duration
            } else {
                target_duration
            };
            pending_duration = 0.0;
            segments.push(Segment {
                url,
                range,
                key: seg_key,
                seq,
                duration,
            });
        }
        Ok(MediaPlaylist { segments, init })
    }
}


async fn fetch_text(
    client: &reqwest::Client,
    url: &str,
    auth: &Option<(String, String)>,
    referer: &Option<String>,
) -> Result<String> {
    let mut req = client
        .get(url)
        .header("Accept", "*/*")
        .header("Accept-Encoding", "identity");
    if let Some(r) = referer.as_deref().filter(|s| !s.is_empty()) {
        req = req.header("Referer", r);
    }
    if let Some((u, p)) = auth {
        req = req.basic_auth(u, Some(p));
    }
    let resp = req.send().await.context("request failed")?;
    if !resp.status().is_success() {
        anyhow::bail!("HTTP {}", resp.status().as_u16());
    }
    Ok(resp.text().await.context("read body failed")?)
}

/// If `text` is a master playlist (contains #EXT-X-STREAM-INF), fetch
/// the highest-bandwidth variant and return its URL + text, plus the URL of
/// its separate audio rendition (`#EXT-X-MEDIA:TYPE=AUDIO`) when the stream
/// keeps sound in its own playlist. The fourth element is the chosen
/// variant's `BANDWIDTH` (0 when the input was already a media playlist),
/// used to estimate the total download size.
async fn pick_variant(
    client: &reqwest::Client,
    base_url: &str,
    text: &str,
    auth: &Option<(String, String)>,
    referer: &Option<String>,
) -> Result<(String, String, Option<String>, u64)> {
    if !text.contains("#EXT-X-STREAM-INF") {
        return Ok((base_url.to_string(), text.to_string(), None, 0));
    }
    let base = url::Url::parse(base_url).context("bad playlist URL")?;

    // Audio renditions by group id (prefer DEFAULT=YES).
    let mut audio: HashMap<String, (String, bool)> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let attrs = parse_attribute_list(rest);
            if attrs.get("TYPE").map(|t| t.eq_ignore_ascii_case("AUDIO")).unwrap_or(false) {
                if let (Some(group), Some(uri)) = (attrs.get("GROUP-ID"), attrs.get("URI")) {
                    let resolved = base.join(uri).map(|u| u.to_string()).unwrap_or_else(|_| uri.clone());
                    let is_default = attrs.get("DEFAULT").map(|d| d.eq_ignore_ascii_case("YES")).unwrap_or(false);
                    match audio.get(group) {
                        Some((_, true)) => {}
                        _ => {
                            audio.insert(group.clone(), (resolved, is_default));
                        }
                    }
                }
            }
        }
    }

    let mut best: Option<(u64, String, Option<String>)> = None;
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if line.starts_with("#EXT-X-STREAM-INF") {
            // `BANDWIDTH=` is not the first token on the line (the prefix is
            // `#EXT-X-STREAM-INF:`), so search for it anywhere in the tag.
            let bw = line
                .split("BANDWIDTH=")
                .nth(1)
                .and_then(|rest| rest.split([',', ' ']).next())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(0);
            let audio_group = line
                .split("AUDIO=")
                .nth(1)
                .and_then(|rest| rest.split([',', ' ']).next())
                .map(|g| g.trim().trim_matches('"').to_string());
            if let Some(next) = lines[i + 1..]
                .iter()
                .find(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))
            {
                let next_url = next.trim();
                if let Ok(u) = base.join(next_url) {
                    if best.as_ref().map(|b| bw > b.0).unwrap_or(true) {
                        best = Some((bw, u.to_string(), audio_group));
                    }
                }
            }
        }
        i += 1;
    }
    let (bw, variant_url, audio_group) =
        best.ok_or_else(|| anyhow!("master playlist had no variants"))?;
    let audio_url = audio_group.and_then(|g| audio.get(&g).map(|(u, _)| u.clone()));
    let text = fetch_text(client, &variant_url, auth, referer).await?;
    Ok((variant_url, text, audio_url, bw))
}

/// Fetch bytes, honouring an optional `Range` request for byte-range segments.
async fn fetch_bytes(
    client: &reqwest::Client,
    url: &str,
    range: Option<(u64, u64)>,
    auth: &Option<(String, String)>,
    referer: &Option<String>,
) -> Result<Vec<u8>> {
    let mut req = client
        .get(url)
        .header("Accept", "*/*")
        .header("Accept-Encoding", "identity");
    if let Some(r) = referer.as_deref().filter(|s| !s.is_empty()) {
        req = req.header("Referer", r);
    }
    if let Some((u, p)) = auth {
        req = req.basic_auth(u, Some(p));
    }
    if let Some((len, off)) = range {
        let end = off + len.saturating_sub(1);
        req = req.header("Range", format!("bytes={off}-{end}"));
    }
    let resp = req.send().await.context("request failed")?;
    if !resp.status().is_success() {
        anyhow::bail!("HTTP {}", resp.status().as_u16());
    }
    resp.bytes().await.map(|b| b.to_vec()).context("read body failed")
}


/// Download one segment, decrypt it when it is AES-128 encrypted, and write
/// the plaintext to its ordered part file. Retries transient failures.
async fn fetch_and_write_segment(
    client: &reqwest::Client,
    seg: &Segment,
    part: &std::path::PathBuf,
    limiter: &Arc<crate::limiter::SpeedLimiter>,
    auth: &Option<(String, String)>,
    referer: &Option<String>,
    key_cache: &KeyCache,
) -> Result<u64> {
    let mut attempt = 0;
    let mut bytes = loop {
        attempt += 1;
        match fetch_bytes(client, &seg.url, seg.range, auth, referer).await {
            Ok(b) => break b,
            Err(e) => {
                if attempt <= 2 {
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    continue;
                }
                return Err(e);
            }
        }
    };

    // AES-128-CBC decryption: fetch (and cache) the key, derive the IV from the
    // key's explicit IV or the segment's media sequence number.
    if let Some(key) = &seg.key {
        let key_bytes = get_key(client, key, auth, referer, key_cache).await?;
        let iv = key.iv.unwrap_or_else(|| seq_iv(seg.seq));
        let plain = aes128_cbc_decrypt(&key_bytes, &iv, &bytes)?;
        bytes = pkcs7_unpad(plain);
    }

    let len = bytes.len() as u64;
    limiter.acquire(len).await;
    std::fs::write(part, &bytes).context("write segment part failed")?;
    Ok(len)
}

/// Fetch a 16-byte AES-128 key, caching it by URI so the whole playlist only
/// downloads the key once even with several concurrent workers.
async fn get_key(
    client: &reqwest::Client,
    key: &KeyInfo,
    auth: &Option<(String, String)>,
    referer: &Option<String>,
    key_cache: &KeyCache,
) -> Result<Arc<Vec<u8>>> {
    {
        let cache = key_cache.lock().await;
        if let Some(k) = cache.get(&key.uri) {
            return Ok(Arc::clone(k));
        }
    }
    let bytes = fetch_bytes(client, &key.uri, None, auth, referer).await?;
    if bytes.len() != 16 {
        anyhow::bail!("AES-128 key has {} bytes (expected 16)", bytes.len());
    }
    let shared = Arc::new(bytes);
    key_cache
        .lock()
        .await
        .insert(key.uri.clone(), Arc::clone(&shared));
    Ok(shared)
}

/// HLS default IV: the segment's media sequence number as a big-endian 128-bit
/// value (RFC 8216 §5.2).
fn seq_iv(seq: u64) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[8..].copy_from_slice(&seq.to_be_bytes());
    iv
}

/// AES-128-CBC decryption (no padding removal) using the `aes` crate.
fn aes128_cbc_decrypt(key: &[u8], iv: &[u8; 16], data: &[u8]) -> Result<Vec<u8>> {
    use aes::cipher::{BlockDecrypt, KeyInit};
    use aes::Aes128;
    if key.len() != 16 {
        anyhow::bail!("AES-128 key must be 16 bytes, got {}", key.len());
    }
    if data.is_empty() || data.len() % 16 != 0 {
        anyhow::bail!(
            "encrypted segment length {} is not a multiple of 16",
            data.len()
        );
    }
    let cipher = Aes128::new_from_slice(key).map_err(|_| anyhow!("invalid AES-128 key"))?;
    let mut out = Vec::with_capacity(data.len());
    let mut prev = *iv;
    for chunk in data.chunks_exact(16) {
        let ct: [u8; 16] = chunk.try_into().expect("16-byte chunk");
        let mut block: aes::cipher::Block<Aes128> = ct.into();
        cipher.decrypt_block(&mut block);
        let dec: [u8; 16] = block.into();
        let mut plain = [0u8; 16];
        for i in 0..16 {
            plain[i] = dec[i] ^ prev[i];
        }
        out.extend_from_slice(&plain);
        prev = ct;
    }
    Ok(out)
}

/// Remove PKCS#7 padding from a decrypted segment.
fn pkcs7_unpad(mut data: Vec<u8>) -> Vec<u8> {
    if let Some(&pad) = data.last() {
        let p = pad as usize;
        if (1..=16).contains(&p)
            && data.len() >= p
            && data[data.len() - p..].iter().all(|&b| b == pad)
        {
            data.truncate(data.len() - p);
        }
    }
    data
}


/// Parse an HLS attribute list (`KEY=value` / `KEY="quoted value"`) into a map
/// with upper-cased keys.
fn parse_attribute_list(text: &str) -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    let mut key = String::new();
    let mut value = String::new();
    let mut in_key = true;
    let mut in_quotes = false;
    for ch in text.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '=' if in_key && !in_quotes => in_key = false,
            ',' if !in_quotes => {
                if !key.is_empty() {
                    attrs.insert(key.trim().to_ascii_uppercase(), value.trim().to_string());
                }
                key.clear();
                value.clear();
                in_key = true;
            }
            _ => {
                if in_key {
                    key.push(ch);
                } else {
                    value.push(ch);
                }
            }
        }
    }
    if !key.is_empty() {
        attrs.insert(key.trim().to_ascii_uppercase(), value.trim().to_string());
    }
    attrs
}

/// Parse `"<length>[@<offset>]"` from a byte-range attribute.
fn parse_byte_range_explicit(s: &str) -> Option<(u64, Option<u64>)> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((len, off)) = s.split_once('@') {
        Some((len.trim().parse().ok()?, Some(off.trim().parse().ok()?)))
    } else {
        Some((s.parse().ok()?, None))
    }
}

/// Parse `"<length>[@<offset>]"` with a default offset.
fn parse_byte_range(s: &str, default_offset: u64) -> Option<(u64, u64)> {
    let (len, off) = parse_byte_range_explicit(s)?;
    Some((len, off.unwrap_or(default_offset)))
}

/// Parse a `0x`-prefixed hex IV into 16 bytes (left-padded when short).
fn parse_hex_iv(value: &str) -> Option<[u8; 16]> {
    let v = value.trim();
    let v = v
        .strip_prefix("0x")
        .or_else(|| v.strip_prefix("0X"))
        .unwrap_or(v);
    let mut hex: String = v.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() > 32 {
        hex = hex[hex.len() - 32..].to_string();
    }
    while hex.len() < 32 {
        hex.insert(0, '0');
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// True when a URL points at an HLS playlist.
pub fn is_hls_url(url: &str) -> bool {
    let lower = url.split(['#', '?']).next().unwrap_or("").to_lowercase();
    lower.ends_with(".m3u8")
}

/// Estimated bytes for `duration_secs` of media at `bandwidth` bits/s.
/// Returns 0 when either input is unknown, so callers can skip reporting.
fn estimate_total_bytes(duration_secs: f64, bandwidth: u64) -> u64 {
    if duration_secs <= 0.0 || bandwidth == 0 {
        0
    } else {
        (duration_secs * bandwidth as f64 / 8.0) as u64
    }
}


/// Download a whole media playlist (init + every segment, decrypted when
/// needed) into one file. Used for the separate audio rendition, which is a
/// playlist of its own.
async fn download_playlist_to_file(
    client: &reqwest::Client,
    playlist_url: &str,
    out_path: &std::path::Path,
    auth: &Option<(String, String)>,
    referer: &Option<String>,
    limiter: &Arc<crate::limiter::SpeedLimiter>,
    cancel: &watch::Receiver<bool>,
    ui: Option<&Arc<dyn crate::ui::ProgressSink>>,
) -> Result<u64> {
    let text = fetch_text(client, playlist_url, auth, referer).await?;
    let media = MediaPlaylist::parse(playlist_url, &text)?;
    if media.segments.is_empty() {
        anyhow::bail!("audio playlist has no segments");
    }
    use std::io::Write;
    let mut out = std::fs::File::create(out_path).context("cannot create audio file")?;
    let mut total = 0u64;
    let key_cache: KeyCache = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    if let Some((init_url, init_range)) = media.init.clone() {
        let bytes = fetch_bytes(client, &init_url, init_range, auth, referer).await?;
        out.write_all(&bytes).context("write failed")?;
        total += bytes.len() as u64;
        if let Some(u) = ui {
            u.on_bytes(bytes.len() as u64);
        }
    }
    for seg in &media.segments {
        if *cancel.borrow() {
            anyhow::bail!("cancelled");
        }
        let mut bytes = fetch_bytes(client, &seg.url, seg.range, auth, referer).await?;
        if let Some(key) = &seg.key {
            let key_bytes = get_key(client, key, auth, referer, &key_cache).await?;
            let iv = key.iv.unwrap_or_else(|| seq_iv(seg.seq));
            bytes = pkcs7_unpad(aes128_cbc_decrypt(&key_bytes, &iv, &bytes)?);
        }
        limiter.acquire(bytes.len() as u64).await;
        out.write_all(&bytes).context("write failed")?;
        total += bytes.len() as u64;
        if let Some(u) = ui {
            u.on_bytes(bytes.len() as u64);
        }
    }
    let _ = out.flush();
    let _ = out.sync_all();
    Ok(total)
}



#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_playlist_selects_the_highest_bandwidth_variant() {
        let text = "#EXTM3U\n\
            #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\nlow/index.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\nhigh/index.m3u8\n";
        let base = url::Url::parse("https://cdn.test/master.m3u8").unwrap();
        let mut best: Option<(u64, String)> = None;
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let line = line.trim();
            if line.starts_with("#EXT-X-STREAM-INF") {
                let bw = line
                    .split("BANDWIDTH=")
                    .nth(1)
                    .and_then(|rest| rest.split([',', ' ']).next())
                    .and_then(|v| v.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                if let Some(next) = lines[i + 1..]
                    .iter()
                    .find(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))
                {
                    let u = base.join(next.trim()).unwrap().to_string();
                    if best.as_ref().map(|b| bw > b.0).unwrap_or(true) {
                        best = Some((bw, u));
                    }
                }
            }
        }
        assert_eq!(best.unwrap().1, "https://cdn.test/high/index.m3u8");
    }

    #[test]
    fn media_playlist_parses_map_and_aes_key() {
        let text = "#EXTM3U\n\
            #EXT-X-MAP:URI=\"init.mp4\"\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"https://cdn.test/key.bin\",IV=0x00000000000000000000000000000001\n\
            #EXTINF:4.0,\nseg1.m4s\n#EXTINF:4.0,\nseg2.m4s\n";
        let media = MediaPlaylist::parse("https://cdn.test/v/index.m3u8", text).unwrap();
        assert_eq!(media.init.as_ref().unwrap().0, "https://cdn.test/v/init.mp4");
        assert_eq!(media.segments.len(), 2);
        let key = media.segments[0].key.as_ref().unwrap();
        assert_eq!(key.uri, "https://cdn.test/key.bin");
        assert_eq!(key.iv.unwrap()[15], 1);
    }

    #[test]
    fn media_playlist_parses_byte_ranges() {
        let text = "#EXTM3U\n\
            #EXT-X-BYTERANGE:100@0\n#EXTINF:4.0,\nall.ts\n\
            #EXT-X-BYTERANGE:200@100\n#EXTINF:4.0,\nall.ts\n";
        let media = MediaPlaylist::parse("https://cdn.test/all.m3u8", text).unwrap();
        assert_eq!(media.segments[0].range, Some((100, 0)));
        assert_eq!(media.segments[1].range, Some((200, 100)));
    }

    #[test]
    fn unsupported_encryption_is_rejected() {
        let text = "#EXTM3U\n\
            #EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key\"\n\
            #EXTINF:4.0,\nseg1.ts\n";
        assert!(MediaPlaylist::parse("https://cdn.test/x.m3u8", text).is_err());
    }

    #[test]
    fn media_playlist_parses_extinf_durations() {
        let text = "#EXTM3U\n\
            #EXT-X-TARGETDURATION:6\n\
            #EXTINF:4.033,\nseg1.ts\n\
            #EXTINF:5.5,Title Here\nseg2.ts\n\
            seg3.ts\n";
        let media = MediaPlaylist::parse("https://cdn.test/v.m3u8", text).unwrap();
        assert_eq!(media.segments.len(), 3);
        assert!((media.segments[0].duration - 4.033).abs() < 1e-9);
        assert!((media.segments[1].duration - 5.5).abs() < 1e-9);
        // A segment without EXTINF falls back to #EXT-X-TARGETDURATION.
        assert!((media.segments[2].duration - 6.0).abs() < 1e-9);
    }

    #[test]
    fn estimate_total_bytes_converts_duration_and_bandwidth() {
        // 100 s at 1 Mbit/s = 12.5 MB.
        assert_eq!(estimate_total_bytes(100.0, 1_000_000), 12_500_000);
        // Unknown inputs yield 0 so callers skip reporting.
        assert_eq!(estimate_total_bytes(0.0, 1_000_000), 0);
        assert_eq!(estimate_total_bytes(100.0, 0), 0);
    }

    #[test]
    fn aes128_cbc_matches_nist_vector() {
        // NIST SP 800-38A F.2.2, first CBC block.
        let key = hex16("2b7e151628aed2a6abf7158809cf4f3c");
        let iv = hex16("000102030405060708090a0b0c0d0e0f");
        let ct = hex_vec("7649abac8119b246cee98e9b12e9197d");
        let pt = aes128_cbc_decrypt(&key, &iv, &ct).unwrap();
        assert_eq!(pt, hex_vec("6bc1bee22e409f96e93d7e117393172a"));
    }

    #[test]
    fn pkcs7_padding_is_stripped() {
        // A full 16-byte block whose last four bytes are the padding value 4.
        let mut block = vec![7u8; 16];
        block[12..].fill(4);
        assert_eq!(pkcs7_unpad(block), vec![7u8; 12]);
        // A bogus trailer is left untouched.
        assert_eq!(pkcs7_unpad(vec![1, 2, 3, 4]), vec![1, 2, 3, 4]);
    }

    fn hex16(s: &str) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap();
        }
        out
    }

    fn hex_vec(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }
}

