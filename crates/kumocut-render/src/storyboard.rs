use std::fs;
use std::path::{Path, PathBuf};

use image::{ImageBuffer, Rgba, RgbaImage};
use kumocut_text::TextRenderer;
use kumocut_timeline::{
    FancyCaptionPreset, SubtitlePosition, VectorOverlayItem, VectorOverlayKind,
};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use crate::asr::{
    AsrOptions, AsrTranscript, FfmpegWhisperBackend, transcribe_media, whisper_model_path,
};
use crate::audit::{SilentSpan, audit_audio};
use crate::autocut::detect_scene_cuts;
use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::{MediaProbeInfo, probe_media};

#[derive(Debug, Clone)]
pub struct AnalyzeOptions {
    pub max_shots: usize,
    pub scene_threshold: f64,
    pub language: Option<String>,
    pub asr_model_name: String,
    pub asr_model_path: Option<PathBuf>,
    pub run_asr: bool,
    pub use_gpu_asr: bool,
}

impl Default for AnalyzeOptions {
    fn default() -> Self {
        Self {
            max_shots: 24,
            scene_threshold: 0.30,
            language: Some("zh".to_string()),
            asr_model_name: "base".to_string(),
            asr_model_path: None,
            run_asr: true,
            use_gpu_asr: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotInfo {
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub mid_sec: f64,
    pub mean_volume_db: Option<f64>,
    pub transcript: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoAnalysisDossier {
    pub media_path: String,
    pub probe: MediaProbeInfo,
    pub storyboard_image: String,
    pub dossier_path: String,
    pub shots: Vec<ShotInfo>,
    pub silent_spans: Vec<SilentSpan>,
    pub transcript: Option<AsrTranscript>,
    pub likely_has_baked_subtitles: bool,
    pub baked_subtitle_confidence: f32,
    pub director_notes: Vec<String>,
}

/// Performs holistic AI video understanding: probes metadata, detects and merges shots,
/// audits audio/silence, optionally runs offline GPU Whisper ASR, checks for baked-in
/// bottom subtitles, builds a numbered `storyboard.jpg`, and writes `dossier.json`.
pub fn analyze_video(
    media_path: &Path,
    out_dir: &Path,
    opts: &AnalyzeOptions,
) -> Result<VideoAnalysisDossier, RenderError> {
    ensure_ffmpeg()?;
    fs::create_dir_all(out_dir)?;

    let probe = probe_media(media_path)?;
    let duration = probe.duration_sec.max(0.1);

    // 1. Scene detection + merge micro-shots (< 0.6s) + cap to max_shots
    let scene_report = detect_scene_cuts(media_path, opts.scene_threshold).ok();
    let mut merged: Vec<(f64, f64)> = Vec::new();
    if let Some(report) = scene_report {
        for seg in report.segments {
            if let Some(last) = merged.last_mut()
                && (seg.end_sec - seg.start_sec) < 0.6
            {
                last.1 = seg.end_sec;
            } else {
                merged.push((seg.start_sec, seg.end_sec));
            }
        }
    }
    if merged.is_empty() {
        merged.push((0.0, duration));
    }

    let max_shots = opts.max_shots.clamp(1, 48);
    let selected_ranges: Vec<(f64, f64)> = if merged.len() <= max_shots {
        merged
    } else {
        (0..max_shots)
            .map(|i| {
                let idx = (i * (merged.len() - 1)) / (max_shots - 1).max(1);
                merged[idx]
            })
            .collect()
    };

    // 2. Audio & silence audit
    let audit = audit_audio(media_path, -38.0, 0.4).ok();
    let silent_spans = audit
        .as_ref()
        .map(|a| a.silent_spans.clone())
        .unwrap_or_default();

    // 3. Optional offline FFmpeg Whisper ASR
    let mut director_notes = Vec::new();
    let resolved_model = opts.asr_model_path.clone().or_else(|| {
        let named = whisper_model_path(&opts.asr_model_name);
        if named.exists() {
            return Some(named);
        }
        for fallback in ["base", "tiny", "small"] {
            let p = whisper_model_path(fallback);
            if p.exists() {
                return Some(p);
            }
        }
        None
    });

    let transcript = if opts.run_asr && probe.has_audio {
        if let Some(model_path) = resolved_model {
            let backend = FfmpegWhisperBackend::new(model_path, opts.use_gpu_asr);
            let asr_opts = AsrOptions {
                language: opts.language.clone(),
                ..Default::default()
            };
            match transcribe_media(media_path, &backend, &asr_opts) {
                Ok(tr) => {
                    director_notes.push(format!(
                        "Offline Whisper ASR succeeded ({} segments).",
                        tr.segments.len()
                    ));
                    Some(tr)
                }
                Err(err) => {
                    director_notes.push(format!("Offline Whisper ASR failed: {err}"));
                    None
                }
            }
        } else {
            director_notes.push(
                "No local Whisper model found; run `kumocut asr download-model --model base` for offline Chinese ASR."
                    .to_string(),
            );
            None
        }
    } else {
        None
    };

    // 4. Build shot list with mapped transcripts
    let mut shots = Vec::with_capacity(selected_ranges.len());
    for (i, (start_sec, end_sec)) in selected_ranges.iter().enumerate() {
        let s = round3(*start_sec);
        let e = round3(*end_sec);
        let dur = round3((e - s).max(0.0));
        let mid = round3(s + dur * 0.5);
        let text = transcript
            .as_ref()
            .map(|tr| {
                tr.segments
                    .iter()
                    .filter(|seg| seg.end_sec >= s && seg.start_sec <= e)
                    .map(|seg| seg.text.trim())
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        shots.push(ShotInfo {
            index: i + 1,
            start_sec: s,
            end_sec: e,
            duration_sec: dur,
            mid_sec: mid,
            mean_volume_db: audit.as_ref().and_then(|a| a.mean_volume_db),
            transcript: text,
        });
    }

    // 5. Extract keyframes, estimate baked-in bottom subtitles, and render numbered storyboard.jpg
    let tile_w = 320_u32;
    let aspect = match (probe.width, probe.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => (h as f64 / w as f64).clamp(0.45, 2.0),
        _ => 16.0 / 9.0,
    };
    let tile_h = (((tile_w as f64 * aspect).round() as u32) / 2 * 2).clamp(120, 568);
    let cols = 4_u32.min(shots.len().max(1) as u32);
    let rows = (shots.len() as u32).div_ceil(cols).max(1);
    let pad = 8_u32;
    let label_h = 34_u32;
    let canvas_w = cols * tile_w + (cols + 1) * pad;
    let canvas_h = rows * (tile_h + label_h) + (rows + 1) * pad;

    let mut canvas: RgbaImage =
        ImageBuffer::from_pixel(canvas_w, canvas_h, Rgba([15, 20, 30, 255]));
    let mut text_renderer = TextRenderer::new();
    let mut baked_votes = 0_u32;
    let mut sampled_frames = 0_u32;

    for (idx, shot) in shots.iter().enumerate() {
        let col = (idx as u32) % cols;
        let row = (idx as u32) / cols;
        let x0 = pad + col * (tile_w + pad);
        let y0 = pad + row * (tile_h + label_h + pad);

        if let Ok(frame_rgba) = extract_scaled_rgba_frame(media_path, shot.mid_sec, tile_w, tile_h)
        {
            sampled_frames += 1;
            if detect_bottom_subtitle_band(&frame_rgba, tile_w, tile_h) {
                baked_votes += 1;
            }
            for fy in 0..tile_h {
                for fx in 0..tile_w {
                    let off = ((fy * tile_w + fx) * 4) as usize;
                    canvas.put_pixel(
                        x0 + fx,
                        y0 + fy,
                        Rgba([
                            frame_rgba[off],
                            frame_rgba[off + 1],
                            frame_rgba[off + 2],
                            255,
                        ]),
                    );
                }
            }
        }

        // Stamp crisp shot label bar using cosmic-text renderer
        let label = format!("#{} {:.1}-{:.1}s", shot.index, shot.start_sec, shot.end_sec);
        let label_item = VectorOverlayItem {
            id: format!("lbl_{}", shot.index),
            start_sec: 0.0,
            end_sec: 1.0,
            x: 0.5,
            y: 0.5,
            keyframes: vec![],
            kind: VectorOverlayKind::FancyCaption {
                text: label,
                preset: FancyCaptionPreset::GoldImpact,
                font_size: 20.0,
                position: SubtitlePosition::Center,
            },
        };
        if let Ok(ov) = text_renderer.rasterize_vector_overlay(&label_item, tile_w, label_h, 0.5) {
            let base_y = y0 + tile_h;
            for oy in 0..ov.height.min(label_h) {
                for ox in 0..ov.width.min(tile_w) {
                    let off = ((oy * ov.width + ox) * 4) as usize;
                    let a = ov.rgba[off + 3] as f32 / 255.0;
                    if a <= 0.01 {
                        continue;
                    }
                    let px = x0 + ((tile_w.saturating_sub(ov.width)) / 2) + ox;
                    let py = base_y + ((label_h.saturating_sub(ov.height)) / 2) + oy;
                    if px < canvas_w && py < canvas_h {
                        let dst = canvas.get_pixel(px, py);
                        let blend = |src: u8, d: u8| -> u8 {
                            ((src as f32 * a) + (d as f32 * (1.0 - a)))
                                .round()
                                .clamp(0.0, 255.0) as u8
                        };
                        canvas.put_pixel(
                            px,
                            py,
                            Rgba([
                                blend(ov.rgba[off], dst[0]),
                                blend(ov.rgba[off + 1], dst[1]),
                                blend(ov.rgba[off + 2], dst[2]),
                                255,
                            ]),
                        );
                    }
                }
            }
        }
    }

    let storyboard_path = out_dir.join("storyboard.jpg");
    let td = TempDir::new()?;
    let tmp_png = td.path().join("storyboard.png");
    canvas
        .save(&tmp_png)
        .map_err(|e| RenderError::Probe(format!("failed to save storyboard PNG: {e}")))?;

    let args = vec![
        "-i".to_string(),
        tmp_png.to_string_lossy().to_string(),
        "-q:v".to_string(),
        "3".to_string(),
        "-y".to_string(),
        storyboard_path.to_string_lossy().to_string(),
    ];
    run_command("ffmpeg", &args)?;

    let baked_conf = if sampled_frames > 0 {
        baked_votes as f32 / sampled_frames as f32
    } else {
        0.0
    };
    let likely_has_baked_subtitles = baked_votes >= 2 || baked_conf >= 0.15;
    if likely_has_baked_subtitles {
        director_notes.push(
            "Likely baked-in subtitles detected in bottom third of frame; place added hooks/titles at Top or Center to avoid colliding."
                .to_string(),
        );
    }
    if probe.has_audio
        && let Some(a) = &audit
        && a.clipping_warning
    {
        director_notes.push(format!(
            "Source audio peaks near clipping (max={:?} dB); lower main clip volume slightly (e.g., 0.8) before layering loud SFX.",
            a.max_volume_db
        ));
    }

    let dossier_path = out_dir.join("dossier.json");
    let dossier = VideoAnalysisDossier {
        media_path: media_path.to_string_lossy().to_string(),
        probe,
        storyboard_image: storyboard_path.to_string_lossy().to_string(),
        dossier_path: dossier_path.to_string_lossy().to_string(),
        shots,
        silent_spans,
        transcript,
        likely_has_baked_subtitles,
        baked_subtitle_confidence: (baked_conf * 100.0).round() / 100.0,
        director_notes,
    };

    let json = serde_json::to_string_pretty(&dossier)?;
    fs::write(&dossier_path, json)?;

    Ok(dossier)
}

pub(crate) fn extract_scaled_rgba_frame(
    source: &Path,
    time_sec: f64,
    w: u32,
    h: u32,
) -> Result<Vec<u8>, RenderError> {
    let args = vec![
        "-ss".to_string(),
        format!("{:.3}", time_sec.max(0.0)),
        "-i".to_string(),
        source.to_string_lossy().to_string(),
        "-frames:v".to_string(),
        "1".to_string(),
        "-vf".to_string(),
        format!("scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}"),
        "-f".to_string(),
        "rawvideo".to_string(),
        "-pix_fmt".to_string(),
        "rgba".to_string(),
        "-".to_string(),
    ];
    let out = run_command("ffmpeg", &args)?;
    let expected = (w as usize) * (h as usize) * 4;
    if out.stdout.len() < expected {
        return Err(RenderError::Probe(format!(
            "short frame decode for {} @ {time_sec:.2}s",
            source.display()
        )));
    }
    Ok(out.stdout[..expected].to_vec())
}

/// Extracts a scaled RGBA frame matching native orientation (`270×480` portrait, `480×270` landscape).
pub(crate) fn extract_native_aspect_rgba_frame(
    source: &Path,
    time_sec: f64,
    is_portrait: bool,
) -> Result<(Vec<u8>, u32, u32), RenderError> {
    let (w, h) = if is_portrait { (270, 480) } else { (480, 270) };
    let rgba = extract_scaled_rgba_frame(source, time_sec, w, h)?;
    Ok((rgba, w, h))
}

/// Heuristic: checks if the bottom third center band contains high horizontal luminance
/// edges plus very bright glyph pixels typical of burned-in short-drama subtitles.
pub(crate) fn detect_bottom_subtitle_band(rgba: &[u8], w: u32, h: u32) -> bool {
    let y_start = ((h as f32) * 0.62) as u32;
    let y_end = ((h as f32) * 0.94) as u32;
    let x_start = ((w as f32) * 0.12) as u32;
    let x_end = ((w as f32) * 0.88) as u32;
    let mut bright_px = 0_u32;
    let mut sharp_edges = 0_u32;
    let mut total_px = 0_u32;

    let luma = |x: u32, y: u32| -> f32 {
        let off = ((y * w + x) * 4) as usize;
        0.299 * rgba[off] as f32 + 0.587 * rgba[off + 1] as f32 + 0.114 * rgba[off + 2] as f32
    };

    for y in y_start..y_end.min(h) {
        for x in x_start..x_end.saturating_sub(1).min(w.saturating_sub(1)) {
            let l0 = luma(x, y);
            let l1 = luma(x + 1, y);
            total_px += 1;
            if l0 > 215.0 {
                bright_px += 1;
            }
            if (l0 - l1).abs() > 95.0 {
                sharp_edges += 1;
            }
        }
    }
    if total_px == 0 {
        return false;
    }
    let bright_ratio = bright_px as f32 / total_px as f32;
    let edge_ratio = sharp_edges as f32 / total_px as f32;
    bright_ratio >= 0.008 && edge_ratio >= 0.010
}

/// Scans 3 lower-third zones (`lower_left`, `lower_center`, `lower_right`) using sharp-edged
/// thin-stroke glyph run detection to flag burned-in subtitles or lower-third chyrons while
/// ignoring broad high-contrast scene objects (e.g. traffic cones or architectural banners).
pub(crate) fn detect_baked_text_zone(rgba: &[u8], w: u32, h: u32) -> (bool, f32, &'static str) {
    let zones: [(&'static str, f32, f32); 3] = [
        ("lower_left", 0.04, 0.46),
        ("lower_center", 0.14, 0.86),
        ("lower_right", 0.54, 0.96),
    ];
    let y_start = ((h as f32) * 0.60) as u32;
    let y_end = (((h as f32) * 0.94).ceil() as u32).min(h);
    let total_rows = y_end.saturating_sub(y_start);
    if total_rows == 0 {
        return (false, 0.0, "");
    }

    let px_rgb = |x: u32, y: u32| -> (i32, i32, i32, f32) {
        let off = ((y * w + x) * 4) as usize;
        let r = rgba[off] as i32;
        let g = rgba[off + 1] as i32;
        let b = rgba[off + 2] as i32;
        let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
        (r, g, b, luma)
    };
    let is_red_ink = |r: i32, g: i32, b: i32| r > 175 && r > g + 50 && r > b + 50;
    let is_ink = |r: i32, g: i32, b: i32, luma: f32| luma > 200.0 || is_red_ink(r, g, b);
    let min_strokes: u32 = if w <= 320 { 5 } else { 7 };
    let strong_strokes: u32 = if w <= 320 { 8 } else { 10 };
    let min_text_rows: u32 = if w <= 320 { 4 } else { 5 };

    let mut any_hit = false;
    let mut best_score = 0.0_f32;
    let mut best_strokes = 0_u32;
    let mut best_zone = "";
    for (name, xf0, xf1) in zones {
        let x0 = ((w as f32) * xf0) as u32;
        let x1 = (((w as f32) * xf1) as u32).min(w);
        if x1 <= x0 + 4 {
            continue;
        }
        let row_total = x1 - x0;
        let mut text_rows = 0_u32;
        let mut zone_strokes = 0_u32;
        let mut quiet_rows = 0_u32;
        for y in y_start..y_end {
            let mut dark_px = 0_u32;
            let mut strokes = 0_u32;
            let mut x = x0;
            while x < x1 {
                let (r, g, b, luma) = px_rgb(x, y);
                if luma < 120.0 {
                    dark_px += 1;
                }
                if is_ink(r, g, b, luma) {
                    let rx0 = x;
                    let mut peak_luma = luma;
                    let mut peak_rg = r - g;
                    let mut any_red = is_red_ink(r, g, b);
                    x += 1;
                    while x < x1 {
                        let (nr, ng, nb, nl) = px_rgb(x, y);
                        if nl < 120.0 {
                            dark_px += 1;
                        }
                        if !is_ink(nr, ng, nb, nl) {
                            break;
                        }
                        if nl > peak_luma {
                            peak_luma = nl;
                        }
                        if nr - ng > peak_rg {
                            peak_rg = nr - ng;
                        }
                        if is_red_ink(nr, ng, nb) {
                            any_red = true;
                        }
                        x += 1;
                    }
                    let rx1 = x;
                    let rw = rx1 - rx0;
                    if (1..=6).contains(&rw) && rx0 > x0 && rx1 < x1 {
                        let (lr, lg, _, ll) = px_rgb(rx0 - 1, y);
                        let (rr, rg, _, rl) = px_rgb(rx1, y);
                        let luma_drop = (peak_luma - ll >= 55.0) && (peak_luma - rl >= 55.0);
                        let red_drop =
                            any_red && (peak_rg - (lr - lg) >= 50) && (peak_rg - (rr - rg) >= 50);
                        if luma_drop || red_drop {
                            strokes += 1;
                        }
                    }
                } else {
                    x += 1;
                }
            }
            if strokes <= 2 {
                quiet_rows += 1;
            }
            if strokes >= min_strokes
                && (dark_px * 100 >= row_total * 15 || strokes >= strong_strokes)
            {
                text_rows += 1;
                zone_strokes += strokes;
            }
        }
        let hit = text_rows >= min_text_rows
            && text_rows <= ((total_rows * 65) / 100).max(6)
            && quiet_rows * 100 >= total_rows * 25;
        let score = (text_rows as f32 / 14.0).clamp(0.0, 1.0);
        if hit
            && (!any_hit
                || score > best_score + 1e-4
                || ((score - best_score).abs() <= 1e-4 && zone_strokes > best_strokes))
        {
            any_hit = true;
            best_score = score;
            best_strokes = zone_strokes;
            best_zone = name;
        } else if !any_hit
            && (score > best_score + 1e-4
                || ((score - best_score).abs() <= 1e-4 && zone_strokes > best_strokes))
        {
            best_score = score;
            best_strokes = zone_strokes;
            best_zone = name;
        }
    }
    (any_hit, best_score, best_zone)
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
