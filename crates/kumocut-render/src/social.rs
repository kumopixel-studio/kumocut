use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use kumocut_assets::{analyze_wav, synthesize_cinema_sfx};
use kumocut_timeline::{TimelineProject, TransitionKind};

use crate::director::DirectorGenre;
use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmartTransitionPlacement {
    pub transition_id: String,
    pub after_clip_index: usize,
    pub kind: String,
    pub duration_sec: f64,
    pub at_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmartTransitionReport {
    pub genre: String,
    pub transitions_added: usize,
    pub l_cuts_applied: usize,
    pub skipped_existing: usize,
    pub placements: Vec<SmartTransitionPlacement>,
}

fn transition_kind_label(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Crossfade => "crossfade",
        TransitionKind::DirectionalBlur => "directional_blur",
        TransitionKind::FlashCut => "flash_cut",
        _ => "transition",
    }
}

/// Applies restrained, idempotent genre-appropriate transitions and optional documentary L-cuts
/// at major act/source-change boundaries while respecting clip duration headroom (`>= max(1.8, dur*3)`).
pub fn apply_smart_transitions(
    project: &mut TimelineProject,
    genre: DirectorGenre,
    max_transitions: usize,
    enable_l_cuts: bool,
) -> Result<SmartTransitionReport, RenderError> {
    let insp = project.inspect();
    if insp.video_clips.len() < 2 {
        return Ok(SmartTransitionReport {
            genre: genre.as_str().to_string(),
            transitions_added: 0,
            l_cuts_applied: 0,
            skipped_existing: 0,
            placements: Vec::new(),
        });
    }

    let (base_dur, min_spacing, is_docu, is_hype) = match genre {
        DirectorGenre::Documentary | DirectorGenre::Vlog | DirectorGenre::ExploreVlog => {
            (0.45_f64, 4.5_f64, true, false)
        }
        DirectorGenre::HypeMontage | DirectorGenre::Tvc => (0.18_f64, 5.0_f64, false, true),
        _ => (0.25_f64, 6.0_f64, false, false),
    };
    let min_clip_dur = 1.8_f64.max(base_dur * 3.0);

    let mut source_changes = Vec::new();
    for i in 0..insp.video_clips.len() - 1 {
        if insp.video_clips[i].source != insp.video_clips[i + 1].source {
            source_changes.push(i);
        }
    }

    let cap = max_transitions.clamp(1, 8);
    let mut selected_times: Vec<f64> = Vec::new();
    let mut placements = Vec::new();
    let mut skipped_existing = 0_usize;
    let mut l_cuts_applied = 0_usize;

    for after_idx in source_changes {
        if placements.len() >= cap {
            break;
        }
        if project
            .transitions
            .iter()
            .any(|t| t.after_clip_index == after_idx)
        {
            skipped_existing += 1;
            continue;
        }
        let ca = &insp.video_clips[after_idx];
        let cb = &insp.video_clips[after_idx + 1];
        let dur_a = ca.timeline_end_sec - ca.timeline_start_sec;
        let dur_b = cb.timeline_end_sec - cb.timeline_start_sec;
        if dur_a < min_clip_dur || dur_b < min_clip_dur {
            continue;
        }
        let cut_t = ca.timeline_end_sec;
        if selected_times
            .iter()
            .any(|&prev| (prev - cut_t).abs() < min_spacing)
        {
            continue;
        }

        let kind = if is_hype {
            if placements.len().is_multiple_of(2) {
                TransitionKind::DirectionalBlur
            } else {
                TransitionKind::FlashCut
            }
        } else {
            TransitionKind::Crossfade
        };

        let tr_id = project
            .add_transition(after_idx, kind, base_dur)
            .map_err(|e| RenderError::Timeline(e.to_string()))?;
        selected_times.push(cut_t);
        placements.push(SmartTransitionPlacement {
            transition_id: tr_id,
            after_clip_index: after_idx,
            kind: transition_kind_label(kind).to_string(),
            duration_sec: base_dur,
            at_sec: (cut_t * 100.0).round() / 100.0,
        });

        if is_docu
            && enable_l_cuts
            && let Some(raw_a) = project.video_track.get(after_idx)
            && !raw_a.mute
            && raw_a.volume > 0.05
            && raw_a.audio_lag_sec == 0.0
            && (raw_a.out_sec - raw_a.in_sec) >= 2.8
            && dur_b >= 2.0
        {
            let clip_id = raw_a.id.clone();
            let lead = raw_a.audio_lead_sec;
            if project.set_clip_audio_overlap(&clip_id, lead, 0.75).is_ok() {
                l_cuts_applied += 1;
            }
        }
    }

    Ok(SmartTransitionReport {
        genre: genre.as_str().to_string(),
        transitions_added: placements.len(),
        l_cuts_applied,
        skipped_existing,
        placements,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoSfxPlacement {
    pub sfx_id: String,
    pub kind: String,
    pub at_sec: f64,
    pub gain_db: f32,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoSfxReport {
    pub sfx_dir: String,
    pub added_count: usize,
    pub skipped_existing: usize,
    pub placements: Vec<AutoSfxPlacement>,
}

/// Automatically places restrained, hit-point-aligned procedural CC0 SFX on major act/source cuts.
/// Idempotent: skips any cut that already has an SFX clip within `±0.75s`.
pub fn auto_sfx_project(
    project: &mut TimelineProject,
    sfx_dir: &Path,
    genre: DirectorGenre,
    max_hits: usize,
) -> Result<AutoSfxReport, RenderError> {
    fs::create_dir_all(sfx_dir)?;
    let soft_path = sfx_dir.join("sfx_cinema_whoosh_soft.wav");
    if !soft_path.exists() {
        synthesize_cinema_sfx(sfx_dir).map_err(|e| RenderError::Probe(e.to_string()))?;
    }

    let insp = project.inspect();
    let total_dur = project.total_duration_sec();
    if insp.video_clips.len() < 2 || total_dur < 3.0 {
        return Ok(AutoSfxReport {
            sfx_dir: sfx_dir.to_string_lossy().to_string(),
            added_count: 0,
            skipped_existing: 0,
            placements: Vec::new(),
        });
    }

    // Prioritize source/act-change cuts first, then remaining internal cuts.
    let mut act_cuts: Vec<f64> = Vec::new();
    let mut other_cuts: Vec<f64> = Vec::new();
    for i in 1..insp.video_clips.len() {
        let t = insp.video_clips[i].timeline_start_sec;
        if t < 1.2 || t > total_dur - 1.0 {
            continue;
        }
        if insp.video_clips[i].source != insp.video_clips[i - 1].source {
            act_cuts.push(t);
        } else {
            other_cuts.push(t);
        }
    }
    act_cuts.extend(other_cuts);

    let cap = max_hits.clamp(1, 8);
    let mut selected: Vec<f64> = Vec::new();
    for t in act_cuts {
        if selected.len() >= cap {
            break;
        }
        if selected.iter().all(|&prev| (prev - t).abs() >= 3.2) {
            selected.push(t);
        }
    }
    selected.sort_by(|a, b| a.total_cmp(b));

    let mut placements = Vec::new();
    let mut skipped_existing = 0_usize;
    let is_hype = matches!(genre, DirectorGenre::HypeMontage | DirectorGenre::Tvc);

    for (idx, t) in selected.into_iter().enumerate() {
        let already_covered = project
            .sfx_track
            .iter()
            .any(|s| (s.at_sec - t).abs() <= 0.75);
        if already_covered {
            skipped_existing += 1;
            continue;
        }
        let (filename, kind, gain_db) = if is_hype {
            match idx {
                0 => ("sfx_cinema_whoosh_heavy.wav", "whoosh_heavy", -15.0_f32),
                1 => ("sfx_cinema_sub_drop_01.wav", "sub_drop", -16.5_f32),
                k if k % 2 == 0 => ("sfx_cinema_whoosh_soft.wav", "whoosh_soft", -15.5_f32),
                _ => ("sfx_cinema_whoosh_heavy.wav", "whoosh_heavy", -15.5_f32),
            }
        } else {
            ("sfx_cinema_whoosh_soft.wav", "whoosh_soft", -20.0_f32)
        };
        let wav_path = sfx_dir.join(filename);
        let hit_sec = analyze_wav(&wav_path)
            .map(|m| m.hit_point_sec)
            .unwrap_or(0.15);
        let src_str = wav_path.to_string_lossy().to_string();
        let sfx_id = project
            .add_sfx(&src_str, t, hit_sec, 0.0, None, gain_db, None)
            .map_err(|e| RenderError::Timeline(e.to_string()))?;
        placements.push(AutoSfxPlacement {
            sfx_id,
            kind: kind.to_string(),
            at_sec: (t * 100.0).round() / 100.0,
            gain_db,
            path: src_str,
        });
    }

    Ok(AutoSfxReport {
        sfx_dir: sfx_dir.to_string_lossy().to_string(),
        added_count: placements.len(),
        skipped_existing,
        placements,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FramingBarsReport {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub crop_w: u32,
    pub crop_h: u32,
    pub crop_x: u32,
    pub crop_y: u32,
    pub horizontal_bar_ratio: f64,
    pub vertical_bar_ratio: f64,
    pub has_pillarbox: bool,
    pub has_letterbox: bool,
    pub samples: usize,
    pub recommended_crop: Option<String>,
}

/// Samples frames with FFmpeg `cropdetect=24:2:0` to detect baked pillarbox/letterbox bars.
pub fn detect_framing_bars(
    media: &Path,
    sample_sec: f64,
) -> Result<FramingBarsReport, RenderError> {
    if !media.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            media.display()
        )));
    }
    ensure_ffmpeg()?;
    let info = probe_media(media)?;
    let full_w = info
        .width
        .filter(|&w| w > 0)
        .ok_or_else(|| RenderError::Probe("media has no video stream width".to_string()))?;
    let full_h = info
        .height
        .filter(|&h| h > 0)
        .ok_or_else(|| RenderError::Probe("media has no video stream height".to_string()))?;
    let dur = info.duration_sec.max(0.5);
    let span = sample_sec.clamp(0.5, 10.0).min(dur);
    let start = if dur > span + 1.0 {
        ((dur - span) * 0.25).max(0.0)
    } else {
        0.0
    };

    let args = vec![
        "-v".to_string(),
        "info".to_string(),
        "-ss".to_string(),
        format!("{start:.2}"),
        "-t".to_string(),
        format!("{span:.2}"),
        "-i".to_string(),
        media.to_string_lossy().to_string(),
        "-vf".to_string(),
        "cropdetect=24:2:0".to_string(),
        "-an".to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];
    let out = run_command("ffmpeg", &args)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        return Err(RenderError::CommandFailed {
            program: "ffmpeg".to_string(),
            code: out.status.code(),
            stderr,
        });
    }

    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut ws = Vec::new();
    let mut hs = Vec::new();
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for line in stderr.lines() {
        if let Some(pos) = line.rfind("crop=") {
            let tail = &line[pos + 5..];
            let token = tail.split_whitespace().next().unwrap_or("");
            let parts: Vec<&str> = token.split(':').collect();
            if parts.len() == 4
                && let (Ok(w), Ok(h), Ok(x), Ok(y)) = (
                    parts[0].parse::<u32>(),
                    parts[1].parse::<u32>(),
                    parts[2].parse::<u32>(),
                    parts[3].parse::<u32>(),
                )
                && w > 0
                && h > 0
            {
                ws.push(w);
                hs.push(h);
                xs.push(x);
                ys.push(y);
            }
        }
    }

    let samples = ws.len();
    let (crop_w, crop_h, crop_x, crop_y) = if samples == 0 {
        (full_w, full_h, 0, 0)
    } else {
        ws.sort_unstable();
        hs.sort_unstable();
        xs.sort_unstable();
        ys.sort_unstable();
        let mid = samples / 2;
        (ws[mid].min(full_w), hs[mid].min(full_h), xs[mid], ys[mid])
    };

    let h_ratio = (1.0 - crop_w as f64 / full_w as f64).max(0.0);
    let v_ratio = (1.0 - crop_h as f64 / full_h as f64).max(0.0);
    let has_pillarbox = h_ratio >= 0.14;
    let has_letterbox = v_ratio >= 0.14;
    let recommended_crop = if has_pillarbox || has_letterbox {
        Some(format!("{crop_w}:{crop_h}:{crop_x}:{crop_y}"))
    } else {
        None
    };

    Ok(FramingBarsReport {
        path: media.to_string_lossy().to_string(),
        width: full_w,
        height: full_h,
        crop_w,
        crop_h,
        crop_x,
        crop_y,
        horizontal_bar_ratio: (h_ratio * 1000.0).round() / 1000.0,
        vertical_bar_ratio: (v_ratio * 1000.0).round() / 1000.0,
        has_pillarbox,
        has_letterbox,
        samples,
        recommended_crop,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GifExportOptions {
    pub start_sec: f64,
    pub duration_sec: f64,
    pub width: u32,
    pub fps: u32,
}

impl Default for GifExportOptions {
    fn default() -> Self {
        Self {
            start_sec: 0.0,
            duration_sec: 3.5,
            width: 480,
            fps: 12,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GifExportReport {
    pub output_path: String,
    pub format: String,
    pub width: u32,
    pub fps: u32,
    pub start_sec: f64,
    pub duration_sec: f64,
    pub size_bytes: u64,
}

/// Exports a short, crisp animated social teaser (`palettegen`+`paletteuse` `.gif` or animated `.webp`).
pub fn export_animated_preview(
    media: &Path,
    output: &Path,
    opts: &GifExportOptions,
) -> Result<GifExportReport, RenderError> {
    if !media.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            media.display()
        )));
    }
    ensure_ffmpeg()?;
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let start = opts.start_sec.max(0.0);
    let dur = opts.duration_sec.clamp(0.5, 15.0);
    let width = opts.width.clamp(160, 1080);
    let fps = opts.fps.clamp(5, 24);
    let is_webp = output
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("webp"));

    let mut args = vec![
        "-v".to_string(),
        "error".to_string(),
        "-ss".to_string(),
        format!("{start:.3}"),
        "-t".to_string(),
        format!("{dur:.3}"),
        "-i".to_string(),
        media.to_string_lossy().to_string(),
    ];

    if is_webp {
        args.extend([
            "-vf".to_string(),
            format!("fps={fps},scale={width}:-2:flags=lanczos"),
            "-an".to_string(),
            "-c:v".to_string(),
            "libwebp_anim".to_string(),
            "-loop".to_string(),
            "0".to_string(),
            "-q:v".to_string(),
            "75".to_string(),
            "-y".to_string(),
            output.to_string_lossy().to_string(),
        ]);
    } else {
        args.extend([
            "-vf".to_string(),
            format!(
                "fps={fps},scale={width}:-2:flags=lanczos,split[s0][s1];[s0]palettegen=stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=3"
            ),
            "-an".to_string(),
            "-loop".to_string(),
            "0".to_string(),
            "-y".to_string(),
            output.to_string_lossy().to_string(),
        ]);
    }

    let out = run_command("ffmpeg", &args)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        return Err(RenderError::CommandFailed {
            program: "ffmpeg".to_string(),
            code: out.status.code(),
            stderr,
        });
    }

    let size_bytes = fs::metadata(output).map(|m| m.len()).unwrap_or(0);
    Ok(GifExportReport {
        output_path: output.to_string_lossy().to_string(),
        format: if is_webp { "webp" } else { "gif" }.to_string(),
        width,
        fps,
        start_sec: (start * 100.0).round() / 100.0,
        duration_sec: (dur * 100.0).round() / 100.0,
        size_bytes,
    })
}
