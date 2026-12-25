use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SilentSpan {
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioAuditReport {
    pub path: String,
    pub mean_volume_db: Option<f64>,
    pub max_volume_db: Option<f64>,
    pub clipping_warning: bool,
    pub too_quiet_warning: bool,
    pub silent_spans: Vec<SilentSpan>,
}

pub fn audit_audio(
    path: &Path,
    silence_threshold_db: f64,
    min_silence_sec: f64,
) -> Result<AudioAuditReport, RenderError> {
    ensure_ffmpeg()?;
    if !path.exists() {
        return Err(RenderError::Probe(format!(
            "audio/media file does not exist: {}",
            path.display()
        )));
    }
    let filter =
        format!("volumedetect,silencedetect=noise={silence_threshold_db}dB:d={min_silence_sec}");
    let args = vec![
        "-i".to_string(),
        path.to_string_lossy().to_string(),
        "-af".to_string(),
        filter,
        "-vn".to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];
    let output = run_command("ffmpeg", &args)?;
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut mean_volume_db = None;
    let mut max_volume_db = None;
    let mut silent_spans = Vec::new();
    let mut pending_start: Option<f64> = None;

    for line in stderr.lines() {
        if let Some(val) = extract_after_marker(line, "mean_volume:") {
            mean_volume_db = parse_db_token(val);
        } else if let Some(val) = extract_after_marker(line, "max_volume:") {
            max_volume_db = parse_db_token(val);
        } else if let Some(val) = extract_after_marker(line, "silence_start:") {
            pending_start = parse_first_float(val);
        } else if let Some(val) = extract_after_marker(line, "silence_end:") {
            let end_sec = parse_first_float(val);
            let dur_sec =
                extract_after_marker(val, "silence_duration:").and_then(parse_first_float);
            if let (Some(start), Some(end)) = (pending_start.take(), end_sec) {
                silent_spans.push(SilentSpan {
                    start_sec: round3(start),
                    end_sec: round3(end),
                    duration_sec: round3(dur_sec.unwrap_or((end - start).max(0.0))),
                });
            }
        }
    }

    let clipping_warning = max_volume_db.is_some_and(|db| db >= -0.5);
    let too_quiet_warning = mean_volume_db.is_some_and(|db| db < -30.0);

    Ok(AudioAuditReport {
        path: path.to_string_lossy().to_string(),
        mean_volume_db,
        max_volume_db,
        clipping_warning,
        too_quiet_warning,
        silent_spans,
    })
}

fn extract_after_marker<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let idx = line.find(marker)?;
    Some(line[idx + marker.len()..].trim())
}

fn parse_db_token(raw: &str) -> Option<f64> {
    let tok = raw.split_whitespace().next()?;
    tok.parse::<f64>().ok()
}

fn parse_first_float(raw: &str) -> Option<f64> {
    let tok = raw.split([' ', '|', '\t']).find(|s| !s.is_empty())?;
    tok.parse::<f64>().ok()
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
