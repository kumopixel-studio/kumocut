use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use image::RgbaImage;
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use kumocut_text::TextRenderer;
use kumocut_timeline::{TimelineProject, VectorOverlayItem, VectorOverlayKind};

use crate::face::{YuNetDetector, default_face_model_path};
use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

const SAMPLE_W: usize = 320;
const SAMPLE_H: usize = 180;
const YUNET_DIM: usize = 640;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThumbnailLayout {
    #[default]
    BottomCenter,
    BottomLeft,
    Center,
}

impl ThumbnailLayout {
    pub fn card_anchor(self) -> (f64, f64) {
        match self {
            Self::BottomCenter => (0.50, 0.78),
            Self::BottomLeft => (0.32, 0.78),
            Self::Center => (0.50, 0.54),
        }
    }

    pub fn from_str_opt(s: Option<&str>) -> Self {
        match s
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
            .replace('-', "_")
            .as_str()
        {
            "bottom_left" | "left" => Self::BottomLeft,
            "center" | "middle" => Self::Center,
            _ => Self::BottomCenter,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThumbnailCandidate {
    pub time_sec: f64,
    pub sharpness: f64,
    pub contrast: f64,
    pub luma_mean: f64,
    pub face_count: usize,
    pub face_score: f64,
    pub total_score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThumbnailPosterReport {
    pub source: String,
    pub selected_time_sec: f64,
    pub output_path: String,
    pub width: u32,
    pub height: u32,
    pub candidates_evaluated: usize,
    pub best_candidate: ThumbnailCandidate,
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn score_rgb_frame(rgb: &[u8], w: usize, h: usize) -> (f64, f64, f64, f64) {
    let n = w * h;
    let mut luma = Vec::with_capacity(n);
    let mut sum = 0.0_f64;
    for i in 0..n {
        let r = rgb[i * 3] as f64;
        let g = rgb[i * 3 + 1] as f64;
        let b = rgb[i * 3 + 2] as f64;
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        luma.push(y);
        sum += y;
    }
    let luma_mean = sum / n.max(1) as f64;
    let mut var_sum = 0.0_f64;
    for &y in &luma {
        let d = y - luma_mean;
        var_sum += d * d;
    }
    let contrast = (var_sum / n.max(1) as f64).sqrt();

    let mut lap_sum = 0.0_f64;
    let mut lap_sq_sum = 0.0_f64;
    let mut lap_cnt = 0_usize;
    for y in 1..h.saturating_sub(1) {
        let row = y * w;
        for x in 1..w.saturating_sub(1) {
            let idx = row + x;
            let lap =
                4.0 * luma[idx] - luma[idx - 1] - luma[idx + 1] - luma[idx - w] - luma[idx + w];
            lap_sum += lap;
            lap_sq_sum += lap * lap;
            lap_cnt += 1;
        }
    }
    let lap_mean = lap_sum / lap_cnt.max(1) as f64;
    let sharpness = ((lap_sq_sum / lap_cnt.max(1) as f64) - lap_mean * lap_mean).max(0.0);

    let exposure_factor = if luma_mean < 35.0 {
        (luma_mean / 35.0).max(0.10)
    } else if luma_mean > 225.0 {
        ((255.0 - luma_mean) / 30.0).max(0.15)
    } else {
        1.0
    };
    let sharp_norm = (sharpness / 4000.0).min(1.0);
    let contrast_norm = (contrast / 85.0).min(1.0);
    let base_score = (sharp_norm * 0.55 + contrast_norm * 0.45) * exposure_factor;
    (sharpness, contrast, luma_mean, base_score)
}

fn letterbox_top_left_rgb640(src: &[u8], sw: usize, sh: usize) -> Vec<u8> {
    let mut dst = vec![0_u8; YUNET_DIM * YUNET_DIM * 3];
    let scale = (YUNET_DIM as f32 / sw as f32).min(YUNET_DIM as f32 / sh as f32);
    let nw = ((sw as f32 * scale).round() as usize).clamp(1, YUNET_DIM);
    let nh = ((sh as f32 * scale).round() as usize).clamp(1, YUNET_DIM);
    for dy in 0..nh {
        let sy = ((dy as f32 / nh as f32) * sh as f32).min((sh - 1) as f32) as usize;
        for dx in 0..nw {
            let sx = ((dx as f32 / nw as f32) * sw as f32).min((sw - 1) as f32) as usize;
            let si = (sy * sw + sx) * 3;
            let di = (dy * YUNET_DIM + dx) * 3;
            dst[di] = src[si];
            dst[di + 1] = src[si + 1];
            dst[di + 2] = src[si + 2];
        }
    }
    dst
}

fn score_media_range(
    media: &Path,
    range_start: f64,
    range_end: f64,
    count: usize,
    use_face_bonus: bool,
) -> Result<Vec<ThumbnailCandidate>, RenderError> {
    let span_total = (range_end - range_start).max(0.05);
    let n = count.clamp(2, 16);
    let frame_bytes = SAMPLE_W * SAMPLE_H * 3;

    let (start_t, sample_dur, sample_fps, expected_frames) = if span_total <= 0.25 {
        (range_start, span_total, 1.0, 1_usize)
    } else {
        let start = range_start + span_total * 0.05;
        let span = (span_total * 0.90).max(0.05);
        let fps = (n as f64 / span).clamp(0.2, 30.0);
        (start, span, fps, n)
    };

    let output = run_command(
        "ffmpeg",
        &[
            "-v".to_string(),
            "error".to_string(),
            "-ss".to_string(),
            format!("{start_t:.3}"),
            "-t".to_string(),
            format!("{sample_dur:.3}"),
            "-i".to_string(),
            media.to_string_lossy().to_string(),
            "-vf".to_string(),
            format!("fps={sample_fps:.4},scale={SAMPLE_W}:{SAMPLE_H}"),
            "-frames:v".to_string(),
            expected_frames.to_string(),
            "-f".to_string(),
            "rawvideo".to_string(),
            "-pix_fmt".to_string(),
            "rgb24".to_string(),
            "-".to_string(),
        ],
    )?;

    let raw = output.stdout;
    let decoded_count = raw.len() / frame_bytes;
    if decoded_count == 0 {
        return Err(RenderError::Probe(format!(
            "no video frames decoded from {}",
            media.display()
        )));
    }

    let mut entries: Vec<(ThumbnailCandidate, &[u8])> = Vec::with_capacity(decoded_count);
    for i in 0..decoded_count {
        let slice = &raw[i * frame_bytes..(i + 1) * frame_bytes];
        let (sharpness, contrast, luma_mean, base_score) =
            score_rgb_frame(slice, SAMPLE_W, SAMPLE_H);
        let t = (start_t + (i as f64 + 0.5) / sample_fps).min((range_end - 0.02).max(range_start));
        entries.push((
            ThumbnailCandidate {
                time_sec: round3(t),
                sharpness: round3(sharpness),
                contrast: round3(contrast),
                luma_mean: round3(luma_mean),
                face_count: 0,
                face_score: 0.0,
                total_score: round3(base_score),
            },
            slice,
        ));
    }

    entries.sort_by(|a, b| b.0.total_score.total_cmp(&a.0.total_score));

    let model_path = default_face_model_path();
    if use_face_bonus
        && model_path.exists()
        && let Ok(detector) = YuNetDetector::load(&model_path)
    {
        for (cand, rgb) in entries.iter_mut().take(3) {
            let buf640 = letterbox_top_left_rgb640(rgb, SAMPLE_W, SAMPLE_H);
            if let Ok(faces) = detector.detect_rgb(&buf640, 0.78)
                && !faces.is_empty()
            {
                let max_score = faces.iter().map(|f| f.score as f64).fold(0.0_f64, f64::max);
                cand.face_count = faces.len();
                cand.face_score = round3(max_score);
                cand.total_score = round3(cand.total_score + 0.35 * max_score);
            }
        }
        entries.sort_by(|a, b| b.0.total_score.total_cmp(&a.0.total_score));
    }

    Ok(entries.into_iter().map(|(c, _)| c).collect())
}

/// Samples candidate frames across a video and scores them by Laplacian sharpness, contrast, midtone balance, and optional YuNet face bonus.
pub fn extract_best_thumbnail_candidates(
    media: &Path,
    count: usize,
    use_face_bonus: bool,
) -> Result<Vec<ThumbnailCandidate>, RenderError> {
    ensure_ffmpeg()?;
    if !media.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            media.display()
        )));
    }
    let info = probe_media(media)?;
    let dur = info.duration_sec.max(0.05);
    score_media_range(media, 0.0, dur, count.clamp(3, 16), use_face_bonus)
}

/// Smoothstep vertical bottom gradient scrim (`y >= start_frac * h`) with zero visible flat seam.
pub fn apply_bottom_gradient_scrim(img: &mut RgbaImage, start_frac: f32, max_alpha: f32) {
    let w = img.width();
    let h = img.height();
    let y_start = ((h as f32) * start_frac.clamp(0.0, 0.95)).round() as u32;
    let span = (h.saturating_sub(y_start)).max(1) as f32;
    let alpha_cap = max_alpha.clamp(0.0, 1.0);
    for y in y_start..h {
        let t = ((y - y_start) as f32 / span).clamp(0.0, 1.0);
        let smooth = t * t * (3.0 - 2.0 * t);
        let dark_alpha = smooth * alpha_cap;
        let inv = 1.0 - dark_alpha;
        for x in 0..w {
            let p = img.get_pixel_mut(x, y);
            p[0] = (p[0] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            p[1] = (p[1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            p[2] = (p[2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn composite_overlay_rgba(dst: &mut RgbaImage, ov_rgba: &[u8], ow: u32, oh: u32, ox: i32, oy: i32) {
    let dw = dst.width() as i32;
    let dh = dst.height() as i32;
    for y in 0..oh as i32 {
        let dy = oy + y;
        if dy < 0 || dy >= dh {
            continue;
        }
        for x in 0..ow as i32 {
            let dx = ox + x;
            if dx < 0 || dx >= dw {
                continue;
            }
            let si = ((y as u32 * ow + x as u32) * 4) as usize;
            let sa = ov_rgba[si + 3] as f32 / 255.0;
            if sa <= 1e-4 {
                continue;
            }
            let sr = ov_rgba[si] as f32 / 255.0;
            let sg = ov_rgba[si + 1] as f32 / 255.0;
            let sb = ov_rgba[si + 2] as f32 / 255.0;

            let p = dst.get_pixel_mut(dx as u32, dy as u32);
            let dr = p[0] as f32 / 255.0;
            let dg = p[1] as f32 / 255.0;
            let db = p[2] as f32 / 255.0;
            let da = p[3] as f32 / 255.0;

            let out_a = sa + da * (1.0 - sa);
            if out_a > 1e-5 {
                let r = (sr * sa + dr * da * (1.0 - sa)) / out_a;
                let g = (sg * sa + dg * da * (1.0 - sa)) / out_a;
                let b = (sb * sa + db * da * (1.0 - sa)) / out_a;
                p[0] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
                p[1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
                p[2] = (b * 255.0).round().clamp(0.0, 255.0) as u8;
                p[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_poster_from_frame(
    media: &Path,
    selected_time_sec: f64,
    out_path: &Path,
    headline: &str,
    subheadline: &str,
    badge: &str,
    accent_color: &str,
    width: u32,
    height: u32,
    layout: ThumbnailLayout,
    candidates_evaluated: usize,
    best_candidate: ThumbnailCandidate,
) -> Result<ThumbnailPosterReport, RenderError> {
    let w = width.max(320);
    let h = height.max(180);

    let tmp = TempDir::new()?;
    let bg_png = tmp.path().join("bg.png");
    let vf =
        format!("scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},vignette=PI/5");
    let _ = run_command(
        "ffmpeg",
        &[
            "-v".to_string(),
            "error".to_string(),
            "-ss".to_string(),
            format!("{selected_time_sec:.3}"),
            "-i".to_string(),
            media.to_string_lossy().to_string(),
            "-frames:v".to_string(),
            "1".to_string(),
            "-vf".to_string(),
            vf,
            "-y".to_string(),
            bg_png.to_string_lossy().to_string(),
        ],
    )?;

    let mut base = image::open(&bg_png)
        .map_err(|e| RenderError::Probe(format!("open extracted thumbnail PNG: {e}")))?
        .to_rgba8();

    apply_bottom_gradient_scrim(&mut base, 0.40, 0.72);

    let (card_x, card_y) = layout.card_anchor();
    let card_item = VectorOverlayItem {
        id: "thumb_hook".to_string(),
        start_sec: 0.0,
        end_sec: 2.0,
        x: card_x,
        y: card_y,
        kind: VectorOverlayKind::HookTitleCard {
            headline: headline.to_string(),
            subheadline: subheadline.to_string(),
            badge: badge.to_string(),
            accent_color: if accent_color.trim().is_empty() {
                "#F59E0B".to_string()
            } else {
                accent_color.to_string()
            },
        },
        keyframes: Vec::new(),
    };
    let mut renderer = TextRenderer::new();
    let ov = renderer.rasterize_vector_overlay(&card_item, w, h, 1.0)?;
    composite_overlay_rgba(&mut base, &ov.rgba, ov.width, ov.height, ov.x_px, ov.y_px);

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    base.save(out_path)
        .map_err(|e| RenderError::Probe(format!("save thumbnail poster PNG: {e}")))?;

    Ok(ThumbnailPosterReport {
        source: media.to_string_lossy().to_string(),
        selected_time_sec: round3(selected_time_sec),
        output_path: out_path.to_string_lossy().to_string(),
        width: w,
        height: h,
        candidates_evaluated,
        best_candidate,
    })
}

/// Renders a high-retention thumbnail poster (`1280x720` default) from a video file using a smooth gradient scrim and `HookTitleCard`.
#[allow(clippy::too_many_arguments)]
pub fn render_thumbnail_poster(
    media: &Path,
    out_path: &Path,
    headline: &str,
    subheadline: &str,
    badge: &str,
    accent_color: &str,
    time_sec: Option<f64>,
    width: u32,
    height: u32,
    samples: usize,
) -> Result<ThumbnailPosterReport, RenderError> {
    render_thumbnail_poster_with_layout(
        media,
        out_path,
        headline,
        subheadline,
        badge,
        accent_color,
        time_sec,
        width,
        height,
        samples,
        ThumbnailLayout::BottomCenter,
    )
}

/// Layout-aware variant of [`render_thumbnail_poster`] supporting `BottomCenter`, `BottomLeft`, and `Center`.
#[allow(clippy::too_many_arguments)]
pub fn render_thumbnail_poster_with_layout(
    media: &Path,
    out_path: &Path,
    headline: &str,
    subheadline: &str,
    badge: &str,
    accent_color: &str,
    time_sec: Option<f64>,
    width: u32,
    height: u32,
    samples: usize,
    layout: ThumbnailLayout,
) -> Result<ThumbnailPosterReport, RenderError> {
    ensure_ffmpeg()?;
    let candidates = extract_best_thumbnail_candidates(media, samples, true)?;
    let candidates_evaluated = candidates.len();
    let best_candidate = candidates.first().cloned().ok_or_else(|| {
        RenderError::Probe(format!(
            "no thumbnail candidates found in {}",
            media.display()
        ))
    })?;
    let selected_time_sec = time_sec.unwrap_or(best_candidate.time_sec).max(0.0);
    compose_poster_from_frame(
        media,
        selected_time_sec,
        out_path,
        headline,
        subheadline,
        badge,
        accent_color,
        width,
        height,
        layout,
        candidates_evaluated,
        best_candidate,
    )
}

/// Renders a clean thumbnail poster directly from raw source clips inside `project.video_track`
/// (avoiding burned-in subtitles, `ChapterBar`, or overlays), with a smooth gradient scrim and `HookTitleCard`.
#[allow(clippy::too_many_arguments)]
pub fn render_project_thumbnail_poster(
    project: &TimelineProject,
    out_path: &Path,
    headline: &str,
    subheadline: &str,
    badge: &str,
    accent_color: &str,
    width: u32,
    height: u32,
    samples_per_clip: usize,
) -> Result<ThumbnailPosterReport, RenderError> {
    render_project_thumbnail_poster_with_layout(
        project,
        out_path,
        headline,
        subheadline,
        badge,
        accent_color,
        width,
        height,
        samples_per_clip,
        ThumbnailLayout::BottomCenter,
    )
}

/// Layout-aware variant of [`render_project_thumbnail_poster`] supporting `BottomCenter`, `BottomLeft`, and `Center`.
#[allow(clippy::too_many_arguments)]
pub fn render_project_thumbnail_poster_with_layout(
    project: &TimelineProject,
    out_path: &Path,
    headline: &str,
    subheadline: &str,
    badge: &str,
    accent_color: &str,
    width: u32,
    height: u32,
    samples_per_clip: usize,
    layout: ThumbnailLayout,
) -> Result<ThumbnailPosterReport, RenderError> {
    ensure_ffmpeg()?;
    let mut seen = BTreeSet::new();
    let mut best_overall: Option<(String, ThumbnailCandidate)> = None;
    let mut total_eval = 0_usize;

    for clip in &project.video_track {
        let p = Path::new(&clip.source);
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") || !p.exists() {
            continue;
        }
        if !seen.insert(clip.source.clone()) {
            continue;
        }
        if seen.len() > 6 {
            break;
        }
        if let Ok(cands) = score_media_range(
            p,
            clip.in_sec.max(0.0),
            clip.out_sec.max(clip.in_sec + 0.2),
            samples_per_clip.clamp(2, 6),
            true,
        ) {
            total_eval += cands.len();
            if let Some(top) = cands.into_iter().next() {
                let replace = best_overall
                    .as_ref()
                    .map(|(_, cur)| top.total_score > cur.total_score)
                    .unwrap_or(true);
                if replace {
                    best_overall = Some((clip.source.clone(), top));
                }
            }
        }
    }

    let (src_path, best_candidate) = best_overall.ok_or_else(|| {
        RenderError::Probe("no readable non-still video clips found in project".to_string())
    })?;
    let selected_time_sec = best_candidate.time_sec;
    compose_poster_from_frame(
        Path::new(&src_path),
        selected_time_sec,
        out_path,
        headline,
        subheadline,
        badge,
        accent_color,
        width,
        height,
        layout,
        total_eval,
        best_candidate,
    )
}
