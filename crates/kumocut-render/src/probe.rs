use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ffmpeg::{RenderError, ensure_ffprobe, run_command};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaProbeInfo {
    pub path: String,
    pub format_name: String,
    pub duration_sec: f64,
    pub size_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub video_codec: Option<String>,
    pub has_audio: bool,
    pub audio_codec: Option<String>,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
}

pub fn probe_media(path: &Path) -> Result<MediaProbeInfo, RenderError> {
    ensure_ffprobe()?;
    if !path.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            path.display()
        )));
    }
    let args = vec![
        "-v".to_string(),
        "quiet".to_string(),
        "-print_format".to_string(),
        "json".to_string(),
        "-show_format".to_string(),
        "-show_streams".to_string(),
        path.to_string_lossy().to_string(),
    ];
    let output = run_command("ffprobe", &args)?;
    let root: Value = serde_json::from_slice(&output.stdout)?;

    let format = root.get("format");
    let format_name = format
        .and_then(|f| f.get("format_name"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let duration_sec = format
        .and_then(|f| f.get("duration"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let size_bytes = format
        .and_then(|f| f.get("size"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);

    let mut width = None;
    let mut height = None;
    let mut fps = None;
    let mut video_codec = None;
    let mut has_audio = false;
    let mut audio_codec = None;
    let mut audio_sample_rate = None;
    let mut audio_channels = None;

    if let Some(streams) = root.get("streams").and_then(Value::as_array) {
        for s in streams {
            let codec_type = s.get("codec_type").and_then(Value::as_str).unwrap_or("");
            let is_attached_pic = s
                .get("disposition")
                .and_then(|d| d.get("attached_pic"))
                .and_then(Value::as_u64)
                == Some(1);
            if codec_type == "video" && !is_attached_pic && video_codec.is_none() {
                width = s.get("width").and_then(Value::as_u64).map(|v| v as u32);
                height = s.get("height").and_then(Value::as_u64).map(|v| v as u32);
                video_codec = s
                    .get("codec_name")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                fps = s
                    .get("avg_frame_rate")
                    .and_then(Value::as_str)
                    .and_then(parse_ratio)
                    .or_else(|| {
                        s.get("r_frame_rate")
                            .and_then(Value::as_str)
                            .and_then(parse_ratio)
                    });
            } else if codec_type == "audio" && !has_audio {
                has_audio = true;
                audio_codec = s
                    .get("codec_name")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                audio_sample_rate = s
                    .get("sample_rate")
                    .and_then(Value::as_str)
                    .and_then(|v| v.parse::<u32>().ok());
                audio_channels = s.get("channels").and_then(Value::as_u64).map(|v| v as u32);
            }
        }
    }

    Ok(MediaProbeInfo {
        path: path.to_string_lossy().to_string(),
        format_name,
        duration_sec,
        size_bytes,
        width,
        height,
        fps,
        video_codec,
        has_audio,
        audio_codec,
        audio_sample_rate,
        audio_channels,
    })
}

fn parse_ratio(raw: &str) -> Option<f64> {
    let (num, den) = raw.split_once('/')?;
    let n = num.parse::<f64>().ok()?;
    let d = den.parse::<f64>().ok()?;
    if d <= 0.0 || n <= 0.0 {
        None
    } else {
        Some((n / d * 1000.0).round() / 1000.0)
    }
}
