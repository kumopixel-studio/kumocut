use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use image::{Rgba, RgbaImage};
use kumocut_assets::{analyze_wav, synthesize_cinema_sfx};
use kumocut_timeline::{TimelineProject, TransitionKind};

use crate::director::DirectorGenre;
use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoryboardShot {
    pub index: usize,
    pub clip_id: String,
    pub source_name: String,
    pub timeline_start_sec: f64,
    pub timeline_end_sec: f64,
    pub duration_sec: f64,
    pub in_sec: f64,
    pub out_sec: f64,
    pub motion: String,
    pub speed: f64,
    pub transition_after: Option<String>,
    pub sfx_at_cut: Option<String>,
    pub subtitle_snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoryboardSheetReport {
    pub project_name: String,
    pub total_duration_sec: f64,
    pub shot_count: usize,
    pub cols: u32,
    pub rows: u32,
    pub sheet_png_path: String,
    pub markdown_path: String,
    pub shots: Vec<StoryboardShot>,
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 6, 8, 16, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [6, 8, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 12],
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 18, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 27, 17],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '#' => [10, 10, 31, 10, 31, 10, 10],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        ':' => [0, 12, 12, 0, 12, 12, 0],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '/' => [1, 2, 2, 4, 8, 8, 16],
        '|' => [4, 4, 4, 4, 4, 4, 4],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        ' ' => [0, 0, 0, 0, 0, 0, 0],
        _ => [0, 0, 14, 14, 14, 0, 0],
    }
}

fn draw_text_5x7(
    img: &mut RgbaImage,
    x0: u32,
    y0: u32,
    text: &str,
    color: Rgba<u8>,
    scale: u32,
    max_w: u32,
) {
    let sc = scale.max(1);
    let step = 6 * sc;
    let img_w = img.width();
    let img_h = img.height();
    let mut cx = x0;
    for ch in text.chars() {
        if cx + 5 * sc > x0 + max_w || cx + 5 * sc > img_w {
            break;
        }
        let rows = glyph_5x7(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5_u32 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    for sy in 0..sc {
                        for sx in 0..sc {
                            let px = cx + rx * sc + sx;
                            let py = y0 + ry as u32 * sc + sy;
                            if px < img_w && py < img_h {
                                img.put_pixel(px, py, color);
                            }
                        }
                    }
                }
            }
        }
        cx += step;
    }
}

/// Exports a dark-studio multi-shot visual storyboard PNG contact sheet and a Markdown shot-list table.
pub fn export_project_storyboard(
    project: &TimelineProject,
    out_dir: &Path,
    cols: u32,
    tile_width: u32,
) -> Result<StoryboardSheetReport, RenderError> {
    fs::create_dir_all(out_dir)?;
    ensure_ffmpeg()?;
    let insp = project.inspect();
    if insp.video_clips.is_empty() {
        return Err(RenderError::Probe(
            "project has no video clips for storyboard export".to_string(),
        ));
    }

    let tile_count = insp.video_clips.len().min(24);
    let eff_cols = cols.clamp(1, 6).min(tile_count as u32);
    let rows = (tile_count as u32).div_ceil(eff_cols);
    let tw = tile_width.clamp(160, 480);
    let raw_th = (tw as f64 * project.canvas.height as f64 / project.canvas.width.max(1) as f64)
        .round() as u32;
    let th = (raw_th.max(90) / 2) * 2;
    let strip_h = 26_u32;
    let margin = 12_u32;
    let gutter = 12_u32;
    let header_h = 34_u32;

    let canvas_w = margin * 2 + eff_cols * tw + (eff_cols - 1) * gutter;
    let canvas_h = header_h + margin * 2 + rows * (th + strip_h) + (rows - 1) * gutter;
    let bg = Rgba([13, 17, 25, 255]);
    let card_bg = Rgba([21, 27, 39, 255]);
    let border = Rgba([45, 58, 79, 255]);
    let amber = Rgba([245, 158, 11, 255]);
    let fg = Rgba([235, 240, 248, 255]);
    let muted = Rgba([162, 176, 198, 255]);
    let mut canvas = RgbaImage::from_pixel(canvas_w, canvas_h, bg);

    let total_dur = project.total_duration_sec();
    let header_txt = format!(
        "KUMOCUT STORYBOARD | {} | {} SHOTS | {:.1}S",
        project.name.to_ascii_uppercase(),
        insp.video_clips.len(),
        total_dur
    );
    draw_text_5x7(
        &mut canvas,
        margin,
        12,
        &header_txt,
        fg,
        2,
        canvas_w.saturating_sub(margin * 2),
    );

    let frame_bytes = (tw * th * 3) as usize;
    let mut shots = Vec::with_capacity(insp.video_clips.len());

    for (i, clip) in insp.video_clips.iter().enumerate() {
        let raw_clip = project.video_track.get(i);
        let in_sec = raw_clip.map(|c| c.in_sec).unwrap_or(clip.in_sec);
        let out_sec = raw_clip.map(|c| c.out_sec).unwrap_or(clip.out_sec);
        let motion = raw_clip
            .map(|c| format!("{:?}", c.motion))
            .unwrap_or_else(|| "None".to_string());
        let speed = raw_clip.map(|c| c.speed).unwrap_or(1.0);
        let source_name = Path::new(&clip.source)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&clip.source)
            .to_string();
        let transition_after = project
            .transitions
            .iter()
            .find(|t| t.after_clip_index == i)
            .map(|t| format!("{:?} ({:.2}s)", t.kind, t.duration_sec));
        let sfx_at_cut = project
            .sfx_track
            .iter()
            .find(|s| (s.at_sec - clip.timeline_start_sec).abs() <= 0.45)
            .map(|s| {
                Path::new(&s.source)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("sfx")
                    .to_string()
            });
        let subtitle_snippet = project
            .subtitle_track
            .iter()
            .find(|s| s.start_sec < clip.timeline_end_sec && s.end_sec > clip.timeline_start_sec)
            .map(|s| s.text.chars().take(48).collect::<String>());

        let dur = (clip.timeline_end_sec - clip.timeline_start_sec).max(0.0);
        shots.push(StoryboardShot {
            index: i + 1,
            clip_id: clip.id.clone(),
            source_name: source_name.clone(),
            timeline_start_sec: (clip.timeline_start_sec * 100.0).round() / 100.0,
            timeline_end_sec: (clip.timeline_end_sec * 100.0).round() / 100.0,
            duration_sec: (dur * 100.0).round() / 100.0,
            in_sec: (in_sec * 100.0).round() / 100.0,
            out_sec: (out_sec * 100.0).round() / 100.0,
            motion,
            speed: (speed * 100.0).round() / 100.0,
            transition_after,
            sfx_at_cut,
            subtitle_snippet,
        });

        if i >= tile_count {
            continue;
        }
        let col = i as u32 % eff_cols;
        let row = i as u32 / eff_cols;
        let ox = margin + col * (tw + gutter);
        let oy = header_h + margin + row * (th + strip_h + gutter);

        // Fill tile & caption background
        for y in 0..(th + strip_h) {
            for x in 0..tw {
                canvas.put_pixel(ox + x, oy + y, card_bg);
            }
        }

        // Decode midpoint frame
        let mid = in_sec + (out_sec - in_sec).max(0.0) * 0.5;
        let src_path = Path::new(&clip.source);
        if src_path.exists()
            && let Ok(out) = run_command(
                "ffmpeg",
                &[
                    "-v".to_string(),
                    "error".to_string(),
                    "-ss".to_string(),
                    format!("{mid:.3}"),
                    "-i".to_string(),
                    clip.source.clone(),
                    "-vf".to_string(),
                    format!(
                        "scale={tw}:{th}:force_original_aspect_ratio=decrease,pad={tw}:{th}:(ow-iw)/2:(oh-ih)/2:color=0x0D1119"
                    ),
                    "-frames:v".to_string(),
                    "1".to_string(),
                    "-f".to_string(),
                    "rawvideo".to_string(),
                    "-pix_fmt".to_string(),
                    "rgb24".to_string(),
                    "-".to_string(),
                ],
            )
            && out.stdout.len() >= frame_bytes
        {
            let rgb = &out.stdout[..frame_bytes];
            for y in 0..th {
                for x in 0..tw {
                    let idx = ((y * tw + x) * 3) as usize;
                    canvas.put_pixel(
                        ox + x,
                        oy + y,
                        Rgba([rgb[idx], rgb[idx + 1], rgb[idx + 2], 255]),
                    );
                }
            }
        }

        // Amber vertical stripe for act/source changes
        let is_act_change = i == 0 || insp.video_clips[i - 1].source != clip.source;
        if is_act_change {
            for y in 0..th {
                for x in 0..4_u32.min(tw) {
                    canvas.put_pixel(ox + x, oy + y, amber);
                }
            }
        }

        // Crisp 1px card border
        for x in 0..tw {
            canvas.put_pixel(ox + x, oy, border);
            canvas.put_pixel(ox + x, oy + th + strip_h - 1, border);
        }
        for y in 0..(th + strip_h) {
            canvas.put_pixel(ox, oy + y, border);
            canvas.put_pixel(ox + tw - 1, oy + y, border);
        }

        // Shot label inside caption strip
        let label = format!(
            "#{:02} {} {:.1}-{:.1}S {}",
            i + 1,
            clip.id,
            clip.timeline_start_sec,
            clip.timeline_end_sec,
            source_name
        );
        draw_text_5x7(
            &mut canvas,
            ox + 6,
            oy + th + 6,
            &label,
            if is_act_change { fg } else { muted },
            2,
            tw.saturating_sub(12),
        );
    }

    let png_path = out_dir.join("storyboard_sheet.png");
    image::DynamicImage::ImageRgba8(canvas)
        .save(&png_path)
        .map_err(|e| RenderError::Probe(format!("failed to save storyboard PNG: {e}")))?;

    let mut md = format!(
        "# Storyboard — {}\n\n- **Total Duration**: {:.2}s\n- **Shots**: {}\n- **Contact Sheet**: `storyboard_sheet.png`\n\n| # | ID | Timeline | Source | Trim | Dur | Motion | Transition | SFX | Subtitle |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
        project.name,
        total_dur,
        shots.len()
    );
    for s in &shots {
        let tr = s.transition_after.as_deref().unwrap_or("-");
        let sfx = s.sfx_at_cut.as_deref().unwrap_or("-");
        let sub = s
            .subtitle_snippet
            .as_deref()
            .unwrap_or("-")
            .replace('|', "/");
        md.push_str(&format!(
            "| {:02} | `{}` | {:.2}–{:.2}s | `{}` | {:.2}–{:.2}s | {:.2}s | {} | {} | {} | {} |\n",
            s.index,
            s.clip_id,
            s.timeline_start_sec,
            s.timeline_end_sec,
            s.source_name,
            s.in_sec,
            s.out_sec,
            s.duration_sec,
            s.motion,
            tr,
            sfx,
            sub
        ));
    }
    let md_path = out_dir.join("storyboard.md");
    fs::write(&md_path, md)?;

    Ok(StoryboardSheetReport {
        project_name: project.name.clone(),
        total_duration_sec: (total_dur * 100.0).round() / 100.0,
        shot_count: shots.len(),
        cols: eff_cols,
        rows,
        sheet_png_path: png_path.to_string_lossy().to_string(),
        markdown_path: md_path.to_string_lossy().to_string(),
        shots,
    })
}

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

    if !placements.is_empty() {
        crate::grade::clamp_tracks_to_timeline_duration(project);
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
