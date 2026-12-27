use std::path::Path;

use serde::{Deserialize, Serialize};

use kumocut_timeline::{EasingKind, FitMode, Keyframe, KeyframeProperty, TimelineProject};

use crate::face::{DetectedFace, FrameFaces, default_face_model_path, detect_faces_in_clip};
use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReframeMode {
    #[default]
    Auto,
    Neural,
    Heuristic,
}

impl std::str::FromStr for ReframeMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "neural" | "yunet" | "face" => Ok(Self::Neural),
            "heuristic" | "skin" | "fast" => Ok(Self::Heuristic),
            other => Err(format!(
                "unknown reframe mode '{other}' (expected auto, neural, or heuristic)"
            )),
        }
    }
}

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
    probe_subject_trajectory_inner(path, in_sec, out_sec, sample_fps, true)
}

fn probe_subject_trajectory_inner(
    path: &Path,
    in_sec: f64,
    out_sec: f64,
    sample_fps: f64,
    allow_skin_heuristic: bool,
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
        let mut sum_r = 0.0_f32;
        let mut sum_g = 0.0_f32;
        let mut sum_b = 0.0_f32;
        for i in 0..(w * h) {
            let r = rgb[i * 3] as f32;
            let g = rgb[i * 3 + 1] as f32;
            let b = rgb[i * 3 + 2] as f32;
            sum_r += r;
            sum_g += g;
            sum_b += b;
            cur_luma[i] = 0.299 * r + 0.587 * g + 0.114 * b;
        }

        let inv_px = 1.0 / (cur_luma.len().max(1) as f32);
        let mean_luma = cur_luma.iter().sum::<f32>() * inv_px;
        let mean_r = sum_r * inv_px;
        let mean_g = sum_g * inv_px;
        let mean_b = sum_b * inv_px;
        let mut col_w_face = vec![0.0_f64; w];
        let mut col_wy_face = vec![0.0_f64; w];
        let mut total_w_face = 0.0_f64;
        let mut col_w_sal = vec![0.0_f64; w];
        let mut col_wy_sal = vec![0.0_f64; w];
        let mut total_w_sal = 0.0_f64;
        let mut skin_hits = 0_usize;

        // Skip 1px border so Sobel stays bounds-safe without branches.
        for y in 1..(h - 1) {
            let ny = y as f32 / (h - 1) as f32;
            // Upper-middle portrait prior strongly favors faces over floor/props.
            let prior_y = 0.45 + 1.15 * (-(ny - 0.34).powi(2) / 0.11).exp();
            let sal_prior_y = 0.60 + 0.85 * (-(ny - 0.42).powi(2) / 0.18).exp();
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
                    let sv = 4.5 * (-dc).exp();
                    if sv > 0.8 {
                        skin_hits += 1;
                    }
                    sv
                } else {
                    0.0
                };

                // Spatial gradient sharpness (kept modest for face lock; boosted for non-face landmarks).
                let gx = (cur_luma[idx + 1] - cur_luma[idx - 1]).abs();
                let gy = (cur_luma[idx + w] - cur_luma[idx - w]).abs();
                let edge = ((gx + gy) / 120.0).clamp(0.0, 2.0);

                // Temporal motion energy favors active speakers / moving subjects.
                let motion = prev_luma
                    .as_ref()
                    .map(|pl| ((cur_luma[idx] - pl[idx]).abs() / 40.0).clamp(0.0, 2.4))
                    .unwrap_or(0.0);

                let ny_crop = ny * 2.0 - 1.0;
                let wt = (skin + edge * 0.35 + motion * 1.15) * prior_y;
                if wt > 0.25 {
                    col_w_face[x] += wt as f64;
                    col_wy_face[x] += (wt * ny_crop) as f64;
                    total_w_face += wt as f64;
                }

                // Non-face structural + frequency-tuned chromatic rarity saliency locks onto
                // sunlit rockets, towers, trains & landmarks without rewarding uniform blue sky.
                let luma_dev = ((cur_luma[idx] - mean_luma).abs() / 55.0).clamp(0.0, 2.2);
                let cmax = r.max(g).max(b);
                let cmin = r.min(g).min(b);
                let chroma = (cmax - cmin) / 255.0;
                let dr = r - mean_r;
                let dg = g - mean_g;
                let db = b - mean_b;
                let color_dev = ((dr * dr + dg * dg + db * db).sqrt() / 90.0).clamp(0.0, 2.0);
                let color_sal = if chroma > 0.25 && color_dev > 0.55 && cur_luma[idx] > 35.0 {
                    (color_dev * chroma * 1.65).clamp(0.0, 2.2)
                } else {
                    0.0
                };
                let swt = (edge * 1.25 + luma_dev * 0.85 + color_sal * 1.30 + motion * 1.10)
                    * sal_prior_y;
                if swt > 0.45 {
                    col_w_sal[x] += swt as f64;
                    col_wy_sal[x] += (swt * ny_crop) as f64;
                    total_w_sal += swt as f64;
                }
            }
        }

        let (col_w, col_wy, total_w) = if allow_skin_heuristic && skin_hits >= 18 {
            (&col_w_face, &col_wy_face, total_w_face)
        } else {
            (&col_w_sal, &col_wy_sal, total_w_sal)
        };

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
            let is_snap = (v - last_v).abs() > 0.40;
            if is_snap && s.time_sec - kfs.last().unwrap().time_sec > 0.06 {
                kfs.push(Keyframe {
                    time_sec: ((s.time_sec - 0.033) * 1000.0).round() / 1000.0,
                    property: prop,
                    value: last_v as f64,
                    easing: EasingKind::Linear,
                });
            }
            kfs.push(Keyframe {
                time_sec: s.time_sec,
                property: prop,
                value: v as f64,
                easing: if is_snap {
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

/// Tracks primary subject with optional pure-Rust YuNet neural face + 5-landmark active-speaker
/// locking (`ReframeMode::Auto` / `Neural`) or fast heuristic fallback (`Heuristic`).
pub fn probe_subject_trajectory_with_mode(
    path: &Path,
    in_sec: f64,
    out_sec: f64,
    sample_fps: f64,
    mode: ReframeMode,
) -> Result<SubjectTrajectory, RenderError> {
    probe_subject_trajectory_with_flag(path, in_sec, out_sec, sample_fps, mode).map(|(t, _)| t)
}

pub(crate) fn probe_subject_trajectory_with_flag(
    path: &Path,
    in_sec: f64,
    out_sec: f64,
    sample_fps: f64,
    mode: ReframeMode,
) -> Result<(SubjectTrajectory, bool), RenderError> {
    let try_neural = matches!(mode, ReframeMode::Auto | ReframeMode::Neural)
        && default_face_model_path().exists();
    let mut neural_confirmed_no_faces = false;
    if try_neural && let Ok(frames) = detect_faces_in_clip(path, in_sec, out_sec, sample_fps, None)
    {
        if frames.iter().any(|fr| !fr.faces.is_empty()) {
            return Ok((
                trajectory_from_faces(path, in_sec, out_sec, sample_fps, &frames),
                true,
            ));
        }
        neural_confirmed_no_faces = true;
    }
    let traj = probe_subject_trajectory_inner(
        path,
        in_sec,
        out_sec,
        sample_fps,
        !neural_confirmed_no_faces,
    )?;
    Ok((traj, false))
}

fn face_eye_and_center(face: &DetectedFace) -> (f32, f32, f32) {
    let [x1, y1, x2, y2] = face.bbox_norm;
    let cx = (x1 + x2) * 0.5;
    let ey = if let Some(ref lm) = face.landmarks {
        (lm.right_eye[1] + lm.left_eye[1]) * 0.5
    } else {
        y1 + (y2 - y1) * 0.36
    };
    let area = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
    (cx, ey, area)
}

fn trajectory_from_faces(
    path: &Path,
    in_sec: f64,
    out_sec: f64,
    sample_fps: f64,
    frames: &[FrameFaces],
) -> SubjectTrajectory {
    let start = in_sec.max(0.0);
    let dur = (out_sec - start).max(0.1);
    let fps = sample_fps.clamp(1.0, 10.0);
    let mut raw_samples = Vec::with_capacity(frames.len());
    let mut active_track: Option<usize> = None;
    let mut last_switch_t = -10.0_f64;
    let mut candidate_track: Option<usize> = None;
    let mut candidate_since_t = 0.0_f64;
    let mut ema_x = 0.0_f32;
    let mut ema_y = 0.0_f32;
    let mut initialized = false;

    for fr in frames {
        if fr.faces.is_empty() {
            raw_samples.push(SubjectSample {
                time_sec: fr.time_sec,
                crop_x: (ema_x * 1000.0).round() / 1000.0,
                crop_y: (ema_y * 1000.0).round() / 1000.0,
                confidence: 0.15,
            });
            continue;
        }

        // Score every face: active-speaker mouth motion dominates, with area and center priors.
        let mut best_face = &fr.faces[0];
        let mut best_score = f32::NEG_INFINITY;
        for f in &fr.faces {
            let (cx, _, area) = face_eye_and_center(f);
            let center_prior = 1.0 - (cx - 0.5).abs() * 0.45;
            let score =
                f.mouth_motion * 2.2 + area.sqrt() * 1.4 + center_prior * 0.35 + f.score * 0.2;
            if score > best_score {
                best_score = score;
                best_face = f;
            }
        }

        let current_face = active_track.and_then(|tid| fr.faces.iter().find(|f| f.track_id == tid));
        let chosen = if let Some(cur) = current_face {
            if best_face.track_id == cur.track_id {
                candidate_track = None;
                cur
            } else {
                // Hysteresis: candidate must lead for >= 0.45s AND current shot held >= 1.2s.
                if candidate_track != Some(best_face.track_id) {
                    candidate_track = Some(best_face.track_id);
                    candidate_since_t = fr.time_sec;
                }
                if fr.time_sec - candidate_since_t >= 0.45 && fr.time_sec - last_switch_t >= 1.2 {
                    active_track = Some(best_face.track_id);
                    last_switch_t = fr.time_sec;
                    candidate_track = None;
                    best_face
                } else {
                    cur
                }
            }
        } else {
            active_track = Some(best_face.track_id);
            last_switch_t = fr.time_sec;
            candidate_track = None;
            best_face
        };

        let (cx, ey, _) = face_eye_and_center(chosen);
        let raw_x = (cx * 2.0 - 1.0).clamp(-1.0, 1.0);
        // Eye-line Rule-of-Thirds: nudge vertical crop so eye midpoint rests near y ≈ 0.34.
        let raw_y = ((ey - 0.34) * 2.0).clamp(-0.6, 0.6);

        if !initialized || (raw_x - ema_x).abs() > 0.30 {
            // Instant virtual multi-cam cut when switching between distinct speakers!
            ema_x = raw_x;
            ema_y = raw_y;
            initialized = true;
        } else {
            if (raw_x - ema_x).abs() > 0.04 {
                ema_x += (raw_x - ema_x) * 0.38;
            }
            if (raw_y - ema_y).abs() > 0.04 {
                ema_y += (raw_y - ema_y) * 0.28;
            }
        }

        raw_samples.push(SubjectSample {
            time_sec: fr.time_sec,
            crop_x: (ema_x * 1000.0).round() / 1000.0,
            crop_y: (ema_y * 1000.0).round() / 1000.0,
            confidence: (chosen.score * 100.0).round() / 100.0,
        });
    }

    apply_leading_and_bleed_guards(&mut raw_samples, in_sec);
    let keyframes_x = simplify_keyframes(&raw_samples, true, 0.06);
    let keyframes_y = simplify_keyframes(&raw_samples, false, 0.06);
    SubjectTrajectory {
        path: path.to_string_lossy().to_string(),
        in_sec: (start * 1000.0).round() / 1000.0,
        out_sec: ((start + dur) * 1000.0).round() / 1000.0,
        sample_fps: fps,
        samples: raw_samples,
        keyframes_x,
        keyframes_y,
    }
}

fn apply_leading_and_bleed_guards(raw_samples: &mut [SubjectSample], in_sec: f64) {
    if let Some(first_real) = raw_samples.iter().position(|s| s.confidence > 0.20)
        && first_real > 0
    {
        let fx = raw_samples[first_real].crop_x;
        let fy = raw_samples[first_real].crop_y;
        for s in &mut raw_samples[..first_real] {
            s.crop_x = fx;
            s.crop_y = fy;
        }
    }
    if in_sec > 0.05
        && raw_samples.len() >= 3
        && (raw_samples[0].crop_x - raw_samples[1].crop_x).abs() > 0.35
        && (raw_samples[1].crop_x - raw_samples[2].crop_x).abs() < 0.25
    {
        raw_samples[0].crop_x = raw_samples[1].crop_x;
        raw_samples[0].crop_y = raw_samples[1].crop_y;
    }
}

/// Maps a normalized horizontal subject center (`0.0..=1.0`) to the exact FFmpeg `crop_x`
/// (`-1.0..=1.0`) matching `x_left = (1 - vis_w) * 0.5 * (1 + crop_x)` in `render.rs`.
pub fn exact_portrait_crop_x(target_cx: f32, src_ar: f32, can_ar: f32) -> f32 {
    if src_ar <= can_ar + 0.01 {
        return 0.0;
    }
    let vis_w = (can_ar / src_ar).clamp(0.15, 0.99);
    (((target_cx - vis_w * 0.5) / (1.0 - vis_w)) * 2.0 - 1.0).clamp(-1.0, 1.0)
}

/// Returns the visible normalized `[x_left, x_right]` span of a `Cover` crop window.
pub fn portrait_visible_x_range(crop_x: f32, src_ar: f32, can_ar: f32) -> (f32, f32) {
    if src_ar <= can_ar + 0.01 {
        return (0.0, 1.0);
    }
    let vis_w = (can_ar / src_ar).clamp(0.15, 0.99);
    let x_left = (1.0 - vis_w) * 0.5 * (1.0 + crop_x.clamp(-1.0, 1.0));
    (x_left, (x_left + vis_w).min(1.0))
}

/// Detects a tight two-shot of two prominent faces whose horizontal union fits inside `max_span`.
/// Returns `Some((min_x1, max_x2, mid_x))` when both faces can be framed together without clipping.
pub(crate) fn prominent_two_shot_union(
    faces: &[DetectedFace],
    max_span: f32,
) -> Option<(f32, f32, f32)> {
    let area = |f: &DetectedFace| {
        (f.bbox_norm[2] - f.bbox_norm[0]).max(0.0) * (f.bbox_norm[3] - f.bbox_norm[1]).max(0.0)
    };
    let max_area = faces.iter().map(area).fold(0.0_f32, f32::max);
    if max_area <= 1e-5 {
        return None;
    }
    let mut prom: Vec<&DetectedFace> = faces
        .iter()
        .filter(|f| f.score >= 0.72 && area(f) >= max_area * 0.35)
        .collect();
    if prom.len() < 2 {
        return None;
    }
    prom.sort_by(|a, b| {
        let sa = a.score + area(a).sqrt();
        let sb = b.score + area(b).sqrt();
        sb.total_cmp(&sa)
    });
    let a = prom[0];
    let b = prom[1];
    let min_x1 = a.bbox_norm[0].min(b.bbox_norm[0]);
    let max_x2 = a.bbox_norm[2].max(b.bbox_norm[2]);
    if max_x2 - min_x1 <= max_span {
        Some((min_x1, max_x2, (min_x1 + max_x2) * 0.5))
    } else {
        None
    }
}

/// Returns timestamps where a detected face overlaps the bottom subtitle safe band (`y2 > 0.78`).
pub fn find_face_subtitle_overlaps(frames: &[FrameFaces]) -> Vec<f64> {
    let mut hits = Vec::new();
    for fr in frames {
        if fr.faces.iter().any(|f| f.bbox_norm[3] > 0.78) {
            hits.push(fr.time_sec);
        }
    }
    hits
}

/// Automatically tracks and applies dynamic `CropX` / `CropY` keyframes to every `Cover` clip
/// in the project (ideal for 16:9 -> 9:16 vertical smart reframing!).
pub fn auto_reframe_project(
    project: &mut TimelineProject,
    sample_fps: f64,
    dynamic: bool,
) -> Result<AutoReframeReport, RenderError> {
    auto_reframe_project_with_mode(project, sample_fps, dynamic, ReframeMode::Auto)
}

pub fn auto_reframe_project_with_mode(
    project: &mut TimelineProject,
    sample_fps: f64,
    dynamic: bool,
    mode: ReframeMode,
) -> Result<AutoReframeReport, RenderError> {
    let mut clips_rep = Vec::new();
    for clip in &mut project.video_track {
        if clip.fit_mode != FitMode::Cover {
            continue;
        }
        let Ok(traj) = probe_subject_trajectory_with_mode(
            Path::new(&clip.source),
            clip.in_sec,
            clip.out_sec,
            sample_fps,
            mode,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoPunchInReport {
    pub clips_scanned: usize,
    pub punch_ins_applied: usize,
    pub j_cuts_applied: usize,
    pub punch_scale: f64,
}

fn normalize_source_key(path: &str) -> String {
    path.trim().replace('\\', "/").to_ascii_lowercase()
}

/// Smooths same-source talking-head jump cuts by alternating subtle `Scale` punch-ins
/// (`1.0 -> scale -> 1.0`) and optional short J-cut audio leads (`audio_lead_sec`).
pub fn auto_punch_in_project(
    project: &mut TimelineProject,
    punch_scale: f64,
    j_cut_lead_sec: f64,
) -> AutoPunchInReport {
    let scale = ((punch_scale.clamp(1.04, 1.30)) * 1000.0).round() / 1000.0;
    let lead = ((j_cut_lead_sec.clamp(0.0, 0.25)) * 100.0).round() / 100.0;
    let mut punch_ins_applied = 0_usize;
    let mut j_cuts_applied = 0_usize;
    let mut prev_punched = false;

    for i in 1..project.video_track.len() {
        let same_source = normalize_source_key(&project.video_track[i].source)
            == normalize_source_key(&project.video_track[i - 1].source);
        if !same_source {
            prev_punched = false;
            continue;
        }
        let clip = &mut project.video_track[i];
        let has_scale_kf = clip
            .keyframes
            .iter()
            .any(|k| k.property == KeyframeProperty::Scale);
        if !prev_punched && !has_scale_kf {
            clip.keyframes.push(Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::Scale,
                value: scale,
                easing: EasingKind::Linear,
            });
            punch_ins_applied += 1;
            prev_punched = true;
        } else {
            prev_punched = false;
        }

        if lead > 0.0
            && !clip.mute
            && clip.audio_lead_sec == 0.0
            && clip.in_sec >= lead
            && clip.duration_sec() >= 0.6
        {
            clip.audio_lead_sec = lead;
            j_cuts_applied += 1;
        }
    }

    AutoPunchInReport {
        clips_scanned: project.video_track.len(),
        punch_ins_applied,
        j_cuts_applied,
        punch_scale: scale,
    }
}

/// Upgrades extreme edge-clamped `Cover` clips on portrait canvases to `BlurFill`
/// so actors entering near the far left/right edges stay unclipped.
pub fn apply_edge_safe_blur_fill(project: &mut TimelineProject, extreme_threshold: f32) -> usize {
    if project.canvas.height <= project.canvas.width {
        return 0;
    }
    let thr = extreme_threshold.clamp(0.55, 0.99);
    let mut upgraded = 0_usize;
    for clip in &mut project.video_track {
        if clip.fit_mode != FitMode::Cover {
            continue;
        }
        let max_edge = clip.crop_x.abs().max(
            clip.keyframes
                .iter()
                .filter(|k| k.property == KeyframeProperty::CropX && k.time_sec <= 0.35)
                .map(|k| k.value.abs() as f32)
                .fold(0.0_f32, f32::max),
        );
        if max_edge >= thr {
            clip.fit_mode = FitMode::BlurFill;
            clip.keyframes.retain(|k| {
                !matches!(
                    k.property,
                    KeyframeProperty::CropX | KeyframeProperty::CropY
                )
            });
            clip.crop_x = 0.0;
            clip.crop_y = 0.0;
            upgraded += 1;
        }
    }
    upgraded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v2033_cut_boundary_bleed_guard_and_step_snap() {
        // 1. Leading no-face backfill + cut-boundary frame-0 bleed guard
        let mut leading = vec![
            SubjectSample {
                time_sec: 0.0,
                crop_x: 0.0,
                crop_y: 0.0,
                confidence: 0.15,
            },
            SubjectSample {
                time_sec: 0.333,
                crop_x: -0.92,
                crop_y: -0.18,
                confidence: 0.88,
            },
            SubjectSample {
                time_sec: 0.667,
                crop_x: -0.90,
                crop_y: -0.17,
                confidence: 0.89,
            },
        ];
        apply_leading_and_bleed_guards(&mut leading, 45.25);
        assert!((leading[0].crop_x - (-0.92)).abs() < 1e-4);

        let mut bleed = vec![
            SubjectSample {
                time_sec: 0.0,
                crop_x: -0.039,
                crop_y: -0.15,
                confidence: 0.86,
            },
            SubjectSample {
                time_sec: 0.333,
                crop_x: -0.954,
                crop_y: -0.16,
                confidence: 0.91,
            },
            SubjectSample {
                time_sec: 0.667,
                crop_x: -0.88,
                crop_y: -0.16,
                confidence: 0.90,
            },
        ];
        apply_leading_and_bleed_guards(&mut bleed, 45.25);
        assert!((bleed[0].crop_x - (-0.954)).abs() < 1e-4);

        // 2. Step-hold keyframe emitted 33ms before hard virtual multi-cam snap
        let snap_samples = vec![
            SubjectSample {
                time_sec: 0.0,
                crop_x: -0.63,
                crop_y: 0.0,
                confidence: 0.9,
            },
            SubjectSample {
                time_sec: 4.333,
                crop_x: -0.63,
                crop_y: 0.0,
                confidence: 0.9,
            },
            SubjectSample {
                time_sec: 4.667,
                crop_x: 0.03,
                crop_y: 0.0,
                confidence: 0.9,
            },
        ];
        let kfs = simplify_keyframes(&snap_samples, true, 0.06);
        assert_eq!(kfs.len(), 3);
        assert!((kfs[1].time_sec - 4.634).abs() < 1e-3);
        assert!((kfs[1].value - (-0.63)).abs() < 1e-3);
        assert!((kfs[2].time_sec - 4.667).abs() < 1e-3);
        assert!((kfs[2].value - 0.03).abs() < 1e-3);
    }
}
