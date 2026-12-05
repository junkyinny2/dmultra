//! Audio/video muxing with a user-supplied or auto-detected FFmpeg.
//!
//! DASH and many HLS streams deliver the picture and the sound as **separate
//! tracks**. Downloading only one of them gives either silent video (sound is
//! in another track) or a file some players refuse to open (raw TS / bare
//! fMP4). DM Ultra never bundled FFmpeg, and the `Settings.ffmpeg_path` hook
//! was only used when the user had typed a path - so on a machine that already
//! has FFmpeg installed nothing was ever muxed. [`find_ffmpeg`] now locates an
//! existing install automatically and the downloaders use it to merge the
//! tracks into one standard MP4.

use std::path::Path;
use std::process::{Command, Stdio};

/// Locate an FFmpeg executable: the configured path first, then `PATH`, then
/// the common Windows install locations (including the WinGet shim).
pub fn find_ffmpeg(configured: &str) -> Option<String> {
    let cfg = configured.trim();
    if !cfg.is_empty() {
        if Path::new(cfg).is_file() || runs(cfg) {
            return Some(cfg.to_string());
        }
    }
    if runs("ffmpeg") {
        return Some("ffmpeg".to_string());
    }
    let mut candidates: Vec<String> = vec![
        r"C:\ffmpeg\bin\ffmpeg.exe".to_string(),
        r"C:\Program Files\ffmpeg\bin\ffmpeg.exe".to_string(),
    ];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            std::path::PathBuf::from(local)
                .join("Microsoft")
                .join("WinGet")
                .join("Links")
                .join("ffmpeg.exe")
                .to_string_lossy()
                .to_string(),
        );
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join("ffmpeg.exe");
            if cand.is_file() {
                return Some(cand.to_string_lossy().to_string());
            }
        }
    }
    for cand in candidates {
        if Path::new(&cand).is_file() {
            return Some(cand);
        }
    }
    None
}

fn runs(exe: &str) -> bool {
    Command::new(exe)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn output_ok(out: &Path) -> bool {
    std::fs::metadata(out)
        .map(|m| m.len() > 1024)
        .unwrap_or(false)
}

fn run_ffmpeg(ffmpeg: &str, args: &[String]) -> bool {
    Command::new(ffmpeg)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Mux a video-only file and an audio-only file into one MP4. Tries a plain
/// stream copy first, then the AAC-ADTS fix, then re-encodes the audio.
pub fn mux_av(ffmpeg: &str, video: &Path, audio: &Path, out: &Path) -> bool {
    let _ = std::fs::remove_file(out);
    let v = video.to_string_lossy().to_string();
    let a = audio.to_string_lossy().to_string();
    let o = out.to_string_lossy().to_string();
    let attempts: Vec<Vec<String>> = vec![
        strings(&["-y", "-i", &v, "-i", &a, "-map", "0:v:0", "-map", "1:a:0", "-c", "copy", &o]),
        strings(&[
            "-y", "-i", &v, "-i", &a, "-map", "0:v:0", "-map", "1:a:0", "-c", "copy",
            "-bsf:a", "aac_adtstoasc", &o,
        ]),
        strings(&[
            "-y", "-i", &v, "-i", &a, "-map", "0:v:0", "-map", "1:a:0",
            "-c:v", "copy", "-c:a", "aac", &o,
        ]),
    ];
    for args in attempts {
        if run_ffmpeg(ffmpeg, &args) && output_ok(out) {
            return true;
        }
    }
    false
}

/// Remux a single audio+video file (TS / raw fMP4) into a standard MP4 so
/// ordinary players accept it. Stream-copies first, re-encodes audio as a
/// fallback.
pub fn remux(ffmpeg: &str, input: &Path, out: &Path) -> bool {
    let _ = std::fs::remove_file(out);
    let i = input.to_string_lossy().to_string();
    let o = out.to_string_lossy().to_string();
    let attempts: Vec<Vec<String>> = vec![
        strings(&["-y", "-i", &i, "-map", "0", "-c", "copy", &o]),
        strings(&["-y", "-i", &i, "-map", "0", "-c", "copy", "-bsf:a", "aac_adtstoasc", &o]),
        strings(&["-y", "-i", &i, "-map", "0", "-c:v", "copy", "-c:a", "aac", &o]),
    ];
    for args in attempts {
        if run_ffmpeg(ffmpeg, &args) && output_ok(out) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_ffmpeg_path_is_returned_when_present() {
        // A path that exists (the running exe) is accepted verbatim.
        let exe = std::env::current_exe().unwrap();
        let found = find_ffmpeg(&exe.to_string_lossy());
        assert_eq!(found.as_deref(), Some(exe.to_string_lossy().as_ref()));
    }

    #[test]
    fn unknown_configured_path_falls_through() {
        // A nonsense path must not be returned; either a real ffmpeg or None.
        let found = find_ffmpeg(r"Q:\nope\ffmpeg.exe");
        if let Some(p) = found {
            assert_ne!(p, r"Q:\nope\ffmpeg.exe");
        }
    }
}
