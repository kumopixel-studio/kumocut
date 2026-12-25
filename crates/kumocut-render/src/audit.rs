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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnergyPoint {
    pub time_sec: f64,
    pub rms_db: f64,
    pub onset_jump_db: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioEnergyReport {
    pub path: String,
    pub duration_sec: f64,
    pub window_sec: f64,
    pub mean_rms_db: f64,
    pub recommended_bgm_gain_db: f64,
    pub climax_sec: f64,
    pub peaks_sec: Vec<f64>,
    pub curve: Vec<EnergyPoint>,
}

/// Decodes audio to 16kHz mono PCM and detects energy climax, spaced beat/drop peaks,
/// and a recommended BGM gain offset toward `-14.0 dB` RMS.
pub fn analyze_audio_energy(
    path: &Path,
    window_sec: f64,
    top_peaks: usize,
) -> Result<AudioEnergyReport, RenderError> {
    analyze_audio_energy_with_spacing(path, window_sec, top_peaks, 2.0)
}

/// Same as `analyze_audio_energy`, with configurable minimum spacing between detected peaks
/// so beat-synced fast montages (e.g. `0.5s–1.2s` cuts) can extract fine-grained hits.
pub fn analyze_audio_energy_with_spacing(
    path: &Path,
    window_sec: f64,
    top_peaks: usize,
    min_spacing_sec: f64,
) -> Result<AudioEnergyReport, RenderError> {
    ensure_ffmpeg()?;
    if !path.exists() {
        return Err(RenderError::Probe(format!(
            "audio/media file does not exist: {}",
            path.display()
        )));
    }
    let sr = 16_000_usize;
    let win = window_sec.clamp(0.1, 5.0);
    let win_samples = ((sr as f64) * win).round().max(160.0) as usize;

    let args = vec![
        "-v".to_string(),
        "error".to_string(),
        "-i".to_string(),
        path.to_string_lossy().to_string(),
        "-vn".to_string(),
        "-ac".to_string(),
        "1".to_string(),
        "-ar".to_string(),
        sr.to_string(),
        "-f".to_string(),
        "f32le".to_string(),
        "-".to_string(),
    ];
    let out = run_command("ffmpeg", &args)?;
    let samples: Vec<f32> = out
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    if samples.is_empty() {
        return Err(RenderError::Probe(format!(
            "no audio samples decoded from {}",
            path.display()
        )));
    }

    let duration_sec = samples.len() as f64 / sr as f64;
    let mut curve = Vec::new();
    let mut prev_db = -60.0_f64;
    let mut active_sum_sq = 0.0_f64;
    let mut active_count = 0_usize;

    for (i, chunk) in samples.chunks(win_samples).enumerate() {
        let sum_sq: f64 = chunk.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sum_sq / chunk.len() as f64).sqrt();
        let rms_db = if rms > 1e-6 {
            (20.0 * rms.log10()).max(-60.0)
        } else {
            -60.0
        };
        if rms_db > -50.0 {
            active_sum_sq += sum_sq / chunk.len() as f64;
            active_count += 1;
        }
        let onset_jump_db = (rms_db - prev_db).max(0.0);
        prev_db = rms_db;
        curve.push(EnergyPoint {
            time_sec: round3(i as f64 * win),
            rms_db: (rms_db * 100.0).round() / 100.0,
            onset_jump_db: (onset_jump_db * 100.0).round() / 100.0,
        });
    }

    let mean_rms_db = if active_count > 0 {
        let mean_rms = (active_sum_sq / active_count as f64).sqrt();
        ((20.0 * mean_rms.max(1e-6).log10()).max(-60.0) * 100.0).round() / 100.0
    } else {
        -60.0
    };
    let recommended_bgm_gain_db =
        (((-14.0 - mean_rms_db).clamp(-18.0, 12.0)) * 100.0).round() / 100.0;

    // Sustained climax: highest 3-window moving average RMS
    let mut best_idx = 0_usize;
    let mut best_score = f64::NEG_INFINITY;
    for i in 0..curve.len() {
        let end = (i + 3).min(curve.len());
        let avg = curve[i..end].iter().map(|p| p.rms_db).sum::<f64>() / (end - i) as f64;
        if avg > best_score {
            best_score = avg;
            best_idx = i;
        }
    }
    let climax_sec = curve.get(best_idx).map(|p| p.time_sec).unwrap_or(0.0);

    // Top spaced drop/beat peaks ranked by combined onset jump + relative loudness
    let mut scored: Vec<(f64, f64)> = curve
        .iter()
        .map(|p| (p.time_sec, p.onset_jump_db + (p.rms_db + 60.0) * 0.25))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut peaks_sec: Vec<f64> = Vec::new();
    let max_peaks = top_peaks.clamp(1, 48);
    let spacing = min_spacing_sec.clamp(0.25, 10.0);
    for (t, _) in scored {
        if peaks_sec.len() >= max_peaks {
            break;
        }
        if peaks_sec
            .iter()
            .all(|&existing| (existing - t).abs() >= spacing)
        {
            peaks_sec.push(round3(t));
        }
    }
    peaks_sec.sort_by(|a, b| a.total_cmp(b));

    Ok(AudioEnergyReport {
        path: path.to_string_lossy().to_string(),
        duration_sec: round3(duration_sec),
        window_sec: round3(win),
        mean_rms_db,
        recommended_bgm_gain_db,
        climax_sec: round3(climax_sec),
        peaks_sec,
        curve,
    })
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
