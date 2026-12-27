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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_sig: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotSimilarityReport {
    pub media_a: String,
    pub time_a_sec: f64,
    pub media_b: String,
    pub time_b_sec: f64,
    pub mean_rgb_diff: f64,
    pub similarity_0_1: f64,
    pub is_near_duplicate: bool,
}

const SIG_COLS: usize = 8;
const SIG_ROWS: usize = 6;
pub const NEAR_DUPLICATE_DIFF_THRESHOLD: f64 = 16.0;

/// Computes an 8×6 spatial RGB cell-average signature (`144` bytes) from an `rgb24` frame.
pub fn compute_rgb_grid_signature(rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
    if w == 0 || h == 0 || rgb.len() < w * h * 3 {
        return Vec::new();
    }
    let mut sig = Vec::with_capacity(SIG_COLS * SIG_ROWS * 3);
    for gy in 0..SIG_ROWS {
        let y0 = gy * h / SIG_ROWS;
        let y1 = ((gy + 1) * h / SIG_ROWS).max(y0 + 1).min(h);
        for gx in 0..SIG_COLS {
            let x0 = gx * w / SIG_COLS;
            let x1 = ((gx + 1) * w / SIG_COLS).max(x0 + 1).min(w);
            let mut r_sum = 0_u64;
            let mut g_sum = 0_u64;
            let mut b_sum = 0_u64;
            let mut cnt = 0_u64;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) * 3;
                    r_sum += rgb[i] as u64;
                    g_sum += rgb[i + 1] as u64;
                    b_sum += rgb[i + 2] as u64;
                    cnt += 1;
                }
            }
            let c = cnt.max(1);
            sig.push((r_sum / c) as u8);
            sig.push((g_sum / c) as u8);
            sig.push((b_sum / c) as u8);
        }
    }
    sig
}

/// Mean L1 per-channel distance (`0.0..=255.0`) between two RGB grid signatures.
pub fn shot_signature_distance(a: &[u8], b: &[u8]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 255.0;
    }
    let sum: u64 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| x.abs_diff(y) as u64)
        .sum();
    sum as f64 / a.len() as f64
}

fn decode_single_rgb_sig(media: &Path, time_sec: f64) -> Result<Vec<u8>, RenderError> {
    if !media.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            media.display()
        )));
    }
    let info = probe_media(media)?;
    let t = time_sec.max(0.0).min((info.duration_sec - 0.1).max(0.0));
    let output = run_command(
        "ffmpeg",
        &[
            "-v".to_string(),
            "error".to_string(),
            "-ss".to_string(),
            format!("{t:.3}"),
            "-i".to_string(),
            media.to_string_lossy().to_string(),
            "-vf".to_string(),
            format!("scale={HL_W}:{HL_H}"),
            "-frames:v".to_string(),
            "1".to_string(),
            "-f".to_string(),
            "rawvideo".to_string(),
            "-pix_fmt".to_string(),
            "rgb24".to_string(),
            "-".to_string(),
        ],
    )?;
    let frame_bytes = HL_W * HL_H * 3;
    if output.stdout.len() < frame_bytes {
        return Err(RenderError::Probe(format!(
            "failed to decode frame at {t:.2}s from {}",
            media.display()
        )));
    }
    Ok(compute_rgb_grid_signature(
        &output.stdout[..frame_bytes],
        HL_W,
        HL_H,
    ))
}

/// Compares two video timestamps perceptually using an 8×6 spatial RGB signature.
pub fn compare_media_shots(
    media_a: &Path,
    time_a_sec: f64,
    media_b: &Path,
    time_b_sec: f64,
) -> Result<ShotSimilarityReport, RenderError> {
    ensure_ffmpeg()?;
    let sig_a = decode_single_rgb_sig(media_a, time_a_sec)?;
    let sig_b = decode_single_rgb_sig(media_b, time_b_sec)?;
    let diff = shot_signature_distance(&sig_a, &sig_b);
    let sim = (1.0 - diff / 255.0).clamp(0.0, 1.0);
    Ok(ShotSimilarityReport {
        media_a: media_a.to_string_lossy().to_string(),
        time_a_sec: round3(time_a_sec.max(0.0)),
        media_b: media_b.to_string_lossy().to_string(),
        time_b_sec: round3(time_b_sec.max(0.0)),
        mean_rgb_diff: round3(diff),
        similarity_0_1: round3(sim),
        is_near_duplicate: diff < NEAR_DUPLICATE_DIFF_THRESHOLD,
    })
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

fn frame_metrics(rgb: &[u8]) -> (f64, f64, f64, f64, Vec<f64>) {
    let n = HL_W * HL_H;
    let mut luma = Vec::with_capacity(n);
    let mut sum = 0.0_f64;
    let mut chroma_sum = 0.0_f64;
    let mut fg_cnt = 0_usize;
    let fg_y0 = HL_H * 35 / 100;
    let fg_y1 = HL_H * 95 / 100;
    let fg_x0 = HL_W * 15 / 100;
    let fg_x1 = HL_W * 85 / 100;
    for py in 0..HL_H {
        let in_y = py >= fg_y0 && py < fg_y1;
        let row = py * HL_W;
        for px in 0..HL_W {
            let i = row + px;
            let r = rgb[i * 3] as f64;
            let g = rgb[i * 3 + 1] as f64;
            let b = rgb[i * 3 + 2] as f64;
            let y = 0.299 * r + 0.587 * g + 0.114 * b;
            luma.push(y);
            sum += y;
            if in_y && px >= fg_x0 && px < fg_x1 {
                let cmax = r.max(g).max(b);
                let cmin = r.min(g).min(b);
                chroma_sum += (cmax - cmin) / 255.0;
                fg_cnt += 1;
            }
        }
    }
    let mean = sum / n.max(1) as f64;
    let color_richness = chroma_sum / fg_cnt.max(1) as f64;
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
    (sharpness, contrast, exposure, color_richness, luma)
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

/// Returns `true` for dead-black leader/tail slates (`mean_y < 7 && max_y < 28`) or
/// dead-white blank frames (`mean_y > 248 && min_y > 235`), preserving dark scenes with highlights.
pub(crate) fn is_blank_rgb_frame(rgb: &[u8]) -> bool {
    let px = rgb.as_chunks::<3>().0;
    if px.is_empty() {
        return true;
    }
    let mut sum = 0.0_f64;
    let mut min_y = 255.0_f64;
    let mut max_y = 0.0_f64;
    for &[r, g, b] in px {
        let y = 0.299 * r as f64 + 0.587 * g as f64 + 0.114 * b as f64;
        sum += y;
        if y < min_y {
            min_y = y;
        }
        if y > max_y {
            max_y = y;
        }
    }
    let mean_y = sum / px.len() as f64;
    (mean_y < 7.0 && max_y < 28.0) || (mean_y > 248.0 && min_y > 235.0)
}

/// Returns `true` when a frame is dominated by a featureless upper sky and featureless lower
/// road/ground (typical dashcam turning-away shot with no hero subject in center frame).
pub(crate) fn is_empty_sky_road_pixels(px: &[u8], w: usize, h: usize, bpp: usize) -> bool {
    if w < 16 || h < 16 || bpp < 3 || px.len() < w * h * bpp {
        return false;
    }
    let mut luma = vec![0.0_f64; w * h];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let o = (row + x) * bpp;
            luma[row + x] =
                0.299 * px[o] as f64 + 0.587 * px[o + 1] as f64 + 0.114 * px[o + 2] as f64;
        }
    }
    let ux0 = w * 20 / 100;
    let ux1 = w * 80 / 100;
    let uy0 = h * 10 / 100;
    let uy1 = h * 60 / 100;
    let ly0 = h * 60 / 100;
    let ly1 = h * 95 / 100;

    let mut upper_hits = 0_usize;
    let mut upper_tot = 0_usize;
    let mut lower_hits = 0_usize;
    let mut lower_tot = 0_usize;

    for y in uy0..ly1.min(h.saturating_sub(1)) {
        let row = y * w;
        for x in ux0..ux1.min(w.saturating_sub(1)) {
            let idx = row + x;
            let o = idx * bpp;
            let r = px[o] as i32;
            let g = px[o + 1] as i32;
            let b = px[o + 2] as i32;
            let lum = luma[idx];
            let grad = (luma[idx + 1] - lum).abs() + (luma[idx + w] - lum).abs();
            let cmax = r.max(g).max(b) as f64;
            let cmin = r.min(g).min(b) as f64;
            let chroma = (cmax - cmin) / 255.0;
            if y < uy1 {
                upper_tot += 1;
                if grad < 10.0 && ((b > r + 22 && b > 100) || (lum > 180.0 && chroma < 0.12)) {
                    upper_hits += 1;
                }
            } else if y >= ly0 {
                lower_tot += 1;
                let is_road = grad < 14.0 && chroma < 0.12 && lum > 85.0;
                let is_green_brush = g >= r && g > b + 6 && lum < 175.0;
                let is_dry_grass = r > b + 12 && r >= g && lum > 55.0 && lum < 160.0 && grad < 28.0;
                if is_road || is_green_brush || is_dry_grass {
                    lower_hits += 1;
                }
            }
        }
    }

    let upper_sky_frac = upper_hits as f64 / upper_tot.max(1) as f64;
    let lower_bg_frac = lower_hits as f64 / lower_tot.max(1) as f64;
    upper_sky_frac >= 0.72 && lower_bg_frac >= 0.42
}

/// Evaluates `is_empty_sky_road_pixels` inside a normalized horizontal crop span `[x_left..x_right]`
/// of an RGBA frame so `9:16` portrait crops panned into sky+foliage are caught accurately.
pub(crate) fn is_empty_sky_road_crop_rgba(
    rgba: &[u8],
    w: usize,
    h: usize,
    x_left: f32,
    x_right: f32,
) -> bool {
    if w < 16 || h < 16 || rgba.len() < w * h * 4 {
        return false;
    }
    if x_right - x_left >= 0.95 {
        return is_empty_sky_road_pixels(rgba, w, h, 4);
    }
    let x0 = ((x_left.clamp(0.0, 1.0) * w as f32).floor() as usize).min(w.saturating_sub(16));
    let x1 = ((x_right.clamp(0.0, 1.0) * w as f32).ceil() as usize).clamp(x0 + 16, w);
    let cw = x1 - x0;
    let mut sub = Vec::with_capacity(cw * h * 4);
    for y in 0..h {
        let row = y * w * 4;
        sub.extend_from_slice(&rgba[row + x0 * 4..row + x1 * 4]);
    }
    is_empty_sky_road_pixels(&sub, cw, h, 4)
}

pub(crate) fn is_empty_sky_road_frame(rgb: &[u8], w: usize, h: usize) -> bool {
    is_empty_sky_road_pixels(rgb, w, h, 3)
}

/// Scans a media file in one lightweight FFmpeg pass to find the active `[start_sec, end_sec]`
/// span excluding leading/trailing dead-black or dead-white blank slates.
pub fn detect_active_non_blank_span(media: &Path) -> Result<Option<(f64, f64)>, RenderError> {
    if !media.exists() {
        return Ok(None);
    }
    ensure_ffmpeg()?;
    let info = probe_media(media)?;
    let dur = info.duration_sec.max(0.1);
    let fps = if dur <= 20.0 {
        2.0
    } else if dur <= 90.0 {
        1.0
    } else {
        0.5
    };
    let output = run_command(
        "ffmpeg",
        &[
            "-v".to_string(),
            "error".to_string(),
            "-i".to_string(),
            media.to_string_lossy().to_string(),
            "-vf".to_string(),
            format!("fps={fps:.2},scale=96:54"),
            "-f".to_string(),
            "rawvideo".to_string(),
            "-pix_fmt".to_string(),
            "rgb24".to_string(),
            "-".to_string(),
        ],
    )?;
    let frame_bytes = 96_usize * 54_usize * 3_usize;
    let count = output.stdout.len() / frame_bytes;
    if count == 0 {
        return Ok(Some((0.0, dur)));
    }
    let mut first_active: Option<f64> = None;
    let mut last_active: Option<f64> = None;
    for i in 0..count {
        let slice = &output.stdout[i * frame_bytes..(i + 1) * frame_bytes];
        if !is_blank_rgb_frame(slice) {
            let t = i as f64 / fps;
            if first_active.is_none() {
                first_active = Some(t);
            }
            last_active = Some(t);
        }
    }
    let (Some(fa), Some(la)) = (first_active, last_active) else {
        return Ok(None);
    };
    let step = 1.0 / fps;
    if fa < 0.45 && la + step >= dur - 0.45 {
        return Ok(Some((0.0, dur)));
    }
    Ok(Some((fa.max(0.0), (la + step).min(dur))))
}

/// Evaluates evenly spaced candidate windows using fast input-seeking (`-ss` before `-i`)
/// and ranks them by Laplacian sharpness, contrast, midtone balance, inter-frame motion, and optional YuNet face bonus.
pub fn select_best_clip_segment(
    media: &Path,
    target_dur: f64,
    max_windows: usize,
    use_face_bonus: bool,
) -> Result<HighlightSelectionReport, RenderError> {
    select_best_clip_segment_with_face_weight(
        media,
        target_dur,
        max_windows,
        if use_face_bonus { 0.30 } else { 0.0 },
    )
}

/// Same as [`select_best_clip_segment`], with signed `face_weight`:
/// - `> 0.0`: reward visible faces (talking-head / portrait highlights).
/// - `< 0.0`: penalize lone close/medium solo presenters (wordless B-roll montages).
pub fn select_best_clip_segment_with_face_weight(
    media: &Path,
    target_dur: f64,
    max_windows: usize,
    face_weight: f64,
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
            frame_sig: Vec::new(),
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
    let (act_s, act_e) = detect_active_non_blank_span(media)
        .ok()
        .flatten()
        .unwrap_or((0.0, dur));
    let (min_start, max_start) = if act_e - act_s >= eff_target + 0.15 {
        let ms = act_s + ((act_e - act_s) * 0.02);
        let mx = (act_e - eff_target).max(ms);
        (ms, mx)
    } else {
        let ms = (dur * 0.03).max(0.0);
        let mx = ((dur - eff_target) * 0.97).max(ms);
        (ms, mx)
    };
    let frame_bytes = HL_W * HL_H * 3;

    let mut entries: Vec<(HighlightWindow, Vec<u8>)> = Vec::with_capacity(n);
    for i in 0..n {
        let frac = if n > 1 {
            i as f64 / (n - 1) as f64
        } else {
            0.0
        };
        let win_start = min_start + (max_start - min_start) * frac;
        let sample_ss = (win_start + 0.08).min((dur - 0.95).max(0.0));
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
                format!("fps=2.0,scale={HL_W}:{HL_H}"),
                "-frames:v".to_string(),
                "3".to_string(),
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
        let n_frames = (raw.len() / frame_bytes).clamp(1, 3);
        let mut metrics = Vec::with_capacity(n_frames);
        for fi in 0..n_frames {
            let f_slice = &raw[fi * frame_bytes..(fi + 1) * frame_bytes];
            metrics.push(frame_metrics(f_slice));
        }
        let rep_idx = if n_frames >= 2 { 1 } else { 0 };
        let f_rep = &raw[rep_idx * frame_bytes..(rep_idx + 1) * frame_bytes];
        let (sharpness, contrast, exposure, color_richness, _) = &metrics[rep_idx];
        let (sharpness, contrast, exposure, color_richness) =
            (*sharpness, *contrast, *exposure, *color_richness);
        let (motion, edge_penalty) = if n_frames >= 2 {
            let edge_w = (HL_W * 18 / 100).max(1);
            let center_x0 = HL_W * 25 / 100;
            let center_x1 = HL_W * 75 / 100;
            let low_y0 = HL_H * 45 / 100;
            let mut sum_motion = 0.0_f64;
            let mut min_pen = 1.0_f64;
            let pair_cnt = n_frames - 1;
            for pi in 0..pair_cnt {
                let luma_a = &metrics[pi].4;
                let luma_b = &metrics[pi + 1].4;
                let mut sum_all = 0.0_f64;
                let mut sum_edge = 0.0_f64;
                let mut cnt_edge = 0_usize;
                let mut sum_low_edge = 0.0_f64;
                let mut cnt_low_edge = 0_usize;
                let mut sum_center = 0.0_f64;
                let mut cnt_center = 0_usize;
                for (idx, (&a, &b)) in luma_a.iter().zip(luma_b.iter()).enumerate() {
                    let d = (a - b).abs();
                    sum_all += d;
                    let px = idx % HL_W;
                    let py = idx / HL_W;
                    if px < edge_w || px >= HL_W.saturating_sub(edge_w) {
                        sum_edge += d;
                        cnt_edge += 1;
                        if py >= low_y0 {
                            sum_low_edge += d;
                            cnt_low_edge += 1;
                        }
                    } else if px >= center_x0 && px < center_x1 {
                        sum_center += d;
                        cnt_center += 1;
                    }
                }
                let mean_all = sum_all / luma_a.len().max(1) as f64;
                let edge_m = sum_edge / cnt_edge.max(1) as f64;
                let low_edge_m = sum_low_edge / cnt_low_edge.max(1) as f64;
                let center_m = sum_center / cnt_center.max(1) as f64;
                let pen = if (edge_m > 18.0 && edge_m > center_m * 1.9)
                    || (low_edge_m > 22.0 && low_edge_m > center_m * 2.0)
                {
                    0.52
                } else {
                    1.0
                };
                sum_motion += mean_all;
                if pen < min_pen {
                    min_pen = pen;
                }
            }
            (sum_motion / pair_cnt as f64, min_pen)
        } else {
            (0.0, 1.0)
        };

        let sharp_norm = (sharpness / 3500.0).min(1.0);
        let contrast_norm = (contrast / 80.0).min(1.0);
        let motion_norm = (motion / 24.0).min(1.0);
        let color_norm = (color_richness / 0.35).min(1.0);
        let sky_road_penalty = if is_empty_sky_road_frame(f_rep, HL_W, HL_H) {
            0.45
        } else {
            1.0
        };
        let total = if is_blank_rgb_frame(f_rep) {
            -1.0
        } else {
            (sharp_norm * 0.40 + contrast_norm * 0.25 + motion_norm * 0.20 + color_norm * 0.15)
                * exposure
                * edge_penalty
                * sky_road_penalty
        };

        let frame_sig = compute_rgb_grid_signature(f_rep, HL_W, HL_H);
        entries.push((
            HighlightWindow {
                start_sec: round3(win_start),
                end_sec: round3((win_start + eff_target).min(dur)),
                sharpness: round3(sharpness),
                contrast: round3(contrast),
                motion: round3(motion),
                face_bonus: 0.0,
                total_score: round3(total),
                frame_sig,
            },
            f_rep.to_vec(),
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
            frame_sig: Vec::new(),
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

    // Optional YuNet face reward (>0) or solo presenter avoidance (<0) for wordless montages.
    let model_path = default_face_model_path();
    if face_weight.abs() > f64::EPSILON
        && model_path.exists()
        && let Ok(detector) = YuNetDetector::load(&model_path)
    {
        let inspect_n = if face_weight < 0.0 { 4 } else { 2 };
        for (win, rgb) in entries.iter_mut().take(inspect_n) {
            let buf640 = letterbox_rgb640(rgb);
            if let Ok(faces) = detector.detect_rgb(&buf640, 0.78)
                && !faces.is_empty()
            {
                let max_score = faces.iter().map(|f| f.score as f64).fold(0.0_f64, f64::max);
                if face_weight > 0.0 {
                    win.face_bonus = round3(face_weight * max_score);
                    win.total_score = round3(win.total_score + win.face_bonus);
                } else if faces.len() == 1 {
                    let f = &faces[0];
                    // Active 16:9 image occupies 640x360 inside 640x640 letterbox (0.5625 height ratio).
                    let area_ratio = ((f.bbox_norm[2] - f.bbox_norm[0]).max(0.0)
                        * (f.bbox_norm[3] - f.bbox_norm[1]).max(0.0))
                        / (360.0 / 640.0);
                    if area_ratio >= 0.012 {
                        win.face_bonus = round3(face_weight * max_score);
                        win.total_score = round3(win.total_score + win.face_bonus);
                    }
                }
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

/// Decodes up to 3 frames across `[in_sec, out_sec]` at `160x90` and returns
/// `(has_edge_intrusion, center_edge_energy, center_chroma, mean_center_motion)` so framing
/// audit and closing-hero upgrade share identical detection metrics.
pub(crate) fn probe_clip_edge_intrusion(
    media: &Path,
    in_sec: f64,
    out_sec: f64,
) -> Option<(bool, f64, f64, f64)> {
    if !media.exists() {
        return None;
    }
    let dur = (out_sec - in_sec).max(0.1);
    let sample_ss = if dur >= 1.2 {
        (in_sec + 0.08).max(0.0)
    } else {
        in_sec.max(0.0)
    };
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
            format!("fps=2.0,scale={HL_W}:{HL_H}"),
            "-frames:v".to_string(),
            "3".to_string(),
            "-f".to_string(),
            "rawvideo".to_string(),
            "-pix_fmt".to_string(),
            "rgb24".to_string(),
            "-".to_string(),
        ],
    )
    .ok()?;
    let raw = output.stdout;
    let frame_bytes = HL_W * HL_H * 3;
    if raw.len() < frame_bytes {
        return None;
    }
    let n_frames = (raw.len() / frame_bytes).clamp(1, 3);
    let mut metrics = Vec::with_capacity(n_frames);
    for fi in 0..n_frames {
        let f_slice = &raw[fi * frame_bytes..(fi + 1) * frame_bytes];
        metrics.push(frame_metrics(f_slice));
    }

    let edge_w = (HL_W * 18 / 100).max(1);
    let center_x0 = HL_W * 25 / 100;
    let center_x1 = HL_W * 75 / 100;
    let low_y0 = HL_H * 45 / 100;

    let mut has_edge_intrusion = false;
    let mut center_motion_sum = 0.0_f64;
    let mut pair_cnt = 0_usize;
    if n_frames >= 2 {
        for pi in 0..(n_frames - 1) {
            let luma_a = &metrics[pi].4;
            let luma_b = &metrics[pi + 1].4;
            let mut sum_edge = 0.0_f64;
            let mut cnt_edge = 0_usize;
            let mut sum_low_edge = 0.0_f64;
            let mut cnt_low_edge = 0_usize;
            let mut sum_center = 0.0_f64;
            let mut cnt_center = 0_usize;
            for (idx, (&a, &b)) in luma_a.iter().zip(luma_b.iter()).enumerate() {
                let d = (a - b).abs();
                let px = idx % HL_W;
                let py = idx / HL_W;
                if px < edge_w || px >= HL_W.saturating_sub(edge_w) {
                    sum_edge += d;
                    cnt_edge += 1;
                    if py >= low_y0 {
                        sum_low_edge += d;
                        cnt_low_edge += 1;
                    }
                } else if px >= center_x0 && px < center_x1 {
                    sum_center += d;
                    cnt_center += 1;
                }
            }
            let edge_m = sum_edge / cnt_edge.max(1) as f64;
            let low_edge_m = sum_low_edge / cnt_low_edge.max(1) as f64;
            let center_m = sum_center / cnt_center.max(1) as f64;
            center_motion_sum += center_m;
            pair_cnt += 1;
            if (edge_m > 18.0 && edge_m > center_m * 1.9)
                || (low_edge_m > 22.0 && low_edge_m > center_m * 2.0)
            {
                has_edge_intrusion = true;
            }
        }
    }
    let mean_center_motion = if pair_cnt > 0 {
        center_motion_sum / pair_cnt as f64
    } else {
        0.0
    };

    // Center ROI spatial edge energy & RGB chroma from representative middle frame
    let rep_idx = if n_frames >= 2 { 1 } else { 0 };
    let f_rep = &raw[rep_idx * frame_bytes..(rep_idx + 1) * frame_bytes];
    let rep_luma = &metrics[rep_idx].4;
    let cy0 = HL_H * 15 / 100;
    let cy1 = (HL_H * 85 / 100).min(HL_H.saturating_sub(1));
    let cx0 = HL_W * 15 / 100;
    let cx1 = (HL_W * 85 / 100).min(HL_W.saturating_sub(1));
    let mut grad_sum = 0.0_f64;
    let mut chroma_sum = 0.0_f64;
    let mut cnt = 0_usize;
    for y in cy0..cy1 {
        let row = y * HL_W;
        for x in cx0..cx1 {
            let idx = row + x;
            let l = rep_luma[idx];
            grad_sum += (rep_luma[idx + 1] - l).abs() + (rep_luma[idx + HL_W] - l).abs();
            let o = idx * 3;
            let r = f_rep[o] as f64;
            let g = f_rep[o + 1] as f64;
            let b = f_rep[o + 2] as f64;
            chroma_sum += (r.max(g).max(b) - r.min(g).min(b)) / 255.0;
            cnt += 1;
        }
    }
    let denom = cnt.max(1) as f64;
    Some((
        has_edge_intrusion,
        grad_sum / denom,
        chroma_sum / denom,
        mean_center_motion,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v2171_empty_sky_road_guard_distinguishes_hero_subject() {
        let w = 160_usize;
        let h = 90_usize;
        // 1. Uniform blue sky (top 60%) + uniform gray asphalt (bottom 40%)
        let mut sky_road = vec![0_u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 3;
                if y < h * 60 / 100 {
                    sky_road[o] = 68;
                    sky_road[o + 1] = 132;
                    sky_road[o + 2] = 212;
                } else {
                    sky_road[o] = 138;
                    sky_road[o + 1] = 140;
                    sky_road[o + 2] = 142;
                }
            }
        }
        assert!(is_empty_sky_road_frame(&sky_road, w, h));

        // 2. Hero rocket/tower occupying center band with orange/white high-contrast detail
        let mut hero = sky_road.clone();
        for y in 12..82 {
            for x in 56..104 {
                let o = (y * w + x) * 3;
                if (x / 4 + y / 4) % 2 == 0 {
                    hero[o] = 235;
                    hero[o + 1] = 110;
                    hero[o + 2] = 45;
                } else {
                    hero[o] = 240;
                    hero[o + 1] = 240;
                    hero[o + 2] = 245;
                }
            }
        }
        assert!(!is_empty_sky_road_frame(&hero, w, h));

        // 3. Blue sky + green roadside foliage/brush triggers empty-crop guard
        let mut sky_bush = sky_road.clone();
        for y in (h * 60 / 100)..h {
            for x in 0..w {
                let o = (y * w + x) * 3;
                sky_bush[o] = 58 + ((x * 7 + y * 13) % 28) as u8;
                sky_bush[o + 1] = 88 + ((x * 11 + y * 5) % 34) as u8;
                sky_bush[o + 2] = 38 + ((x * 3 + y * 7) % 18) as u8;
            }
        }
        assert!(is_empty_sky_road_frame(&sky_bush, w, h));

        // 4. Portrait crop over right-side sky+bush triggers even when a rocket sits on far left
        let mut wide_rgba = vec![255_u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let s = (y * w + x) * 3;
                let d = (y * w + x) * 4;
                if x < 42 && (15..=82).contains(&y) {
                    wide_rgba[d] = if (x + y) % 4 < 2 { 235 } else { 245 };
                    wide_rgba[d + 1] = if (x + y) % 4 < 2 { 110 } else { 245 };
                    wide_rgba[d + 2] = if (x + y) % 4 < 2 { 45 } else { 250 };
                } else {
                    wide_rgba[d] = sky_bush[s];
                    wide_rgba[d + 1] = sky_bush[s + 1];
                    wide_rgba[d + 2] = sky_bush[s + 2];
                }
            }
        }
        assert!(is_empty_sky_road_crop_rgba(&wide_rgba, w, h, 0.55, 0.90));
        assert!(!is_empty_sky_road_crop_rgba(&wide_rgba, w, h, 0.0, 0.35));
    }
}
