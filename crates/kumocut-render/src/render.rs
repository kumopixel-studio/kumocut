use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use kumocut_render_gpu::GpuRenderer;
use kumocut_text::{TextRenderer, save_overlay_png};
use kumocut_timeline::{
    AudioBedKind, BlendMode, CinemaLook, ClipMotion, EffectKind, FitMode, Keyframe,
    KeyframeProperty, OverlayLayer, SidechainSource, SubtitlePosition, SubtitleStyle,
    TimelineProject, TransitionKind, effective_transition_overlap_sec, generate_ass,
};

use crate::ffmpeg::{RenderError, ensure_ffmpeg, escape_ffmpeg_filter_path, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderBackend {
    #[default]
    Auto,
    Ffmpeg,
    Gpu,
}

#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub output_path: PathBuf,
    pub crf: u8,
    pub preset: String,
    pub font_name: Option<String>,
    pub backend: RenderBackend,
    /// Optional master loudness normalization target (e.g. `-14.0` LUFS for short video).
    pub target_lufs: Option<f64>,
    /// Attempt hardware H.264 encoder (NVENC/QSV/AMF/VideoToolbox) with transparent fallback to `libx264`.
    pub hw_accel: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            output_path: PathBuf::new(),
            crf: 20,
            preset: "veryfast".to_string(),
            font_name: None,
            backend: RenderBackend::Auto,
            target_lufs: None,
            hw_accel: false,
        }
    }
}

impl RenderOptions {
    pub fn new(output_path: impl Into<PathBuf>) -> Self {
        Self {
            output_path: output_path.into(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderResult {
    pub output_path: String,
    pub duration_sec: f64,
    pub video_clips_rendered: usize,
    pub sfx_clips_rendered: usize,
    pub bgm_clips_rendered: usize,
    pub subtitles_rendered: usize,
    #[serde(default)]
    pub overlays_rendered: usize,
    #[serde(default)]
    pub transitions_rendered: usize,
    #[serde(default)]
    pub vector_overlays_rendered: usize,
    #[serde(default)]
    pub backend_used: String,
    pub ffmpeg_args: Vec<String>,
}

/// Renders a single composite RGBA8 frame of `project` at `time_sec` using
/// `GpuRenderer` + `TextRenderer`, suitable for live preview windows (`kumocut-ui`)
/// and single-frame inspection.
pub fn render_frame_rgba(
    project: &TimelineProject,
    time_sec: f64,
    gpu: &mut GpuRenderer,
    text: &mut TextRenderer,
) -> Result<(Vec<u8>, u32, u32), RenderError> {
    ensure_ffmpeg()?;
    let w = project.canvas.width;
    let h = project.canvas.height;
    if w == 0 || h == 0 {
        return Err(RenderError::Timeline(format!(
            "invalid canvas dimensions {w}x{h}"
        )));
    }

    let mut work_proj = project.clone();
    let mut decoded_sources: HashMap<String, (Vec<u8>, u32, u32)> = HashMap::new();
    let spans = project.inspect().video_clips;

    // Identify active video clips (including both clips inside a transition overlap).
    let mut active_video_indices = Vec::new();
    for tr in &project.transitions {
        let idx = tr.after_clip_index;
        if idx + 1 < project.video_track.len() && idx + 1 < spans.len() {
            let left_dur = project.video_track[idx].duration_sec();
            let right_dur = project.video_track[idx + 1].duration_sec();
            let overlap = effective_transition_overlap_sec(left_dur, right_dur, tr.duration_sec);
            let overlap_start = spans[idx + 1].timeline_start_sec;
            let overlap_end = overlap_start + overlap;
            if overlap > 0.0 && time_sec >= overlap_start && time_sec <= overlap_end {
                active_video_indices.push(idx);
                active_video_indices.push(idx + 1);
            }
        }
    }
    if active_video_indices.is_empty() {
        for (i, span) in spans.iter().enumerate() {
            if time_sec >= span.timeline_start_sec && time_sec <= span.timeline_end_sec {
                active_video_indices.push(i);
                break;
            }
        }
    }

    for &i in &active_video_indices {
        let clip = &project.video_track[i];
        let local_t = (time_sec - spans[i].timeline_start_sec).max(0.0);
        let source_t = (clip.in_sec + local_t * clip.effective_speed())
            .clamp(clip.in_sec, (clip.out_sec - 0.001).max(0.0));
        let key = format!("__vclip_{i}");
        let (rgba, sw, sh) = decode_single_frame_rgba(Path::new(&clip.source), source_t)?;
        decoded_sources.insert(key.clone(), (rgba, sw, sh));
        work_proj.video_track[i].source = key;
    }

    for (j, ov) in project.overlay_track.iter().enumerate() {
        let dur = ov.duration_sec();
        if dur <= 0.0 || time_sec < ov.timeline_start_sec || time_sec > ov.timeline_start_sec + dur
        {
            continue;
        }
        let local_t = (time_sec - ov.timeline_start_sec).max(0.0);
        let source_t = (ov.in_sec + local_t).clamp(ov.in_sec, (ov.out_sec - 0.001).max(0.0));
        let key = format!("__ovclip_{j}");
        let (rgba, sw, sh) = decode_single_frame_rgba(Path::new(&ov.source), source_t)?;
        decoded_sources.insert(key.clone(), (rgba, sw, sh));
        work_proj.overlay_track[j].source = key;
    }

    let mut frame = gpu.render_project_frame_rgba(&work_proj, time_sec, &decoded_sources, &[])?;

    for item in &project.vector_overlays {
        if time_sec < item.start_sec || time_sec > item.end_sec {
            continue;
        }
        let ov = text.rasterize_vector_overlay(item, w, h, time_sec)?;
        gpu.composite_rgba(
            &mut frame, w, h, &ov.rgba, ov.width, ov.height, ov.x_px, ov.y_px, 1.0,
        )?;
    }

    Ok((frame, w, h))
}

fn decode_single_frame_rgba(
    source: &Path,
    timestamp_sec: f64,
) -> Result<(Vec<u8>, u32, u32), RenderError> {
    let info = probe_media(source)?;
    let sw = info.width.ok_or_else(|| {
        RenderError::Probe(format!(
            "source has no video dimensions: {}",
            source.display()
        ))
    })?;
    let sh = info.height.ok_or_else(|| {
        RenderError::Probe(format!(
            "source has no video dimensions: {}",
            source.display()
        ))
    })?;

    let args = if is_still_image_path(&source.to_string_lossy()) {
        vec![
            "-i".to_string(),
            source.to_string_lossy().to_string(),
            "-frames:v".to_string(),
            "1".to_string(),
            "-f".to_string(),
            "rawvideo".to_string(),
            "-pix_fmt".to_string(),
            "rgba".to_string(),
            "-".to_string(),
        ]
    } else {
        vec![
            "-ss".to_string(),
            format!("{:.4}", timestamp_sec.max(0.0)),
            "-i".to_string(),
            source.to_string_lossy().to_string(),
            "-frames:v".to_string(),
            "1".to_string(),
            "-f".to_string(),
            "rawvideo".to_string(),
            "-pix_fmt".to_string(),
            "rgba".to_string(),
            "-".to_string(),
        ]
    };
    let out = run_command("ffmpeg", &args)?;
    let expected = (sw as usize) * (sh as usize) * 4;
    if out.stdout.len() < expected {
        // Fallback: seek to 0 if timestamp was slightly past last keyframe/frame
        let fallback_args = vec![
            "-i".to_string(),
            source.to_string_lossy().to_string(),
            "-frames:v".to_string(),
            "1".to_string(),
            "-f".to_string(),
            "rawvideo".to_string(),
            "-pix_fmt".to_string(),
            "rgba".to_string(),
            "-".to_string(),
        ];
        let fb = run_command("ffmpeg", &fallback_args)?;
        if fb.stdout.len() < expected {
            return Err(RenderError::Probe(format!(
                "failed to decode RGBA frame from {} (expected {expected} bytes, got {})",
                source.display(),
                fb.stdout.len()
            )));
        }
        return Ok((fb.stdout[..expected].to_vec(), sw, sh));
    }
    Ok((out.stdout[..expected].to_vec(), sw, sh))
}

pub fn render_project(
    project: &TimelineProject,
    opts: &RenderOptions,
) -> Result<RenderResult, RenderError> {
    ensure_ffmpeg()?;
    if project.video_track.is_empty() {
        return Err(RenderError::Timeline(
            "cannot render project with an empty video_track".to_string(),
        ));
    }

    let total_dur = project.total_duration_sec();
    if total_dur <= 0.0 {
        return Err(RenderError::Timeline(
            "project total duration must be positive".to_string(),
        ));
    }

    match opts.backend {
        RenderBackend::Gpu => render_project_gpu(project, opts, total_dur),
        RenderBackend::Auto | RenderBackend::Ffmpeg => {
            render_project_ffmpeg(project, opts, total_dur)
        }
    }
}

// ---------------------------------------------------------------------------
// FFmpeg Render Backend
// ---------------------------------------------------------------------------

fn render_project_ffmpeg(
    project: &TimelineProject,
    opts: &RenderOptions,
    mut total_dur: f64,
) -> Result<RenderResult, RenderError> {
    let w = project.canvas.width;
    let h = project.canvas.height;
    let fps = project.canvas.fps;

    let mut args: Vec<String> = Vec::new();
    let mut filter_parts: Vec<String> = Vec::new();
    let mut next_input_idx = 0_usize;

    // 1. Add video clip inputs & probe audio presence (supports still PNG/JPG/WebP plates!)
    let mut clip_has_audio = Vec::with_capacity(project.video_track.len());
    let mut clip_media_durations = Vec::with_capacity(project.video_track.len());
    let mut clip_input_indices = Vec::with_capacity(project.video_track.len());
    for clip in &project.video_track {
        if !Path::new(&clip.source).exists() {
            return Err(RenderError::Probe(format!(
                "video file does not exist: {}",
                clip.source
            )));
        }
        clip_input_indices.push(next_input_idx);
        if is_still_image_path(&clip.source) {
            clip_has_audio.push(false);
            clip_media_durations.push(clip.out_sec + 1.0);
            args.push("-framerate".to_string());
            args.push(format!("{fps:.4}"));
            args.push("-loop".to_string());
            args.push("1".to_string());
            args.push("-t".to_string());
            args.push(format!("{:.4}", clip.out_sec + 1.0));
        } else {
            let info = probe_media(Path::new(&clip.source))?;
            clip_has_audio.push(info.has_audio);
            let real_dur = if info.duration_sec > 0.0 {
                info.duration_sec
            } else {
                clip.out_sec
            };
            clip_media_durations.push(real_dur);
        }
        args.push("-i".to_string());
        args.push(clip.source.clone());
        next_input_idx += 1;
    }

    let mut clip_windows = Vec::with_capacity(project.video_track.len());
    let mut any_clamped = false;
    for (i, clip) in project.video_track.iter().enumerate() {
        let win = effective_clip_window(
            clip,
            is_still_image_path(&clip.source),
            clip_media_durations[i],
        );
        if (win.0 - clip.in_sec).abs() > 1e-4 || (win.1 - clip.out_sec).abs() > 1e-4 {
            any_clamped = true;
        }
        clip_windows.push(win);
    }
    if any_clamped {
        total_dur = effective_video_total_dur(&clip_windows, &project.transitions);
    }

    // 2. Add overlay clip inputs & probe audio presence (supports still Nano Banana VFX PNGs!)
    let mut ov_has_audio = Vec::with_capacity(project.overlay_track.len());
    let mut ov_input_indices = Vec::with_capacity(project.overlay_track.len());
    for ov in &project.overlay_track {
        if !Path::new(&ov.source).exists() {
            return Err(RenderError::Probe(format!(
                "overlay file does not exist: {}",
                ov.source
            )));
        }
        ov_input_indices.push(next_input_idx);
        if is_still_image_path(&ov.source) {
            ov_has_audio.push(false);
            args.push("-framerate".to_string());
            args.push(format!("{fps:.4}"));
            args.push("-loop".to_string());
            args.push("1".to_string());
            args.push("-t".to_string());
            args.push(format!("{:.4}", ov.out_sec + 1.0));
        } else {
            let info = probe_media(Path::new(&ov.source))?;
            ov_has_audio.push(info.has_audio);
        }
        args.push("-i".to_string());
        args.push(ov.source.clone());
        next_input_idx += 1;
    }

    // 3. Add SFX inputs
    let mut sfx_input_indices = Vec::with_capacity(project.sfx_track.len());
    for sfx in &project.sfx_track {
        if !Path::new(&sfx.source).exists() {
            return Err(RenderError::Probe(format!(
                "SFX file does not exist: {}",
                sfx.source
            )));
        }
        sfx_input_indices.push(next_input_idx);
        args.push("-i".to_string());
        args.push(sfx.source.clone());
        next_input_idx += 1;
    }

    // 4. Add BGM inputs (skipping out-of-range / zero-length clips)
    let mut bgm_input_indices: Vec<Option<usize>> = Vec::with_capacity(project.bgm_track.len());
    for bgm in &project.bgm_track {
        if !Path::new(&bgm.source).exists() {
            return Err(RenderError::Probe(format!(
                "BGM file does not exist: {}",
                bgm.source
            )));
        }
        if bgm_active_span(bgm, total_dur).is_none() {
            bgm_input_indices.push(None);
            continue;
        }
        bgm_input_indices.push(Some(next_input_idx));
        if bgm.loop_audio {
            args.push("-stream_loop".to_string());
            args.push("-1".to_string());
        }
        args.push("-i".to_string());
        args.push(bgm.source.clone());
        next_input_idx += 1;
    }

    // 4b. Add audio bed inputs (Voiceover, Ambience, MusicStem)
    let mut bed_input_indices: Vec<Option<usize>> = Vec::with_capacity(project.audio_beds.len());
    for bed in &project.audio_beds {
        if !Path::new(&bed.source).exists() {
            return Err(RenderError::Probe(format!(
                "audio bed file does not exist: {}",
                bed.source
            )));
        }
        if audio_span_active(bed.start_sec, bed.end_sec, total_dur).is_none() {
            bed_input_indices.push(None);
            continue;
        }
        bed_input_indices.push(Some(next_input_idx));
        if bed.loop_audio {
            args.push("-stream_loop".to_string());
            args.push("-1".to_string());
        }
        args.push("-i".to_string());
        args.push(bed.source.clone());
        next_input_idx += 1;
    }

    // 5. Rasterize vector overlays to temp PNGs & add as looped inputs
    let temp_dir = TempDir::new()?;
    let mut vec_input_indices = Vec::with_capacity(project.vector_overlays.len());
    let mut vec_sizes = Vec::with_capacity(project.vector_overlays.len());
    if !project.vector_overlays.is_empty() {
        let mut text_renderer = TextRenderer::new();
        for (i, item) in project.vector_overlays.iter().enumerate() {
            let mid_t = item.start_sec + (item.end_sec - item.start_sec) * 0.5;
            // When Opacity keyframes are present, let FFmpeg's `geq` expression drive opacity
            // dynamically rather than baking `mid_t` opacity into the static PNG alpha channel.
            let mut raster_item = item.clone();
            if item
                .keyframes
                .iter()
                .any(|k| k.property == KeyframeProperty::Opacity)
            {
                raster_item
                    .keyframes
                    .retain(|k| k.property != KeyframeProperty::Opacity);
            }
            let ov = text_renderer.rasterize_vector_overlay(&raster_item, w, h, mid_t)?;
            let png_path = temp_dir.path().join(format!("vec_overlay_{i}.png"));
            save_overlay_png(&ov, &png_path)?;
            vec_input_indices.push(next_input_idx);
            vec_sizes.push(ov);
            args.push("-loop".to_string());
            args.push("1".to_string());
            args.push("-t".to_string());
            args.push(format!("{total_dur:.4}"));
            args.push("-i".to_string());
            args.push(png_path.to_string_lossy().to_string());
            next_input_idx += 1;
        }
    }

    // 5b. Subtle lower-third gradient scrim behind graded bottom subtitles for bright road/foam/sky legibility
    let needs_cinema_scrim = project.subtitle_track.iter().any(|s| {
        matches!(
            s.position,
            SubtitlePosition::Bottom | SubtitlePosition::BottomLeft | SubtitlePosition::BottomRight
        ) && (project.subtitle_scrim
            || s.style == SubtitleStyle::Cinema
            || (project.cinema.is_some()
                && matches!(s.style, SubtitleStyle::Default | SubtitleStyle::Punch)))
    });
    let scrim_input = if needs_cinema_scrim {
        let is_vert = h > w;
        let scrim_frac = if is_vert { 0.30 } else { 0.24 };
        let scrim_h = ((h as f64) * scrim_frac)
            .round()
            .max(if is_vert { 48.0 } else { 32.0 }) as u32;
        let mut scrim_img = image::RgbaImage::new(1, scrim_h);
        let denom = (scrim_h.saturating_sub(1)).max(1) as f64;
        for y in 0..scrim_h {
            let t = y as f64 / denom;
            let raw_a = if is_vert {
                115.0 * t.powf(1.20)
            } else {
                120.0 * t.powf(1.22)
            };
            let alpha = raw_a.round().clamp(0.0, 255.0) as u8;
            scrim_img.put_pixel(0, y, image::Rgba([0, 0, 0, alpha]));
        }
        let scrim_path = temp_dir.path().join("cinema_sub_scrim.png");
        image::DynamicImage::ImageRgba8(scrim_img)
            .save(&scrim_path)
            .map_err(|e| RenderError::Probe(format!("failed to save cinema scrim PNG: {e}")))?;
        let idx = next_input_idx;
        args.push("-i".to_string());
        args.push(scrim_path.to_string_lossy().to_string());
        next_input_idx += 1;
        Some((idx, scrim_h))
    } else {
        None
    };

    // 5c. Rounded translucent glass pill backdrop PNG behind AudioVisualizer (anti-aliased SDF)
    let viz_pill_input = if let Some(viz) = &project.audio_visualizer {
        let vw = (((viz.width_ratio.clamp(0.10, 1.0) * w as f32).round() as u32).max(32)) & !1;
        let vh = (((viz.height_ratio.clamp(0.03, 0.50) * h as f32).round() as u32).max(16)) & !1;
        let radius = (vh / 4).clamp(6, 14) as f64;
        let half_w = vw as f64 * 0.5;
        let half_h = vh as f64 * 0.5;
        let inner_w = (half_w - radius).max(0.0);
        let inner_h = (half_h - radius).max(0.0);
        let mut pill_img = image::RgbaImage::new(vw, vh);
        for py in 0..vh {
            let dy = (py as f64 + 0.5 - half_h).abs() - inner_h;
            for px in 0..vw {
                let dx = (px as f64 + 0.5 - half_w).abs() - inner_w;
                let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
                let inside = dx.max(dy).min(0.0);
                let sdf = outside + inside - radius;
                if sdf > 0.5 {
                    continue;
                }
                let cov = (0.5 - sdf).clamp(0.0, 1.0);
                let (mut rr, mut gg, mut bb, mut aa) = (10.0_f64, 13.0_f64, 20.0_f64, 64.0 * cov);
                if sdf >= -1.4 {
                    rr = 255.0;
                    gg = 255.0;
                    bb = 255.0;
                    aa = (86.0 * cov).max(aa * 0.80);
                } else if py == 1 && (px as f64) >= radius && (px as f64) + radius < vw as f64 {
                    rr = 255.0;
                    gg = 255.0;
                    bb = 255.0;
                    aa = 44.0;
                } else if py + 2 == vh && (px as f64) >= radius && (px as f64) + radius < vw as f64
                {
                    rr = 255.0;
                    gg = 255.0;
                    bb = 255.0;
                    aa = 42.0;
                }
                pill_img.put_pixel(
                    px,
                    py,
                    image::Rgba([
                        rr.round() as u8,
                        gg.round() as u8,
                        bb.round() as u8,
                        aa.round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
        let pill_path = temp_dir.path().join("audio_viz_pill.png");
        image::DynamicImage::ImageRgba8(pill_img)
            .save(&pill_path)
            .map_err(|e| RenderError::Probe(format!("failed to save viz pill PNG: {e}")))?;
        let idx = next_input_idx;
        args.push("-i".to_string());
        args.push(pill_path.to_string_lossy().to_string());
        Some(idx)
    } else {
        None
    };

    // 6. Per-clip video chains (including keyframes)
    let mut v_labels = Vec::with_capacity(project.video_track.len());
    let spans = project.inspect().video_clips;
    let mut track_id_audio_sources: HashMap<String, String> = HashMap::new();

    for (i, clip) in project.video_track.iter().enumerate() {
        let idx = clip_input_indices[i];
        let v_lbl = format!("v{i}");
        let (eff_in, eff_out, clip_dur) = clip_windows[i];
        let speed = clip.effective_speed();
        let setpts_expr = if clip.has_speed_ramp() {
            let ds = (eff_out - eff_in).max(0.01);
            let v0 = speed;
            let ve = clip.effective_speed_end();
            let r = ve / v0;
            let ln_r = r.ln();
            format!(
                "setpts='({ds:.6}/({v0:.6}*({ln_r:.6})))*(1-pow({r:.6}\\,-min(max(((PTS-STARTPTS)*TB)/{ds:.6}\\,0)\\,1)))/TB'"
            )
        } else if (speed - 1.0).abs() > 1e-4 {
            format!("setpts=(PTS-STARTPTS)/{speed:.6}")
        } else {
            "setpts=PTS-STARTPTS".to_string()
        };
        let scale_kf = build_keyframe_expr(&clip.keyframes, KeyframeProperty::Scale, "t");
        let rot_kf = build_keyframe_expr(&clip.keyframes, KeyframeProperty::RotationDeg, "t");
        let x_kf = build_keyframe_expr(&clip.keyframes, KeyframeProperty::X, "t");
        let y_kf = build_keyframe_expr(&clip.keyframes, KeyframeProperty::Y, "t");
        let op_kf = build_keyframe_expr(&clip.keyframes, KeyframeProperty::Opacity, "T");

        let has_spatial_or_opacity_kf = scale_kf.is_some()
            || rot_kf.is_some()
            || x_kf.is_some()
            || y_kf.is_some()
            || op_kf.is_some();

        let eq_seg = if clip.brightness.abs() > 1e-4
            || (clip.contrast - 1.0).abs() > 1e-4
            || (clip.saturation - 1.0).abs() > 1e-4
        {
            format!(
                ",eq=brightness={:.3}:contrast={:.3}:saturation={:.3}",
                clip.brightness.clamp(-0.5, 0.5),
                clip.contrast.clamp(0.5, 2.0),
                clip.saturation.clamp(0.0, 2.0)
            )
        } else {
            String::new()
        };
        let motion_seg = build_clip_motion_filter(clip.motion, w, h, fps, clip_dur);
        let fps_seg = if clip.optical_flow && speed < 0.85 && !clip.has_speed_ramp() {
            format!("minterpolate=fps={fps:.4}:mi_mode=mci:mc_mode=aobmc:me_mode=bidir:vsbmc=1")
        } else {
            format!("fps={fps:.4}")
        };

        let src_prefix = if clip.fit_mode == FitMode::BlurFill {
            let bg = format!("bf_bg{i}");
            let fg = format!("bf_fg{i}");
            let bg_o = format!("bf_bgo{i}");
            let fg_o = format!("bf_fgo{i}");
            let bf_out = format!("bf_out{i}");
            filter_parts.push(format!(
                "[{idx}:v]trim=start={eff_in:.4}:end={eff_out:.4},{setpts_expr},split=2[{bg}][{fg}]"
            ));
            filter_parts.push(format!(
                "[{bg}]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},gblur=sigma=24,eq=brightness=-0.16:saturation=0.82[{bg_o}]"
            ));
            filter_parts.push(format!(
                "[{fg}]scale={w}:{h}:force_original_aspect_ratio=decrease[{fg_o}]"
            ));
            filter_parts.push(format!(
                "[{bg_o}][{fg_o}]overlay=x='(W-w)/2':y='(H-h)/2',setsar=1,{fps_seg}[{bf_out}]"
            ));
            format!("[{bf_out}]")
        } else {
            let scale_chain = match clip.fit_mode {
                FitMode::Cover => {
                    let cx_kf = build_keyframe_expr(&clip.keyframes, KeyframeProperty::CropX, "t");
                    let cy_kf = build_keyframe_expr(&clip.keyframes, KeyframeProperty::CropY, "t");
                    let cx = clip.crop_x.clamp(-1.0, 1.0);
                    let cy = clip.crop_y.clamp(-1.0, 1.0);
                    if cx_kf.is_some() || cy_kf.is_some() {
                        let x_expr = cx_kf
                            .map(|e| format!("(iw-{w})*0.5*(1+clip({e}\\,-1\\,1))"))
                            .unwrap_or_else(|| format!("(iw-{w})*0.5*(1+{cx:.4})"));
                        let y_expr = cy_kf
                            .map(|e| format!("(ih-{h})*0.5*(1+clip({e}\\,-1\\,1))"))
                            .unwrap_or_else(|| format!("(ih-{h})*0.5*(1+{cy:.4})"));
                        format!(
                            "scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}:x='{x_expr}':y='{y_expr}'"
                        )
                    } else if cx.abs() > 1e-4 || cy.abs() > 1e-4 {
                        format!(
                            "scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}:x='(iw-{w})*0.5*(1+{cx:.4})':y='(ih-{h})*0.5*(1+{cy:.4})'"
                        )
                    } else {
                        format!("scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}")
                    }
                }
                FitMode::Contain | FitMode::BlurFill => format!(
                    "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black"
                ),
            };
            format!(
                "[{idx}:v]trim=start={eff_in:.4}:end={eff_out:.4},{setpts_expr},{scale_chain},setsar=1,{fps_seg}"
            )
        };

        let src_is_bracketed = clip.fit_mode == FitMode::BlurFill;
        if !has_spatial_or_opacity_kf {
            let raw_tail = format!("{motion_seg}{eq_seg},format=yuv420p");
            let tail = if src_is_bracketed {
                raw_tail.trim_start_matches(',')
            } else {
                raw_tail.as_str()
            };
            filter_parts.push(format!("{src_prefix}{tail}[{v_lbl}]"));
        } else {
            let fg_lbl = format!("vfg{i}");
            let bg_lbl = format!("vbg{i}");
            let raw_tail = format!("{motion_seg}{eq_seg}");
            let tail = if src_is_bracketed {
                raw_tail.trim_start_matches(',')
            } else {
                raw_tail.as_str()
            };
            let mut fg_chain = if src_is_bracketed && tail.is_empty() {
                format!("{src_prefix}null")
            } else {
                format!("{src_prefix}{tail}")
            };
            if let Some(r_expr) = rot_kf {
                fg_chain.push_str(&format!(
                    ",format=yuva420p,rotate=a='({r_expr})*PI/180':ow='ceil(hypot(iw\\,ih)/2)*2':oh='ceil(hypot(iw\\,ih)/2)*2':fillcolor=none"
                ));
            }
            if let Some(o_expr) = op_kf {
                fg_chain.push_str(&format!(
                    ",format=yuva420p,geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a='alpha(X,Y)*clip({o_expr}\\,0\\,1)'"
                ));
            }
            if let Some(s_expr) = scale_kf {
                fg_chain.push_str(&format!(
                    ",scale=w='max(2\\,trunc(iw*({s_expr})/2)*2)':h='max(2\\,trunc(ih*({s_expr})/2)*2)':eval=frame"
                ));
            }
            fg_chain.push_str(&format!("[{fg_lbl}]"));
            filter_parts.push(fg_chain);

            filter_parts.push(format!(
                "color=c=black:s={w}x{h}:r={fps:.4}:d={clip_dur:.4},format=yuv420p[{bg_lbl}]"
            ));
            let ox = x_kf
                .map(|e| format!("({w}-w)/2+({e})*{w}"))
                .unwrap_or_else(|| format!("({w}-w)/2"));
            let oy = y_kf
                .map(|e| format!("({h}-h)/2+({e})*{h}"))
                .unwrap_or_else(|| format!("({h}-h)/2"));
            filter_parts.push(format!(
                "[{bg_lbl}][{fg_lbl}]overlay=x='{ox}':y='{oy}':eval=frame:shortest=1,format=yuv420p[{v_lbl}]"
            ));
        }
        v_labels.push(v_lbl);
    }

    // 7. Chain video_track + transitions (`xfade`)
    let n = project.video_track.len();
    let mut v_cur = v_labels[0].clone();
    let mut cur_dur = clip_windows[0].2;
    let mut transitions_rendered = 0_usize;

    for i in 0..n.saturating_sub(1) {
        let next_v = &v_labels[i + 1];
        let left_dur = clip_windows[i].2;
        let right_dur = clip_windows[i + 1].2;

        let tr_opt = project.transitions.iter().find(|t| t.after_clip_index == i);
        let overlap = tr_opt
            .map(|t| effective_transition_overlap_sec(left_dur, right_dur, t.duration_sec))
            .unwrap_or(0.0);

        let out_v = format!("vx{i}");

        if let Some(tr) = tr_opt
            && overlap > 0.001
        {
            let xfade_name = map_transition_to_xfade(tr.kind);
            let offset = (cur_dur - overlap).max(0.0);
            let cur_tb = format!("{out_v}_tb0");
            let next_tb = format!("{out_v}_tb1");
            filter_parts.push(format!("[{v_cur}]settb=AVTB[{cur_tb}]"));
            filter_parts.push(format!("[{next_v}]settb=AVTB[{next_tb}]"));
            filter_parts.push(format!(
                "[{cur_tb}][{next_tb}]xfade=transition={xfade_name}:duration={overlap:.4}:offset={offset:.4}[{out_v}]"
            ));
            cur_dur = offset + right_dur;
            transitions_rendered += 1;
        } else {
            filter_parts.push(format!("[{v_cur}][{next_v}]concat=n=2:v=1:a=0[{out_v}]"));
            cur_dur += right_dur;
        }

        v_cur = out_v;
    }

    // Rename final main video stream cleanly and build main audio graph (supports J-Cut / L-Cut)
    let v_base_lbl = "vbase".to_string();
    filter_parts.push(format!("[{v_cur}]format=yuv420p[{v_base_lbl}]"));
    v_cur = v_base_lbl;

    build_main_audio_graph(
        project,
        total_dur,
        &spans,
        &clip_input_indices,
        &clip_has_audio,
        &clip_media_durations,
        &mut track_id_audio_sources,
        &mut filter_parts,
    );

    // 8. Multi-track `overlay_track` Pass 1: UnderCinema (PiP, cutouts, base overlays)
    let mut overlay_audio_labels: Vec<String> = Vec::new();
    apply_overlay_layer_pass(
        project,
        OverlayLayer::UnderCinema,
        &ov_input_indices,
        &ov_has_audio,
        w,
        h,
        fps,
        total_dur,
        &mut v_cur,
        &mut overlay_audio_labels,
        &mut track_id_audio_sources,
        &mut filter_parts,
    );

    // 9. Video effects chain (closing FadeOut deferred until after overlays & subtitles)
    let mut deferred_closing_fadeouts: Vec<(f64, f64)> = Vec::new();
    for (i, fx) in project.effects.iter().enumerate() {
        let next_lbl = format!("vfx{i}");
        let start = fx.start_sec.max(0.0);
        let dur = fx.kind.duration_sec().max(0.01);
        let end = start + dur;

        if matches!(fx.kind, EffectKind::FadeOut { .. }) && start >= total_dur * 0.70 {
            deferred_closing_fadeouts.push((start, dur));
            continue;
        }

        match fx.kind {
            EffectKind::Shake { intensity, .. } => {
                let amp = intensity.max(1.0);
                filter_parts.push(format!(
                    "[{v_cur}]crop=w=iw*0.94:h=ih*0.94:x='(iw-ow)/2+if(between(t\\,{start:.4}\\,{end:.4})\\,sin(t*90)*{amp:.2}\\,0)':y='(ih-oh)/2+if(between(t\\,{start:.4}\\,{end:.4})\\,cos(t*110)*{amp:.2}\\,0)',scale={w}:{h}[{next_lbl}]"
                ));
            }
            EffectKind::FlashWhite { opacity, .. } => {
                let aa = opacity.clamp(0.05, 1.0);
                let flash_lbl = format!("flashw{i}");
                filter_parts.push(format!(
                    "color=c=white:s={w}x{h}:r={fps:.4}:d={dur:.4},format=rgba,fade=t=out:st=0:d={dur:.4}:alpha=1,colorchannelmixer=aa={aa:.3},setpts=PTS+{start:.4}/TB[{flash_lbl}]"
                ));
                filter_parts.push(format!(
                    "[{v_cur}][{flash_lbl}]overlay=eof_action=pass:shortest=0:enable='between(t\\,{start:.4}\\,{end:.4})'[{next_lbl}]"
                ));
            }
            EffectKind::FlashRed { opacity, .. } => {
                let aa = opacity.clamp(0.05, 1.0);
                let flash_lbl = format!("flashr{i}");
                filter_parts.push(format!(
                    "color=c=red:s={w}x{h}:r={fps:.4}:d={dur:.4},format=rgba,fade=t=out:st=0:d={dur:.4}:alpha=1,colorchannelmixer=aa={aa:.3},setpts=PTS+{start:.4}/TB[{flash_lbl}]"
                ));
                filter_parts.push(format!(
                    "[{v_cur}][{flash_lbl}]overlay=eof_action=pass:shortest=0:enable='between(t\\,{start:.4}\\,{end:.4})'[{next_lbl}]"
                ));
            }
            EffectKind::FlashExposure { intensity, .. } => {
                let aa = intensity.clamp(0.05, 1.0);
                let flash_lbl = format!("flashe{i}");
                filter_parts.push(format!(
                    "color=c=0xFFE8BE:s={w}x{h}:r={fps:.4}:d={dur:.4},format=rgba,fade=t=out:st=0:d={dur:.4}:alpha=1,colorchannelmixer=aa={aa:.3},setpts=PTS+{start:.4}/TB[{flash_lbl}]"
                ));
                filter_parts.push(format!(
                    "[{v_cur}][{flash_lbl}]overlay=eof_action=pass:shortest=0:enable='between(t\\,{start:.4}\\,{end:.4})'[{next_lbl}]"
                ));
            }
            EffectKind::LightSweep {
                intensity,
                angle_deg,
                ..
            } => {
                let amt = intensity.clamp(0.05, 1.0);
                let slope = (angle_deg.clamp(-75.0, 75.0) * std::f32::consts::PI / 180.0).tan();
                let sw = ((w / 4).max(32)) & !1;
                let sh = ((h / 4).max(18)) & !1;
                let bg_dur = total_dur + 0.5;
                let sweep_raw = format!("ls_raw{i}");
                let sweep_base = format!("ls_base{i}");
                let sweep_expr =
                    format!("((X/W)+((Y/H)-0.5)*{slope:.3})-(((T-{start:.4})/{dur:.4})*1.7-0.35)");
                filter_parts.push(format!(
                    "color=c=black:s={sw}x{sh}:r={fps:.4}:d={bg_dur:.4},format=rgb24,geq=r='clip(255*exp(-pow({sweep_expr}\\,2)/0.024)\\,0\\,255)':g='clip(236*exp(-pow({sweep_expr}\\,2)/0.024)\\,0\\,255)':b='clip(198*exp(-pow({sweep_expr}\\,2)/0.024)\\,0\\,255)':enable='between(t\\,{start:.4}\\,{end:.4})',scale={w}:{h}:flags=bilinear,format=gbrp[{sweep_raw}]"
                ));
                filter_parts.push(format!("[{v_cur}]format=gbrp[{sweep_base}]"));
                filter_parts.push(format!(
                    "[{sweep_base}][{sweep_raw}]blend=all_mode=screen:all_opacity={amt:.3}:shortest=1:enable='between(t\\,{start:.4}\\,{end:.4})',format=yuv420p[{next_lbl}]"
                ));
            }
            EffectKind::FilmHalation { intensity, .. } => {
                let amt = intensity.clamp(0.05, 1.0);
                let ha = format!("fh_a{i}");
                let hb = format!("fh_b{i}");
                let hblur = format!("fh_blur{i}");
                filter_parts.push(format!("[{v_cur}]split=2[{ha}][{hb}]"));
                filter_parts.push(format!(
                    "[{hb}]eq=brightness=-0.38:contrast=2.2,format=gbrp,colorchannelmixer=rr=1.0:gg=0.38:bb=0.08,gblur=sigma=12:enable='between(t\\,{start:.4}\\,{end:.4})'[{hblur}]"
                ));
                filter_parts.push(format!("[{ha}]format=gbrp[{ha}_rgb]"));
                filter_parts.push(format!(
                    "[{ha}_rgb][{hblur}]blend=all_mode=screen:all_opacity={amt:.3}:enable='between(t\\,{start:.4}\\,{end:.4})',format=yuv420p[{next_lbl}]"
                ));
            }
            EffectKind::GlowBloom { intensity, .. } => {
                let amt = intensity.clamp(0.05, 1.0);
                let ga = format!("gb_a{i}");
                let gb = format!("gb_b{i}");
                let gblur = format!("gb_blur{i}");
                filter_parts.push(format!("[{v_cur}]split=2[{ga}][{gb}]"));
                filter_parts.push(format!(
                    "[{gb}]eq=brightness=-0.16:contrast=1.35,gblur=sigma=18:enable='between(t\\,{start:.4}\\,{end:.4})',format=gbrp[{gblur}]"
                ));
                filter_parts.push(format!("[{ga}]format=gbrp[{ga}_rgb]"));
                filter_parts.push(format!(
                    "[{ga}_rgb][{gblur}]blend=all_mode=screen:all_opacity={amt:.3}:enable='between(t\\,{start:.4}\\,{end:.4})',format=yuv420p[{next_lbl}]"
                ));
            }
            EffectKind::WhipBlur { strength, .. } => {
                let sx = (strength.round() as i32).clamp(2, 64);
                filter_parts.push(format!(
                    "[{v_cur}]avgblur=sizeX={sx}:sizeY=1:enable='between(t\\,{start:.4}\\,{end:.4})'[{next_lbl}]"
                ));
            }
            EffectKind::FadeIn { .. } => {
                filter_parts.push(format!(
                    "[{v_cur}]fade=t=in:st={start:.4}:d={dur:.4}[{next_lbl}]"
                ));
            }
            EffectKind::FadeOut { .. } => {
                filter_parts.push(format!(
                    "[{v_cur}]fade=t=out:st={start:.4}:d={dur:.4}[{next_lbl}]"
                ));
            }
            EffectKind::ZoomPunch { scale, .. } => {
                let ds = (scale - 1.0).max(0.05);
                filter_parts.push(format!(
                    "[{v_cur}]scale=w='max(2\\,trunc(iw*(1+if(between(t\\,{start:.4}\\,{end:.4})\\,{ds:.4}*sin(PI*(t-{start:.4})/{dur:.4})\\,0))/2)*2)':h='max(2\\,trunc(ih*(1+if(between(t\\,{start:.4}\\,{end:.4})\\,{ds:.4}*sin(PI*(t-{start:.4})/{dur:.4})\\,0))/2)*2)':eval=frame,crop=w={w}:h={h}:x='(iw-{w})/2':y='(ih-{h})/2'[{next_lbl}]"
                ));
            }
            EffectKind::Vignette { intensity, .. } => {
                let angle = (intensity.clamp(0.05, 1.0) * std::f32::consts::FRAC_PI_2).max(0.2);
                filter_parts.push(format!(
                    "[{v_cur}]vignette=angle={angle:.4}:enable='between(t\\,{start:.4}\\,{end:.4})'[{next_lbl}]"
                ));
            }
            EffectKind::ChromaticAberration { intensity, .. } => {
                let shift = (intensity.round() as i32).clamp(1, 64);
                filter_parts.push(format!(
                    "[{v_cur}]format=rgba,rgbashift=rh={shift}:bh=-{shift}:enable='between(t\\,{start:.4}\\,{end:.4})',format=yuv420p[{next_lbl}]"
                ));
            }
            EffectKind::Grayscale { .. } => {
                filter_parts.push(format!(
                    "[{v_cur}]hue=s=0:enable='between(t\\,{start:.4}\\,{end:.4})'[{next_lbl}]"
                ));
            }
            EffectKind::Blur { radius, .. } => {
                let sigma = radius.clamp(0.5, 40.0);
                filter_parts.push(format!(
                    "[{v_cur}]gblur=sigma={sigma:.2}:enable='between(t\\,{start:.4}\\,{end:.4})'[{next_lbl}]"
                ));
            }
            EffectKind::RgbGlitch { intensity, .. } => {
                let sx = (intensity.round() as i32).clamp(2, 48);
                let sy = ((sx / 3).max(1)).clamp(1, 16);
                filter_parts.push(format!(
                    "[{v_cur}]format=rgba,rgbashift=rh={sx}:rv=-{sy}:bh=-{sx}:bv={sy}:enable='between(t\\,{start:.4}\\,{end:.4})',format=yuv420p[{next_lbl}]"
                ));
            }
            EffectKind::CameraImpact { intensity, .. } => {
                let amt = intensity.clamp(0.02, 0.25);
                let sx = ((amt * w as f32 * 0.14).round()).clamp(3.0, 28.0);
                let sy = ((amt * h as f32 * 0.14).round()).clamp(3.0, 22.0);
                filter_parts.push(format!(
                    "[{v_cur}]scale=w='max(2\\,trunc(iw*(1+if(between(t\\,{start:.4}\\,{end:.4})\\,{amt:.4}*exp(-5.0*(t-{start:.4})/{dur:.4})\\,0))/2)*2)':h='max(2\\,trunc(ih*(1+if(between(t\\,{start:.4}\\,{end:.4})\\,{amt:.4}*exp(-5.0*(t-{start:.4})/{dur:.4})\\,0))/2)*2)':eval=frame,crop=w={w}:h={h}:x='clip((iw-{w})/2+if(between(t\\,{start:.4}\\,{end:.4})\\,sin((t-{start:.4})*58)*{sx:.1}*exp(-5.0*(t-{start:.4})/{dur:.4})\\,0)\\,0\\,iw-{w})':y='clip((ih-{h})/2+if(between(t\\,{start:.4}\\,{end:.4})\\,cos((t-{start:.4})*49)*{sy:.1}*exp(-5.0*(t-{start:.4})/{dur:.4})\\,0)\\,0\\,ih-{h})'[{next_lbl}]"
                ));
            }
            EffectKind::ColorPulse { intensity, .. } => {
                let b_amp = (intensity.clamp(0.05, 1.0) * 0.16).clamp(0.01, 0.18);
                let s_amp = (intensity.clamp(0.05, 1.0) * 0.45).clamp(0.04, 0.55);
                filter_parts.push(format!(
                    "[{v_cur}]eq=brightness='if(between(t\\,{start:.4}\\,{end:.4})\\,{b_amp:.4}*sin(PI*(t-{start:.4})/{dur:.4})\\,0)':saturation='1+if(between(t\\,{start:.4}\\,{end:.4})\\,{s_amp:.4}*sin(PI*(t-{start:.4})/{dur:.4})\\,0)':eval=frame[{next_lbl}]"
                ));
            }
        }
        v_cur = next_lbl;
    }

    // 10. Optional 3D LUT
    if let Some(lut) = &project.lut {
        let lut_path = Path::new(&lut.path);
        if !lut_path.exists() {
            return Err(RenderError::Probe(format!(
                "LUT file does not exist: {}",
                lut.path
            )));
        }
        let escaped_lut = escape_ffmpeg_filter_path(lut_path);
        let next_lbl = "vlut".to_string();
        filter_parts.push(format!("[{v_cur}]lut3d=file='{escaped_lut}'[{next_lbl}]"));
        v_cur = next_lbl;
    }

    // 10b. Optional Cinema grade, vignette, grain (letterbox deferred until after OverCinema overlays!)
    let mut letterbox_filter: Option<String> = None;
    if let Some(cinema) = &project.cinema {
        let mut c_filters: Vec<String> = Vec::new();
        match cinema.look {
            CinemaLook::None => {}
            CinemaLook::CinematicWarm => c_filters.push(
                "colorbalance=rs=0.05:gs=0.01:bs=-0.04:rm=0.04:gm=0.01:bm=-0.03:rh=0.05:gh=0.02:bh=-0.04,eq=contrast=1.06:saturation=1.06".to_string(),
            ),
            CinemaLook::TealOrange => c_filters.push(
                "colorbalance=rs=-0.06:gs=0.01:bs=0.07:rm=0.03:gm=0.0:bm=-0.02:rh=0.08:gh=0.02:bh=-0.05,eq=contrast=1.08:saturation=1.08".to_string(),
            ),
            CinemaLook::Filmic => c_filters.push(
                "colorbalance=rs=-0.02:gs=0.0:bs=0.03:rm=0.02:gm=0.01:bm=-0.01:rh=0.04:gh=0.02:bh=-0.03,eq=contrast=1.07:saturation=0.95:gamma=0.98".to_string(),
            ),
            CinemaLook::Nostalgic => c_filters.push(
                "colorbalance=rs=0.06:gs=0.03:bs=-0.05:rm=0.05:gm=0.02:bm=-0.04,eq=contrast=1.03:saturation=0.86".to_string(),
            ),
            CinemaLook::CoolNight => c_filters.push(
                "colorbalance=rs=-0.05:gs=0.0:bs=0.08:rm=-0.03:gm=0.01:bm=0.05,eq=contrast=1.08:saturation=0.96".to_string(),
            ),
        }
        if cinema.vignette_strength > 0.005 {
            let s = cinema.vignette_strength.clamp(0.0, 1.0);
            let denom = 5.5 - 2.6 * s;
            c_filters.push(format!("vignette=angle=PI/{denom:.2}"));
        }
        if cinema.film_grain > 0.005 {
            let g = (cinema.film_grain.clamp(0.0, 1.0) * 14.0).round().max(1.0) as u32;
            c_filters.push(format!("noise=alls={g}:allf=t"));
        }
        if let Some(ratio) = cinema.letterbox_ratio {
            let canvas_ratio = w as f64 / h as f64;
            if ratio.is_finite() && ratio > canvas_ratio + 0.02 {
                let active_h = ((w as f64 / ratio).round() as u32).clamp(2, h);
                let bar_h = ((h.saturating_sub(active_h)) / 2) & !1;
                if bar_h >= 2 {
                    let bottom_y = h.saturating_sub(bar_h);
                    letterbox_filter = Some(format!(
                        "drawbox=x=0:y=0:w={w}:h={bar_h}:color=black:t=fill,drawbox=x=0:y={bottom_y}:w={w}:h={bar_h}:color=black:t=fill"
                    ));
                }
            }
        }
        if !c_filters.is_empty() {
            let next_lbl = "vcinema".to_string();
            filter_parts.push(format!("[{v_cur}]{}[{next_lbl}]", c_filters.join(",")));
            v_cur = next_lbl;
        }
    }

    // 10c. Multi-track `overlay_track` Pass 2: OverCinema (optical light leaks, flares, bokeh INSIDE matte bars)
    apply_overlay_layer_pass(
        project,
        OverlayLayer::OverCinema,
        &ov_input_indices,
        &ov_has_audio,
        w,
        h,
        fps,
        total_dur,
        &mut v_cur,
        &mut overlay_audio_labels,
        &mut track_id_audio_sources,
        &mut filter_parts,
    );

    if let Some(lb) = letterbox_filter {
        let next_lbl = "vletterbox".to_string();
        filter_parts.push(format!("[{v_cur}]{lb}[{next_lbl}]"));
        v_cur = next_lbl;
    }

    // 11. Vector overlays (rasterized via `kumocut-text` PNGs)
    for (i, item) in project.vector_overlays.iter().enumerate() {
        let idx = vec_input_indices[i];
        let ov = &vec_sizes[i];
        let start = item.start_sec.max(0.0);
        let end = item.end_sec.max(start + 0.01);
        let next_lbl = format!("vvec{i}");

        let local_t_var = format!("(t-{start:.4})");
        let x_expr = build_keyframe_expr(&item.keyframes, KeyframeProperty::X, &local_t_var)
            .map(|e| format!("({e})*{w}-{}", ov.width as f64 * 0.5))
            .unwrap_or_else(|| format!("{}", ov.x_px));
        let y_expr = build_keyframe_expr(&item.keyframes, KeyframeProperty::Y, &local_t_var)
            .map(|e| format!("({e})*{h}-{}", ov.height as f64 * 0.5))
            .unwrap_or_else(|| format!("{}", ov.y_px));

        let op_t_var = format!("(T-{start:.4})");
        let vec_dur = (end - start).max(0.05);
        let ov_src_lbl = if let Some(op_expr) =
            build_keyframe_expr(&item.keyframes, KeyframeProperty::Opacity, &op_t_var)
        {
            let lbl = format!("vec_op{i}");
            filter_parts.push(format!(
                "[{idx}:v]format=yuva420p,geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a='alpha(X,Y)*clip({op_expr}\\,0\\,1)'[{lbl}]"
            ));
            lbl
        } else {
            let fade_d = 0.22_f64.min(vec_dur * 0.30);
            let fo_st = (vec_dur - fade_d).max(0.0);
            let is_ch_bar = matches!(
                item.kind,
                kumocut_timeline::VectorOverlayKind::ChapterBar { .. }
            );
            let contiguous_prev = is_ch_bar
                && project
                    .vector_overlays
                    .iter()
                    .enumerate()
                    .any(|(j, other)| {
                        j != i
                            && matches!(
                                other.kind,
                                kumocut_timeline::VectorOverlayKind::ChapterBar { .. }
                            )
                            && (other.end_sec - start).abs() <= 0.06
                    });
            let contiguous_next = is_ch_bar
                && project
                    .vector_overlays
                    .iter()
                    .enumerate()
                    .any(|(j, other)| {
                        j != i
                            && matches!(
                                other.kind,
                                kumocut_timeline::VectorOverlayKind::ChapterBar { .. }
                            )
                            && (other.start_sec - end).abs() <= 0.06
                    });
            let mut vfade_chain =
                format!("[{idx}:v]trim=duration={vec_dur:.4},setpts=PTS-STARTPTS,format=rgba");
            if !contiguous_prev {
                vfade_chain.push_str(&format!(",fade=t=in:st=0:d={fade_d:.4}:alpha=1"));
            }
            if !contiguous_next {
                vfade_chain.push_str(&format!(",fade=t=out:st={fo_st:.4}:d={fade_d:.4}:alpha=1"));
            }
            let lbl = format!("vec_fade{i}");
            vfade_chain.push_str(&format!(",setpts=PTS-STARTPTS+{start:.4}/TB[{lbl}]"));
            filter_parts.push(vfade_chain);
            lbl
        };

        filter_parts.push(format!(
            "[{v_cur}][{ov_src_lbl}]overlay=x='{x_expr}':y='{y_expr}':eval=frame:eof_action=pass:shortest=0:enable='between(t\\,{start:.4}\\,{end:.4})'[{next_lbl}]"
        ));
        v_cur = next_lbl;
    }

    // 12. Optional cinema lower-third scrim + ASS subtitles
    if let Some((s_idx, scrim_h)) = scrim_input {
        let scrim_y = h.saturating_sub(scrim_h);
        filter_parts.push(format!(
            "[{s_idx}:v]scale={w}:{scrim_h},format=rgba[vscrim]"
        ));
        filter_parts.push(format!(
            "[{v_cur}][vscrim]overlay=0:{scrim_y}:eof_action=repeat:shortest=0[vscrimmed]"
        ));
        v_cur = "vscrimmed".to_string();
    }
    if !project.subtitle_track.is_empty() {
        let ass_path = temp_dir.path().join("subtitles.ass");
        let ass_text = generate_ass(project, opts.font_name.as_deref());
        fs::write(&ass_path, ass_text)?;
        let escaped_ass = escape_ffmpeg_filter_path(&ass_path);
        let next_lbl = "vsub".to_string();
        filter_parts.push(format!("[{v_cur}]ass='{escaped_ass}'[{next_lbl}]"));
        v_cur = next_lbl;
    }

    // 12b. Multi-track `overlay_track` Pass 3: OverSubtitles (subtle lens glints/bokeh kissing titles)
    apply_overlay_layer_pass(
        project,
        OverlayLayer::OverSubtitles,
        &ov_input_indices,
        &ov_has_audio,
        w,
        h,
        fps,
        total_dur,
        &mut v_cur,
        &mut overlay_audio_labels,
        &mut track_id_audio_sources,
        &mut filter_parts,
    );

    // 13. Build SFX, BGM, and True Sidechain Ducking audio chains
    let mut sfx_audio_labels = Vec::with_capacity(project.sfx_track.len());
    for (i, sfx) in project.sfx_track.iter().enumerate() {
        let idx = sfx_input_indices[i];
        let (eff_start_sec, eff_trim_start_sec) = sfx.effective_placement();
        let delay_ms = (eff_start_sec * 1000.0).round() as u64;
        let lbl = format!("sfx{i}");
        let trim_expr = match sfx.duration_sec {
            Some(dur) => format!("atrim=start={eff_trim_start_sec:.4}:duration={dur:.4}"),
            None => format!("atrim=start={eff_trim_start_sec:.4}"),
        };
        filter_parts.push(format!(
            "[{idx}:a]{trim_expr},asetpts=PTS-STARTPTS,volume={:.2}dB,aformat=sample_rates=48000:channel_layouts=stereo,{}[{lbl}]",
            sfx.volume_db,
            delay_pad_trim_suffix(delay_ms, total_dur)
        ));
        sfx_audio_labels.push(lbl.clone());
        track_id_audio_sources.insert(sfx.id.clone(), lbl);
    }

    append_audio_mix_and_ducking(
        project,
        total_dur,
        opts.target_lufs.or(project.target_lufs),
        &bgm_input_indices,
        &bed_input_indices,
        &sfx_audio_labels,
        &overlay_audio_labels,
        &mut track_id_audio_sources,
        &mut filter_parts,
    );

    // 14. Optional native FFmpeg AudioVisualizer (waveform / spectrum bars) driven by final mixed audio
    let a_map_lbl = if let Some(viz) = &project.audio_visualizer {
        filter_parts.push("[aout]asplit=2[aout_fin][aviz_in]".to_string());
        let vw = (((viz.width_ratio.clamp(0.10, 1.0) * w as f32).round() as u32).max(32)) & !1;
        let vh = (((viz.height_ratio.clamp(0.03, 0.50) * h as f32).round() as u32).max(16)) & !1;
        let vx =
            ((viz.x_ratio.clamp(0.0, 0.95) * w as f32).round() as u32).min(w.saturating_sub(vw));
        let vy =
            ((viz.y_ratio.clamp(0.0, 0.95) * h as f32).round() as u32).min(h.saturating_sub(vh));
        let hex = normalize_ffmpeg_hex_color(&viz.color);
        let aa = viz.opacity.clamp(0.05, 1.0);
        let viz_gen = match viz.style {
            kumocut_timeline::AudioVisualizerStyle::Waveform => {
                format!(
                    "aformat=channel_layouts=mono,showwaves=s={vw}x{vh}:mode=cline:colors={hex}:rate={fps:.4}"
                )
            }
            kumocut_timeline::AudioVisualizerStyle::SpectrumBars => {
                format!(
                    "aformat=channel_layouts=mono,aresample=12000,showfreqs=s={vw}x{vh}:mode=bar:fscale=log:ascale=cbrt:colors={hex},fps={fps:.4}"
                )
            }
        };
        let speech_present = project
            .audio_beds
            .iter()
            .any(|b| b.kind == AudioBedKind::Voiceover)
            || !project.subtitle_track.is_empty();
        let mut speech_end = 0.0_f64;
        for bed in &project.audio_beds {
            if bed.kind == AudioBedKind::Voiceover {
                let end = bed.end_sec.unwrap_or_else(|| {
                    probe_media(Path::new(&bed.source))
                        .map(|info| {
                            bed.start_sec + (info.duration_sec - bed.source_in_sec).max(0.0)
                        })
                        .unwrap_or(bed.start_sec)
                });
                speech_end = speech_end.max(end);
            }
        }
        for sub in &project.subtitle_track {
            speech_end = speech_end.max(sub.end_sec);
        }
        let viz_fade_st = if speech_present && speech_end >= 0.8 && total_dur - speech_end >= 1.2 {
            Some((speech_end + 0.25).min((total_dur - 0.55).max(0.1)))
        } else {
            None
        };
        if let Some(pill_idx) = viz_pill_input {
            if let Some(st) = viz_fade_st {
                filter_parts.push(format!(
                    "[{pill_idx}:v]loop=loop=-1:size=1:start=0,fps={fps:.4},trim=0:{total_dur:.4},setpts=PTS-STARTPTS,format=rgba,fade=t=out:st={st:.4}:d=0.45:alpha=1[aviz_bg]"
                ));
                filter_parts.push(format!(
                    "[{v_cur}][aviz_bg]overlay=x={vx}:y={vy}:eof_action=pass:shortest=0[vviz_bg]"
                ));
            } else {
                filter_parts.push(format!("[{pill_idx}:v]format=rgba[aviz_bg]"));
                filter_parts.push(format!(
                    "[{v_cur}][aviz_bg]overlay=x={vx}:y={vy}:eof_action=repeat:shortest=0[vviz_bg]"
                ));
            }
            v_cur = "vviz_bg".to_string();
        }
        let viz_fade_tail = viz_fade_st
            .map(|st| format!(",fade=t=out:st={st:.4}:d=0.45:alpha=1"))
            .unwrap_or_default();
        filter_parts.push(format!(
            "[aviz_in]{viz_gen},format=rgba,colorkey=0x000000:0.06:0.12,colorchannelmixer=aa={aa:.3},trim=0:{total_dur:.4},setpts=PTS-STARTPTS{viz_fade_tail}[aviz_bars]"
        ));
        let next_v = "vviz".to_string();
        filter_parts.push(format!(
            "[{v_cur}][aviz_bars]overlay=x={vx}:y={vy}:eof_action=pass:shortest=0[{next_v}]"
        ));
        v_cur = next_v;
        "[aout_fin]"
    } else {
        "[aout]"
    };

    // 14b. Master closing FadeOut applied to full composite (including ChapterBar, subtitles & AudioVisualizer)
    for (fo_idx, (start, dur)) in deferred_closing_fadeouts.into_iter().enumerate() {
        let next_lbl = if fo_idx == 0 {
            "vfadeout_master".to_string()
        } else {
            format!("vfadeout_master_{fo_idx}")
        };
        filter_parts.push(format!(
            "[{v_cur}]fade=t=out:st={start:.4}:d={dur:.4}[{next_lbl}]"
        ));
        v_cur = next_lbl;
    }

    let filter_complex = filter_parts.join(";");
    if let Some(parent) = opts.output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    args.extend([
        "-filter_complex".to_string(),
        filter_complex,
        "-map".to_string(),
        format!("[{v_cur}]"),
        "-map".to_string(),
        a_map_lbl.to_string(),
        "-c:v".to_string(),
        "libx264".to_string(),
        "-preset".to_string(),
        opts.preset.clone(),
        "-crf".to_string(),
        opts.crf.to_string(),
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
        "-c:a".to_string(),
        "aac".to_string(),
        "-b:a".to_string(),
        "192k".to_string(),
        "-movflags".to_string(),
        "+faststart".to_string(),
        "-y".to_string(),
        opts.output_path.to_string_lossy().to_string(),
    ]);

    let exec_args = maybe_externalize_filter_complex(&args, temp_dir.path(), "filter_complex.txt")?;
    let mut backend_used = "ffmpeg".to_string();
    let mut reported_args = args;
    let apply_hw_codec_args = |cmd: &mut Vec<String>, hw_codec: &str| -> bool {
        let Some(pos) = cmd
            .windows(2)
            .position(|w| w[0] == "-c:v" && w[1] == "libx264")
        else {
            return false;
        };
        cmd[pos + 1] = hw_codec.to_string();
        // Remove x264-only -preset/-crf flags when switching to hardware codec, replacing with balanced bitrate.
        if let Some(p_idx) = cmd.iter().position(|a| a == "-preset") {
            cmd.drain(p_idx..=(p_idx + 1).min(cmd.len() - 1));
        }
        if let Some(c_idx) = cmd.iter().position(|a| a == "-crf") {
            let mut end_idx = (c_idx + 1).min(cmd.len() - 1);
            if end_idx >= cmd.len() {
                end_idx = c_idx;
            }
            cmd.splice(c_idx..=end_idx, ["-b:v".to_string(), "8M".to_string()]);
        }
        true
    };
    if opts.hw_accel
        && let Some(hw_codec) = crate::hw::preferred_hw_h264_codec()
    {
        let mut hw_args = exec_args.clone();
        if apply_hw_codec_args(&mut hw_args, &hw_codec) {
            if run_command("ffmpeg", &hw_args).is_ok() {
                backend_used = format!("ffmpeg+{hw_codec}");
                let _ = apply_hw_codec_args(&mut reported_args, &hw_codec);
            } else {
                run_command("ffmpeg", &exec_args)?;
            }
        } else {
            run_command("ffmpeg", &exec_args)?;
        }
    } else {
        run_command("ffmpeg", &exec_args)?;
    }

    Ok(RenderResult {
        output_path: opts.output_path.to_string_lossy().to_string(),
        duration_sec: total_dur,
        video_clips_rendered: project.video_track.len(),
        sfx_clips_rendered: project.sfx_track.len(),
        bgm_clips_rendered: project.bgm_track.len(),
        subtitles_rendered: project.subtitle_track.len(),
        overlays_rendered: project.overlay_track.len(),
        transitions_rendered,
        vector_overlays_rendered: project.vector_overlays.len(),
        backend_used,
        ffmpeg_args: reported_args,
    })
}

// ---------------------------------------------------------------------------
// GPU Render Backend (`wgpu` + `kumocut-text` + FFmpeg Audio/Mux Pipeline)
// ---------------------------------------------------------------------------

struct RawFrameStream {
    child: Child,
    stdout: ChildStdout,
    frame_bytes: usize,
    width: u32,
    height: u32,
    last_frame: Option<Vec<u8>>,
    eof: bool,
}

impl RawFrameStream {
    fn spawn(
        source: &Path,
        in_sec: f64,
        src_dur_sec: f64,
        speed: f64,
        fps: f64,
    ) -> Result<Self, RenderError> {
        let info = probe_media(source)?;
        let width = info.width.ok_or_else(|| {
            RenderError::Probe(format!(
                "source has no video dimensions: {}",
                source.display()
            ))
        })?;
        let height = info.height.ok_or_else(|| {
            RenderError::Probe(format!(
                "source has no video dimensions: {}",
                source.display()
            ))
        })?;
        let frame_bytes = (width as usize) * (height as usize) * 4;
        let vf = if (speed - 1.0).abs() > 1e-4 {
            format!("setpts=(PTS-STARTPTS)/{speed:.6},fps={fps:.4}")
        } else {
            format!("fps={fps:.4}")
        };

        let mut child = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-ss",
                &format!("{in_sec:.4}"),
                "-t",
                &format!("{src_dur_sec:.4}"),
                "-i",
                &source.to_string_lossy(),
                "-vf",
                &vf,
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| RenderError::Probe("failed to capture decoder stdout".to_string()))?;

        Ok(Self {
            child,
            stdout,
            frame_bytes,
            width,
            height,
            last_frame: None,
            eof: false,
        })
    }

    fn next_frame(&mut self) -> Result<Option<(Vec<u8>, u32, u32)>, RenderError> {
        if self.eof {
            return Ok(self
                .last_frame
                .as_ref()
                .map(|f| (f.clone(), self.width, self.height)));
        }
        let mut buf = vec![0u8; self.frame_bytes];
        let mut read = 0usize;
        while read < self.frame_bytes {
            match self.stdout.read(&mut buf[read..]) {
                Ok(0) => {
                    self.eof = true;
                    break;
                }
                Ok(n) => read += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(RenderError::Io(e)),
            }
        }
        if read == self.frame_bytes {
            self.last_frame = Some(buf.clone());
            Ok(Some((buf, self.width, self.height)))
        } else {
            self.eof = true;
            Ok(self
                .last_frame
                .as_ref()
                .map(|f| (f.clone(), self.width, self.height)))
        }
    }

    fn finish(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for RawFrameStream {
    fn drop(&mut self) {
        self.finish();
    }
}

fn render_project_gpu(
    project: &TimelineProject,
    opts: &RenderOptions,
    total_dur: f64,
) -> Result<RenderResult, RenderError> {
    let w = project.canvas.width;
    let h = project.canvas.height;
    let fps = project.canvas.fps.max(1.0);
    if w == 0 || h == 0 {
        return Err(RenderError::Timeline(format!(
            "invalid canvas dimensions {w}x{h}"
        )));
    }

    let temp_dir = TempDir::new()?;
    let audio_wav = temp_dir.path().join("gpu_audio.wav");
    render_audio_mix_wav(
        project,
        total_dur,
        opts.target_lufs.or(project.target_lufs),
        &audio_wav,
    )?;

    let mut gpu = GpuRenderer::new_headless()?;
    let mut text_renderer = TextRenderer::new();

    // Open continuous rawvideo RGBA streams for every video clip & overlay clip
    let mut clip_streams = Vec::with_capacity(project.video_track.len());
    let mut work_proj = project.clone();
    for (i, clip) in project.video_track.iter().enumerate() {
        let src_dur = (clip.out_sec - clip.in_sec).max(0.05);
        let stream = RawFrameStream::spawn(
            Path::new(&clip.source),
            clip.in_sec,
            src_dur,
            clip.effective_speed(),
            fps,
        )?;
        clip_streams.push(stream);
        work_proj.video_track[i].source = format!("__vclip_{i}");
    }

    let mut ov_streams = Vec::with_capacity(project.overlay_track.len());
    for (j, ov) in project.overlay_track.iter().enumerate() {
        let stream = RawFrameStream::spawn(
            Path::new(&ov.source),
            ov.in_sec,
            ov.duration_sec().max(0.05),
            1.0,
            fps,
        )?;
        ov_streams.push(stream);
        work_proj.overlay_track[j].source = format!("__ovclip_{j}");
    }

    if let Some(parent) = opts.output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    // Build optional LUT + ASS post-filter on encoder input 0:v
    let mut post_vf_parts = Vec::new();
    if let Some(lut) = &project.lut {
        let lut_path = Path::new(&lut.path);
        if !lut_path.exists() {
            return Err(RenderError::Probe(format!(
                "LUT file does not exist: {}",
                lut.path
            )));
        }
        post_vf_parts.push(format!(
            "lut3d=file='{}'",
            escape_ffmpeg_filter_path(lut_path)
        ));
    }
    if !project.subtitle_track.is_empty() {
        let ass_path = temp_dir.path().join("subtitles.ass");
        fs::write(&ass_path, generate_ass(project, opts.font_name.as_deref()))?;
        post_vf_parts.push(format!("ass='{}'", escape_ffmpeg_filter_path(&ass_path)));
    }
    // Ensure even dimensions for libx264 yuv420p even when canvas width/height is odd.
    post_vf_parts.push("scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string());

    let enc_args = vec![
        "-f".to_string(),
        "rawvideo".to_string(),
        "-pix_fmt".to_string(),
        "rgba".to_string(),
        "-s".to_string(),
        format!("{w}x{h}"),
        "-r".to_string(),
        format!("{fps:.4}"),
        "-i".to_string(),
        "pipe:0".to_string(),
        "-i".to_string(),
        audio_wav.to_string_lossy().to_string(),
        "-vf".to_string(),
        post_vf_parts.join(","),
        "-map".to_string(),
        "0:v".to_string(),
        "-map".to_string(),
        "1:a".to_string(),
        "-c:v".to_string(),
        "libx264".to_string(),
        "-preset".to_string(),
        opts.preset.clone(),
        "-crf".to_string(),
        opts.crf.to_string(),
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
        "-c:a".to_string(),
        "aac".to_string(),
        "-b:a".to_string(),
        "192k".to_string(),
        "-movflags".to_string(),
        "+faststart".to_string(),
        "-y".to_string(),
        opts.output_path.to_string_lossy().to_string(),
    ];

    let mut encoder = Command::new("ffmpeg")
        .args(&enc_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;

    let mut enc_stdin = encoder
        .stdin
        .take()
        .ok_or_else(|| RenderError::Probe("failed to open encoder stdin".to_string()))?;

    let spans = project.inspect().video_clips;
    let total_frames = ((total_dur * fps).round() as usize).max(1);
    let half_frame = 0.5 / fps;

    let mut write_err: Option<RenderError> = None;
    for f_idx in 0..total_frames {
        let time_sec = (f_idx as f64) / fps;
        let mut decoded_sources: HashMap<String, (Vec<u8>, u32, u32)> = HashMap::new();

        for (i, span) in spans.iter().enumerate() {
            if time_sec >= span.timeline_start_sec - half_frame
                && time_sec <= span.timeline_end_sec + half_frame
                && let Some(frame_tuple) = clip_streams[i].next_frame()?
            {
                decoded_sources.insert(format!("__vclip_{i}"), frame_tuple);
            }
        }

        for (j, ov) in project.overlay_track.iter().enumerate() {
            let dur = ov.duration_sec();
            if dur > 0.0
                && time_sec >= ov.timeline_start_sec - half_frame
                && time_sec <= ov.timeline_start_sec + dur + half_frame
                && let Some(frame_tuple) = ov_streams[j].next_frame()?
            {
                decoded_sources.insert(format!("__ovclip_{j}"), frame_tuple);
            }
        }

        let mut frame_rgba =
            gpu.render_project_frame_rgba(&work_proj, time_sec, &decoded_sources, &[])?;

        for item in &project.vector_overlays {
            if time_sec < item.start_sec || time_sec > item.end_sec {
                continue;
            }
            let ov = text_renderer.rasterize_vector_overlay(item, w, h, time_sec)?;
            gpu.composite_rgba(
                &mut frame_rgba,
                w,
                h,
                &ov.rgba,
                ov.width,
                ov.height,
                ov.x_px,
                ov.y_px,
                1.0,
            )?;
        }

        if let Err(e) = enc_stdin.write_all(&frame_rgba) {
            write_err = Some(RenderError::Io(e));
            break;
        }
    }

    drop(enc_stdin);
    for s in &mut clip_streams {
        s.finish();
    }
    for s in &mut ov_streams {
        s.finish();
    }

    let enc_out = encoder.wait_with_output()?;
    if !enc_out.status.success() {
        let stderr = String::from_utf8_lossy(&enc_out.stderr).trim().to_string();
        return Err(RenderError::CommandFailed {
            program: "ffmpeg".to_string(),
            code: enc_out.status.code(),
            stderr,
        });
    }
    if let Some(e) = write_err {
        return Err(e);
    }

    let transitions_rendered = project
        .transitions
        .iter()
        .filter(|tr| {
            let idx = tr.after_clip_index;
            idx + 1 < project.video_track.len()
                && effective_transition_overlap_sec(
                    project.video_track[idx].duration_sec(),
                    project.video_track[idx + 1].duration_sec(),
                    tr.duration_sec,
                ) > 0.001
        })
        .count();

    Ok(RenderResult {
        output_path: opts.output_path.to_string_lossy().to_string(),
        duration_sec: total_dur,
        video_clips_rendered: project.video_track.len(),
        sfx_clips_rendered: project.sfx_track.len(),
        bgm_clips_rendered: project.bgm_track.len(),
        subtitles_rendered: project.subtitle_track.len(),
        overlays_rendered: project.overlay_track.len(),
        transitions_rendered,
        vector_overlays_rendered: project.vector_overlays.len(),
        backend_used: "gpu".to_string(),
        ffmpeg_args: enc_args,
    })
}

fn render_audio_mix_wav(
    project: &TimelineProject,
    total_dur: f64,
    target_lufs: Option<f64>,
    out_wav: &Path,
) -> Result<(), RenderError> {
    let mut args: Vec<String> = Vec::new();
    let mut filter_parts: Vec<String> = Vec::new();
    let mut next_input_idx = 0_usize;

    let mut clip_has_audio = Vec::with_capacity(project.video_track.len());
    let mut clip_media_durations = Vec::with_capacity(project.video_track.len());
    let mut clip_input_indices = Vec::with_capacity(project.video_track.len());
    for clip in &project.video_track {
        let info = probe_media(Path::new(&clip.source))?;
        clip_has_audio.push(info.has_audio);
        clip_media_durations.push(info.duration_sec.max(clip.out_sec));
        clip_input_indices.push(next_input_idx);
        args.push("-i".to_string());
        args.push(clip.source.clone());
        next_input_idx += 1;
    }

    let mut ov_has_audio = Vec::with_capacity(project.overlay_track.len());
    let mut ov_input_indices = Vec::with_capacity(project.overlay_track.len());
    for ov in &project.overlay_track {
        let info = probe_media(Path::new(&ov.source))?;
        ov_has_audio.push(info.has_audio);
        ov_input_indices.push(next_input_idx);
        args.push("-i".to_string());
        args.push(ov.source.clone());
        next_input_idx += 1;
    }

    let mut sfx_input_indices = Vec::with_capacity(project.sfx_track.len());
    for sfx in &project.sfx_track {
        if !Path::new(&sfx.source).exists() {
            return Err(RenderError::Probe(format!(
                "SFX file does not exist: {}",
                sfx.source
            )));
        }
        sfx_input_indices.push(next_input_idx);
        args.push("-i".to_string());
        args.push(sfx.source.clone());
        next_input_idx += 1;
    }

    let mut bgm_input_indices: Vec<Option<usize>> = Vec::with_capacity(project.bgm_track.len());
    for bgm in &project.bgm_track {
        if !Path::new(&bgm.source).exists() {
            return Err(RenderError::Probe(format!(
                "BGM file does not exist: {}",
                bgm.source
            )));
        }
        if bgm_active_span(bgm, total_dur).is_none() {
            bgm_input_indices.push(None);
            continue;
        }
        bgm_input_indices.push(Some(next_input_idx));
        if bgm.loop_audio {
            args.push("-stream_loop".to_string());
            args.push("-1".to_string());
        }
        args.push("-i".to_string());
        args.push(bgm.source.clone());
        next_input_idx += 1;
    }

    let mut bed_input_indices: Vec<Option<usize>> = Vec::with_capacity(project.audio_beds.len());
    for bed in &project.audio_beds {
        if !Path::new(&bed.source).exists() {
            return Err(RenderError::Probe(format!(
                "audio bed file does not exist: {}",
                bed.source
            )));
        }
        if audio_span_active(bed.start_sec, bed.end_sec, total_dur).is_none() {
            bed_input_indices.push(None);
            continue;
        }
        bed_input_indices.push(Some(next_input_idx));
        if bed.loop_audio {
            args.push("-stream_loop".to_string());
            args.push("-1".to_string());
        }
        args.push("-i".to_string());
        args.push(bed.source.clone());
        next_input_idx += 1;
    }

    let spans = project.inspect().video_clips;
    let mut track_id_audio_sources: HashMap<String, String> = HashMap::new();

    build_main_audio_graph(
        project,
        total_dur,
        &spans,
        &clip_input_indices,
        &clip_has_audio,
        &clip_media_durations,
        &mut track_id_audio_sources,
        &mut filter_parts,
    );

    let mut overlay_audio_labels = Vec::new();
    for (i, ov) in project.overlay_track.iter().enumerate() {
        let dur = ov.duration_sec();
        if dur <= 0.0 || ov.mute || !ov_has_audio[i] {
            continue;
        }
        let idx = ov_input_indices[i];
        let delay_ms = (ov.timeline_start_sec.max(0.0) * 1000.0).round() as u64;
        let ova_lbl = format!("ova{i}");
        let vol_kf = build_keyframe_expr(&ov.keyframes, KeyframeProperty::VolumeDb, "t");
        let vol_filter = match vol_kf {
            Some(db_expr) => format!(
                "volume='{:.4}*pow(10\\,({db_expr})/20)':eval=frame",
                ov.volume
            ),
            None => format!("volume={:.4}", ov.volume),
        };
        filter_parts.push(format!(
            "[{idx}:a]atrim=start={:.4}:end={:.4},asetpts=PTS-STARTPTS,{vol_filter},aformat=sample_rates=48000:channel_layouts=stereo,adelay={delay_ms}:all=1,apad,atrim=0:{total_dur:.4},asetpts=PTS-STARTPTS[{ova_lbl}]",
            ov.in_sec, ov.out_sec
        ));
        overlay_audio_labels.push(ova_lbl.clone());
        track_id_audio_sources.insert(ov.id.clone(), ova_lbl);
    }

    let mut sfx_audio_labels = Vec::with_capacity(project.sfx_track.len());
    for (i, sfx) in project.sfx_track.iter().enumerate() {
        let idx = sfx_input_indices[i];
        let (eff_start_sec, eff_trim_start_sec) = sfx.effective_placement();
        let delay_ms = (eff_start_sec * 1000.0).round() as u64;
        let lbl = format!("sfx{i}");
        let trim_expr = match sfx.duration_sec {
            Some(dur) => format!("atrim=start={eff_trim_start_sec:.4}:duration={dur:.4}"),
            None => format!("atrim=start={eff_trim_start_sec:.4}"),
        };
        filter_parts.push(format!(
            "[{idx}:a]{trim_expr},asetpts=PTS-STARTPTS,volume={:.2}dB,aformat=sample_rates=48000:channel_layouts=stereo,{}[{lbl}]",
            sfx.volume_db,
            delay_pad_trim_suffix(delay_ms, total_dur)
        ));
        sfx_audio_labels.push(lbl.clone());
        track_id_audio_sources.insert(sfx.id.clone(), lbl);
    }

    append_audio_mix_and_ducking(
        project,
        total_dur,
        target_lufs,
        &bgm_input_indices,
        &bed_input_indices,
        &sfx_audio_labels,
        &overlay_audio_labels,
        &mut track_id_audio_sources,
        &mut filter_parts,
    );

    args.extend([
        "-filter_complex".to_string(),
        filter_parts.join(";"),
        "-map".to_string(),
        "[aout]".to_string(),
        "-vn".to_string(),
        "-c:a".to_string(),
        "pcm_s16le".to_string(),
        "-ar".to_string(),
        "48000".to_string(),
        "-ac".to_string(),
        "2".to_string(),
        "-y".to_string(),
        out_wav.to_string_lossy().to_string(),
    ]);

    let fc_dir = TempDir::new()?;
    let exec_args =
        maybe_externalize_filter_complex(&args, fc_dir.path(), "audio_filter_complex.txt")?;
    run_command("ffmpeg", &exec_args)?;
    Ok(())
}

/// Writes `-filter_complex` to a UTF-8 script file and uses FFmpeg's `-/filter_complex`
/// syntax when the command line would risk OS length limits (e.g. Windows 32 KB `os error 206`).
fn maybe_externalize_filter_complex(
    args: &[String],
    temp_dir: &Path,
    filename: &str,
) -> Result<Vec<String>, RenderError> {
    let total_chars: usize = args.iter().map(|a| a.len() + 3).sum();
    if total_chars < 12_000 {
        return Ok(args.to_vec());
    }
    let Some(pos) = args.iter().position(|a| a == "-filter_complex") else {
        return Ok(args.to_vec());
    };
    if pos + 1 >= args.len() {
        return Ok(args.to_vec());
    }
    let script_path = temp_dir.join(filename);
    fs::write(&script_path, &args[pos + 1])?;
    let mut out = args.to_vec();
    out[pos] = "-/filter_complex".to_string();
    out[pos + 1] = script_path.to_string_lossy().to_string();
    Ok(out)
}

// ---------------------------------------------------------------------------
// Shared Audio Mix + True Sidechain Ducking Helpers
// ---------------------------------------------------------------------------

/// Returns true when `path` has a still-image extension (looped as video/VFX plate).
fn effective_clip_window(
    clip: &kumocut_timeline::VideoClip,
    is_still: bool,
    media_dur: f64,
) -> (f64, f64, f64) {
    if is_still || media_dur <= 0.05 {
        return (clip.in_sec, clip.out_sec, clip.duration_sec().max(0.01));
    }
    let eff_in = clip.in_sec.clamp(0.0, (media_dur - 0.02).max(0.0));
    let eff_out = clip
        .out_sec
        .min(media_dur)
        .max((eff_in + 0.02).min(media_dur.max(0.02)));
    let orig_span = (clip.out_sec - clip.in_sec).max(0.01);
    let eff_span = (eff_out - eff_in).max(0.01);
    let eff_dur = if eff_span < orig_span - 1e-4 {
        (clip.duration_sec() * (eff_span / orig_span)).max(0.01)
    } else {
        clip.duration_sec().max(0.01)
    };
    (eff_in, eff_out, eff_dur)
}

fn effective_video_total_dur(
    clip_windows: &[(f64, f64, f64)],
    transitions: &[kumocut_timeline::TimelineTransition],
) -> f64 {
    let Some(&(_, _, first_dur)) = clip_windows.first() else {
        return 0.0;
    };
    let mut cur = first_dur;
    for i in 0..clip_windows.len().saturating_sub(1) {
        let left_dur = clip_windows[i].2;
        let right_dur = clip_windows[i + 1].2;
        let overlap = transitions
            .iter()
            .find(|t| t.after_clip_index == i)
            .map(|t| effective_transition_overlap_sec(left_dur, right_dur, t.duration_sec))
            .unwrap_or(0.0);
        cur = (cur - overlap).max(0.0) + right_dur;
    }
    cur
}

pub(crate) fn is_still_image_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff"
            )
        })
        .unwrap_or(false)
}

#[allow(clippy::too_many_arguments)]
fn apply_overlay_layer_pass(
    project: &TimelineProject,
    layer: OverlayLayer,
    ov_input_indices: &[usize],
    ov_has_audio: &[bool],
    w: u32,
    h: u32,
    fps: f64,
    total_dur: f64,
    v_cur: &mut String,
    overlay_audio_labels: &mut Vec<String>,
    track_id_audio_sources: &mut HashMap<String, String>,
    filter_parts: &mut Vec<String>,
) {
    for (i, ov) in project.overlay_track.iter().enumerate() {
        if ov.layer != layer {
            continue;
        }
        let idx = ov_input_indices[i];
        let dur = ov.duration_sec();
        if dur <= 0.0 {
            continue;
        }
        let start = ov.timeline_start_sec.max(0.0);
        let end = start + dur;

        let base_w = (((ov.width * f64::from(w)).round() as u32).max(2) / 2) * 2;
        let base_h = (((ov.height * f64::from(h)).round() as u32).max(2) / 2) * 2;
        let base_w = base_w.max(2);
        let base_h = base_h.max(2);

        let ov_pre = format!("ov_pre{i}");
        let ov_scale_chain = match ov.fit_mode {
            Some(FitMode::Cover) => {
                format!(
                    "scale={base_w}:{base_h}:force_original_aspect_ratio=increase,crop={base_w}:{base_h}"
                )
            }
            Some(FitMode::Contain | FitMode::BlurFill) => format!(
                "scale={base_w}:{base_h}:force_original_aspect_ratio=decrease,pad={base_w}:{base_h}:(ow-iw)/2:(oh-ih)/2:color=black@0"
            ),
            None => format!("scale={base_w}:{base_h}"),
        };
        let mut chain = format!(
            "[{idx}:v]trim=start={:.4}:end={:.4},setpts=PTS-STARTPTS,{ov_scale_chain},setsar=1,fps={fps:.4}",
            ov.in_sec, ov.out_sec
        );

        if ov.border_width > 0 {
            let bw = ov.border_width.min(32);
            let bhex = normalize_ffmpeg_hex_color(ov.border_color.as_deref().unwrap_or("#FFFFFF"));
            chain.push_str(&format!(
                ",pad=iw+{}:ih+{}:{bw}:{bw}:color={bhex}",
                bw * 2,
                bw * 2
            ));
        }

        if let Some(ck) = &ov.chroma_key {
            let hex = normalize_ffmpeg_hex_color(&ck.color);
            let sim = ck.similarity.clamp(0.01, 1.0);
            let blend = ck.blend.clamp(0.0, 1.0);
            chain.push_str(&format!(",format=rgba,colorkey={hex}:{sim:.3}:{blend:.3}"));
        }

        let rot_kf = build_keyframe_expr(&ov.keyframes, KeyframeProperty::RotationDeg, "t");
        let has_rotate = rot_kf.is_some();
        if let Some(r_expr) = rot_kf {
            chain.push_str(&format!(
                ",format=yuva420p,rotate=a='({r_expr})*PI/180':ow='ceil(hypot(iw\\,ih)/2)*2':oh='ceil(hypot(iw\\,ih)/2)*2':fillcolor=none"
            ));
        }

        if let Some(op_expr) = build_keyframe_expr(&ov.keyframes, KeyframeProperty::Opacity, "T") {
            chain.push_str(&format!(
                ",format=yuva420p,geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a='alpha(X,Y)*clip({op_expr}\\,0\\,1)'"
            ));
        } else if (ov.opacity - 1.0).abs() > 1e-4 {
            let aa = ov.opacity.clamp(0.0, 1.0);
            chain.push_str(&format!(",format=rgba,colorchannelmixer=aa={aa:.3}"));
        } else {
            chain.push_str(",format=yuva420p");
        }

        let mut fi = ov.fade_in_sec.max(0.0);
        let mut fo = ov.fade_out_sec.max(0.0);
        if fi + fo > dur {
            let scale = dur / (fi + fo);
            fi *= scale;
            fo *= scale;
        }
        if fi > 0.005 {
            chain.push_str(&format!(",fade=t=in:st=0:d={fi:.4}:alpha=1"));
        }
        if fo > 0.005 {
            let fo_st = (dur - fo).max(0.0);
            chain.push_str(&format!(",fade=t=out:st={fo_st:.4}:d={fo:.4}:alpha=1"));
        }

        if let Some(s_expr) = build_keyframe_expr(&ov.keyframes, KeyframeProperty::Scale, "t") {
            chain.push_str(&format!(
                ",scale=w='max(2\\,trunc(iw*({s_expr})/2)*2)':h='max(2\\,trunc(ih*({s_expr})/2)*2)':eval=frame"
            ));
        }

        if ov.blend_mode != BlendMode::Normal {
            chain.push_str(",format=rgba");
        }
        chain.push_str(&format!(",setpts=PTS-STARTPTS+{start:.4}/TB[{ov_pre}]"));
        filter_parts.push(chain);

        let local_t_var = format!("(t-{start:.4})");
        let raw_x_expr = build_keyframe_expr(&ov.keyframes, KeyframeProperty::X, &local_t_var)
            .unwrap_or_else(|| format!("{:.4}", ov.x));
        let raw_y_expr = build_keyframe_expr(&ov.keyframes, KeyframeProperty::Y, &local_t_var)
            .unwrap_or_else(|| format!("{:.4}", ov.y));
        let (x_expr, y_expr) = if has_rotate {
            let s_post = build_keyframe_expr(&ov.keyframes, KeyframeProperty::Scale, &local_t_var)
                .unwrap_or_else(|| "1.0".to_string());
            (
                format!("({raw_x_expr})*{w}+{base_w}*({s_post})*0.5-w*0.5"),
                format!("({raw_y_expr})*{h}+{base_h}*({s_post})*0.5-h*0.5"),
            )
        } else {
            (format!("({raw_x_expr})*{w}"), format!("({raw_y_expr})*{h}"))
        };

        let next_v = format!("vov{i}");
        match ov.blend_mode {
            BlendMode::Normal => {
                filter_parts.push(format!(
                    "[{v_cur}][{ov_pre}]overlay=x='{x_expr}':y='{y_expr}':eval=frame:eof_action=pass:shortest=0:enable='between(t\\,{start:.4}\\,{end:.4})'[{next_v}]"
                ));
            }
            mode => {
                let neutral = match mode {
                    BlendMode::Screen | BlendMode::Add => "black",
                    BlendMode::Multiply => "white",
                    BlendMode::Overlay => "0x808080",
                    BlendMode::Normal => "black",
                };
                let blend_name = match mode {
                    BlendMode::Normal => "normal",
                    BlendMode::Screen => "screen",
                    BlendMode::Add => "addition",
                    BlendMode::Multiply => "multiply",
                    BlendMode::Overlay => "overlay",
                };
                let bg_c = format!("ov_bg{i}");
                let ov_full = format!("ov_full{i}");
                let base_rgb = format!("ov_base_rgb{i}");
                let ov_rgb = format!("ov_top_rgb{i}");
                let blended = format!("ov_blend{i}");

                let bg_dur = total_dur + 0.5;
                filter_parts.push(format!(
                    "color=c={neutral}:s={w}x{h}:r={fps:.4}:d={bg_dur:.4},format=rgba[{bg_c}]"
                ));
                filter_parts.push(format!(
                    "[{bg_c}][{ov_pre}]overlay=x='{x_expr}':y='{y_expr}':eval=frame:format=rgb:eof_action=pass:shortest=0:enable='between(t\\,{start:.4}\\,{end:.4})'[{ov_full}]"
                ));
                filter_parts.push(format!("[{v_cur}]format=gbrp[{base_rgb}]"));
                filter_parts.push(format!("[{ov_full}]format=gbrp[{ov_rgb}]"));
                filter_parts.push(format!(
                    "[{base_rgb}][{ov_rgb}]blend=all_mode={blend_name}:shortest=1:enable='between(t\\,{start:.4}\\,{end:.4})'[{blended}]"
                ));
                filter_parts.push(format!("[{blended}]format=yuv420p[{next_v}]"));
            }
        }
        *v_cur = next_v;

        // Non-muted overlay audio
        if !ov.mute && ov_has_audio[i] {
            let ova_lbl = format!("ova{i}");
            let delay_ms = (start * 1000.0).round() as u64;
            let vol_kf = build_keyframe_expr(&ov.keyframes, KeyframeProperty::VolumeDb, "t");
            let vol_filter = match vol_kf {
                Some(db_expr) => format!(
                    "volume='{:.4}*pow(10\\,({db_expr})/20)':eval=frame",
                    ov.volume
                ),
                None => format!("volume={:.4}", ov.volume),
            };
            filter_parts.push(format!(
                "[{idx}:a]atrim=start={:.4}:end={:.4},asetpts=PTS-STARTPTS,{vol_filter},aformat=sample_rates=48000:channel_layouts=stereo,{}[{ova_lbl}]",
                ov.in_sec,
                ov.out_sec,
                delay_pad_trim_suffix(delay_ms, total_dur)
            ));
            overlay_audio_labels.push(ova_lbl.clone());
            track_id_audio_sources.insert(ov.id.clone(), ova_lbl);
        }
    }
}

/// Materializes FFmpeg `adelay` into leading zero-samples before `apad`/`atrim` so
/// FFmpeg 9.1 never collapses the delay offset when resetting PTS.
fn delay_pad_trim_suffix(delay_ms: u64, total_dur: f64) -> String {
    if delay_ms > 0 {
        format!(
            "adelay={delay_ms}:all=1,aresample=async=1:first_pts=0,apad,atrim=0:{total_dur:.4},asetpts=PTS-STARTPTS"
        )
    } else {
        format!("apad,atrim=0:{total_dur:.4},asetpts=PTS-STARTPTS")
    }
}

/// Builds a pitch-safe speed filter (`rubberband` when `preserve_pitch` is true, else `atempo`).
fn build_speed_audio_chain(speed: f64, preserve_pitch: bool) -> String {
    let rem = speed.clamp(0.25, 4.0);
    if (rem - 1.0).abs() <= 1e-4 {
        return String::new();
    }
    if preserve_pitch {
        format!("rubberband=tempo={rem:.4}:transients=mixed")
    } else {
        build_atempo_chain(rem)
    }
}

/// Decomposes any playback speed in `0.25..=4.0` into chained FFmpeg `atempo` filters
/// (each stage strictly inside `[0.5, 2.0]`).
fn build_atempo_chain(speed: f64) -> String {
    let mut rem = speed.clamp(0.25, 4.0);
    if (rem - 1.0).abs() <= 1e-4 {
        return String::new();
    }
    let mut stages = Vec::new();
    while rem < 0.5 - 1e-6 {
        stages.push("atempo=0.5".to_string());
        rem /= 0.5;
    }
    while rem > 2.0 + 1e-6 {
        stages.push("atempo=2.0".to_string());
        rem /= 2.0;
    }
    if (rem - 1.0).abs() > 1e-4 {
        stages.push(format!("atempo={rem:.4}"));
    }
    stages.join(",")
}

#[allow(clippy::too_many_arguments)]
fn build_main_audio_graph(
    project: &TimelineProject,
    total_dur: f64,
    spans: &[kumocut_timeline::ClipSpan],
    clip_input_indices: &[usize],
    clip_has_audio: &[bool],
    clip_media_durations: &[f64],
    track_id_audio_sources: &mut HashMap<String, String>,
    filter_parts: &mut Vec<String>,
) {
    let n = project.video_track.len();
    let has_jl_cut = project
        .video_track
        .iter()
        .any(|c| c.audio_lead_sec > 0.001 || c.audio_lag_sec > 0.001);

    if !has_jl_cut {
        let mut a_labels = Vec::with_capacity(n);
        for (i, clip) in project.video_track.iter().enumerate() {
            let idx = clip_input_indices[i];
            let (eff_in, eff_out, clip_dur) = effective_clip_window(
                clip,
                is_still_image_path(&clip.source),
                clip_media_durations[i],
            );
            let a_lbl = format!("a{i}");
            if clip_has_audio[i] && !clip.mute {
                let vol_kf = build_keyframe_expr(&clip.keyframes, KeyframeProperty::VolumeDb, "t");
                let vol_filter = match vol_kf {
                    Some(db_expr) => format!(
                        "volume='{:.4}*pow(10\\,({db_expr})/20)':eval=frame",
                        clip.volume
                    ),
                    None => format!("volume={:.4}", clip.volume),
                };
                let avg_speed = if clip.has_speed_ramp() {
                    (eff_out - eff_in).max(0.01) / clip_dur
                } else {
                    clip.effective_speed()
                };
                let atempo = build_speed_audio_chain(
                    avg_speed,
                    clip.preserve_pitch && !clip.has_speed_ramp(),
                );
                let atempo_seg = if atempo.is_empty() {
                    String::new()
                } else {
                    format!("{atempo},")
                };
                let prev_burn = i > 0
                    && project.transitions.iter().any(|t| {
                        t.after_clip_index == i - 1 && t.kind == TransitionKind::BurnBlack
                    });
                let next_burn = i + 1 < n
                    && project
                        .transitions
                        .iter()
                        .any(|t| t.after_clip_index == i && t.kind == TransitionKind::BurnBlack);
                let mut burn_afade = String::new();
                if prev_burn {
                    let d_in = 0.35_f64.min(clip_dur * 0.25);
                    if d_in > 0.01 {
                        burn_afade.push_str(&format!(",afade=t=in:st=0:d={d_in:.4}:curve=qsin"));
                    }
                }
                if next_burn {
                    let d_out = 0.65_f64.min(clip_dur * 0.35);
                    if d_out > 0.01 {
                        let st = (clip_dur - d_out).max(0.0);
                        burn_afade
                            .push_str(&format!(",afade=t=out:st={st:.4}:d={d_out:.4}:curve=qsin"));
                    }
                }
                filter_parts.push(format!(
                    "[{idx}:a]atrim=start={eff_in:.4}:end={eff_out:.4},asetpts=PTS-STARTPTS,{atempo_seg}{vol_filter},aformat=sample_rates=48000:channel_layouts=stereo{burn_afade}[{a_lbl}]"
                ));
            } else {
                filter_parts.push(format!(
                    "anullsrc=r=48000:cl=stereo,atrim=duration={clip_dur:.4},asetpts=PTS-STARTPTS[{a_lbl}]"
                ));
            }
            a_labels.push(a_lbl.clone());

            if project.ducking.iter().any(
                |d| matches!(&d.sidechain_source, SidechainSource::TrackId { id } if id == &clip.id),
            ) {
                let main_branch = format!("a{i}_main");
                let sc_src = format!("a{i}_sc_src");
                filter_parts.push(format!("[{a_lbl}]asplit=2[{main_branch}][{sc_src}]"));
                *a_labels.last_mut().unwrap() = main_branch;

                let delay_ms = (spans[i].timeline_start_sec * 1000.0).round() as u64;
                let sc_aligned = format!("sc_clip_{i}");
                filter_parts.push(format!(
                    "[{sc_src}]{}[{sc_aligned}]",
                    delay_pad_trim_suffix(delay_ms, total_dur)
                ));
                track_id_audio_sources.insert(clip.id.clone(), sc_aligned);
            }
        }

        let mut a_cur = a_labels[0].clone();
        for i in 0..n.saturating_sub(1) {
            let next_a = &a_labels[i + 1];
            let left_dur = effective_clip_window(
                &project.video_track[i],
                is_still_image_path(&project.video_track[i].source),
                clip_media_durations[i],
            )
            .2;
            let right_dur = effective_clip_window(
                &project.video_track[i + 1],
                is_still_image_path(&project.video_track[i + 1].source),
                clip_media_durations[i + 1],
            )
            .2;
            let overlap = project
                .transitions
                .iter()
                .find(|t| t.after_clip_index == i)
                .map(|t| effective_transition_overlap_sec(left_dur, right_dur, t.duration_sec))
                .unwrap_or(0.0);
            let out_a = format!("ax{i}");
            if overlap > 0.001 {
                filter_parts.push(format!(
                    "[{a_cur}][{next_a}]acrossfade=d={overlap:.4}:c1=tri:c2=tri[{out_a}]"
                ));
            } else {
                filter_parts.push(format!("[{a_cur}][{next_a}]concat=n=2:v=0:a=1[{out_a}]"));
            }
            a_cur = out_a;
        }

        filter_parts.push(format!(
            "[{a_cur}]apad,atrim=0:{total_dur:.4},asetpts=PTS-STARTPTS[amain_raw]"
        ));
        return;
    }

    // J-Cut / L-Cut independent audio timeline alignment path
    let mut active_labels = Vec::with_capacity(n);
    for (i, clip) in project.video_track.iter().enumerate() {
        if !clip_has_audio[i] || clip.mute {
            continue;
        }
        let idx = clip_input_indices[i];
        let (eff_in, eff_out, eff_dur) = effective_clip_window(
            clip,
            is_still_image_path(&clip.source),
            clip_media_durations[i],
        );
        let speed = if clip.has_speed_ramp() {
            (eff_out - eff_in).max(0.01) / eff_dur
        } else {
            clip.effective_speed()
        };
        let lead = clip
            .audio_lead_sec
            .max(0.0)
            .min(eff_in / speed)
            .min(spans[i].timeline_start_sec);
        let lag = clip
            .audio_lag_sec
            .max(0.0)
            .min((clip_media_durations[i] - eff_out).max(0.0) / speed)
            .min((total_dur - spans[i].timeline_end_sec).max(0.0));

        let a_in = (eff_in - lead * speed).max(0.0);
        let a_out = (eff_out + lag * speed).max(a_in + 0.01);
        let a_dur = (a_out - a_in) / speed;
        let a_tl_start = (spans[i].timeline_start_sec - lead).max(0.0);
        let delay_ms = (a_tl_start * 1000.0).round() as u64;

        let prev_tr_ov = if i > 0 {
            let prev_dur = effective_clip_window(
                &project.video_track[i - 1],
                is_still_image_path(&project.video_track[i - 1].source),
                clip_media_durations[i - 1],
            )
            .2;
            project
                .transitions
                .iter()
                .find(|t| t.after_clip_index == i - 1)
                .map(|t| effective_transition_overlap_sec(prev_dur, eff_dur, t.duration_sec))
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let next_tr_ov = if i + 1 < n {
            let next_dur = effective_clip_window(
                &project.video_track[i + 1],
                is_still_image_path(&project.video_track[i + 1].source),
                clip_media_durations[i + 1],
            )
            .2;
            project
                .transitions
                .iter()
                .find(|t| t.after_clip_index == i)
                .map(|t| effective_transition_overlap_sec(eff_dur, next_dur, t.duration_sec))
                .unwrap_or(0.0)
        } else {
            0.0
        };

        let prev_is_burn = i > 0
            && project
                .transitions
                .iter()
                .any(|t| t.after_clip_index == i - 1 && t.kind == TransitionKind::BurnBlack);
        let next_is_burn = i + 1 < n
            && project
                .transitions
                .iter()
                .any(|t| t.after_clip_index == i && t.kind == TransitionKind::BurnBlack);
        let mut fade_in_qsin = false;
        let mut fade_out_qsin = false;
        let mut fade_in_d = if i == 0 {
            0.0
        } else if lead > 0.001 {
            (lead * 0.30).clamp(0.02, 0.08)
        } else if prev_is_burn {
            fade_in_qsin = true;
            prev_tr_ov.max(0.35).min(a_dur * 0.25)
        } else if prev_tr_ov > 0.001 {
            prev_tr_ov
        } else {
            0.015
        };
        let mut fade_out_d = if i + 1 == n {
            0.015
        } else if lag > 0.001 {
            (lag * 0.65).clamp(0.06, 0.55)
        } else if next_is_burn {
            fade_out_qsin = true;
            next_tr_ov.max(0.65).min(a_dur * 0.35)
        } else if next_tr_ov > 0.001 {
            next_tr_ov
        } else {
            0.015
        };
        if fade_in_d + fade_out_d > a_dur * 0.9 {
            let scale = (a_dur * 0.9) / (fade_in_d + fade_out_d);
            fade_in_d *= scale;
            fade_out_d *= scale;
        }

        let vol_kf = build_keyframe_expr(&clip.keyframes, KeyframeProperty::VolumeDb, "t");
        let vol_filter = match vol_kf {
            Some(db_expr) => format!(
                "volume='{:.4}*pow(10\\,({db_expr})/20)':eval=frame",
                clip.volume
            ),
            None => format!("volume={:.4}", clip.volume),
        };

        let mut chain = vec![
            format!("atrim=start={a_in:.4}:end={a_out:.4}"),
            "asetpts=PTS-STARTPTS".to_string(),
        ];
        let atempo = build_speed_audio_chain(speed, clip.preserve_pitch && !clip.has_speed_ramp());
        if !atempo.is_empty() {
            chain.push(atempo);
        }
        chain.push(vol_filter);
        chain.push("aformat=sample_rates=48000:channel_layouts=stereo".to_string());
        if fade_in_d > 0.001 {
            let curve = if fade_in_qsin { ":curve=qsin" } else { "" };
            chain.push(format!("afade=t=in:st=0:d={fade_in_d:.4}{curve}"));
        }
        if fade_out_d > 0.001 {
            let st = (a_dur - fade_out_d).max(0.0);
            let curve = if fade_out_qsin { ":curve=qsin" } else { "" };
            chain.push(format!("afade=t=out:st={st:.4}:d={fade_out_d:.4}{curve}"));
        }
        chain.push(delay_pad_trim_suffix(delay_ms, total_dur));

        let base_lbl = format!("a_jl_{i}");
        filter_parts.push(format!("[{idx}:a]{}[{base_lbl}]", chain.join(",")));

        if project.ducking.iter().any(
            |d| matches!(&d.sidechain_source, SidechainSource::TrackId { id } if id == &clip.id),
        ) {
            let main_branch = format!("a_jl_{i}_main");
            let sc_aligned = format!("sc_clip_{i}");
            filter_parts.push(format!("[{base_lbl}]asplit=2[{main_branch}][{sc_aligned}]"));
            track_id_audio_sources.insert(clip.id.clone(), sc_aligned);
            active_labels.push(main_branch);
        } else {
            active_labels.push(base_lbl);
        }
    }

    match active_labels.len() {
        0 => filter_parts.push(format!(
            "anullsrc=r=48000:cl=stereo,atrim=duration={total_dur:.4},asetpts=PTS-STARTPTS[amain_raw]"
        )),
        1 => filter_parts.push(format!("[{}]anull[amain_raw]", active_labels[0])),
        k => {
            let inputs = active_labels
                .iter()
                .map(|l| format!("[{l}]"))
                .collect::<String>();
            filter_parts.push(format!(
                "{inputs}amix=inputs={k}:duration=first:dropout_transition=0:normalize=0,atrim=0:{total_dur:.4},asetpts=PTS-STARTPTS[amain_raw]"
            ));
        }
    }
}

fn audio_span_active(start_sec: f64, end_sec: Option<f64>, total_dur: f64) -> Option<(f64, f64)> {
    let start = start_sec.max(0.0);
    if start >= total_dur - 0.005 {
        return None;
    }
    let end = end_sec.unwrap_or(total_dur).clamp(start, total_dur);
    if end <= start + 0.005 {
        return None;
    }
    Some((start, end - start))
}

fn bgm_active_span(bgm: &kumocut_timeline::BgmClip, total_dur: f64) -> Option<(f64, f64)> {
    audio_span_active(bgm.start_sec, bgm.end_sec, total_dur)
}

#[allow(clippy::too_many_arguments)]
fn append_audio_mix_and_ducking(
    project: &TimelineProject,
    total_dur: f64,
    target_lufs: Option<f64>,
    bgm_input_indices: &[Option<usize>],
    bed_input_indices: &[Option<usize>],
    sfx_audio_labels: &[String],
    overlay_audio_labels: &[String],
    track_id_audio_sources: &mut HashMap<String, String>,
    filter_parts: &mut Vec<String>,
) {
    // Prepare pre-aligned BGM streams BEFORE sidechain compression
    let mut bgm_cur_labels: HashMap<usize, String> = HashMap::new();
    for (i, bgm) in project.bgm_track.iter().enumerate() {
        let Some(idx) = bgm_input_indices[i] else {
            continue;
        };
        let Some((start, span)) = bgm_active_span(bgm, total_dur) else {
            continue;
        };
        let delay_ms = (start * 1000.0).round() as u64;
        let lbl = format!("bgm{i}_pre");

        let source_in = bgm.source_in_sec.max(0.0);
        let mut chain = vec![
            format!("atrim=start={source_in:.4}:duration={span:.4}"),
            "asetpts=PTS-STARTPTS".to_string(),
        ];
        if bgm.fade_in_sec > 0.0 {
            chain.push(format!(
                "afade=t=in:st=0:d={:.4}",
                bgm.fade_in_sec.min(span)
            ));
        }
        if bgm.fade_out_sec > 0.0 {
            let fade_d = bgm.fade_out_sec.min(span);
            let fade_st = (span - fade_d).max(0.0);
            chain.push(format!("afade=t=out:st={fade_st:.4}:d={fade_d:.4}"));
        }
        if let Some(db_expr) = build_keyframe_expr(&bgm.keyframes, KeyframeProperty::VolumeDb, "t")
        {
            chain.push(format!(
                "volume='pow(10\\,({:.2}+({db_expr}))/20)':eval=frame",
                bgm.volume_db
            ));
        } else {
            chain.push(format!("volume={:.2}dB", bgm.volume_db));
        }
        chain.push("aformat=sample_rates=48000:channel_layouts=stereo".to_string());
        chain.push(delay_pad_trim_suffix(delay_ms, total_dur));

        filter_parts.push(format!("[{idx}:a]{}[{lbl}]", chain.join(",")));
        bgm_cur_labels.insert(i, lbl);
    }

    // Prepare audio beds (Voiceover with optional vocal polish, Ambience, MusicStem)
    let mut bed_audio_labels: Vec<String> = Vec::with_capacity(project.audio_beds.len());
    let mut voiceover_labels: Vec<String> = Vec::new();
    for (i, bed) in project.audio_beds.iter().enumerate() {
        let Some(idx) = bed_input_indices[i] else {
            continue;
        };
        let Some((start, span)) = audio_span_active(bed.start_sec, bed.end_sec, total_dur) else {
            continue;
        };
        let delay_ms = (start * 1000.0).round() as u64;
        let lbl = format!("bed{i}");
        let source_in = bed.source_in_sec.max(0.0);
        let mut chain = vec![
            format!("atrim=start={source_in:.4}:duration={span:.4}"),
            "asetpts=PTS-STARTPTS".to_string(),
        ];
        if bed.voice_polish {
            chain.push(crate::music_remix::voice_preset_filter(bed.voice_preset).to_string());
        }
        if bed.fade_in_sec > 0.0 {
            chain.push(format!(
                "afade=t=in:st=0:d={:.4}",
                bed.fade_in_sec.min(span)
            ));
        }
        if bed.fade_out_sec > 0.0 {
            let fade_d = bed.fade_out_sec.min(span);
            let fade_st = (span - fade_d).max(0.0);
            chain.push(format!("afade=t=out:st={fade_st:.4}:d={fade_d:.4}"));
        }
        if let Some(db_expr) = build_keyframe_expr(&bed.keyframes, KeyframeProperty::VolumeDb, "t")
        {
            chain.push(format!(
                "volume='pow(10\\,({:.2}+({db_expr}))/20)':eval=frame",
                bed.volume_db
            ));
        } else {
            chain.push(format!("volume={:.2}dB", bed.volume_db));
        }
        chain.push("aformat=sample_rates=48000:channel_layouts=stereo".to_string());
        chain.push(delay_pad_trim_suffix(delay_ms, total_dur));

        filter_parts.push(format!("[{idx}:a]{}[{lbl}]", chain.join(",")));
        bed_audio_labels.push(lbl.clone());
        if bed.kind == AudioBedKind::Voiceover {
            voiceover_labels.push(lbl.clone());
        }
        track_id_audio_sources.insert(bed.id.clone(), lbl);
    }

    // Count how many sidechain branches are needed from each source (MainDialogue or TrackId)
    let mut main_sc_jobs: Vec<(usize, usize)> = Vec::new(); // (rule_idx, bgm_idx)
    let mut track_sc_jobs: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();

    for (r_idx, rule) in project.ducking.iter().enumerate() {
        for (b_idx, bgm) in project.bgm_track.iter().enumerate() {
            if !bgm_cur_labels.contains_key(&b_idx) {
                continue;
            }
            let matches_target = rule
                .target_bgm_id
                .as_deref()
                .is_none_or(|target_id| target_id == bgm.id);
            if !matches_target {
                continue;
            }
            match &rule.sidechain_source {
                SidechainSource::MainDialogue => {
                    main_sc_jobs.push((r_idx, b_idx));
                }
                SidechainSource::TrackId { id } => {
                    if track_id_audio_sources.contains_key(id) {
                        track_sc_jobs
                            .entry(id.clone())
                            .or_default()
                            .push((r_idx, b_idx));
                    }
                }
            }
        }
    }

    // Acyclic reverse ducking: attenuate original camera audio (`[amain_raw]`) when Voiceover beds speak,
    // BEFORE feeding `[amain_base]` into BGM MainDialogue sidechain rules.
    let mut replaced_track_labels: HashMap<String, String> = HashMap::new();
    let amain_base = if let Some(duck_db) = project.original_duck_db
        && duck_db.is_finite()
        && duck_db < -0.5
        && !voiceover_labels.is_empty()
    {
        let mut trig_inputs = Vec::with_capacity(voiceover_labels.len());
        for vo_lbl in &voiceover_labels {
            let mix_copy = format!("{vo_lbl}_odmix");
            let sc_copy = format!("{vo_lbl}_odsc");
            filter_parts.push(format!("[{vo_lbl}]asplit=2[{mix_copy}][{sc_copy}]"));
            replaced_track_labels.insert(vo_lbl.clone(), mix_copy);
            trig_inputs.push(format!("[{sc_copy}]"));
        }
        let trig_lbl = if trig_inputs.len() == 1 {
            trig_inputs[0]
                .trim_start_matches('[')
                .trim_end_matches(']')
                .to_string()
        } else {
            filter_parts.push(format!(
                "{}amix=inputs={}:duration=first:dropout_transition=0:normalize=0,atrim=0:{total_dur:.4},asetpts=PTS-STARTPTS[vo_orig_trig]",
                trig_inputs.join(""),
                trig_inputs.len()
            ));
            "vo_orig_trig".to_string()
        };
        let mix =
            (1.0 - 10_f64.powf(f64::from(duck_db.clamp(-24.0, -1.0)) / 20.0)).clamp(0.15, 0.98);
        filter_parts.push(format!(
            "[amain_raw][{trig_lbl}]sidechaincompress=threshold=0.031623:ratio=6.000:attack=15.00:release=260.00:makeup=1:level_sc=1:mix={mix:.4}[amain_ducked]"
        ));
        "amain_ducked".to_string()
    } else {
        "amain_raw".to_string()
    };

    // Split [amain_base] (plus any Voiceover beds!) -> [amain] + 1 sidechain copy per MainDialogue job
    let amain_label = if main_sc_jobs.is_empty() {
        amain_base
    } else if voiceover_labels.is_empty() {
        let splits = 1 + main_sc_jobs.len();
        let mut out_names = vec!["[amain]".to_string()];
        for k in 0..main_sc_jobs.len() {
            out_names.push(format!("[sc_main_{k}]"));
        }
        filter_parts.push(format!(
            "[{amain_base}]asplit={splits}{}",
            out_names.join("")
        ));
        "amain".to_string()
    } else {
        // Split each voiceover bed (consuming `_odmix` if reverse ducking already split it)
        // so it stays in the final mix AND triggers MainDialogue ducking
        let mut trig_inputs = vec!["[amain_sc_in]".to_string()];
        filter_parts.push(format!("[{amain_base}]asplit=2[amain][amain_sc_in]"));
        for vo_lbl in &voiceover_labels {
            let cur_vo = replaced_track_labels
                .get(vo_lbl)
                .cloned()
                .unwrap_or_else(|| vo_lbl.clone());
            let mix_copy = format!("{vo_lbl}_vomix");
            let sc_copy = format!("{vo_lbl}_vosc");
            filter_parts.push(format!("[{cur_vo}]asplit=2[{mix_copy}][{sc_copy}]"));
            replaced_track_labels.insert(vo_lbl.clone(), mix_copy);
            trig_inputs.push(format!("[{sc_copy}]"));
        }
        let n_trig = trig_inputs.len();
        let mut out_names = Vec::with_capacity(main_sc_jobs.len());
        for k in 0..main_sc_jobs.len() {
            out_names.push(format!("[sc_main_{k}]"));
        }
        if main_sc_jobs.len() == 1 {
            filter_parts.push(format!(
                "{}amix=inputs={n_trig}:duration=first:dropout_transition=0:normalize=0,atrim=0:{total_dur:.4},asetpts=PTS-STARTPTS[sc_main_0]",
                trig_inputs.join("")
            ));
        } else {
            filter_parts.push(format!(
                "{}amix=inputs={n_trig}:duration=first:dropout_transition=0:normalize=0,atrim=0:{total_dur:.4},asetpts=PTS-STARTPTS,asplit={}{}",
                trig_inputs.join(""),
                main_sc_jobs.len(),
                out_names.join("")
            ));
        }
        "amain".to_string()
    };

    // Split any TrackId sources needed both in mix and by ducking rules
    let mut track_sc_branch_labels: HashMap<(usize, usize), String> = HashMap::new();
    for (id, jobs) in &track_sc_jobs {
        if let Some(src_lbl) = track_id_audio_sources.get(id) {
            let src_for_split = replaced_track_labels
                .get(src_lbl)
                .cloned()
                .unwrap_or_else(|| src_lbl.clone());
            let keep_mix = overlay_audio_labels.contains(src_lbl)
                || sfx_audio_labels.contains(src_lbl)
                || bed_audio_labels.contains(src_lbl);
            let total_branches = jobs.len() + usize::from(keep_mix);
            let mut out_names = Vec::with_capacity(total_branches);
            if keep_mix {
                let mix_copy = format!("{src_lbl}_mix");
                out_names.push(format!("[{mix_copy}]"));
                replaced_track_labels.insert(src_lbl.clone(), mix_copy);
            }
            for &(r_idx, b_idx) in jobs {
                let br = format!("sc_tid_{r_idx}_{b_idx}");
                out_names.push(format!("[{br}]"));
                track_sc_branch_labels.insert((r_idx, b_idx), br);
            }
            filter_parts.push(format!(
                "[{src_for_split}]asplit={total_branches}{}",
                out_names.join("")
            ));
        }
    }

    // Map main_sc_jobs indices to their split label
    let mut main_sc_branch_labels: HashMap<(usize, usize), String> = HashMap::new();
    for (k, &job) in main_sc_jobs.iter().enumerate() {
        main_sc_branch_labels.insert(job, format!("sc_main_{k}"));
    }

    // Apply sidechaincompress per matching (rule, bgm)
    for (r_idx, rule) in project.ducking.iter().enumerate() {
        for (&b_idx, cur_bgm) in bgm_cur_labels.iter_mut() {
            let sc_lbl = main_sc_branch_labels
                .get(&(r_idx, b_idx))
                .or_else(|| track_sc_branch_labels.get(&(r_idx, b_idx)));
            let Some(sc_lbl) = sc_lbl else {
                continue;
            };
            let thr_lin = 10_f64
                .powf(f64::from(rule.threshold_db) / 20.0)
                .clamp(0.00098, 1.0);
            let ratio = f64::from(rule.ratio).clamp(1.0, 20.0);
            let attack = rule.attack_ms.clamp(0.01, 2000.0);
            let release = rule.release_ms.clamp(0.01, 9000.0);
            let mix = (1.0 - 10_f64.powf(f64::from(rule.duck_depth_db) / 20.0)).clamp(0.15, 1.0);

            let next_bgm = format!("bgm{b_idx}_d{r_idx}");
            filter_parts.push(format!(
                "[{cur_bgm}][{sc_lbl}]sidechaincompress=threshold={thr_lin:.6}:ratio={ratio:.3}:attack={attack:.2}:release={release:.2}:makeup=1:level_sc=1:mix={mix:.4}[{next_bgm}]"
            ));
            *cur_bgm = next_bgm;
        }
    }

    let mut mix_inputs = vec![format!("[{amain_label}]")];
    for lbl in sfx_audio_labels {
        let final_lbl = replaced_track_labels.get(lbl).unwrap_or(lbl);
        mix_inputs.push(format!("[{final_lbl}]"));
    }
    for lbl in overlay_audio_labels {
        let final_lbl = replaced_track_labels.get(lbl).unwrap_or(lbl);
        mix_inputs.push(format!("[{final_lbl}]"));
    }
    for lbl in &bed_audio_labels {
        let final_lbl = replaced_track_labels.get(lbl).unwrap_or(lbl);
        mix_inputs.push(format!("[{final_lbl}]"));
    }
    for b_idx in 0..project.bgm_track.len() {
        if let Some(lbl) = bgm_cur_labels.get(&b_idx) {
            mix_inputs.push(format!("[{lbl}]"));
        }
    }
    // Optional subtle pink-filtered room tone floor prevents dead-digital silence across hard cuts.
    if let Some(rt_db) = project.room_tone_db
        && rt_db.is_finite()
    {
        let clamped_db = rt_db.clamp(-65.0, -30.0);
        filter_parts.push(format!(
            "anoisesrc=c=pink:r=48000:d={total_dur:.4},lowpass=f=1400,volume={clamped_db:.1}dB,aformat=sample_rates=48000:channel_layouts=stereo[room_tone]"
        ));
        mix_inputs.push("[room_tone]".to_string());
    }

    let loudnorm_seg = match target_lufs {
        Some(lufs) if lufs.is_finite() => {
            format!(
                ",acompressor=threshold=-18dB:ratio=3:attack=5:release=80:knee=4:makeup=1,loudnorm=I={:.1}:TP=-2.0:LRA=8",
                lufs.clamp(-24.0, -8.0)
            )
        }
        _ => String::new(),
    };
    if mix_inputs.len() == 1 {
        filter_parts.push(format!(
            "{}atrim=0:{total_dur:.4}{loudnorm_seg},alimiter=limit=0.76:attack=5:release=60:level=disabled[aout]",
            mix_inputs[0]
        ));
    } else {
        filter_parts.push(format!(
            "{}amix=inputs={}:duration=first:dropout_transition=0:normalize=0,atrim=0:{total_dur:.4}{loudnorm_seg},alimiter=limit=0.76:attack=5:release=60:level=disabled[aout]",
            mix_inputs.join(""),
            mix_inputs.len()
        ));
    }
}

// ---------------------------------------------------------------------------
// Expression & Mapping Helpers
// ---------------------------------------------------------------------------

fn build_keyframe_expr(
    keyframes: &[Keyframe],
    prop: KeyframeProperty,
    time_var: &str,
) -> Option<String> {
    let mut matching: Vec<&Keyframe> = keyframes.iter().filter(|k| k.property == prop).collect();
    if matching.is_empty() {
        return None;
    }
    matching.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

    if matching.len() == 1 {
        return Some(format!("{:.4}", matching[0].value));
    }

    let first = matching[0];
    let last = matching[matching.len() - 1];
    let mut expr = format!("{:.4}", last.value);

    for pair in matching.windows(2).rev() {
        let a = pair[0];
        let b = pair[1];
        let dt = (b.time_sec - a.time_sec).max(1e-5);
        let dv = b.value - a.value;
        let u = format!("(({time_var}-{:.4})/{dt:.5})", a.time_sec);
        let seg_expr = if dv.abs() < 1e-9 {
            format!("{:.4}", a.value)
        } else {
            match b.easing {
                kumocut_timeline::EasingKind::Linear => {
                    format!("{:.4}+{dv:.4}*{u}", a.value)
                }
                kumocut_timeline::EasingKind::EaseIn => {
                    format!("{:.4}+{dv:.4}*pow({u}\\,3)", a.value)
                }
                kumocut_timeline::EasingKind::EaseOut => {
                    format!("{:.4}+{dv:.4}*(1-pow(1-{u}\\,3))", a.value)
                }
                kumocut_timeline::EasingKind::EaseInOut => {
                    format!("{:.4}+{dv:.4}*pow({u}\\,2)*(3-2*{u})", a.value)
                }
            }
        };
        expr = format!(
            "if(lt({time_var}\\,{:.4})\\,{seg_expr}\\,{expr})",
            b.time_sec
        );
    }

    Some(format!(
        "if(lt({time_var}\\,{:.4})\\,{:.4}\\,{expr})",
        first.time_sec, first.value
    ))
}

fn build_clip_motion_filter(motion: ClipMotion, w: u32, h: u32, fps: f64, clip_dur: f64) -> String {
    let total_frames = (clip_dur * fps).round().max(2.0);
    let up_w = (((w as f64) * 1.08).round() as u32).max(w + 2) & !1;
    let up_h = (((h as f64) * 1.08).round() as u32).max(h + 2) & !1;
    match motion {
        ClipMotion::None => String::new(),
        ClipMotion::SlowZoomIn => {
            let ss_w = w.saturating_mul(2);
            let ss_h = h.saturating_mul(2);
            format!(
                ",scale={ss_w}:{ss_h}:flags=bilinear,zoompan=z='1+0.065*min(on/{total_frames:.1}\\,1)':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d=1:s={w}x{h}:fps={fps:.4},setsar=1,setpts=PTS-STARTPTS"
            )
        }
        ClipMotion::SlowZoomOut => {
            let ss_w = w.saturating_mul(2);
            let ss_h = h.saturating_mul(2);
            format!(
                ",scale={ss_w}:{ss_h}:flags=bilinear,zoompan=z='1.065-0.065*min(on/{total_frames:.1}\\,1)':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d=1:s={w}x{h}:fps={fps:.4},setsar=1,setpts=PTS-STARTPTS"
            )
        }
        ClipMotion::PanLeft => format!(
            ",scale={up_w}:{up_h}:flags=bilinear,crop={w}:{h}:x='(iw-{w})*(1-min(t/{clip_dur:.4}\\,1))':y='(ih-{h})/2',setsar=1"
        ),
        ClipMotion::PanRight => format!(
            ",scale={up_w}:{up_h}:flags=bilinear,crop={w}:{h}:x='(iw-{w})*min(t/{clip_dur:.4}\\,1)':y='(ih-{h})/2',setsar=1"
        ),
        ClipMotion::Handheld => {
            let hh_w = (((w as f64) * 1.045).round() as u32).max(w + 4) & !1;
            let hh_h = (((h as f64) * 1.045).round() as u32).max(h + 4) & !1;
            format!(
                ",scale={hh_w}:{hh_h}:flags=bilinear,crop={w}:{h}:x='(iw-{w})/2+(iw-{w})*0.36*sin(t*2.15+0.4*sin(t*5.3))':y='(ih-{h})/2+(ih-{h})*0.36*cos(t*1.73+0.5*sin(t*4.1))',setsar=1"
            )
        }
        ClipMotion::ZoomPunchIn => {
            let ss_w = w.saturating_mul(2);
            let ss_h = h.saturating_mul(2);
            let punch_frames = (0.28 * fps).max(3.0);
            format!(
                ",scale={ss_w}:{ss_h}:flags=bilinear,zoompan=z='1+0.10*(1-pow(1-min(on/{punch_frames:.1}\\,1)\\,3))':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d=1:s={w}x{h}:fps={fps:.4},setsar=1,setpts=PTS-STARTPTS"
            )
        }
    }
}

fn map_transition_to_xfade(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Crossfade => "fade",
        TransitionKind::WipeLeft => "wipeleft",
        TransitionKind::WipeRight => "wiperight",
        TransitionKind::WipeUp => "wipeup",
        TransitionKind::WipeDown => "wipedown",
        TransitionKind::SlideLeft => "slideleft",
        TransitionKind::SlideRight => "slideright",
        TransitionKind::ZoomIn => "zoomin",
        TransitionKind::RadialWipe => "radial",
        TransitionKind::CircleOpen => "circleopen",
        TransitionKind::CircleClose => "circleclose",
        TransitionKind::Pixelize => "pixelize",
        TransitionKind::DirectionalBlur => "hblur",
        TransitionKind::GlitchSlice => "hlslice",
        TransitionKind::FlashCut => "fadewhite",
        TransitionKind::BurnBlack => "fadeblack",
        TransitionKind::DreamyDissolve => "dissolve",
        TransitionKind::SpinSwirl => "squeezeh",
    }
}

fn normalize_ffmpeg_hex_color(raw: &str) -> String {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix('#')
        .or_else(|| trimmed.strip_prefix("0x"))
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex.len() >= 6 && hex[..6].chars().all(|c| c.is_ascii_hexdigit()) {
        format!("0x{}", &hex[..6])
    } else {
        "0x00FF00".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maybe_externalize_filter_complex_swaps_flag_above_threshold() {
        let dir = TempDir::new().unwrap();
        let short_args = vec![
            "-filter_complex".to_string(),
            "color=c=black:s=64x64[v]".to_string(),
        ];
        let unchanged =
            maybe_externalize_filter_complex(&short_args, dir.path(), "fc.txt").unwrap();
        assert_eq!(unchanged, short_args);

        let huge_graph = "x".repeat(13_000);
        let long_args = vec!["-filter_complex".to_string(), huge_graph.clone()];
        let external = maybe_externalize_filter_complex(&long_args, dir.path(), "fc.txt").unwrap();
        assert_eq!(external[0], "-/filter_complex");
        let saved = fs::read_to_string(&external[1]).unwrap();
        assert_eq!(saved, huge_graph);
    }
}
