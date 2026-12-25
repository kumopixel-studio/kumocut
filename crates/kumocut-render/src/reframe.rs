use std::path::Path;

use serde::{Deserialize, Serialize};

use kumocut_timeline::{EasingKind, FitMode, Keyframe, KeyframeProperty, TimelineProject};

use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubjectSample {
    pub time_sec: f64,
    pub crop_x: f32,
    pub crop_y: f32,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubjectTrajectory {
    pub path: String,
    pub in_sec: f64,
    pub out_sec: f64,
    pub sample_fps: f64,
    pub samples: Vec<SubjectSample>,
    pub keyframes_x: Vec<Keyframe>,
    pub keyframes_y: Vec<Keyframe>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoReframeClipReport {
    pub clip_id: String,
    pub source: String,
    pub static_crop_x: f32,
    pub static_crop_y: f32,
    pub keyframes_added: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoReframeReport {
    pub clips_processed: usize,
    pub clips: Vec<AutoReframeClipReport>,
}

/// Decodes a clip at `160x90` `rgb24` via FFmpeg and tracks the primary subject using
/// skin-tone likelihood + Sobel edge sharpness + temporal frame-difference motion + headroom prior.
/// Applies EMA gimbal smoothing, a dead-zone (`0.04`), and instant snap on scene jumps (`> 0.45`).
pub fn probe_subject_trajectory(
    path: &Path,
    in_sec: f64,
    out_sec: f64,
    sample_fps: f64,
) -> Result<SubjectTrajectory, RenderError> {
    ensure_ffmpeg()?;
    if !path.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            path.display()
        )));
    }
    let start = in_sec.max(0.0);
    let dur = (out_sec - start).max(0.1);
    let fps = sample_fps.clamp(1.0, 10.0);
    let w = 160_usize;
    let h = 90_usize;
    let frame_bytes = w * h * 3;

    let args = vec![
        "-v".to_string(),
        "error".to_string(),
        "-ss".to_string(),
        format!("{start:.4}"),
        "-t".to_string(),
        format!("{dur:.4}"),
        "-i".to_string(),
        path.to_string_lossy().to_string(),
        "-vf".to_string(),
        format!("fps={fps:.4},scale={w}:{h}"),
        "-an".to_string(),
        "-f".to_string(),
        "rawvideo".to_string(),
        "-pix_fmt".to_string(),
        "rgb24".to_string(),
        "-".to_string(),
    ];
    let out = run_command("ffmpeg", &args)?;
    let n_frames = out.stdout.len() / frame_bytes;
    if n_frames == 0 {
        return Err(RenderError::Probe(format!(
            "no video frames decoded for subject tracking: {}",
            path.display()
        )));
    }

    let mut raw_samples = Vec::with_capacity(n_frames);
    let mut prev_luma: Option<Vec<f32>> = None;
    let mut ema_x = 0.0_f32;
    let mut ema_y = 0.0_f32;
    let mut cur_luma = vec![0.0_f32; w * h];

    for f in 0..n_frames {
        let base = f * frame_bytes;
        let rgb = &out.stdout[base..base + frame_bytes];
        for i in 0..(w * h) {
            let r = rgb[i * 3] as f32;
            let g = rgb[i * 3 + 1] as f32;
            let b = rgb[i * 3 + 2] as f32;
            cur_luma[i] = 0.299 * r + 0.587 * g + 0.114 * b;
        }

        let mut col_w = vec![0.0_f64; w];
        let mut col_wy = vec![0.0_f64; w];
        let mut total_w = 0.0_f64;

        // Skip 1px border so Sobel stays bounds-safe without branches.
        for y in 1..(h - 1) {
            let ny = y as f32 / (h - 1) as f32;
            // Upper-middle portrait prior strongly favors faces over floor/props.
            let prior_y = 0.45 + 1.15 * (-(ny - 0.34).powi(2) / 0.11).exp();
            for x in 1..(w - 1) {
                let idx = y * w + x;
                let p = idx * 3;
                let r = rgb[p] as f32;
                let g = rgb[p + 1] as f32;
                let b = rgb[p + 2] as f32;

                // Skin-tone likelihood in YCbCr (strong face/speaker lock).
                let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
                let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;
                let skin = if (77.0..=127.0).contains(&cb)
                    && (133.0..=173.0).contains(&cr)
                    && cur_luma[idx] > 38.0
                {
                    let dc = ((cb - 102.0) / 25.0).powi(2) + ((cr - 153.0) / 20.0).powi(2);
                    4.5 * (-dc).exp()
                } else {
                    0.0
                };

                // Spatial gradient sharpness (kept modest so textured props do not steal focus).
                let gx = (cur_luma[idx + 1] - cur_luma[idx - 1]).abs();
                let gy = (cur_luma[idx + w] - cur_luma[idx - w]).abs();
                let edge = ((gx + gy) / 120.0).clamp(0.0, 2.0);

                // Temporal motion energy favors active speakers / moving subjects.
                let motion = prev_luma
                    .as_ref()
                    .map(|pl| ((cur_luma[idx] - pl[idx]).abs() / 40.0).clamp(0.0, 2.4))
                    .unwrap_or(0.0);

                let wt = (skin + edge * 0.35 + motion * 1.15) * prior_y;
                if wt > 0.25 {
                    let ny_crop = ny * 2.0 - 1.0;
                    col_w[x] += wt as f64;
                    col_wy[x] += (wt * ny_crop) as f64;
                    total_w += wt as f64;
                }
            }
        }

        // Sliding horizontal density window (~23% width) picks the strongest subject peak
        // instead of averaging across empty space between two off-center speakers.
        let win_hw = 18_usize;
        let prev_px = (((ema_x + 1.0) * 0.5) * (w - 1) as f32)
            .round()
            .clamp(1.0, (w - 2) as f32) as usize;
        let mut best_x = w / 2;
        let mut best_score = 0.0_f64;
        for cx in 1..(w - 1) {
            let lo = cx.saturating_sub(win_hw).max(1);
            let hi = (cx + win_hw).min(w - 2);
            let mut sum = 0.0_f64;
            for v in &col_w[lo..=hi] {
                sum += *v;
            }
            // Gentle temporal stickiness reduces hopping when two speakers share similar energy.
            let stick = if f > 0 {
                let d = (cx as f64 - prev_px as f64) / w as f64;
                1.0 + 0.14 * (-d * d / 0.04).exp()
            } else {
                1.0
            };
            let score = sum * stick;
            if score > best_score {
                best_score = score;
                best_x = cx;
            }
        }

        // Refine crop center strictly inside the winning peak window.
        let ref_hw = 24_usize;
        let r_lo = best_x.saturating_sub(ref_hw).max(1);
        let r_hi = (best_x + ref_hw).min(w - 2);
        let mut local_w = 0.0_f64;
        let mut local_wx = 0.0_f64;
        let mut local_wy = 0.0_f64;
        for x in r_lo..=r_hi {
            let wt = col_w[x];
            if wt > 0.0 {
                let nx = (x as f32 / (w - 1) as f32) * 2.0 - 1.0;
                local_w += wt;
                local_wx += wt * nx as f64;
                local_wy += col_wy[x];
            }
        }

        let (raw_x, raw_y, conf) = if local_w > 10.0 && total_w > 10.0 {
            (
                ((local_wx / local_w) as f32).clamp(-1.0, 1.0),
                ((local_wy / local_w) as f32).clamp(-1.0, 1.0),
                ((local_w / 1200.0) as f32).clamp(0.05, 1.0),
            )
        } else {
            (ema_x, ema_y, 0.05)
        };

        // Hard-cut snap if subject jumps strongly; otherwise smooth EMA with 0.04 dead-zone.
        if f == 0 || (raw_x - ema_x).abs() > 0.45 || (raw_y - ema_y).abs() > 0.45 {
            ema_x = raw_x;
            ema_y = raw_y;
        } else {
            if (raw_x - ema_x).abs() > 0.04 {
                ema_x += (raw_x - ema_x) * 0.36;
            }
            if (raw_y - ema_y).abs() > 0.04 {
                ema_y += (raw_y - ema_y) * 0.32;
            }
        }

        raw_samples.push(SubjectSample {
            time_sec: ((f as f64 / fps) * 1000.0).round() / 1000.0,
            crop_x: (ema_x * 1000.0).round() / 1000.0,
            crop_y: (ema_y * 1000.0).round() / 1000.0,
            confidence: (conf * 100.0).round() / 100.0,
        });

        match &mut prev_luma {
            Some(pl) => pl.copy_from_slice(&cur_luma),
            None => prev_luma = Some(cur_luma.clone()),
        }
    }

    let keyframes_x = simplify_keyframes(&raw_samples, true, 0.06);
    let keyframes_y = simplify_keyframes(&raw_samples, false, 0.06);

    Ok(SubjectTrajectory {
        path: path.to_string_lossy().to_string(),
        in_sec: (start * 1000.0).round() / 1000.0,
        out_sec: ((start + dur) * 1000.0).round() / 1000.0,
        sample_fps: fps,
        samples: raw_samples,
        keyframes_x,
        keyframes_y,
    })
}

fn simplify_keyframes(samples: &[SubjectSample], is_x: bool, tol: f32) -> Vec<Keyframe> {
    if samples.is_empty() {
        return Vec::new();
    }
    let val = |s: &SubjectSample| if is_x { s.crop_x } else { s.crop_y };
    let prop = if is_x {
        KeyframeProperty::CropX
    } else {
        KeyframeProperty::CropY
    };
    let mut kfs = vec![Keyframe {
        time_sec: samples[0].time_sec,
        property: prop,
        value: val(&samples[0]) as f64,
        easing: EasingKind::EaseInOut,
    }];
    let mut last_v = val(&samples[0]);
    for s in samples.iter().skip(1) {
        let v = val(s);
        if (v - last_v).abs() >= tol {
            kfs.push(Keyframe {
                time_sec: s.time_sec,
                property: prop,
                value: v as f64,
                easing: if (v - last_v).abs() > 0.40 {
                    EasingKind::Linear
                } else {
                    EasingKind::EaseInOut
                },
            });
            last_v = v;
        }
    }
    let last = &samples[samples.len() - 1];
    if (last.time_sec - kfs.last().unwrap().time_sec).abs() > 0.05 {
        kfs.push(Keyframe {
            time_sec: last.time_sec,
            property: prop,
            value: val(last) as f64,
            easing: EasingKind::EaseInOut,
        });
    }
    kfs
}

/// Automatically tracks and applies dynamic `CropX` / `CropY` keyframes to every `Cover` clip
/// in the project (ideal for 16:9 -> 9:16 vertical smart reframing!).
pub fn auto_reframe_project(
    project: &mut TimelineProject,
    sample_fps: f64,
    dynamic: bool,
) -> Result<AutoReframeReport, RenderError> {
    let mut clips_rep = Vec::new();
    for clip in &mut project.video_track {
        if clip.fit_mode != FitMode::Cover {
            continue;
        }
        let Ok(traj) = probe_subject_trajectory(
            Path::new(&clip.source),
            clip.in_sec,
            clip.out_sec,
            sample_fps,
        ) else {
            // Gracefully skip still images or unreadable clips without aborting the whole batch.
            continue;
        };
        let mean_x = if traj.samples.is_empty() {
            0.0
        } else {
            traj.samples.iter().map(|s| s.crop_x).sum::<f32>() / traj.samples.len() as f32
        };
        let mean_y = if traj.samples.is_empty() {
            0.0
        } else {
            traj.samples.iter().map(|s| s.crop_y).sum::<f32>() / traj.samples.len() as f32
        };
        clip.crop_x = (mean_x.clamp(-1.0, 1.0) * 1000.0).round() / 1000.0;
        clip.crop_y = (mean_y.clamp(-1.0, 1.0) * 1000.0).round() / 1000.0;

        // Replace prior crop keyframes cleanly.
        clip.keyframes.retain(|k| {
            !matches!(
                k.property,
                KeyframeProperty::CropX | KeyframeProperty::CropY
            )
        });

        let mut added = 0_usize;
        if dynamic && traj.keyframes_x.len() >= 2 {
            // Only emit dynamic keyframes if subject actually moves meaningfully (> 0.08 spread).
            let min_x = traj
                .keyframes_x
                .iter()
                .map(|k| k.value)
                .fold(f64::INFINITY, f64::min);
            let max_x = traj
                .keyframes_x
                .iter()
                .map(|k| k.value)
                .fold(f64::NEG_INFINITY, f64::max);
            if max_x - min_x >= 0.08 {
                added += traj.keyframes_x.len();
                clip.keyframes.extend(traj.keyframes_x);
            }
        }
        clips_rep.push(AutoReframeClipReport {
            clip_id: clip.id.clone(),
            source: clip.source.clone(),
            static_crop_x: clip.crop_x,
            static_crop_y: clip.crop_y,
            keyframes_added: added,
        });
    }
    Ok(AutoReframeReport {
        clips_processed: clips_rep.len(),
        clips: clips_rep,
    })
}
