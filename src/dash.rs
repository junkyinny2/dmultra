//! DASH (.mpd) download support (IDM-style video grabbing).
//!
//! Fetches the MPD, picks the highest-bandwidth video representation,
//! expands its SegmentTemplate (`$RepresentationID$`, `$Number$`, `$Time$`,
//! `$Bandwidth$`, `$width$`, `$height$`, zero-padded forms like
//! `$Number%05d$`), downloads the initialization section and every media
//! segment, and concatenates them into one fragmented MP4.
//!
//! The previous implementation never resolved relative URLs against the MPD,
//! only replaced `$Number$`, ignored `$Time$`/`$RepresentationID$`, and
//! defaulted a duration-based playlist to a single segment - which is why the
//! saved `.mp4` was unplayable.

use crate::state::{DownloadRec, Status};
use anyhow::{anyhow, Context, Result};
use std::sync::Arc;
use tokio::sync::watch;

pub fn is_dash_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.ends_with(".mpd")
        || lower.contains(".mpd?")
        || lower.contains(".mpd#")
        || lower.contains(".mpd/")
}

pub enum DashOutcome {
    Complete { total: u64 },
    Cancelled,
    Failed(String),
}

/// One DASH representation with everything needed to download it.
#[derive(Clone)]
struct Rep {
    id: String,
    bandwidth: u64,
    width: u64,
    height: u64,
    mime: String,
    base: url::Url,
    init: Option<String>,
    media: String,
    /// `(number, time)` for every segment, already enumerated.
    segments: Vec<(u64, Option<u64>)>,
    start_number: u64,
    /// Total media duration in seconds (from the segment timeline or the
    /// template's fixed duration), used to estimate the download size.
    duration_secs: f64,
}

impl Rep {
    fn is_video(&self) -> bool {
        let m = self.mime.to_ascii_lowercase();
        m.contains("video") || (m.is_empty() && self.width > 0)
    }
    fn is_audio(&self) -> bool {
        let m = self.mime.to_ascii_lowercase();
        m.contains("audio")
    }
    /// True when this track lives in an MP4 container (H.264/AAC family). A
    /// VP9/AV1 WebM track muxed into an MP4 is what players "cannot render".
    fn is_mp4(&self) -> bool {
        let m = self.mime.to_ascii_lowercase();
        m.is_empty() || m.contains("mp4") || m.contains("avc") || m.contains("hvc")
    }
}

pub async fn run_dash(
    state: Arc<tokio::sync::Mutex<crate::state::State>>,
    mut rec: DownloadRec,
    _limiter: Arc<crate::limiter::SpeedLimiter>,
    _quota: Option<Arc<crate::limiter::QuotaTracker>>,
    mut cancel: watch::Receiver<bool>,
    ui: Option<Arc<dyn crate::ui::ProgressSink>>,
    referer: Option<String>,
    auth: Option<(String, String)>,
) -> (DownloadRec, DashOutcome) {
    let settings = { state.lock().await.settings.clone() };
    let mpd_url = match url::Url::parse(&rec.url) {
        Ok(u) => u,
        Err(_) => {
            rec.status = Status::Failed;
            rec.last_error = Some("invalid URL".into());
            let msg = rec.last_error.clone().unwrap_or_default();
            return (rec, DashOutcome::Failed(msg));
        }
    };
    let client = match crate::http::make_client(&settings, &mpd_url) {
        Ok(c) => c,
        Err(e) => {
            rec.status = Status::Failed;
            rec.last_error = Some(format!("client build failed: {e:#}"));
            let msg = rec.last_error.clone().unwrap_or_default();
            return (rec, DashOutcome::Failed(msg));
        }
    };
    let referer_hdr = referer.clone();
    let auth_hdr = auth.clone();

    // Fetch the MPD.
    let mpd = match fetch_text(&client, &rec.url, &auth_hdr, &referer_hdr).await {
        Ok(t) => t,
        Err(e) => {
            rec.status = Status::Failed;
            rec.last_error = Some(format!("mpd fetch failed: {e:#}"));
            let msg = rec.last_error.clone().unwrap_or_default();
            return (rec, DashOutcome::Failed(msg));
        }
    };

    // Resolve the MPD base directory: MPD-level <BaseURL> if present, else the
    // URL of the MPD itself.
    let mpd_base = resolve_mpd_base(&mpd, &mpd_url);
    let reps = parse_representations(&mpd, &mpd_base);
    if reps.is_empty() {
        rec.status = Status::Failed;
        rec.last_error = Some("no downloadable representation found in MPD".into());
        let msg = rec.last_error.clone().unwrap_or_default();
        return (rec, DashOutcome::Failed(msg));
    }

    // Choose the video representation. Prefer the MP4/H.264 family even when a
    // higher-resolution VP9/AV1 (WebM) rendition exists: an MP4 carrying VP9 is
    // exactly the "cannot render" result ordinary players report.
    let want_mp4 = reps.iter().any(|r| r.is_video() && r.is_mp4());
    let chosen = reps
        .iter()
        .filter(|r| r.is_video())
        .filter(|r| !want_mp4 || r.is_mp4())
        .max_by_key(|r| (r.height, r.bandwidth))
        .or_else(|| {
            reps.iter()
                .filter(|r| r.is_video())
                .max_by_key(|r| (r.height, r.bandwidth))
        })
        .or_else(|| reps.iter().filter(|r| !r.is_audio()).max_by_key(|r| r.bandwidth))
        .or_else(|| reps.iter().max_by_key(|r| r.bandwidth))
        .cloned()
        .expect("reps is not empty");

    if chosen.media.is_empty() && chosen.init.is_none() {
        rec.status = Status::Failed;
        rec.last_error = Some("representation has no SegmentTemplate".into());
        let msg = rec.last_error.clone().unwrap_or_default();
        return (rec, DashOutcome::Failed(msg));
    }

    // Pick the best separate audio representation (DASH keeps sound in its own
    // AdaptationSet), matching the chosen video's container family. Without it
    // the muxed result would be silent.
    let audio = reps
        .iter()
        .filter(|r| r.is_audio())
        .filter(|r| !want_mp4 || r.is_mp4())
        .max_by_key(|r| r.bandwidth)
        .or_else(|| reps.iter().filter(|r| r.is_audio()).max_by_key(|r| r.bandwidth))
        .cloned();
    let ffmpeg = crate::mux::find_ffmpeg(&settings.ffmpeg_path);

    // The final container follows the chosen family (MP4 normally, WebM when
    // only VP9/AV1 is available).
    let container_ext = if chosen.is_mp4() { "mp4" } else { "webm" };
    let final_path = if container_ext == "mp4" {
        ensure_mp4(&rec.save_path)
    } else {
        rec.save_path.with_extension("webm")
    };
    if let Some(parent) = final_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp_dir = settings.temp_path.join(format!("d{}_dash", rec.id));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let video_tmp = tmp_dir.join(format!("video.{container_ext}"));

    // Estimate the total transfer so progress can show a percentage: DASH
    // segments carry no Content-Length for the whole file, so use media
    // seconds × bandwidth for the video plus the separate audio rendition.
    if let Some(ui) = &ui {
        ui.begin();
        let mut est = estimate_total_bytes(chosen.bandwidth, chosen.duration_secs);
        if let Some(a) = &audio {
            est = est.saturating_add(estimate_total_bytes(a.bandwidth, a.duration_secs));
        }
        if est > 0 {
            ui.set_total(est);
        }
    }
    let mut total_written = match download_rep(
        &client, &chosen, &video_tmp, &auth_hdr, &referer_hdr, &cancel, ui.as_ref(),
    )
    .await
    {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            let msg = format!("{e:#}");
            if msg.contains("cancelled") {
                rec.status = Status::Paused;
                return (rec, DashOutcome::Cancelled);
            }
            rec.status = Status::Failed;
            rec.last_error = Some(msg.clone());
            return (rec, DashOutcome::Failed(msg));
        }
    };

    // Mux the video and audio into one MP4 (fixes silent video). Fall back to
    // the video track alone when there is no audio, no FFmpeg, or muxing fails.
    let mut produced = false;
    if let Some(ff) = &ffmpeg {
        if let Some(a) = &audio {
            let audio_tmp = tmp_dir.join("audio.mp4");
            if let Ok(na) =
                download_rep(&client, a, &audio_tmp, &auth_hdr, &referer_hdr, &cancel, ui.as_ref())
                    .await
            {
                total_written += na;
                produced = crate::mux::mux_av(ff, &video_tmp, &audio_tmp, &final_path);
            }
        }
        if !produced {
            produced = crate::mux::remux(ff, &video_tmp, &final_path);
        }
    }
    if !produced {
        // No FFmpeg (or it failed): keep the concatenated video track.
        let _ = std::fs::remove_file(&final_path);
        if let Err(e) = std::fs::copy(&video_tmp, &final_path) {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            rec.status = Status::Failed;
            rec.last_error = Some(format!("write failed: {e}"));
            let msg = rec.last_error.clone().unwrap_or_default();
            return (rec, DashOutcome::Failed(msg));
        }
        total_written = std::fs::metadata(&final_path)
            .map(|m| m.len())
            .unwrap_or(total_written);
    }
    let _ = std::fs::remove_dir_all(&tmp_dir);
    rec.save_path = final_path;

    rec.file_size = total_written;
    rec.status = Status::Complete;
    rec.last_error = None;
    {
        let mut st = state.lock().await;
        if let Some(r) = st.get_mut(rec.id) {
            *r = rec.clone();
        } else {
            st.downloads.push(rec.clone());
        }
        let _ = st.save();
    }
    (rec, DashOutcome::Complete { total: total_written })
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
        return Err(anyhow!("HTTP {}", resp.status().as_u16()));
    }
    resp.text().await.context("read body failed")
}

async fn fetch_bytes(
    client: &reqwest::Client,
    url: &str,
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
    let resp = req.send().await.context("request failed")?;
    if !resp.status().is_success() {
        return Err(anyhow!("HTTP {}", resp.status().as_u16()));
    }
    resp.bytes().await.map(|b| b.to_vec()).context("read body failed")
}

/// Resolve the base URL the MPD's relative paths are measured from: the first
/// document-level `<BaseURL>` joined to the MPD URL, otherwise the MPD URL.
fn resolve_mpd_base(mpd: &str, mpd_url: &url::Url) -> url::Url {
    if let Some(base) = text_element(mpd, "BaseURL") {
        if let Ok(joined) = mpd_url.join(base.trim()) {
            return joined;
        }
    }
    mpd_url.clone()
}

/// Parse every `<Representation>` in the MPD into a downloadable `Rep`.
fn parse_representations(mpd: &str, mpd_base: &url::Url) -> Vec<Rep> {
    let mut reps = Vec::new();
    let duration = extract_attr(mpd, "mediaPresentationDuration")
        .and_then(|d| parse_iso_duration(&d))
        .unwrap_or(0.0);

    // Walk adaptation sets, carrying their inherited template/timeline/base.
    let mut rest = mpd;
    while let Some(pos) = rest.find("<AdaptationSet") {
        let after = &rest[pos..];
        let end = after
            .find("</AdaptationSet>")
            .map(|e| e + "</AdaptationSet>".len())
            .or_else(|| after[1..].find("<AdaptationSet").map(|e| e + 1))
            .unwrap_or(after.len());
        let block = &after[..end];
        let adapt_attrs = tag_attr_string(block);
        let adapt_mime = extract_attr(adapt_attrs, "mimeType")
            .or_else(|| extract_attr(adapt_attrs, "contentType"))
            .unwrap_or_default();
        let adapt_base = text_element(block, "BaseURL")
            .and_then(|b| mpd_base.join(b.trim()).ok());
        let adapt_template = find_tag_attrs(block, "SegmentTemplate");
        let adapt_timeline = find_timeline(block);

        // Each representation inherits or overrides the adaptation-level data.
        let mut rep_rest = block;
        while let Some(rp) = rep_rest.find("<Representation") {
            let rep_after = &rep_rest[rp..];
            let rep_end = rep_after[1..]
                .find("<Representation")
                .map(|e| e + 1)
                .unwrap_or(rep_after.len());
            let rep_block = &rep_after[..rep_end];
            let rep_attrs = tag_attr_string(rep_block);
            let id = extract_attr(rep_attrs, "id").unwrap_or_default();
            let bandwidth = extract_attr(rep_attrs, "bandwidth")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let width = extract_attr(rep_attrs, "width")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let height = extract_attr(rep_attrs, "height")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let mime = extract_attr(rep_attrs, "mimeType").unwrap_or_else(|| adapt_mime.clone());
            let base = text_element(rep_block, "BaseURL")
                .and_then(|b| adapt_base.clone().unwrap_or_else(|| mpd_base.clone()).join(b.trim()).ok())
                .or_else(|| adapt_base.clone())
                .unwrap_or_else(|| mpd_base.clone());
            let template = find_tag_attrs(rep_block, "SegmentTemplate")
                .or_else(|| adapt_template.as_deref().map(|s| s.to_string()));
            let timeline = find_timeline(rep_block).or_else(|| adapt_timeline.clone());

            if let Some(template) = template {
                let media = extract_attr(&template, "media").unwrap_or_default();
                let init = extract_attr(&template, "initialization");
                let timescale = extract_attr(&template, "timescale")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(1);
                let seg_duration = extract_attr(&template, "duration")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
                let start_number = extract_attr(&template, "startNumber")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(1);
                let segments = compute_segments(
                    timeline.as_deref(),
                    start_number,
                    timescale,
                    seg_duration,
                    duration,
                );
                let duration_secs =
                    rep_duration_secs(timeline.as_deref(), timescale, seg_duration, segments.len());
                reps.push(Rep {
                    id,
                    bandwidth,
                    width,
                    height,
                    mime,
                    base,
                    init,
                    media,
                    segments,
                    start_number,
                    duration_secs,
                });
            }
            rep_rest = &rep_after[rep_end..];
        }
        rest = &after[end..];
    }
    reps
}


/// Enumerate `(number, time)` for a representation. Honours a
/// `<SegmentTimeline>` when present, else a fixed `duration` over the MPD's
/// total length.
fn compute_segments(
    timeline: Option<&str>,
    start_number: u64,
    timescale: u64,
    seg_duration: u64,
    mpd_duration: f64,
) -> Vec<(u64, Option<u64>)> {
    let mut out = Vec::new();
    if let Some(tl) = timeline {
        let mut number = start_number;
        let mut running: i64 = 0;
        let mut rest = tl;
        while let Some(pos) = rest.find("<S ") {
            let s = &rest[pos..];
            let end = s.find('>').map(|e| e + 1).unwrap_or(s.len());
            let attrs = tag_attr_string(s);
            let t = extract_attr(attrs, "t").and_then(|v| v.parse::<i64>().ok());
            let d = extract_attr(attrs, "d")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            let r = extract_attr(attrs, "r")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            let mut time = t.unwrap_or(running);
            for _ in 0..=r.max(0) {
                out.push((number, Some(time as u64)));
                number += 1;
                time += d;
            }
            running = time;
            rest = &s[end..];
        }
        if !out.is_empty() {
            return out;
        }
    }
    // Fixed-duration numbering.
    if seg_duration > 0 && timescale > 0 && mpd_duration > 0.0 {
        let seg_secs = seg_duration as f64 / timescale as f64;
        let count = (mpd_duration / seg_secs).ceil() as u64;
        for i in 0..count {
            out.push((start_number + i, None));
        }
    }
    out
}

/// Expand a SegmentTemplate into a concrete path, substituting the DASH
/// identifiers and their zero-padded forms (`$Number%05d$`).
fn expand_template(template: &str, rep: &Rep, number: Option<u64>, time: Option<u64>) -> String {
    let mut s = template.replace("$$", "\u{0}"); // protect literal '$'
    // Identifier replacements ($Name$ and $Name%0Nd$).
    let number_val = number.unwrap_or(0);
    s = replace_identifier(&s, "Number", &number_val.to_string());
    let time_val = time.unwrap_or(0);
    s = replace_identifier(&s, "Time", &time_val.to_string());
    s = replace_identifier(&s, "RepresentationID", &rep.id);
    s = replace_identifier(&s, "Bandwidth", &rep.bandwidth.to_string());
    s = replace_identifier(&s, "width", &rep.width.to_string());
    s = replace_identifier(&s, "height", &rep.height.to_string());
    s.replace('\u{0}', "$")
}

/// Replace `$name$` and `$name%0Nd$` occurrences with `value`.
fn replace_identifier(s: &str, name: &str, value: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut rest = s;
    let needle = format!("${name}");
    loop {
        match rest.find(&needle) {
            Some(pos) => {
                result.push_str(&rest[..pos]);
                let tail = &rest[pos + needle.len()..];
                // Optional printf-style format up to the closing '$'.
                if let Some(close) = tail.find('$') {
                    let fmt = &tail[..close];
                    let formatted = format_identifier(fmt, value);
                    result.push_str(&formatted);
                    rest = &tail[close + 1..];
                } else {
                    // No closing '$': leave the rest untouched.
                    result.push_str(&rest[pos..]);
                    rest = "";
                    break;
                }
            }
            None => {
                result.push_str(rest);
                break;
            }
        }
    }
    result
}

/// Apply a printf-style width format (`"%05d"`) to a numeric string.
fn format_identifier(fmt: &str, value: &str) -> String {
    if fmt.is_empty() {
        return value.to_string();
    }
    // Accept "%0Nd" / "%Nd" / "%d"; anything else falls back to the raw value.
    let body = fmt.trim_end_matches('d');
    if let Some(rest) = body.strip_prefix('%') {
        let width: usize = rest
            .trim_start_matches('0')
            .parse()
            .unwrap_or(0);
        if width > 0 {
            return format!("{value:0>width$}");
        }
    }
    value.to_string()
}

/// Resolve a (possibly relative) expanded path against the representation base.
fn resolve_url(base: &url::Url, path: &str) -> String {
    if let Ok(abs) = url::Url::parse(path) {
        if abs.has_host() {
            return abs.to_string();
        }
    }
    base.join(path).map(|u| u.to_string()).unwrap_or_else(|_| path.to_string())
}


/// Attribute portion of a tag whose text starts at `<` (up to the first `>`).
fn tag_attr_string(tag: &str) -> &str {
    let start = tag.find('<').map(|i| i + 1).unwrap_or(0);
    let end = tag[start..].find('>').map(|i| i + start).unwrap_or(tag.len());
    &tag[start..end]
}

/// Read an attribute value (`name="value"`) from a tag's attribute string.
fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=");
    let mut search = 0;
    while let Some(pos) = attrs[search..].find(&needle) {
        let abs = search + pos;
        let boundary_ok = abs == 0 || {
            let c = attrs.as_bytes()[abs - 1];
            !(c.is_ascii_alphanumeric() || c == b'-' || c == b':' || c == b'_')
        };
        if boundary_ok {
            let rest = &attrs[abs + needle.len()..];
            if let Some(stripped) = rest.strip_prefix('"') {
                if let Some(end) = stripped.find('"') {
                    return Some(stripped[..end].to_string());
                }
            } else if let Some(stripped) = rest.strip_prefix('\'') {
                if let Some(end) = stripped.find('\'') {
                    return Some(stripped[..end].to_string());
                }
            }
        }
        search = abs + needle.len();
    }
    None
}

/// Text content of the first `<name>...</name>` element.
fn text_element(s: &str, name: &str) -> Option<String> {
    let open = format!("<{name}");
    let start = s.find(&open)?;
    let after = &s[start..];
    let gt = after.find('>')?;
    // Self-closing element has no text.
    if after[..gt].ends_with('/') {
        return None;
    }
    let body = &after[gt + 1..];
    let close = format!("</{name}>");
    let end = body.find(&close)?;
    Some(body[..end].to_string())
}

/// Attribute string of the first `<name ...>` tag within `s`.
fn find_tag_attrs(s: &str, name: &str) -> Option<String> {
    let open = format!("<{name}");
    let pos = s.find(&open)?;
    Some(tag_attr_string(&s[pos..]).to_string())
}

/// Inner text of the first `<SegmentTimeline>...</SegmentTimeline>`.
fn find_timeline(s: &str) -> Option<String> {
    let open = s.find("<SegmentTimeline")?;
    let after = &s[open..];
    let body = &after[after.find('>')? + 1..];
    let end = body.find("</SegmentTimeline>")?;
    Some(body[..end].to_string())
}

/// Parse an ISO-8601 duration (`PT1H2M3.5S`) into seconds.
fn parse_iso_duration(value: &str) -> Option<f64> {
    let s = value.trim();
    let s = s.strip_prefix("P").or_else(|| s.strip_prefix("p"))?;
    let mut total = 0.0f64;
    let mut num = String::new();
    let mut in_time = false;
    for ch in s.chars() {
        match ch {
            'T' | 't' => in_time = true,
            '0'..='9' | '.' => num.push(ch),
            unit => {
                let v: f64 = num.parse().ok()?;
                num.clear();
                total += match unit {
                    'D' | 'd' => v * 86400.0,
                    'H' | 'h' if in_time => v * 3600.0,
                    'M' | 'm' if in_time => v * 60.0,
                    'S' | 's' => v,
                    _ => 0.0,
                };
            }
        }
    }
    Some(total)
}


/// Ensure the save path ends in `.mp4` (DASH always produces an MP4).
fn ensure_mp4(path: &std::path::Path) -> std::path::PathBuf {
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("m4v") => {
            path.to_path_buf()
        }
        _ => path.with_extension("mp4"),
    }
}

/// Total media seconds for a representation: the sum of its
/// `<SegmentTimeline>` entries when present, else `seg_duration /
/// timescale × segment count`. 0 when neither is known.
fn rep_duration_secs(
    timeline: Option<&str>,
    timescale: u64,
    seg_duration: u64,
    count: usize,
) -> f64 {
    if let Some(tl) = timeline {
        let mut rest = tl;
        let mut ticks = 0.0f64;
        while let Some(pos) = rest.find("<S ") {
            let s = &rest[pos..];
            let end = s.find('>').map(|e| e + 1).unwrap_or(s.len());
            let attrs = tag_attr_string(s);
            let d = extract_attr(attrs, "d")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            let r = extract_attr(attrs, "r")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            ticks += d as f64 * ((r + 1).max(0)) as f64;
            rest = &s[end.min(s.len())..];
        }
        if timescale > 0 && ticks > 0.0 {
            return ticks / timescale as f64;
        }
    }
    if timescale > 0 && seg_duration > 0 {
        return (seg_duration as f64 / timescale as f64) * count as f64;
    }
    0.0
}

/// Estimated bytes for `duration_secs` of media at `bandwidth` bits/s.
/// Returns 0 when either input is unknown, so callers can skip reporting.
fn estimate_total_bytes(bandwidth: u64, duration_secs: f64) -> u64 {
    if bandwidth == 0 || duration_secs <= 0.0 {
        0
    } else {
        (duration_secs * bandwidth as f64 / 8.0) as u64
    }
}

/// Download a representation (init + segments, in order) into `out_path`.
async fn download_rep(
    client: &reqwest::Client,
    rep: &Rep,
    out_path: &std::path::Path,
    auth: &Option<(String, String)>,
    referer: &Option<String>,
    cancel: &watch::Receiver<bool>,
    ui: Option<&Arc<dyn crate::ui::ProgressSink>>,
) -> Result<u64> {
    use std::io::Write;
    let mut out = std::fs::File::create(out_path).context("cannot create output")?;
    let mut total = 0u64;
    if let Some(init) = &rep.init {
        let url = expand_template(init, rep, None, None);
        let abs = resolve_url(&rep.base, &url);
        let bytes = fetch_bytes(client, &abs, auth, referer)
            .await
            .context("init segment failed")?;
        out.write_all(&bytes).context("write failed")?;
        total += bytes.len() as u64;
    }
    for (number, time) in &rep.segments {
        if *cancel.borrow() {
            anyhow::bail!("cancelled");
        }
        let tpl = expand_template(&rep.media, rep, Some(*number), *time);
        let abs = resolve_url(&rep.base, &tpl);
        let bytes = fetch_bytes(client, &abs, auth, referer)
            .await
            .with_context(|| format!("segment {number} failed"))?;
        out.write_all(&bytes).context("write failed")?;
        total += bytes.len() as u64;
        if let Some(ui) = ui {
            ui.on_bytes(bytes.len() as u64);
        }
    }
    let _ = out.flush();
    let _ = out.sync_all();
    Ok(total)
}



#[cfg(test)]
mod tests {
    use super::*;

    fn rep() -> Rep {
        Rep {
            id: "v1".into(),
            bandwidth: 5000,
            width: 1920,
            height: 1080,
            mime: "video/mp4".into(),
            base: url::Url::parse("https://cdn.test/v1/").unwrap(),
            init: Some("$RepresentationID$/init.mp4".into()),
            media: String::new(),
            segments: Vec::new(),
            start_number: 1,
            duration_secs: 0.0,
        }
    }

    #[test]
    fn template_expands_identifiers_and_padding() {
        let r = rep();
        assert_eq!(
            expand_template("$RepresentationID$/seg-$Number%05d$.m4s", &r, Some(7), None),
            "v1/seg-00007.m4s"
        );
        assert_eq!(expand_template("$Bandwidth$/q", &r, None, None), "5000/q");
        assert_eq!(expand_template("x$$y", &r, None, None), "x$y");
    }

    #[test]
    fn relative_template_resolves_against_base() {
        let r = rep();
        assert_eq!(
            resolve_url(&r.base, "seg-1.m4s"),
            "https://cdn.test/v1/seg-1.m4s"
        );
    }

    #[test]
    fn timeline_segments_enumerate_with_repeats() {
        let tl = r#"<S t="0" d="4" r="2"/><S d="4"/>"#;
        let segs = compute_segments(Some(tl), 1, 1, 0, 0.0);
        assert_eq!(
            segs,
            vec![(1, Some(0)), (2, Some(4)), (3, Some(8)), (4, Some(12))]
        );
    }

    #[test]
    fn fixed_duration_playlist_is_not_truncated() {
        // 10 s presentation, 4 s segments => 3 segments (ceil).
        let segs = compute_segments(None, 1, 1, 4, 10.0);
        assert_eq!(segs, vec![(1, None), (2, None), (3, None)]);
    }

    #[test]
    fn iso_duration_parses() {
        assert_eq!(parse_iso_duration("PT1H2M3.5S").unwrap(), 3723.5);
    }

    #[test]
    fn rep_duration_from_timeline_and_fallback() {
        // SegmentTimeline: 4-tick segments ×3 (r="2") + one more, timescale 1.
        let tl = r#"<S t="0" d="4" r="2"/><S d="4"/>"#;
        assert!((rep_duration_secs(Some(tl), 1, 0, 0) - 16.0).abs() < 1e-9);
        // No timeline: seg_duration / timescale × segment count.
        assert!((rep_duration_secs(None, 90000, 360000, 3) - 12.0).abs() < 1e-9);
        // Nothing known → 0.
        assert_eq!(rep_duration_secs(None, 0, 0, 5), 0.0);
    }

    #[test]
    fn estimate_total_bytes_converts_duration_and_bandwidth() {
        // 100 s at 1 Mbit/s = 12.5 MB.
        assert_eq!(estimate_total_bytes(1_000_000, 100.0), 12_500_000);
        // Unknown inputs yield 0 so callers skip reporting.
        assert_eq!(estimate_total_bytes(0, 100.0), 0);
        assert_eq!(estimate_total_bytes(1_000_000, 0.0), 0);
    }

    #[test]
    fn representation_selection_prefers_best_video() {
        let mpd = r#"<MPD mediaPresentationDuration="PT8S">
  <Period><AdaptationSet mimeType="video/mp4">
    <Representation id="lo" bandwidth="800" width="640" height="360">
      <SegmentTemplate media="v/$RepresentationID$/s-$Number$.m4s" initialization="v/$RepresentationID$/init.mp4" duration="4"/>
    </Representation>
    <Representation id="hi" bandwidth="5000" width="1920" height="1080">
      <SegmentTemplate media="v/$RepresentationID$/s-$Number$.m4s" initialization="v/$RepresentationID$/init.mp4" duration="4"/>
    </Representation>
  </AdaptationSet></Period></MPD>"#;
        let base = url::Url::parse("https://cdn.test/m.mpd").unwrap();
        let reps = parse_representations(mpd, &base);
        let best = reps
            .iter()
            .filter(|r| r.is_video())
            .max_by_key(|r| (r.height, r.bandwidth))
            .unwrap();
        assert_eq!(best.id, "hi");
        assert_eq!(best.segments.len(), 2); // 8s / 4s
        assert_eq!(
            resolve_url(&best.base, &expand_template(best.media.as_str(), best, Some(2), None)),
            "https://cdn.test/v/hi/s-2.m4s"
        );
    }
}

