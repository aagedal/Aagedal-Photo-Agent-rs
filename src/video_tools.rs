//! Cross-platform FFmpeg / FFprobe video probing, GPUI frame extraction, filmstrip
//! thumbnail generation, and frame-accurate still extraction (matching SwiftUI
//! `FullScreenVideoPlayer` and `VideoStillExtractionView`).

use crate::voice_memo::detect_ffmpeg_binary;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

#[allow(dead_code)]
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mov", "m4v", "mkv", "webm", "avi", "mts", "m2ts", "mxf",
];

#[allow(dead_code)]
pub fn is_video_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO_EXTENSIONS.iter().any(|v| v.eq_ignore_ascii_case(e)))
}

pub fn detect_ffprobe_binary() -> String {
    for cand in [
        "/opt/homebrew/bin/ffprobe",
        "/usr/local/bin/ffprobe",
        "/usr/bin/ffprobe",
        "ffprobe",
    ] {
        if cand == "ffprobe" || Path::new(cand).is_file() {
            return cand.to_string();
        }
    }
    "ffprobe".to_string()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoMetadata {
    pub duration_secs: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub video_codec: String,
    pub audio_codec: Option<String>,
    pub creation_time: Option<String>,
}

/// Format seconds as `HH:MM:SS.ff` timecode.
pub fn format_timecode(secs: f64) -> String {
    let clamped = if secs.is_finite() { secs.max(0.0) } else { 0.0 };
    let total_ms = (clamped * 1000.0).round() as u64;
    let h = total_ms / 3_600_000;
    let m = (total_ms % 3_600_000) / 60_000;
    let s = (total_ms % 60_000) / 1000;
    let cs = (total_ms % 1000) / 10;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}.{cs:02}")
    } else {
        format!("{m:02}:{s:02}.{cs:02}")
    }
}

/// Parse `ffprobe -print_format json -show_format -show_streams` JSON output.
pub fn parse_ffprobe_json(json_bytes: &[u8]) -> Result<VideoMetadata> {
    let root: Value = serde_json::from_slice(json_bytes).context("parse ffprobe JSON")?;
    let mut meta = VideoMetadata {
        fps: 25.0,
        ..Default::default()
    };

    if let Some(dur_str) = root.pointer("/format/duration").and_then(Value::as_str)
        && let Ok(d) = dur_str.parse::<f64>()
    {
        meta.duration_secs = d.max(0.0);
    }
    meta.creation_time = root
        .pointer("/format/tags/creation_time")
        .and_then(Value::as_str)
        .map(str::to_string);

    if let Some(streams) = root.get("streams").and_then(Value::as_array) {
        for s in streams {
            let codec_type = s.get("codec_type").and_then(Value::as_str).unwrap_or("");
            if codec_type == "video" && meta.width == 0 {
                meta.width = s.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                meta.height = s.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                meta.video_codec = s
                    .get("codec_name")
                    .and_then(Value::as_str)
                    .unwrap_or("video")
                    .to_string();
                // Check `avg_frame_rate` first, falling back to `r_frame_rate` when `avg_frame_rate`
                // is `"0/0"` (common on VFR / MKV / MOV containers).
                let parse_rate = |val: Option<&Value>| -> Option<f64> {
                    let rate = val?.as_str()?;
                    let mut parts = rate.split('/');
                    let num = parts.next()?.parse::<f64>().ok()?;
                    let den = parts.next()?.parse::<f64>().ok()?;
                    if den > 0.0 && num > 0.0 && (num / den).is_finite() {
                        Some((num / den).clamp(1.0, 240.0))
                    } else {
                        None
                    }
                };
                if let Some(fps) =
                    parse_rate(s.get("avg_frame_rate")).or_else(|| parse_rate(s.get("r_frame_rate")))
                {
                    meta.fps = fps;
                }
            } else if codec_type == "audio" && meta.audio_codec.is_none() {
                meta.audio_codec = s
                    .get("codec_name")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
        }
    }
    Ok(meta)
}

/// Probe video container & stream metadata via `ffprobe`.
pub fn probe_video_metadata(video_path: &Path) -> Result<VideoMetadata> {
    let bin = detect_ffprobe_binary();
    let out = Command::new(&bin)
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(video_path)
        .output()
        .with_context(|| format!("launch ffprobe ('{bin}')"))?;
    if !out.status.success() {
        return Err(anyhow!(
            "ffprobe failed on {}: {}",
            video_path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    parse_ffprobe_json(&out.stdout)
}

/// Build FFmpeg single-frame extraction CLI arguments (fast seek + PNG pipe).
pub fn build_frame_extract_args(
    video_path: &Path,
    timestamp_secs: f64,
    max_edge: Option<u32>,
) -> Vec<String> {
    let ts = format!("{:.3}", timestamp_secs.max(0.0));
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-ss".to_string(),
        ts,
        "-i".to_string(),
        video_path.to_string_lossy().to_string(),
        "-frames:v".to_string(),
        "1".to_string(),
    ];
    if let Some(edge) = max_edge {
        args.push("-vf".to_string());
        args.push(format!(
            "scale='min({edge},iw)':'min({edge},ih)':force_original_aspect_ratio=decrease"
        ));
    }
    args.extend([
        "-f".to_string(),
        "image2pipe".to_string(),
        "-vcodec".to_string(),
        "png".to_string(),
        "-".to_string(),
    ]);
    args
}

/// Extract a single video frame at `timestamp_secs` into `(bgra8, width, height)` for GPUI display.
pub fn extract_video_frame_bgra(
    video_path: &Path,
    timestamp_secs: f64,
    max_edge: u32,
) -> Result<(Vec<u8>, u32, u32)> {
    let bin = detect_ffmpeg_binary();
    let args = build_frame_extract_args(video_path, timestamp_secs, Some(max_edge.clamp(120, 2560)));
    let out = Command::new(&bin)
        .args(&args)
        .output()
        .with_context(|| format!("launch ffmpeg ('{bin}')"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(anyhow!(
            "FFmpeg frame extraction failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let dyn_img = image::load_from_memory(&out.stdout).context("decode extracted video PNG frame")?;
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut bgra = rgba.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Ok((bgra, w, h))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoStillFormat {
    #[default]
    Jpeg,
    Png,
}

impl VideoStillFormat {
    pub const ALL: [Self; 2] = [Self::Jpeg, Self::Png];

    pub fn label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG (Quality 95)",
            Self::Png => "PNG (Lossless)",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }
}

/// Extract a full-resolution still frame from `video_path` at `timestamp_secs` into `dest_dir`,
/// naming it `{stem}_still_{MMSS_cc}.{ext}`.
pub fn save_video_still(
    video_path: &Path,
    timestamp_secs: f64,
    dest_dir: &Path,
    format: VideoStillFormat,
) -> Result<PathBuf> {
    std::fs::create_dir_all(dest_dir)?;
    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let tc_tag = format_timecode(timestamp_secs).replace([':', '.'], "_");
    let mut out_path = dest_dir.join(format!("{stem}_still_{tc_tag}.{}", format.ext()));
    let mut idx = 1usize;
    while out_path.exists() {
        out_path = dest_dir.join(format!("{stem}_still_{tc_tag}_{idx}.{}", format.ext()));
        idx += 1;
    }

    let bin = detect_ffmpeg_binary();
    let safe_ts = if timestamp_secs.is_finite() {
        timestamp_secs.max(0.0)
    } else {
        0.0
    };
    let ts = format!("{safe_ts:.3}");
    let mut cmd = Command::new(&bin);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-ss",
        &ts,
        "-i",
        &video_path.to_string_lossy(),
        "-frames:v",
        "1",
    ]);
    if format == VideoStillFormat::Jpeg {
        cmd.args(["-q:v", "2"]);
    }
    cmd.arg(&out_path);
    let out = cmd
        .output()
        .with_context(|| format!("launch ffmpeg ('{bin}') for still extraction"))?;
    if !out.status.success() || !out_path.is_file() {
        let _ = std::fs::remove_file(&out_path);
        return Err(anyhow!(
            "Failed to save video still: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_timecode_extensions_and_ffprobe_parsing_work() {
        assert!(is_video_path(Path::new("/shoots/clip.MOV")));
        assert!(is_video_path(Path::new("/shoots/match.mp4")));
        assert!(!is_video_path(Path::new("/shoots/photo.ARW")));

        assert_eq!(format_timecode(0.0), "00:00.00");
        assert_eq!(format_timecode(65.42), "01:05.42");
        assert_eq!(format_timecode(3661.5), "01:01:01.50");

        let sample = br#"{
            "format": { "duration": "123.456", "tags": { "creation_time": "2026-06-19T14:22:00Z" } },
            "streams": [
                { "codec_type": "video", "codec_name": "hevc", "width": 3840, "height": 2160, "avg_frame_rate": "60000/1001" },
                { "codec_type": "audio", "codec_name": "aac" }
            ]
        }"#;
        let meta = parse_ffprobe_json(sample).unwrap();
        assert_eq!(meta.width, 3840);
        assert_eq!(meta.height, 2160);
        assert_eq!(meta.video_codec, "hevc");
        assert_eq!(meta.audio_codec.as_deref(), Some("aac"));
        assert!((meta.fps - 59.94).abs() < 0.05);
        assert!((meta.duration_secs - 123.456).abs() < 1e-3);

        let args = build_frame_extract_args(Path::new("/tmp/a.mp4"), 12.5, Some(1280));
        assert!(args.contains(&"12.500".to_string()));
        assert!(args.iter().any(|a| a.contains("scale='min(1280,iw)'")));
    }
}
