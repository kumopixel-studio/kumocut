use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::face::{YuNetDetector, default_face_model_path};
use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

const HL_W: usize = 160;
const HL_H: usize = 90;
const YUNET_DIM: usize = 640;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HighlightWindow {
    pub start_sec: f64,
    pub end_sec: f64,
    pub sharpness: f64,
    pub contrast: f64,
    pub motion: f64,
    pub face_bonus: f64,
    pub total_score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HighlightSelectionReport {
    pub source: String,
    pub media_duration_sec: f64,
    pub target_duration_sec: f64,
    pub windows: Vec<HighlightWindow>,
    pub best: HighlightWindow,
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn frame_metrics(rgb: &[u8]) -> (f64, f64, f64, Vec<f64>) {
    let n = HL_W * HL_H;
    let mut luma = Vec::with_capacity(n);
    let mut sum = 0.0_f64;
    for i in 0..n {
        let y = 0.299 * rgb[i * 3] as f64
            + 0.587 * rgb[i * 3 + 1] as f64
            + 0.114 * rgb[i * 3 + 2] as f64;
        luma.push(y);
        sum += y;
    }
    let mean = sum / n.max(1) as f64;
    let var = luma.iter().map(|y| (y - mean) * (y - mean)).sum::<f64>() / n.max(1) as f64;
    let contrast = var.sqrt();

    let mut lap_sum = 0.0_f64;
    let mut lap_sq = 0.0_f64;
    let mut cnt = 0_usize;
    for y in 1..HL_H.saturating_sub(1) {
        let row = y * HL_W;
        for x in 1..HL_W.saturating_sub(1) {
            let idx = row + x;
            let lap = 4.0 * luma[idx]
                - luma[idx - 1]
                - luma[idx + 1]
                - luma[idx - HL_W]
                - luma[idx + HL_W];
            lap_sum += lap;
            lap_sq += lap * lap;
            cnt += 1;
        }
    }
    let lm = lap_sum / cnt.max(1) as f64;
    let sharpness = ((lap_sq / cnt.max(1) as f64) - lm * lm).max(0.0);

    let exposure = if mean < 35.0 {
        (mean / 35.0).max(0.10)
    } else if mean > 225.0 {
        ((255.0 - mean) / 30.0).max(0.15)
    } else {
        1.0
    };
    (sharpness, contrast, exposure, luma)
}

fn letterbox_rgb640(src: &[u8]) -> Vec<u8> {
    let mut dst = vec![0_u8; YUNET_DIM * YUNET_DIM * 3];
    let scale = (YUNET_DIM as f32 / HL_W as f32).min(YUNET_DIM as f32 / HL_H as f32);
    let nw = ((HL_W as f32 * scale).round() as usize).clamp(1, YUNET_DIM);
    let nh = ((HL_H as f32 * scale).round() as usize).clamp(1, YUNET_DIM);
    for dy in 0..nh {
        let sy = ((dy as f32 / nh as f32) * HL_H as f32).min((HL_H - 1) as f32) as usize;
        for dx in 0..nw {
            let sx = ((dx as f32 / nw as f32) * HL_W as f32).min((HL_W - 1) as f32) as usize;
            let si = (sy * HL_W + sx) * 3;
            let di = (dy * YUNET_DIM + dx) * 3;
            dst[di] = src[si];
            dst[di + 1] = src[si + 1];
            dst[di + 2] = src[si + 2];
        }
    }
    dst
}

/// Evaluates evenly spaced candidate windows using fast input-seeking (`-ss` before `-i`)
/// and ranks them by Laplacian sharpness, contrast, midtone balance, inter-frame motion, and optional YuNet face bonus.
pub fn select_best_clip_segment(
    media: &Path,
    target_dur: f64,
    max_windows: usize,
    use_face_bonus: bool,
) -> Result<HighlightSelectionReport, RenderError> {
    ensure_ffmpeg()?;
    if !media.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            media.display()
        )));
    }
    let info = probe_media(media)?;
    let dur = info.duration_sec.max(0.1);
    let eff_target = target_dur.max(0.5).min(dur);

    if dur <= eff_target + 0.5 {
        let single = HighlightWindow {
            start_sec: 0.0,
            end_sec: round3(dur),
            sharpness: 0.0,
            contrast: 0.0,
            motion: 0.0,
            face_bonus: 0.0,
            total_score: 1.0,
        };
        return Ok(HighlightSelectionReport {
            source: media.to_string_lossy().to_string(),
            media_duration_sec: round3(dur),
            target_duration_sec: round3(eff_target),
            windows: vec![single.clone()],
            best: single,
        });
    }

    let n = max_windows.clamp(3, 8);
    let min_start = (dur * 0.03).max(0.0);
    let max_start = ((dur - eff_target) * 0.97).max(min_start);
    let frame_bytes = HL_W * HL_H * 3;

    let mut entries: Vec<(HighlightWindow, Vec<u8>)> = Vec::with_capacity(n);
    for i in 0..n {
        let frac = if n > 1 {
            i as f64 / (n - 1) as f64
        } else {
            0.0
        };
        let win_start = min_start + (max_start - min_start) * frac;
        let sample_ss = (win_start + (eff_target * 0.25).min(0.6)).min((dur - 0.55).max(0.0));
        let output = run_command(
            "ffmpeg",
            &[
                "-v".to_string(),
                "error".to_string(),
                "-ss".to_string(),
                format!("{sample_ss:.3}"),
                "-i".to_string(),
                media.to_string_lossy().to_string(),
                "-vf".to_string(),
                format!("fps=2.22,scale={HL_W}:{HL_H}"),
                "-frames:v".to_string(),
                "2".to_string(),
                "-f".to_string(),
                "rawvideo".to_string(),
                "-pix_fmt".to_string(),
                "rgb24".to_string(),
                "-".to_string(),
            ],
        )?;

        let raw = output.stdout;
        if raw.len() < frame_bytes {
            continue;
        }
        let f0 = &raw[..frame_bytes];
        let (sharpness, contrast, exposure, luma0) = frame_metrics(f0);
        let motion = if raw.len() >= frame_bytes * 2 {
            let f1 = &raw[frame_bytes..frame_bytes * 2];
            let (_, _, _, luma1) = frame_metrics(f1);
            luma0
                .iter()
                .zip(luma1.iter())
                .map(|(a, b)| (a - b).abs())
                .sum::<f64>()
                / luma0.len().max(1) as f64
        } else {
            0.0
        };

        let sharp_norm = (sharpness / 3500.0).min(1.0);
        let contrast_norm = (contrast / 80.0).min(1.0);
        let motion_norm = (motion / 24.0).min(1.0);
        let total = (sharp_norm * 0.45 + contrast_norm * 0.30 + motion_norm * 0.25) * exposure;

        entries.push((
            HighlightWindow {
                start_sec: round3(win_start),
                end_sec: round3((win_start + eff_target).min(dur)),
                sharpness: round3(sharpness),
                contrast: round3(contrast),
                motion: round3(motion),
                face_bonus: 0.0,
                total_score: round3(total),
            },
            f0.to_vec(),
        ));
    }

    if entries.is_empty() {
        let fallback = HighlightWindow {
            start_sec: 0.0,
            end_sec: round3(eff_target),
            sharpness: 0.0,
            contrast: 0.0,
            motion: 0.0,
            face_bonus: 0.0,
            total_score: 0.0,
        };
        return Ok(HighlightSelectionReport {
            source: media.to_string_lossy().to_string(),
            media_duration_sec: round3(dur),
            target_duration_sec: round3(eff_target),
            windows: vec![fallback.clone()],
            best: fallback,
        });
    }

    entries.sort_by(|a, b| b.0.total_score.total_cmp(&a.0.total_score));

    // Optional YuNet face bonus evaluated on top-2 windows only.
    let model_path = default_face_model_path();
    if use_face_bonus
        && model_path.exists()
        && let Ok(detector) = YuNetDetector::load(&model_path)
    {
        for (win, rgb) in entries.iter_mut().take(2) {
            let buf640 = letterbox_rgb640(rgb);
            if let Ok(faces) = detector.detect_rgb(&buf640, 0.78)
                && !faces.is_empty()
            {
                let max_score = faces.iter().map(|f| f.score as f64).fold(0.0_f64, f64::max);
                win.face_bonus = round3(0.30 * max_score);
                win.total_score = round3(win.total_score + win.face_bonus);
            }
        }
        entries.sort_by(|a, b| b.0.total_score.total_cmp(&a.0.total_score));
    }

    let windows: Vec<HighlightWindow> = entries.into_iter().map(|(w, _)| w).collect();
    let best = windows[0].clone();
    Ok(HighlightSelectionReport {
        source: media.to_string_lossy().to_string(),
        media_duration_sec: round3(dur),
        target_duration_sec: round3(eff_target),
        windows,
        best,
    })
}
