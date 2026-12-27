use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use image::{Rgba, RgbaImage};
use kumocut_assets::{analyze_wav, synthesize_cinema_sfx, synthesize_starter_sfx};
use kumocut_timeline::{
    AudioBedKind, ClipMotion, EasingKind, EffectKind, FancyCaptionPreset, FitMode, Keyframe,
    KeyframeProperty, SubtitlePosition, TimelineProject, TransitionKind, VectorOverlayKind,
    VideoClip, WeChatTheme,
};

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoChapterItem {
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub title: String,
    pub source_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoChaptersReport {
    pub chapters_added: usize,
    pub markers_added: usize,
    pub chapter_bars_added: usize,
    pub chapters_text: String,
    pub chapters: Vec<AutoChapterItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualProfileReport {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub duration_sec: f64,
    pub aspect_label: String,
    pub has_pillarbox: bool,
    pub has_letterbox: bool,
    pub recommended_crop: Option<String>,
    pub mean_luma: f64,
    pub contrast: f64,
    pub motion_score: f64,
    pub lighting_mood: String,
    pub camera_style: String,
    pub face_detected: bool,
    #[serde(default)]
    pub has_baked_text: bool,
    #[serde(default)]
    pub baked_text_zone: Option<String>,
    pub recommended_fit: String,
    pub recommended_look: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakedTextReport {
    pub path: String,
    pub samples_checked: usize,
    pub hit_count: usize,
    pub likely_has_baked_text: bool,
    pub confidence: f64,
    pub dominant_zone: Option<String>,
    pub sample_hits_sec: Vec<f64>,
    pub recommendation: String,
}

/// Samples frames across `15%..85%` of a video to flag burned-in subtitles or lower-third chyrons
/// in `lower_left`, `lower_center`, or `lower_right` before editing.
pub fn detect_media_baked_text(
    media: &Path,
    samples: usize,
) -> Result<BakedTextReport, RenderError> {
    if !media.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            media.display()
        )));
    }
    ensure_ffmpeg()?;
    let info = probe_media(media)?;
    let dur = info.duration_sec.max(0.2);
    let n = samples.clamp(2, 8);
    let mut checked = 0_usize;
    let mut hit_count = 0_usize;
    let mut max_score = 0.0_f32;
    let mut sample_hits_sec = Vec::new();
    let mut zone_counts: HashMap<&'static str, usize> = HashMap::new();

    let mut sample_ts: Vec<f64> = Vec::with_capacity(n);
    if dur >= 25.0 {
        sample_ts.push((dur * 0.045).clamp(4.0, 13.5).min((dur - 0.05).max(0.0)));
        let body = n.saturating_sub(1);
        for i in 0..body {
            let frac = 0.20 + (0.65 * i as f64) / (body.saturating_sub(1).max(1) as f64);
            sample_ts.push((dur * frac).min((dur - 0.05).max(0.0)));
        }
    } else {
        for i in 0..n {
            let frac = 0.15 + (0.70 * i as f64) / (n.saturating_sub(1).max(1) as f64);
            sample_ts.push((dur * frac).min((dur - 0.05).max(0.0)));
        }
    }

    let is_portrait = info.height > info.width;
    for t in sample_ts {
        if let Ok((rgba, fw, fh)) =
            crate::storyboard::extract_native_aspect_rgba_frame(media, t, is_portrait)
        {
            checked += 1;
            let (hit, score, zone) = crate::storyboard::detect_baked_text_zone(&rgba, fw, fh);
            if hit {
                hit_count += 1;
                sample_hits_sec.push((t * 100.0).round() / 100.0);
                *zone_counts.entry(zone).or_insert(0) += 1;
                if score > max_score {
                    max_score = score;
                }
            } else if score > max_score && hit_count == 0 {
                max_score = score;
            }
        }
    }

    let dominant_zone = zone_counts
        .into_iter()
        .max_by_key(|&(_, cnt)| cnt)
        .map(|(z, _)| z.to_string());
    let likely_has_baked_text = hit_count >= 1 && (hit_count * 2 >= checked || max_score >= 0.45);
    let confidence = if checked == 0 {
        0.0
    } else if likely_has_baked_text {
        ((max_score as f64).max(hit_count as f64 / checked as f64)).clamp(0.0, 1.0)
    } else {
        (max_score as f64 * 0.4).clamp(0.0, 1.0)
    };
    let recommendation = if likely_has_baked_text {
        "Trim clean non-text segment, crop out lower-third chyron, or substitute a clean clip before editing."
            .to_string()
    } else {
        "No baked subtitles or lower-third chyrons detected.".to_string()
    };

    Ok(BakedTextReport {
        path: media.to_string_lossy().to_string(),
        samples_checked: checked,
        hit_count,
        likely_has_baked_text,
        confidence: (confidence * 100.0).round() / 100.0,
        dominant_zone,
        sample_hits_sec,
        recommendation,
    })
}

fn humanize_stem(source: &str) -> String {
    let stem = Path::new(source)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Scene");
    let words: Vec<String> = stem
        .split(['_', '-'])
        .filter(|w| {
            !w.is_empty()
                && !w.eq_ignore_ascii_case("cc0")
                && !w.eq_ignore_ascii_case("mp4")
                && !w.eq_ignore_ascii_case("final")
        })
        .map(|w| {
            let mut ch = w.chars();
            match ch.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + ch.as_str(),
                None => String::new(),
            }
        })
        .collect();
    let joined = if words.is_empty() {
        stem.to_string()
    } else {
        words.join(" ")
    };
    joined.chars().take(28).collect()
}

fn fmt_mmss(sec: f64) -> String {
    let s = sec.max(0.0).floor() as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AmbienceDuckClipItem {
    pub clip_id: String,
    pub keyframes_written: usize,
    pub preserved_tail_fade: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AmbienceDuckReport {
    pub speech_spans_merged: usize,
    pub clips_updated: usize,
    pub skipped_existing: usize,
    pub keyframes_written: usize,
    pub speech_duck_db: f64,
    pub min_breath_sec: f64,
    pub items: Vec<AmbienceDuckClipItem>,
}

/// Writes smooth, idempotent clip-local `VolumeDb` ducking keyframes on unmuted video clips
/// under active speech spans (from subtitles or `Voiceover` audio beds), letting native
/// ambience breathe back up in pauses `>= min_breath_sec` while preserving closing tail fades.
pub fn duck_clip_ambience_for_voiceover(
    project: &mut TimelineProject,
    speech_duck_db: f64,
    min_breath_sec: f64,
) -> AmbienceDuckReport {
    let duck_db = speech_duck_db.clamp(-24.0, -1.0);
    let min_breath = min_breath_sec.clamp(0.25, 3.0);
    let ramp = 0.22_f64;
    let total_dur = project.total_duration_sec();

    let mut raw_spans: Vec<(f64, f64)> = project
        .subtitle_track
        .iter()
        .filter(|s| s.end_sec > s.start_sec + 0.05)
        .map(|s| (s.start_sec.max(0.0), s.end_sec))
        .collect();
    if raw_spans.is_empty() {
        raw_spans = project
            .audio_beds
            .iter()
            .filter(|b| b.kind == AudioBedKind::Voiceover)
            .filter_map(|b| {
                let end = b.end_sec.unwrap_or(total_dur);
                (end > b.start_sec + 0.05).then_some((b.start_sec.max(0.0), end))
            })
            .collect();
    }
    raw_spans.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (s, e) in raw_spans {
        if let Some(last) = merged.last_mut()
            && s - last.1 < min_breath
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }

    let insp = project.inspect();
    let mut clips_updated = 0_usize;
    let mut skipped_existing = 0_usize;
    let mut keyframes_written = 0_usize;
    let mut items = Vec::new();

    for (i, insp_clip) in insp.video_clips.iter().enumerate() {
        let Some(raw) = project.video_track.get_mut(i) else {
            continue;
        };
        let dur = (insp_clip.timeline_end_sec - insp_clip.timeline_start_sec).max(0.0);
        if raw.mute || raw.volume <= 0.01 || dur < 0.4 || merged.is_empty() {
            continue;
        }
        let c_start = insp_clip.timeline_start_sec;
        let c_end = insp_clip.timeline_end_sec;
        let local_spans: Vec<(f64, f64)> = merged
            .iter()
            .filter_map(|&(s, e)| {
                let ls = (s - c_start).max(0.0);
                let le = (e - c_start).min(dur);
                (e > c_start + 0.03 && s < c_end - 0.03 && le > ls + 0.05).then_some((ls, le))
            })
            .collect();
        if local_spans.is_empty() {
            continue;
        }

        let mut old_vol_kfs: Vec<Keyframe> = raw
            .keyframes
            .iter()
            .filter(|k| k.property == KeyframeProperty::VolumeDb)
            .cloned()
            .collect();
        old_vol_kfs.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));

        let tail_fade: Option<(f64, f64, f64)> = if old_vol_kfs.len() >= 2 {
            let last = &old_vol_kfs[old_vol_kfs.len() - 1];
            let prev = &old_vol_kfs[old_vol_kfs.len() - 2];
            if last.value <= -3.0
                && last.time_sec >= dur - 0.15
                && prev.time_sec >= (dur - 2.2).max(0.0)
                && prev.value > last.value + 2.0
            {
                Some((prev.time_sec, last.time_sec.min(dur), last.value))
            } else {
                None
            }
        } else {
            None
        };

        let speech_env_db = |t: f64| -> f64 {
            let mut db = 0.0_f64;
            for &(ls, le) in &local_spans {
                let span_db = if t >= ls && t <= le {
                    duck_db
                } else if t >= ls - ramp && t < ls {
                    let u = ((t - (ls - ramp)) / ramp).clamp(0.0, 1.0);
                    u * duck_db
                } else if t > le && t <= le + ramp {
                    let u = ((le + ramp - t) / ramp).clamp(0.0, 1.0);
                    u * duck_db
                } else {
                    0.0
                };
                if span_db < db {
                    db = span_db;
                }
            }
            db
        };

        let tail_db = |t: f64| -> f64 {
            if let Some((fs, fe, fdb)) = tail_fade
                && t > fs
            {
                let u = ((t - fs) / (fe - fs).max(0.05)).clamp(0.0, 1.0);
                u * fdb
            } else {
                0.0
            }
        };

        let mut cand_ts: Vec<f64> = vec![0.0, dur];
        for &(ls, le) in &local_spans {
            cand_ts.push((ls - ramp).max(0.0));
            cand_ts.push(ls);
            cand_ts.push(le);
            cand_ts.push((le + ramp).min(dur));
        }
        if let Some((fs, fe, _)) = tail_fade {
            cand_ts.push(fs.clamp(0.0, dur));
            cand_ts.push(fe.clamp(0.0, dur));
        }
        cand_ts.sort_by(|a, b| a.total_cmp(b));

        let mut pts: Vec<(f64, f64)> = Vec::new();
        for t in cand_ts {
            let tc = ((t.clamp(0.0, dur)) * 1000.0).round() / 1000.0;
            let val = ((speech_env_db(tc).min(tail_db(tc))) * 100.0).round() / 100.0;
            if let Some(last) = pts.last_mut()
                && (tc - last.0).abs() <= 0.03
            {
                last.1 = last.1.min(val);
            } else {
                pts.push((tc, val));
            }
        }

        let last_idx = pts.len().saturating_sub(1);
        let new_kfs: Vec<Keyframe> = pts
            .into_iter()
            .enumerate()
            .map(|(ki, (t, v))| Keyframe {
                time_sec: t,
                property: KeyframeProperty::VolumeDb,
                value: v,
                easing: if tail_fade.is_some() && ki == last_idx {
                    EasingKind::EaseOut
                } else {
                    EasingKind::Linear
                },
            })
            .collect();

        let is_same = old_vol_kfs.len() == new_kfs.len()
            && old_vol_kfs.iter().zip(new_kfs.iter()).all(|(a, b)| {
                (a.time_sec - b.time_sec).abs() <= 0.03 && (a.value - b.value).abs() <= 0.1
            });
        if is_same {
            skipped_existing += 1;
            continue;
        }

        raw.keyframes
            .retain(|k| k.property != KeyframeProperty::VolumeDb);
        let written = new_kfs.len();
        raw.keyframes.extend(new_kfs);
        raw.keyframes
            .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        clips_updated += 1;
        keyframes_written += written;
        items.push(AmbienceDuckClipItem {
            clip_id: raw.id.clone(),
            keyframes_written: written,
            preserved_tail_fade: tail_fade.is_some(),
        });
    }

    AmbienceDuckReport {
        speech_spans_merged: merged.len(),
        clips_updated,
        skipped_existing,
        keyframes_written,
        speech_duck_db: duck_db,
        min_breath_sec: min_breath,
        items,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechCutAdjustment {
    pub clip_index: usize,
    pub clip_id: String,
    pub old_cut_sec: f64,
    pub new_cut_sec: f64,
    pub shift_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechCutAlignReport {
    pub candidate_pauses: usize,
    pub aligned_count: usize,
    pub skipped_already_aligned: usize,
    pub adjustments: Vec<SpeechCutAdjustment>,
}

/// Gently nudges internal video cut points onto nearby sentence-end or speech-pause boundaries
/// derived from `subtitle_track`, symmetrically slipping `(clip_a.out_sec, clip_b.in_sec)`
/// when handle headroom allows so total timeline duration stays locked.
pub fn align_cuts_to_speech(
    project: &mut TimelineProject,
    max_shift_sec: f64,
) -> Result<SpeechCutAlignReport, RenderError> {
    let mut subs: Vec<_> = project.subtitle_track.iter().collect();
    subs.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

    let mut primary = Vec::new();
    let mut secondary = Vec::new();
    for (idx, sub) in subs.iter().enumerate() {
        let trimmed = sub.text.trim();
        let is_sent_end = trimmed.ends_with(['。', '！', '？', '.', '!', '?']);
        let gap_next = subs
            .get(idx + 1)
            .map(|n| n.start_sec - sub.end_sec)
            .unwrap_or(1.0);
        if is_sent_end || gap_next >= 0.28 {
            primary.push(sub.end_sec + 0.06);
        } else {
            secondary.push(sub.end_sec + 0.04);
        }
    }
    let candidate_pauses = primary.len() + secondary.len();
    if project.video_track.len() < 2 || candidate_pauses == 0 {
        return Ok(SpeechCutAlignReport {
            candidate_pauses,
            aligned_count: 0,
            skipped_already_aligned: 0,
            adjustments: Vec::new(),
        });
    }

    let max_shift = max_shift_sec.clamp(0.15, 2.5);
    let mut src_durs: HashMap<String, f64> = HashMap::new();
    for clip in &project.video_track {
        if !src_durs.contains_key(&clip.source) {
            let ext = Path::new(&clip.source)
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let d = if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") {
                0.0
            } else {
                probe_media(Path::new(&clip.source))
                    .map(|info| info.duration_sec)
                    .unwrap_or(0.0)
            };
            src_durs.insert(clip.source.clone(), d);
        }
    }

    let mut adjustments = Vec::new();
    let mut skipped_already_aligned = 0_usize;

    let n_cuts = project.video_track.len() - 1;
    for i in 0..n_cuts {
        let insp = project.inspect();
        let cut_t = insp.video_clips[i + 1].timeline_start_sec;
        let target = primary
            .iter()
            .copied()
            .filter(|&t| (t - cut_t).abs() <= max_shift)
            .min_by(|a, b| (a - cut_t).abs().total_cmp(&(b - cut_t).abs()))
            .or_else(|| {
                secondary
                    .iter()
                    .copied()
                    .filter(|&t| (t - cut_t).abs() <= max_shift * 0.65)
                    .min_by(|a, b| (a - cut_t).abs().total_cmp(&(b - cut_t).abs()))
            });
        let Some(target_t) = target else {
            continue;
        };
        if (target_t - cut_t).abs() < 0.08 {
            skipped_already_aligned += 1;
            continue;
        }
        let delta = target_t - cut_t;

        let src_a = project.video_track[i].source.clone();
        let in_a = project.video_track[i].in_sec;
        let out_a = project.video_track[i].out_sec;
        let dur_a_src = src_durs.get(&src_a).copied().unwrap_or(0.0);

        let src_b = project.video_track[i + 1].source.clone();
        let in_b = project.video_track[i + 1].in_sec;
        let out_b = project.video_track[i + 1].out_sec;
        let dur_b_src = src_durs.get(&src_b).copied().unwrap_or(0.0);

        let no_sib_overlap = |skip_idx: usize, src: &str, cs: f64, ce: f64| -> bool {
            project.video_track.iter().enumerate().all(|(k, sib)| {
                if k == skip_idx || sib.source != src {
                    return true;
                }
                ce + 0.25 <= sib.in_sec || cs >= sib.out_sec + 0.25
            })
        };

        let new_out_a = out_a + delta;
        let a_ok = new_out_a - in_a >= 1.4
            && (dur_a_src <= 0.25 || new_out_a <= dur_a_src - 0.05)
            && (dur_a_src <= 0.25 || no_sib_overlap(i, &src_a, in_a, new_out_a));

        let new_in_b = in_b + delta;
        let b_ok = dur_b_src > 0.25
            && new_in_b >= 0.0
            && out_b - new_in_b >= 1.4
            && no_sib_overlap(i + 1, &src_b, new_in_b, out_b);

        if a_ok && b_ok {
            let na = (new_out_a * 100.0).round() / 100.0;
            let nb = (new_in_b * 100.0).round() / 100.0;
            let applied = ((na - out_a) * 100.0).round() / 100.0;
            let clip_id = project.video_track[i].id.clone();
            project.video_track[i].out_sec = na;
            project.video_track[i + 1].in_sec = nb;
            for kf in &mut project.video_track[i + 1].keyframes {
                kf.time_sec = ((kf.time_sec - applied).max(0.0) * 1000.0).round() / 1000.0;
            }
            adjustments.push(SpeechCutAdjustment {
                clip_index: i,
                clip_id,
                old_cut_sec: (cut_t * 100.0).round() / 100.0,
                new_cut_sec: ((cut_t + applied) * 100.0).round() / 100.0,
                shift_sec: applied,
            });
        } else {
            let max_out_a = if dur_a_src <= 0.25 {
                out_a + max_shift
            } else {
                let mut lim = (dur_a_src - 0.05).max(out_a);
                for (k, sib) in project.video_track.iter().enumerate() {
                    if k != i && sib.source == src_a && sib.in_sec >= out_a - 0.01 {
                        lim = lim.min((sib.in_sec - 0.25).max(out_a));
                    }
                }
                lim
            };
            let min_out_a = (in_a + 1.4).min(out_a);
            let clamped_out_a =
                ((out_a + delta).clamp(min_out_a, max_out_a) * 100.0).round() / 100.0;
            let applied = ((clamped_out_a - out_a) * 100.0).round() / 100.0;
            if applied.abs() >= 0.08
                && (dur_a_src <= 0.25 || no_sib_overlap(i, &src_a, in_a, clamped_out_a))
            {
                let clip_id = project.video_track[i].id.clone();
                project.video_track[i].out_sec = clamped_out_a;
                adjustments.push(SpeechCutAdjustment {
                    clip_index: i,
                    clip_id,
                    old_cut_sec: (cut_t * 100.0).round() / 100.0,
                    new_cut_sec: ((cut_t + applied) * 100.0).round() / 100.0,
                    shift_sec: applied,
                });
            }
        }
    }

    if !adjustments.is_empty() {
        crate::grade::clamp_tracks_to_timeline_duration(project);
    }

    Ok(SpeechCutAlignReport {
        candidate_pauses,
        aligned_count: adjustments.len(),
        skipped_already_aligned,
        adjustments,
    })
}

fn clean_chapter_title(raw: &str) -> String {
    let mut s = raw
        .replace("**", "")
        .replace(['\r', '\n'], " ")
        .trim()
        .trim_matches(['"', '\'', '“', '”', '‘', '’', '「', '」', '『', '』'])
        .trim()
        .to_string();

    let lead_fillers = [
        "我们可以",
        "我们看到",
        "就是说",
        "其实",
        "那么",
        "所以",
        "但是",
        "然后",
        "就是",
        "嗯",
        "啊",
        "哦",
        "呢",
        "那",
        "而",
    ];
    loop {
        let mut stripped = false;
        for f in lead_fillers {
            if let Some(rest) = s.strip_prefix(f) {
                let trimmed = rest.trim_start_matches(['，', ',', '、', ' ']).trim();
                if trimmed.chars().count() >= 3 {
                    s = trimmed.to_string();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }

    let is_ascii_only = s.is_ascii();
    let clause_seps = [
        '，', '。', '！', '？', '；', '：', '、', ',', '.', '!', '?', ';', ':',
    ];
    let first_clause = s
        .split(clause_seps)
        .map(str::trim)
        .find(|c| !c.is_empty())
        .unwrap_or(&s);
    let fc_len = first_clause.chars().count();
    s = if (!is_ascii_only && (3..=12).contains(&fc_len))
        || (is_ascii_only && (3..=24).contains(&fc_len))
    {
        first_clause.to_string()
    } else {
        let limit = if is_ascii_only { 24 } else { 12 };
        first_clause.chars().take(limit).collect::<String>()
    };

    let cjk_danglers = [
        '的', '了', '在', '着', '过', '地', '得', '和', '与', '或', '及', '把', '被', '将', '对',
        '向', '从', '是', '也', '都', '就', '而', '并', '但', '却', '吗', '呢', '吧', '啊', '呀',
    ];
    while s.chars().count() > 2 {
        if let Some(last) = s.chars().last()
            && cjk_danglers.contains(&last)
        {
            s.pop();
            s = s.trim_end().to_string();
        } else {
            break;
        }
    }

    if is_ascii_only {
        let en_stops = [
            "the", "a", "an", "of", "in", "on", "to", "and", "for", "with", "is", "are",
        ];
        let mut parts: Vec<&str> = s.split_whitespace().collect();
        while parts.len() > 2 {
            if let Some(last) = parts.last()
                && en_stops.contains(&last.to_ascii_lowercase().as_str())
            {
                parts.pop();
            } else {
                break;
            }
        }
        s = parts.join(" ");
    }

    s.trim().to_string()
}

/// Automatically derives logical act chapters from consecutive same-source runs,
/// adding idempotent timeline markers and optional cut-aligned `ChapterBar` overlays.
pub fn auto_generate_chapters(
    project: &mut TimelineProject,
    add_chapter_bar: bool,
    max_chapters: usize,
) -> Result<AutoChaptersReport, RenderError> {
    let insp = project.inspect();
    let total_dur = project.total_duration_sec();
    if insp.video_clips.is_empty() || total_dur <= 0.1 {
        return Ok(AutoChaptersReport {
            chapters_added: 0,
            markers_added: 0,
            chapter_bars_added: 0,
            chapters_text: String::new(),
            chapters: Vec::new(),
        });
    }

    // Group consecutive clips sharing the same source into acts.
    let mut acts: Vec<(f64, f64, String)> = Vec::new();
    for clip in &insp.video_clips {
        if let Some(last) = acts.last_mut()
            && last.2 == clip.source
        {
            last.1 = clip.timeline_end_sec;
        } else {
            acts.push((
                clip.timeline_start_sec,
                clip.timeline_end_sec,
                clip.source.clone(),
            ));
        }
    }

    // Single long source -> split evenly into 3 chapters if >= 9s.
    if acts.len() == 1 && total_dur >= 9.0 {
        let src = acts[0].2.clone();
        acts.clear();
        let step = total_dur / 3.0;
        for i in 0..3 {
            acts.push((i as f64 * step, (i + 1) as f64 * step, src.clone()));
        }
    }

    // Merge tiny <2.2s acts into neighbor when multiple acts exist.
    let mut i = 0_usize;
    while acts.len() > 1 && i < acts.len() {
        if acts[i].1 - acts[i].0 < 2.2 {
            let removed = acts.remove(i);
            if i == 0 {
                acts[0].0 = removed.0;
            } else {
                acts[i - 1].1 = removed.1;
                i = i.saturating_sub(1);
            }
        } else {
            i += 1;
        }
    }

    let cap = max_chapters.clamp(2, 8);
    while acts.len() > cap {
        let last = acts.pop().unwrap();
        if let Some(prev) = acts.last_mut() {
            prev.1 = last.1;
        }
    }

    let mut chapters: Vec<AutoChapterItem> = Vec::with_capacity(acts.len());
    for (idx, (s, e, src)) in acts.iter().enumerate() {
        let marker_title = project
            .markers
            .iter()
            .find(|m| (m.time_sec - s).abs() <= 1.5 && !m.label.trim().is_empty())
            .map(|m| m.label.trim().to_string());
        let sub_title = project
            .subtitle_track
            .iter()
            .find(|sub| sub.start_sec < *e && sub.end_sec > *s && !sub.text.trim().is_empty())
            .map(|sub| clean_chapter_title(&sub.text))
            .filter(|t| !t.is_empty());
        let raw_title = marker_title
            .or(sub_title.clone())
            .unwrap_or_else(|| humanize_stem(src));
        let title = if idx == acts.len() - 1 && raw_title == "第4幕 · 困境" {
            sub_title.unwrap_or_else(|| "第4幕 · 落点".to_string())
        } else {
            raw_title
        };
        let source_name = Path::new(src)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(src)
            .to_string();
        let start_sec = if idx == 0 {
            0.0
        } else {
            (*s * 100.0).round() / 100.0
        };
        let end_sec = (*e * 100.0).round() / 100.0;
        chapters.push(AutoChapterItem {
            index: idx + 1,
            start_sec,
            end_sec,
            title,
            source_name,
        });
    }

    let mut markers_added = 0_usize;
    for ch in &chapters {
        let exists = project
            .markers
            .iter()
            .any(|m| (m.time_sec - ch.start_sec).abs() <= 1.5);
        if !exists {
            let t = ch.start_sec.min((total_dur - 0.1).max(0.0));
            if project
                .add_marker(
                    t,
                    ch.title.clone(),
                    Some("#D6A35D".to_string()),
                    "ai",
                    Some("auto-generated chapter marker".to_string()),
                )
                .is_ok()
            {
                markers_added += 1;
            }
        }
    }

    let has_ch_bar = project
        .vector_overlays
        .iter()
        .any(|v| matches!(v.kind, VectorOverlayKind::ChapterBar { .. }));
    let mut chapter_bars_added = 0_usize;
    if add_chapter_bar && !has_ch_bar && chapters.len() >= 2 {
        let ch_titles: Vec<String> = chapters.iter().map(|c| c.title.clone()).collect();
        let ch_y = if project.canvas.height > project.canvas.width {
            0.08
        } else {
            0.06
        };
        let max_end = (total_dur - 0.35).max(0.5);
        for (ci, ch) in chapters.iter().enumerate() {
            let s = ch.start_sec.max(0.15).min(max_end - 0.4);
            let next_s = chapters
                .get(ci + 1)
                .map(|next| next.start_sec.max(0.15).min(max_end - 0.4));
            let e = next_s
                .map_or(ch.end_sec, |ns| ch.end_sec.min(ns))
                .min(max_end);
            if e > s + 0.4
                && project
                    .add_vector_overlay(
                        s,
                        e,
                        0.5,
                        ch_y,
                        VectorOverlayKind::ChapterBar {
                            chapters: ch_titles.clone(),
                            active_index: ci,
                            accent_color: "#D6A35D".to_string(),
                            theme: WeChatTheme::Dark,
                        },
                    )
                    .is_ok()
            {
                chapter_bars_added += 1;
            }
        }
        if chapter_bars_added > 0 {
            crate::grade::resolve_vector_overlay_collisions(project);
        }
    }

    let chapters_text = chapters
        .iter()
        .map(|c| format!("{} {}", fmt_mmss(c.start_sec), c.title))
        .collect::<Vec<_>>()
        .join("\n");

    Ok(AutoChaptersReport {
        chapters_added: chapters.len(),
        markers_added,
        chapter_bars_added,
        chapters_text,
        chapters,
    })
}

/// One-shot pre-flight visual profile combining probe metadata, `cropdetect` framing bars,
/// `signalstats` exposure, perceptual camera motion stability, and optional YuNet face check.
pub fn probe_media_visual_profile(media: &Path) -> Result<VisualProfileReport, RenderError> {
    if !media.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            media.display()
        )));
    }
    let info = probe_media(media)?;
    let w = info.width.unwrap_or(0);
    let h = info.height.unwrap_or(0);
    let dur = info.duration_sec.max(0.1);
    let bars = detect_framing_bars(media, 2.5_f64.min(dur))?;
    let (act_s, act_e) = crate::highlight::detect_active_non_blank_span(media)
        .ok()
        .flatten()
        .unwrap_or((0.0, dur));
    let color = crate::audit::probe_clip_color_stats(
        media,
        act_s,
        (act_s + 4.0).min(act_e.max(act_s + 0.5)),
    )
    .ok();
    let hl = crate::highlight::select_best_clip_segment(media, dur.clamp(0.5, 2.0), 3, true).ok();

    let mean_luma = color.as_ref().map(|c| c.y_avg).unwrap_or(100.0);
    let contrast = hl.as_ref().map(|r| r.best.contrast).unwrap_or(0.0);
    let motion_score = hl.as_ref().map(|r| r.best.motion).unwrap_or(0.0);
    let face_detected = hl
        .as_ref()
        .is_some_and(|r| r.windows.iter().any(|win| win.face_bonus > 0.0));

    let mut max_sig_diff = 0.0_f64;
    if let Some(rep) = hl.as_ref() {
        for i in 0..rep.windows.len() {
            for j in (i + 1)..rep.windows.len() {
                let a = &rep.windows[i].frame_sig;
                let b = &rep.windows[j].frame_sig;
                if !a.is_empty() && a.len() == b.len() {
                    let d = crate::highlight::shot_signature_distance(a, b);
                    if d > max_sig_diff {
                        max_sig_diff = d;
                    }
                }
            }
        }
    }

    let ratio = w as f64 / h.max(1) as f64;
    let aspect_label = if (1.65..=1.90).contains(&ratio) {
        "16:9".to_string()
    } else if (0.50..=0.62).contains(&ratio) {
        "9:16".to_string()
    } else if (1.25..=1.42).contains(&ratio) {
        "4:3".to_string()
    } else if (0.92..=1.08).contains(&ratio) {
        "1:1".to_string()
    } else {
        format!("{w}x{h}")
    };

    let lighting_mood = if mean_luma < 65.0 {
        "low_key_night"
    } else if mean_luma < 145.0 {
        "balanced_cinematic"
    } else {
        "bright_daylight"
    };
    let camera_style = if max_sig_diff < 16.0 && motion_score < 3.0 {
        "static_tripod"
    } else {
        "dynamic_motion"
    };
    let recommended_fit = if bars.has_pillarbox {
        "blur_fill"
    } else {
        "cover"
    };
    let recommended_look = if mean_luma < 65.0 {
        "cool_night"
    } else if mean_luma >= 145.0 {
        "filmic"
    } else {
        "cinematic_warm"
    };

    let baked_rep = detect_media_baked_text(media, 6).ok();
    let has_baked_text = baked_rep.as_ref().is_some_and(|b| b.likely_has_baked_text);
    let baked_text_zone = baked_rep
        .as_ref()
        .filter(|b| b.likely_has_baked_text)
        .and_then(|b| b.dominant_zone.clone());

    Ok(VisualProfileReport {
        path: media.to_string_lossy().to_string(),
        width: w,
        height: h,
        duration_sec: (dur * 100.0).round() / 100.0,
        aspect_label,
        has_pillarbox: bars.has_pillarbox,
        has_letterbox: bars.has_letterbox,
        recommended_crop: bars.recommended_crop,
        mean_luma: (mean_luma * 100.0).round() / 100.0,
        contrast: (contrast * 100.0).round() / 100.0,
        motion_score: (motion_score * 100.0).round() / 100.0,
        lighting_mood: lighting_mood.to_string(),
        camera_style: camera_style.to_string(),
        face_detected,
        has_baked_text,
        baked_text_zone,
        recommended_fit: recommended_fit.to_string(),
        recommended_look: recommended_look.to_string(),
    })
}

/// Exports a dark-studio multi-shot visual storyboard PNG contact sheet and a Markdown shot-list table.
pub fn export_project_storyboard(
    project: &TimelineProject,
    out_dir: &Path,
    cols: u32,
    tile_width: u32,
) -> Result<StoryboardSheetReport, RenderError> {
    export_project_storyboard_with_cover(project, out_dir, cols, tile_width, false)
}

/// Same as [`export_project_storyboard`], with optional `fit_cover` full-bleed cropping per tile.
pub fn export_project_storyboard_with_cover(
    project: &TimelineProject,
    out_dir: &Path,
    cols: u32,
    tile_width: u32,
    fit_cover: bool,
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
            .filter_map(|s| {
                let ov =
                    s.end_sec.min(clip.timeline_end_sec) - s.start_sec.max(clip.timeline_start_sec);
                (ov > 0.05).then_some((ov, s))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, s)| s.text.chars().take(48).collect::<String>());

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
        let use_cover =
            fit_cover || raw_clip.is_some_and(|c| c.fit_mode == kumocut_timeline::FitMode::Cover);
        let scale_vf = if use_cover {
            format!("scale={tw}:{th}:force_original_aspect_ratio=increase,crop={tw}:{th}")
        } else {
            format!(
                "scale={tw}:{th}:force_original_aspect_ratio=decrease,pad={tw}:{th}:(ow-iw)/2:(oh-ih)/2:color=0x0D1119"
            )
        };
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
                    scale_vf,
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
    #[serde(default)]
    pub l_cut_sec: f64,
    #[serde(default)]
    pub handles_extended: usize,
    #[serde(default)]
    pub timeline_delta_sec: f64,
    pub placements: Vec<SmartTransitionPlacement>,
}

fn transition_kind_label(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Crossfade => "crossfade",
        TransitionKind::BurnBlack => "burn_black",
        TransitionKind::DirectionalBlur => "directional_blur",
        TransitionKind::FlashCut => "flash_cut",
        _ => "transition",
    }
}

/// Returns `true` when cutting between `clip_a`'s tail and `clip_b`'s head crosses sharply
/// clashing color/luminance palettes (e.g., dark sea twilight -> bright blue sky, or warm crowd
/// -> bright cyan highway), where a crisp `BurnBlack` dip avoids muddy ghosted crossfades.
pub(crate) fn is_chromatic_transition_clash(
    clip_a: &kumocut_timeline::VideoClip,
    clip_b: &kumocut_timeline::VideoClip,
) -> bool {
    let pa = Path::new(&clip_a.source);
    let pb = Path::new(&clip_b.source);
    if !pa.exists() || !pb.exists() {
        return false;
    }
    let ta = (clip_a.out_sec - 0.15).max(clip_a.in_sec);
    let tb = (clip_b.in_sec + 0.15).min(clip_b.out_sec);
    let mean_luma_br = |rgba: &[u8]| -> (f64, f64, f64) {
        let mut l_sum = 0.0_f64;
        let mut br_sum = 0.0_f64;
        let mut top_br_sum = 0.0_f64;
        let mut cnt = 0_usize;
        let mut top_cnt = 0_usize;
        let top_limit = 80 * 22;
        for px in rgba.as_chunks::<4>().0 {
            let r = px[0] as f64;
            let g = px[1] as f64;
            let b = px[2] as f64;
            let br = b - r;
            l_sum += 0.299 * r + 0.587 * g + 0.114 * b;
            br_sum += br;
            if cnt < top_limit {
                top_br_sum += br;
                top_cnt += 1;
            }
            cnt += 1;
        }
        let d = cnt.max(1) as f64;
        let td = top_cnt.max(1) as f64;
        (l_sum / d, br_sum / d, top_br_sum / td)
    };
    match (
        crate::storyboard::extract_scaled_rgba_frame(pa, ta, 80, 45),
        crate::storyboard::extract_scaled_rgba_frame(pb, tb, 80, 45),
    ) {
        (Ok(fa), Ok(fb)) => {
            let (la, bra, top_a) = mean_luma_br(&fa);
            let (lb, brb, top_b) = mean_luma_br(&fb);
            let dbr = (bra - brb).abs();
            let dbr_top = (top_a - top_b).abs();
            let dl = (la - lb).abs();
            dbr >= 60.0 || dbr_top >= 65.0 || (dl >= 42.0 && dbr >= 25.0)
        }
        _ => false,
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
    apply_smart_transitions_with_l_cut(project, genre, max_transitions, enable_l_cuts, None)
}

/// Same as [`apply_smart_transitions`], with an optional explicit L-cut tail duration in seconds.
pub fn apply_smart_transitions_with_l_cut(
    project: &mut TimelineProject,
    genre: DirectorGenre,
    max_transitions: usize,
    enable_l_cuts: bool,
    l_cut_sec: Option<f64>,
) -> Result<SmartTransitionReport, RenderError> {
    let before_total = project.total_duration_sec();
    let eff_l_cut = if !enable_l_cuts {
        0.0
    } else if let Some(sec) = l_cut_sec {
        sec.clamp(0.0, 1.50)
    } else {
        match genre {
            DirectorGenre::Documentary | DirectorGenre::Vlog | DirectorGenre::ExploreVlog => 0.75,
            DirectorGenre::PodcastClip
            | DirectorGenre::ShortDrama
            | DirectorGenre::KnowledgeTalk
            | DirectorGenre::Compare
            | DirectorGenre::Explainer => 0.45,
            DirectorGenre::HypeMontage | DirectorGenre::Tvc => 0.0,
        }
    };
    let eff_l_cut_round = (eff_l_cut * 100.0).round() / 100.0;
    let insp = project.inspect();
    if insp.video_clips.len() < 2 {
        return Ok(SmartTransitionReport {
            genre: genre.as_str().to_string(),
            transitions_added: 0,
            l_cuts_applied: 0,
            skipped_existing: 0,
            l_cut_sec: eff_l_cut_round,
            handles_extended: 0,
            timeline_delta_sec: 0.0,
            placements: Vec::new(),
        });
    }

    let mut src_durs: HashMap<String, f64> = HashMap::new();
    for clip in &project.video_track {
        if !src_durs.contains_key(&clip.source) {
            let ext = Path::new(&clip.source)
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let d = if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") {
                0.0
            } else {
                probe_media(Path::new(&clip.source))
                    .map(|info| info.duration_sec)
                    .unwrap_or(0.0)
            };
            src_durs.insert(clip.source.clone(), d);
        }
    }

    let (base_dur, min_spacing, _is_docu, is_hype) = match genre {
        DirectorGenre::Documentary | DirectorGenre::Vlog | DirectorGenre::ExploreVlog => {
            (0.45_f64, 2.2_f64, true, false)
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
    let mut handles_extended = 0_usize;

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

        let mut tr_dur = base_dur;
        let kind = if is_hype {
            if placements.len().is_multiple_of(2) {
                TransitionKind::DirectionalBlur
            } else {
                TransitionKind::FlashCut
            }
        } else if after_idx + 1 < project.video_track.len()
            && is_chromatic_transition_clash(
                &project.video_track[after_idx],
                &project.video_track[after_idx + 1],
            )
        {
            tr_dur = base_dur.min(0.40);
            TransitionKind::BurnBlack
        } else {
            TransitionKind::Crossfade
        };

        let tr_id = project
            .add_transition(after_idx, kind, tr_dur)
            .map_err(|e| RenderError::Timeline(e.to_string()))?;

        // NLE handle-based dissolve: extend clip A's tail and pull clip B's head symmetrically
        // where source headroom allows (without overlapping siblings) so total duration stays locked.
        if after_idx + 1 < project.video_track.len() {
            let src_a = project.video_track[after_idx].source.clone();
            let out_a = project.video_track[after_idx].out_sec;
            let src_b = project.video_track[after_idx + 1].source.clone();
            let in_b = project.video_track[after_idx + 1].in_sec;
            let dur_a_src = src_durs.get(&src_a).copied().unwrap_or(0.0);
            let dur_b_src = src_durs.get(&src_b).copied().unwrap_or(0.0);

            let max_add_a = if dur_a_src <= 0.25 {
                base_dur
            } else {
                let mut lim = (dur_a_src - 0.05).max(out_a);
                for (k, sib) in project.video_track.iter().enumerate() {
                    if k != after_idx && sib.source == src_a && sib.in_sec >= out_a - 0.01 {
                        lim = lim.min((sib.in_sec - 0.25).max(out_a));
                    }
                }
                (lim - out_a).max(0.0)
            };
            let max_pull_b = if dur_b_src <= 0.25 {
                0.0
            } else {
                let mut lim = 0.0_f64;
                for (k, sib) in project.video_track.iter().enumerate() {
                    if k != after_idx + 1 && sib.source == src_b && sib.out_sec <= in_b + 0.01 {
                        lim = lim.max((sib.out_sec + 0.25).min(in_b));
                    }
                }
                (in_b - lim).max(0.0)
            };

            let half = (base_dur * 0.5).max(0.0);
            let mut add_a = half.min(max_add_a);
            let mut pull_b = half.min(max_pull_b);
            let rem = (base_dur - add_a - pull_b).max(0.0);
            if rem > 0.005 {
                let extra_a = rem.min((max_add_a - add_a).max(0.0));
                add_a += extra_a;
                let extra_b = (rem - extra_a).min((max_pull_b - pull_b).max(0.0));
                pull_b += extra_b;
            }
            if add_a > 0.005 {
                let new_out = ((out_a + add_a) * 100.0).round() / 100.0;
                project.video_track[after_idx].out_sec = new_out;
            }
            if pull_b > 0.005 {
                let new_in = ((in_b - pull_b).max(0.0) * 100.0).round() / 100.0;
                let applied_pull = (in_b - new_in).max(0.0);
                project.video_track[after_idx + 1].in_sec = new_in;
                for kf in &mut project.video_track[after_idx + 1].keyframes {
                    kf.time_sec = ((kf.time_sec + applied_pull) * 1000.0).round() / 1000.0;
                }
            }
            if add_a + pull_b > 0.01 {
                handles_extended += 1;
            }
        }

        selected_times.push(cut_t);
        placements.push(SmartTransitionPlacement {
            transition_id: tr_id,
            after_clip_index: after_idx,
            kind: transition_kind_label(kind).to_string(),
            duration_sec: base_dur,
            at_sec: (cut_t * 100.0).round() / 100.0,
        });

        if eff_l_cut >= 0.05
            && let Some(raw_a) = project.video_track.get(after_idx)
            && !raw_a.mute
            && raw_a.volume > 0.05
            && raw_a.audio_lag_sec == 0.0
            && (raw_a.out_sec - raw_a.in_sec) >= (eff_l_cut + 1.5).max(2.0)
            && dur_b >= (eff_l_cut + 0.8).max(1.4)
        {
            let clip_id = raw_a.id.clone();
            let lead = raw_a.audio_lead_sec;
            if project
                .set_clip_audio_overlap(&clip_id, lead, eff_l_cut_round)
                .is_ok()
            {
                l_cuts_applied += 1;
            }
        }
    }

    if !placements.is_empty() {
        crate::grade::clamp_tracks_to_timeline_duration(project);
    }
    let timeline_delta_sec =
        ((project.total_duration_sec() - before_total) * 100.0).round() / 100.0;

    Ok(SmartTransitionReport {
        genre: genre.as_str().to_string(),
        transitions_added: placements.len(),
        l_cuts_applied,
        skipped_existing,
        l_cut_sec: eff_l_cut_round,
        handles_extended,
        timeline_delta_sec,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternInterruptItem {
    pub clip_index: usize,
    pub clip_id: String,
    pub timeline_start_sec: f64,
    pub duration_sec: f64,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternInterruptReport {
    pub genre: String,
    pub max_hold_sec: f64,
    pub clips_scanned: usize,
    pub interrupts_added: usize,
    pub skipped_already_dynamic: usize,
    pub items: Vec<PatternInterruptItem>,
}

/// Injects restrained motion or midpoint `Scale` push-in pattern interrupts into static clips
/// that exceed `max_hold_sec` (genre-tuned defaults) so retention never stalls.
pub fn inject_pattern_interrupts(
    project: &mut TimelineProject,
    genre: DirectorGenre,
    max_hold_sec: Option<f64>,
) -> PatternInterruptReport {
    let default_hold = match genre {
        DirectorGenre::HypeMontage
        | DirectorGenre::Tvc
        | DirectorGenre::ShortDrama
        | DirectorGenre::Explainer => 3.8_f64,
        DirectorGenre::PodcastClip | DirectorGenre::KnowledgeTalk | DirectorGenre::Compare => 4.5,
        DirectorGenre::Documentary | DirectorGenre::Vlog | DirectorGenre::ExploreVlog => 6.5,
    };
    let max_hold = max_hold_sec.unwrap_or(default_hold).clamp(2.0, 12.0);
    let spans = project.inspect().video_clips;
    let clips_scanned = spans.len();
    let mut skipped_already_dynamic = 0_usize;
    let mut items = Vec::new();
    let mut zoom_toggle = 0_usize;

    for (i, span) in spans.iter().enumerate() {
        let Some(clip) = project.video_track.get_mut(i) else {
            continue;
        };
        let is_dynamic = clip.motion != ClipMotion::None
            || clip.keyframes.iter().any(|k| {
                matches!(
                    k.property,
                    KeyframeProperty::Scale | KeyframeProperty::CropX
                )
            })
            || clip.has_speed_ramp();
        if is_dynamic {
            skipped_already_dynamic += 1;
            continue;
        }
        let dur = (span.timeline_end_sec - span.timeline_start_sec).max(0.0);
        if dur < max_hold {
            continue;
        }
        let action = if dur >= max_hold + 1.5 {
            let t1 = ((dur * 0.48) * 100.0).round() / 100.0;
            let t2 = ((dur * 0.58) * 100.0).round() / 100.0;
            let t3 = (dur * 100.0).round() / 100.0;
            clip.keyframes.extend([
                Keyframe {
                    time_sec: 0.0,
                    property: KeyframeProperty::Scale,
                    value: 1.0,
                    easing: EasingKind::EaseInOut,
                },
                Keyframe {
                    time_sec: t1,
                    property: KeyframeProperty::Scale,
                    value: 1.0,
                    easing: EasingKind::EaseInOut,
                },
                Keyframe {
                    time_sec: t2,
                    property: KeyframeProperty::Scale,
                    value: 1.08,
                    easing: EasingKind::EaseInOut,
                },
                Keyframe {
                    time_sec: t3,
                    property: KeyframeProperty::Scale,
                    value: 1.04,
                    easing: EasingKind::EaseInOut,
                },
            ]);
            "scale_push_in_1.08x"
        } else if zoom_toggle.is_multiple_of(2) {
            clip.motion = ClipMotion::SlowZoomIn;
            zoom_toggle += 1;
            "slow_zoom_in"
        } else {
            clip.motion = ClipMotion::SlowZoomOut;
            zoom_toggle += 1;
            "slow_zoom_out"
        };
        items.push(PatternInterruptItem {
            clip_index: i,
            clip_id: clip.id.clone(),
            timeline_start_sec: (span.timeline_start_sec * 100.0).round() / 100.0,
            duration_sec: (dur * 100.0).round() / 100.0,
            action: action.to_string(),
        });
    }

    PatternInterruptReport {
        genre: genre.as_str().to_string(),
        max_hold_sec: (max_hold * 100.0).round() / 100.0,
        clips_scanned,
        interrupts_added: items.len(),
        skipped_already_dynamic,
        items,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColdOpenHookReport {
    pub applied: bool,
    pub already_has_hook: bool,
    pub hook_clip_id: Option<String>,
    pub source_clip_index: Option<usize>,
    pub hook_duration_sec: f64,
    pub timeline_shift_sec: f64,
    pub transition_id: Option<String>,
    pub sfx_id: Option<String>,
    pub caption_id: Option<String>,
}

/// Prepends a 1.2s-3.0s climax cold-open hook clip with `ZoomPunchIn` + `FlashCut`,
/// avoiding source-window overlap with existing clips and shifting timeline-anchored items cleanly.
pub fn build_cold_open_hook(
    project: &mut TimelineProject,
    hook_sec: f64,
    sfx_dir: Option<&Path>,
    teaser_text: Option<&str>,
) -> Result<ColdOpenHookReport, RenderError> {
    if project
        .markers
        .iter()
        .any(|m| m.label.contains("Cold-Open Hook") && m.time_sec <= 0.5)
    {
        return Ok(ColdOpenHookReport {
            applied: false,
            already_has_hook: true,
            hook_clip_id: None,
            source_clip_index: None,
            hook_duration_sec: 0.0,
            timeline_shift_sec: 0.0,
            transition_id: None,
            sfx_id: None,
            caption_id: None,
        });
    }
    if project.video_track.is_empty() {
        return Err(RenderError::Timeline(
            "timeline has no video clips for cold-open hook".to_string(),
        ));
    }

    let hook_dur = ((hook_sec.clamp(1.2, 3.0)) * 100.0).round() / 100.0;
    let before_total = project.total_duration_sec();
    let n_clips = project.video_track.len();

    let is_still_src = |src: &str| {
        let ext = Path::new(src)
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp")
    };

    let mut cand_indices: Vec<usize> = if n_clips >= 2 {
        (n_clips / 2..n_clips)
            .chain(1..n_clips / 2)
            .chain(0..1)
            .collect()
    } else {
        vec![0]
    };
    cand_indices.dedup();

    let mut src_durs: HashMap<String, f64> = HashMap::new();
    for clip in &project.video_track {
        if !src_durs.contains_key(&clip.source) {
            let d = if is_still_src(&clip.source) {
                f64::INFINITY
            } else {
                probe_media(Path::new(&clip.source))
                    .map(|i| i.duration_sec)
                    .unwrap_or(clip.out_sec)
            };
            src_durs.insert(clip.source.clone(), d);
        }
    }

    let mut picked: Option<(usize, String, f64, f64, FitMode)> = None;
    for &ci in &cand_indices {
        let src = project.video_track[ci].source.clone();
        let fit = project.video_track[ci].fit_mode;
        let max_d = src_durs.get(&src).copied().unwrap_or(0.0);
        if max_d.is_infinite() {
            picked = Some((ci, src, 0.0, hook_dur, fit));
            break;
        }
        if max_d < hook_dur + 0.05 {
            continue;
        }
        let mut used: Vec<(f64, f64)> = project
            .video_track
            .iter()
            .filter(|c| c.source == src)
            .map(|c| (c.in_sec, c.out_sec))
            .collect();
        used.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut free_windows: Vec<(f64, f64)> = Vec::new();
        let mut cursor = 0.0_f64;
        for &(us, ue) in &used {
            let gap_end = (us - 0.35).min(max_d - 0.05);
            if gap_end - cursor >= hook_dur {
                free_windows.push((cursor, gap_end));
            }
            cursor = cursor.max(ue + 0.35);
        }
        let tail_end = max_d - 0.05;
        if tail_end - cursor >= hook_dur {
            free_windows.push((cursor, tail_end));
        }

        if let Some(&(fs, fe)) = free_windows.last() {
            let cs = ((fs + (fe - fs - hook_dur) * 0.5) * 100.0).round() / 100.0;
            let ce = ((cs + hook_dur).min(max_d - 0.05) * 100.0).round() / 100.0;
            if ce - cs >= hook_dur.min(1.0) {
                picked = Some((ci, src, cs, ce, fit));
                break;
            }
        }
    }

    if picked.is_none() {
        let carve_idx = cand_indices
            .iter()
            .copied()
            .filter(|&ci| project.video_track[ci].duration_sec() >= hook_dur + 1.4)
            .max_by(|&a, &b| {
                project.video_track[a]
                    .duration_sec()
                    .total_cmp(&project.video_track[b].duration_sec())
            });
        if let Some(ci) = carve_idx {
            let src = project.video_track[ci].source.clone();
            let fit = project.video_track[ci].fit_mode;
            let old_out = project.video_track[ci].out_sec;
            let cs = ((old_out - hook_dur) * 100.0).round() / 100.0;
            let ce = (old_out * 100.0).round() / 100.0;
            project.video_track[ci].out_sec =
                ((cs - 0.35).max(project.video_track[ci].in_sec + 0.8) * 100.0).round() / 100.0;
            picked = Some((ci, src, cs, ce, fit));
        } else {
            let ci = cand_indices[0];
            let src = project.video_track[ci].source.clone();
            let fit = project.video_track[ci].fit_mode;
            let max_d = src_durs.get(&src).copied().unwrap_or(hook_dur);
            let ce = if max_d.is_infinite() {
                hook_dur
            } else {
                hook_dur.min(max_d).max(0.5)
            };
            picked = Some((ci, src, 0.0, (ce * 100.0).round() / 100.0, fit));
        }
    }

    let (source_clip_index, hook_src, h_in, h_out, h_fit) = picked.expect("picked hook clip");
    let mut hook_idx = 1_usize;
    let hook_clip_id = loop {
        let cand = format!("v_hook_{hook_idx}");
        if !project.video_track.iter().any(|c| c.id == cand) {
            break cand;
        }
        hook_idx += 1;
    };
    let hook_clip = VideoClip {
        id: hook_clip_id.clone(),
        source: hook_src,
        in_sec: h_in,
        out_sec: h_out,
        volume: 0.0,
        mute: true,
        fit_mode: h_fit,
        speed: 1.0,
        speed_end: None,
        preserve_pitch: true,
        motion: ClipMotion::ZoomPunchIn,
        crop_x: 0.0,
        crop_y: 0.0,
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        optical_flow: false,
        audio_lead_sec: 0.0,
        audio_lag_sec: 0.0,
        keyframes: Vec::new(),
    };
    let actual_hook_dur = (h_out - h_in).max(0.0);
    project.video_track.insert(0, hook_clip);

    for tr in &mut project.transitions {
        tr.after_clip_index += 1;
    }
    let transition_id = if project.video_track.len() >= 2
        && project.video_track[0].duration_sec() >= 0.8
        && project.video_track[1].duration_sec() >= 0.8
    {
        project
            .add_transition(0, TransitionKind::FlashCut, 0.22)
            .ok()
    } else {
        None
    };

    let after_total = project.total_duration_sec();
    let shift = ((after_total - before_total).max(0.0) * 100.0).round() / 100.0;

    for sub in &mut project.subtitle_track {
        sub.start_sec = ((sub.start_sec + shift) * 100.0).round() / 100.0;
        sub.end_sec = ((sub.end_sec + shift) * 100.0).round() / 100.0;
        for w in &mut sub.words {
            w.start_sec = ((w.start_sec + shift) * 100.0).round() / 100.0;
            w.end_sec = ((w.end_sec + shift) * 100.0).round() / 100.0;
        }
    }
    for v in &mut project.vector_overlays {
        v.start_sec = ((v.start_sec + shift) * 100.0).round() / 100.0;
        v.end_sec = ((v.end_sec + shift) * 100.0).round() / 100.0;
    }
    for fx in &mut project.effects {
        fx.start_sec = ((fx.start_sec + shift) * 100.0).round() / 100.0;
    }
    for sfx in &mut project.sfx_track {
        sfx.at_sec = ((sfx.at_sec + shift) * 100.0).round() / 100.0;
    }
    for m in &mut project.markers {
        m.time_sec = ((m.time_sec + shift) * 100.0).round() / 100.0;
    }
    for ov in &mut project.overlay_track {
        ov.timeline_start_sec = ((ov.timeline_start_sec + shift) * 100.0).round() / 100.0;
    }
    for bed in &mut project.audio_beds {
        bed.start_sec = ((bed.start_sec + shift) * 100.0).round() / 100.0;
        if let Some(end) = &mut bed.end_sec {
            *end = ((*end + shift) * 100.0).round() / 100.0;
        }
    }
    for bgm in &mut project.bgm_track {
        if bgm.start_sec <= 0.1 && bgm.end_sec.is_some_and(|e| (e - before_total).abs() <= 0.6) {
            bgm.end_sec = Some(after_total);
        } else if bgm.start_sec > 0.1 {
            bgm.start_sec = ((bgm.start_sec + shift) * 100.0).round() / 100.0;
            if let Some(end) = &mut bgm.end_sec {
                *end = ((*end + shift) * 100.0).round() / 100.0;
            }
        }
    }

    let sfx_id = if let Some(dir) = sfx_dir {
        fs::create_dir_all(dir)?;
        let heavy_wav = dir.join("sfx_cinema_whoosh_heavy.wav");
        if !heavy_wav.exists() {
            synthesize_cinema_sfx(dir).map_err(|e| RenderError::Probe(e.to_string()))?;
        }
        let hit_sec = analyze_wav(&heavy_wav)
            .map(|m| m.hit_point_sec)
            .unwrap_or(0.15);
        project
            .add_sfx(
                heavy_wav.to_string_lossy().as_ref(),
                shift,
                hit_sec,
                0.0,
                None,
                -15.5,
                None,
            )
            .ok()
    } else {
        None
    };

    let caption_id = if let Some(txt) = teaser_text.map(str::trim).filter(|s| !s.is_empty()) {
        let is_vertical = project.canvas.height > project.canvas.width;
        let cap_end = (shift - 0.12).max(0.6).min(after_total - 0.1);
        if cap_end > 0.25 {
            project
                .add_vector_overlay(
                    0.15,
                    cap_end,
                    0.5,
                    if is_vertical { 0.32 } else { 0.44 },
                    VectorOverlayKind::FancyCaption {
                        text: txt.to_string(),
                        preset: FancyCaptionPreset::GoldImpact,
                        font_size: if is_vertical { 54.0 } else { 64.0 },
                        position: SubtitlePosition::Center,
                    },
                )
                .ok()
        } else {
            None
        }
    } else {
        None
    };

    let _ = project.add_marker(
        0.0,
        "Cold-Open Hook".to_string(),
        Some("#F59E0B".to_string()),
        "ai",
        Some("Prepended climax hook with ZoomPunchIn + FlashCut".to_string()),
    );
    crate::grade::clamp_tracks_to_timeline_duration(project);

    Ok(ColdOpenHookReport {
        applied: true,
        already_has_hook: false,
        hook_clip_id: Some(hook_clip_id),
        source_clip_index: Some(source_clip_index),
        hook_duration_sec: (actual_hook_dur * 100.0).round() / 100.0,
        timeline_shift_sec: shift,
        transition_id,
        sfx_id,
        caption_id,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogueJCutItem {
    pub clip_index: usize,
    pub clip_id: String,
    pub lead_sec: f64,
    pub at_cut_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogueJCutReport {
    pub genre: String,
    pub target_lead_sec: f64,
    pub j_cuts_applied: usize,
    pub skipped_muted: usize,
    pub skipped_no_headroom: usize,
    pub skipped_existing: usize,
    pub items: Vec<DialogueJCutItem>,
}

/// Applies handle-safe, idempotent J-cuts (`audio_lead_sec`, "声音先入") across internal cuts
/// where the incoming clip is unmuted and has sufficient `in_sec` head headroom.
pub fn apply_dialogue_j_cuts(
    project: &mut TimelineProject,
    lead_sec: Option<f64>,
    genre: DirectorGenre,
) -> DialogueJCutReport {
    let default_lead = match genre {
        DirectorGenre::ShortDrama | DirectorGenre::Documentary | DirectorGenre::ExploreVlog => 0.35,
        DirectorGenre::PodcastClip
        | DirectorGenre::Explainer
        | DirectorGenre::KnowledgeTalk
        | DirectorGenre::Vlog
        | DirectorGenre::Compare => 0.25,
        DirectorGenre::HypeMontage | DirectorGenre::Tvc => 0.0,
    };
    let target = ((lead_sec.unwrap_or(default_lead).clamp(0.0, 1.20)) * 100.0).round() / 100.0;
    if target < 0.05 || project.video_track.len() < 2 {
        return DialogueJCutReport {
            genre: genre.as_str().to_string(),
            target_lead_sec: target,
            j_cuts_applied: 0,
            skipped_muted: 0,
            skipped_no_headroom: 0,
            skipped_existing: 0,
            items: Vec::new(),
        };
    }

    let spans = project.inspect().video_clips;
    let mut skipped_muted = 0_usize;
    let mut skipped_no_headroom = 0_usize;
    let mut skipped_existing = 0_usize;
    let mut items = Vec::new();

    for i in 1..project.video_track.len() {
        let prev_dur = project.video_track[i - 1].duration_sec();
        let (clip_id, muted, vol, existing_lead, existing_lag, in_sec, speed, cur_dur) = {
            let c = &project.video_track[i];
            (
                c.id.clone(),
                c.mute,
                c.volume,
                c.audio_lead_sec,
                c.audio_lag_sec,
                c.in_sec,
                c.effective_speed().max(0.1),
                c.duration_sec(),
            )
        };
        if muted || vol <= 0.05 {
            skipped_muted += 1;
            continue;
        }
        if existing_lead > 0.01 {
            skipped_existing += 1;
            continue;
        }
        let avail_head = (in_sec / speed).max(0.0);
        let applied = ((target.min(avail_head).min(prev_dur * 0.45)) * 100.0).round() / 100.0;
        if applied < 0.08 || cur_dur < 1.0 || prev_dur < 0.8 {
            skipped_no_headroom += 1;
            continue;
        }
        if project
            .set_clip_audio_overlap(&clip_id, applied, existing_lag)
            .is_ok()
        {
            let at_cut = spans
                .get(i)
                .map(|s| (s.timeline_start_sec * 100.0).round() / 100.0)
                .unwrap_or(0.0);
            items.push(DialogueJCutItem {
                clip_index: i,
                clip_id,
                lead_sec: applied,
                at_cut_sec: at_cut,
            });
        }
    }

    DialogueJCutReport {
        genre: genre.as_str().to_string(),
        target_lead_sec: target,
        j_cuts_applied: items.len(),
        skipped_muted,
        skipped_no_headroom,
        skipped_existing,
        items,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogueCutSnapItem {
    pub clip_index: usize,
    pub clip_id: String,
    pub old_in_sec: f64,
    pub new_in_sec: f64,
    pub old_out_sec: f64,
    pub new_out_sec: f64,
    pub snapped_in: bool,
    pub snapped_out: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogueCutSnapReport {
    pub clips_scanned: usize,
    pub clips_snapped: usize,
    pub boundaries_snapped: usize,
    pub skipped_muted: usize,
    pub skipped_no_silence: usize,
    pub max_shift_sec: f64,
    pub items: Vec<DialogueCutSnapItem>,
}

/// Snaps unmuted clip `in_sec`/`out_sec` boundaries onto real acoustic silence pauses
/// ("不切字 · 气口对齐") without overlapping sibling clips from the same source.
pub fn snap_dialogue_cuts_to_silence(
    project: &mut TimelineProject,
    noise_db: f64,
    min_silence_sec: f64,
    max_shift_sec: f64,
) -> Result<DialogueCutSnapReport, RenderError> {
    let eff_noise = noise_db.clamp(-60.0, -15.0);
    let eff_min_sil = min_silence_sec.clamp(0.08, 1.5);
    let eff_max_shift = max_shift_sec.clamp(0.15, 2.5);
    let before_total = project.total_duration_sec();

    let is_still_src = |src: &str| {
        let ext = Path::new(src)
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp")
    };

    let mut sil_cache: HashMap<String, Option<crate::autocut::SilenceCutReport>> = HashMap::new();
    for clip in &project.video_track {
        if clip.mute || clip.volume <= 0.05 || is_still_src(&clip.source) {
            continue;
        }
        if !sil_cache.contains_key(&clip.source) {
            let rep = crate::autocut::detect_silence_gaps(
                Path::new(&clip.source),
                eff_noise,
                eff_min_sil,
                0.04,
            )
            .ok();
            sil_cache.insert(clip.source.clone(), rep);
        }
    }

    let clips_scanned = project.video_track.len();
    let mut skipped_muted = 0_usize;
    let mut skipped_no_silence = 0_usize;
    let mut clips_snapped = 0_usize;
    let mut boundaries_snapped = 0_usize;
    let mut max_shift_applied = 0.0_f64;
    let mut items = Vec::new();

    let r2 = |v: f64| (v * 100.0).round() / 100.0;

    for i in 0..clips_scanned {
        let (clip_id, src, muted, vol, old_in, old_out) = {
            let c = &project.video_track[i];
            (
                c.id.clone(),
                c.source.clone(),
                c.mute,
                c.volume,
                c.in_sec,
                c.out_sec,
            )
        };
        if muted || vol <= 0.05 || is_still_src(&src) {
            skipped_muted += 1;
            continue;
        }
        let Some(Some(sil_rep)) = sil_cache.get(&src) else {
            skipped_no_silence += 1;
            continue;
        };
        if sil_rep.silent_spans.is_empty() {
            skipped_no_silence += 1;
            continue;
        }

        let mut safe_min_in = 0.0_f64;
        let mut safe_max_out = sil_rep.duration_sec.max(old_out);
        for (k, sib) in project.video_track.iter().enumerate() {
            if k == i || sib.source != src {
                continue;
            }
            if sib.out_sec <= old_in + 0.01 {
                safe_min_in = safe_min_in.max((sib.out_sec + 0.12).min(old_in));
            }
            if sib.in_sec >= old_out - 0.01 {
                safe_max_out = safe_max_out.min((sib.in_sec - 0.12).max(old_out));
            }
        }

        let already_silent = |t: f64| {
            sil_rep
                .silent_spans
                .iter()
                .any(|s| t >= s.start_sec - 0.015 && t <= s.end_sec + 0.015)
        };
        let min_dur = 1.0_f64.min((old_out - old_in).max(0.25));

        let mut new_in = old_in;
        let mut snapped_in = false;
        if old_in > 0.02 && !already_silent(old_in) {
            let best_in = sil_rep
                .silent_spans
                .iter()
                .map(|s| (s.end_sec - 0.06).max(s.start_sec))
                .filter(|&cand| {
                    (cand - old_in).abs() <= eff_max_shift
                        && cand >= safe_min_in
                        && cand <= old_out - min_dur
                })
                .min_by(|a, b| (a - old_in).abs().total_cmp(&(b - old_in).abs()));
            if let Some(cand) = best_in {
                let rounded = r2(cand);
                if (rounded - old_in).abs() >= 0.02
                    && rounded >= safe_min_in
                    && rounded <= old_out - min_dur
                {
                    new_in = rounded;
                    snapped_in = true;
                }
            }
        }

        let mut new_out = old_out;
        let mut snapped_out = false;
        if old_out < sil_rep.duration_sec - 0.02 && !already_silent(old_out) {
            let best_out = sil_rep
                .silent_spans
                .iter()
                .map(|s| (s.start_sec + 0.06).min(s.end_sec))
                .filter(|&cand| {
                    (cand - old_out).abs() <= eff_max_shift
                        && cand >= new_in + min_dur
                        && cand <= safe_max_out
                })
                .min_by(|a, b| (a - old_out).abs().total_cmp(&(b - old_out).abs()));
            if let Some(cand) = best_out {
                let rounded = r2(cand);
                if (rounded - old_out).abs() >= 0.02
                    && rounded >= new_in + min_dur
                    && rounded <= safe_max_out
                {
                    new_out = rounded;
                    snapped_out = true;
                }
            }
        }

        if snapped_in || snapped_out {
            project.video_track[i].in_sec = new_in;
            project.video_track[i].out_sec = new_out;
            clips_snapped += 1;
            if snapped_in {
                boundaries_snapped += 1;
                max_shift_applied = max_shift_applied.max((new_in - old_in).abs());
            }
            if snapped_out {
                boundaries_snapped += 1;
                max_shift_applied = max_shift_applied.max((new_out - old_out).abs());
            }
            items.push(DialogueCutSnapItem {
                clip_index: i,
                clip_id,
                old_in_sec: r2(old_in),
                new_in_sec: new_in,
                old_out_sec: r2(old_out),
                new_out_sec: new_out,
                snapped_in,
                snapped_out,
            });
        }
    }

    if clips_snapped > 0 {
        let after_total = project.total_duration_sec();
        for bgm in &mut project.bgm_track {
            if bgm.start_sec <= 0.1 && bgm.end_sec.is_some_and(|e| (e - before_total).abs() <= 0.6)
            {
                bgm.end_sec = Some(after_total);
            }
        }
        for fx in &mut project.effects {
            if let kumocut_timeline::EffectKind::FadeOut { duration_sec } = fx.kind
                && (fx.start_sec + duration_sec - before_total).abs() <= 0.6
            {
                fx.start_sec = r2((after_total - duration_sec).max(0.0));
            }
        }
        crate::grade::clamp_tracks_to_timeline_duration(project);
    }

    Ok(DialogueCutSnapReport {
        clips_scanned,
        clips_snapped,
        boundaries_snapped,
        skipped_muted,
        skipped_no_silence,
        max_shift_sec: r2(max_shift_applied),
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MusicBreathDropItem {
    pub bgm_id: String,
    pub drop_start_sec: f64,
    pub hit_sec: f64,
    pub breath_sec: f64,
    pub drop_db: f64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MusicBreathReport {
    pub bgm_clips_scanned: usize,
    pub dropouts_added: usize,
    pub skipped_existing: usize,
    pub breath_sec: f64,
    pub drop_db: f64,
    pub items: Vec<MusicBreathDropItem>,
}

fn select_climax_hit_points(
    project: &TimelineProject,
    min_hit: f64,
    min_spacing: f64,
    max_hits: usize,
) -> Vec<(f64, String)> {
    let total_dur = project.total_duration_sec();
    if total_dur < 4.0 || max_hits == 0 {
        return Vec::new();
    }
    let insp = project.inspect();
    let max_hit = total_dur - 1.2;
    let marker_min = min_hit.max(2.2);
    let cut_min = min_hit.max(2.2);
    let mut cands: Vec<(f64, u8, String)> = Vec::new();

    for tr in &project.transitions {
        if matches!(
            tr.kind,
            TransitionKind::FlashCut | TransitionKind::DirectionalBlur
        ) && let Some(clip_span) = insp.video_clips.get(tr.after_clip_index)
        {
            let t = clip_span.timeline_end_sec;
            if t >= min_hit && t <= max_hit {
                let kind_name = if tr.kind == TransitionKind::FlashCut {
                    "flash_cut"
                } else {
                    "directional_blur"
                };
                cands.push((t, 3, kind_name.to_string()));
            }
        }
    }

    for m in &project.markers {
        if m.label.contains("Cold-Open Hook") && m.time_sec <= 0.5 {
            continue;
        }
        if m.time_sec >= marker_min && m.time_sec <= max_hit {
            cands.push((m.time_sec, 2, format!("marker:{}", m.label)));
        }
    }

    for fx in &project.effects {
        let fx_name = match fx.kind {
            kumocut_timeline::EffectKind::CameraImpact { .. } => Some("camera_impact"),
            kumocut_timeline::EffectKind::ZoomPunch { .. } => Some("zoom_punch"),
            kumocut_timeline::EffectKind::FlashWhite { .. } => Some("flash_white"),
            _ => None,
        };
        if let Some(name) = fx_name
            && fx.start_sec >= marker_min
            && fx.start_sec <= max_hit
        {
            cands.push((fx.start_sec, 2, format!("fx:{name}")));
        }
    }

    let mut source_changes = Vec::new();
    for i in 0..insp.video_clips.len().saturating_sub(1) {
        if insp.video_clips[i].source != insp.video_clips[i + 1].source {
            let t = insp.video_clips[i].timeline_end_sec;
            if t >= cut_min && t <= max_hit {
                source_changes.push((t, 1_u8, "act_cut".to_string()));
            }
        }
    }
    if !source_changes.is_empty() {
        cands.extend(source_changes);
    } else {
        for i in 0..insp.video_clips.len().saturating_sub(1) {
            let t = insp.video_clips[i].timeline_end_sec;
            if t >= cut_min && t <= max_hit {
                cands.push((t, 1_u8, "scene_cut".to_string()));
            }
        }
    }

    let ideal = total_dur * 0.62;
    cands.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| (a.0 - ideal).abs().total_cmp(&(b.0 - ideal).abs()))
    });

    let mut selected: Vec<(f64, String)> = Vec::new();
    for (t, _, reason) in cands {
        if selected.len() >= max_hits {
            break;
        }
        if selected
            .iter()
            .all(|(prev, _)| (prev - t).abs() >= min_spacing)
        {
            selected.push((t, reason));
        }
    }
    selected.sort_by(|a, b| a.0.total_cmp(&b.0));
    selected
}

/// Injects smooth, idempotent pre-hit music breath dropouts ("音乐抽离 / 情绪爆点留白")
/// via additive `VolumeDb` keyframes on `BgmClip` right before climax/transition/marker hits.
pub fn inject_music_breath_dropouts(
    project: &mut TimelineProject,
    breath_sec: f64,
    drop_db: f64,
    max_drops: usize,
) -> MusicBreathReport {
    let eff_breath = ((breath_sec.clamp(0.20, 0.90)) * 100.0).round() / 100.0;
    let eff_drop = ((drop_db.clamp(-36.0, -12.0)) * 10.0).round() / 10.0;
    let cap = max_drops.clamp(1, 6);
    let total_dur = project.total_duration_sec();
    let r2 = |v: f64| (v * 100.0).round() / 100.0;

    if project.bgm_track.is_empty() || total_dur < 4.0 {
        return MusicBreathReport {
            bgm_clips_scanned: project.bgm_track.len(),
            dropouts_added: 0,
            skipped_existing: 0,
            breath_sec: eff_breath,
            drop_db: eff_drop,
            items: Vec::new(),
        };
    }

    let selected = select_climax_hit_points(project, 1.6, 4.5, cap);

    let bgm_clips_scanned = project.bgm_track.len();
    let mut skipped_existing = 0_usize;
    let mut items = Vec::new();

    for bgm in &mut project.bgm_track {
        let bgm_end = bgm.end_sec.unwrap_or(total_dur).min(total_dur);
        let bgm_span = (bgm_end - bgm.start_sec).max(0.0);
        let mut added_any = false;
        for &(hit_sec, ref reason) in &selected {
            let local_hit = hit_sec - bgm.start_sec;
            if local_hit < eff_breath + 0.35 || local_hit > bgm_span - 0.8 {
                continue;
            }
            let exists = bgm.keyframes.iter().any(|k| {
                k.property == KeyframeProperty::VolumeDb
                    && (k.time_sec - local_hit).abs() <= 1.2
                    && k.value <= -10.0
            });
            if exists {
                skipped_existing += 1;
                continue;
            }
            let t0 = (local_hit - eff_breath - 0.06).max(0.05);
            let t1 = (local_hit - eff_breath).max(t0 + 0.02);
            let t2 = (local_hit - 0.04).max(t1 + 0.08);
            let t3 = (local_hit + 0.04).min(bgm_span - 0.05);
            if t3 <= t2 + 0.01 {
                continue;
            }
            bgm.keyframes.push(Keyframe {
                time_sec: r2(t0),
                property: KeyframeProperty::VolumeDb,
                value: 0.0,
                easing: EasingKind::Linear,
            });
            bgm.keyframes.push(Keyframe {
                time_sec: r2(t1),
                property: KeyframeProperty::VolumeDb,
                value: eff_drop,
                easing: EasingKind::EaseIn,
            });
            bgm.keyframes.push(Keyframe {
                time_sec: r2(t2),
                property: KeyframeProperty::VolumeDb,
                value: eff_drop,
                easing: EasingKind::Linear,
            });
            bgm.keyframes.push(Keyframe {
                time_sec: r2(t3),
                property: KeyframeProperty::VolumeDb,
                value: 0.0,
                easing: EasingKind::EaseOut,
            });
            added_any = true;
            items.push(MusicBreathDropItem {
                bgm_id: bgm.id.clone(),
                drop_start_sec: r2(bgm.start_sec + t1),
                hit_sec: r2(hit_sec),
                breath_sec: eff_breath,
                drop_db: eff_drop,
                reason: reason.clone(),
            });
        }
        if added_any {
            bgm.keyframes
                .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
        }
    }

    MusicBreathReport {
        bgm_clips_scanned,
        dropouts_added: items.len(),
        skipped_existing,
        breath_sec: eff_breath,
        drop_db: eff_drop,
        items,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleEmphasisItem {
    pub subtitle_id: String,
    pub keyword: String,
    pub before_text: String,
    pub after_text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleEmphasisReport {
    pub genre: String,
    pub subtitles_scanned: usize,
    pub emphasized_count: usize,
    pub skipped_already_emphasized: usize,
    pub skipped_no_match: usize,
    pub items: Vec<SubtitleEmphasisItem>,
}

fn find_numeric_emphasis_token(text: &str) -> Option<String> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0_usize;
    while i < chars.len() {
        if chars[i].1.is_ascii_digit() {
            let start_b = chars[i].0;
            let mut j = i;
            while j < chars.len()
                && (chars[j].1.is_ascii_digit()
                    || matches!(chars[j].1, '.' | ':' | '%' | 'x' | 'X' | 'K' | 'M' | 'B'))
            {
                j += 1;
            }
            if j < chars.len()
                && matches!(
                    chars[j].1,
                    's' | '秒' | '倍' | '万' | '亿' | '年' | '分' | '帧'
                )
            {
                j += 1;
            }
            let end_b = if j < chars.len() {
                chars[j].0
            } else {
                text.len()
            };
            let cand = &text[start_b..end_b];
            let len = cand.chars().count();
            if (2..=8).contains(&len) {
                return Some(cand.to_string());
            }
            i = j;
            continue;
        }
        i += 1;
    }
    None
}

/// Highlights at most ONE high-impact keyword per subtitle with `**keyword**` markdown
/// ("爆款重点词异色放大"), keeping edits idempotent and compatible with `KaraokePop` ASS tags.
pub fn emphasize_subtitle_keywords(
    project: &mut TimelineProject,
    genre: DirectorGenre,
    extra_keywords: &[String],
) -> SubtitleEmphasisReport {
    let mut extra_sorted: Vec<String> = extra_keywords
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    extra_sorted.sort_by_key(|b| std::cmp::Reverse(b.chars().count()));

    let mut lexicon: Vec<&str> = match genre {
        DirectorGenre::ShortDrama => vec![
            "不可能",
            "真相",
            "秘密",
            "离婚",
            "首富",
            "跪下",
            "背叛",
            "娘子",
            "夫君",
            "今夜",
            "为何",
            "记住",
            "千万",
            "后悔",
            "身份",
        ],
        DirectorGenre::Explainer
        | DirectorGenre::PodcastClip
        | DirectorGenre::KnowledgeTalk
        | DirectorGenre::Compare => vec![
            "底层规则",
            "判断力",
            "创作者",
            "环境声",
            "核心",
            "关键",
            "冲突",
            "呼吸",
            "留白",
            "语义",
            "剪辑",
            "节奏",
            "情绪",
            "逻辑",
            "效率",
            "框架",
            "模型",
            "算法",
            "本质",
            "真正",
            "唯一",
            "第一",
            "最后",
            "critical",
            "secret",
            "truth",
            "never",
            "first",
        ],
        _ => vec![
            "真相", "关键", "核心", "呼吸", "留白", "冲突", "情绪", "第一", "最后", "唯一", "真正",
            "秘密", "记住",
        ],
    };
    lexicon.sort_by_key(|b| std::cmp::Reverse(b.chars().count()));

    let subtitles_scanned = project.subtitle_track.len();
    let mut skipped_already_emphasized = 0_usize;
    let mut skipped_no_match = 0_usize;
    let mut items = Vec::new();

    for sub in &mut project.subtitle_track {
        if sub.text.contains("**") {
            skipped_already_emphasized += 1;
            continue;
        }
        if matches!(
            sub.style,
            kumocut_timeline::SubtitleStyle::TitleCard
                | kumocut_timeline::SubtitleStyle::ChapterTitle
                | kumocut_timeline::SubtitleStyle::CornerMeta
        ) || sub.text.chars().filter(|c| !c.is_whitespace()).count() < 3
        {
            skipped_no_match += 1;
            continue;
        }

        let matched_kw = extra_sorted
            .iter()
            .find(|kw| sub.text.contains(kw.as_str()))
            .cloned()
            .or_else(|| find_numeric_emphasis_token(&sub.text))
            .or_else(|| {
                let low = sub.text.to_ascii_lowercase();
                lexicon
                    .iter()
                    .find(|&&kw| {
                        if kw.is_ascii() {
                            low.contains(kw)
                        } else {
                            sub.text.contains(kw)
                        }
                    })
                    .and_then(|&kw| {
                        if kw.is_ascii() {
                            low.find(kw)
                                .map(|pos| sub.text[pos..pos + kw.len()].to_string())
                        } else {
                            Some(kw.to_string())
                        }
                    })
            });

        let Some(kw) = matched_kw else {
            skipped_no_match += 1;
            continue;
        };
        let Some(pos) = sub.text.find(&kw) else {
            skipped_no_match += 1;
            continue;
        };
        let before = sub.text.clone();
        let after = format!("{}**{}**{}", &before[..pos], kw, &before[pos + kw.len()..]);
        sub.text = after.clone();
        items.push(SubtitleEmphasisItem {
            subtitle_id: sub.id.clone(),
            keyword: kw,
            before_text: before,
            after_text: after,
        });
    }

    SubtitleEmphasisReport {
        genre: genre.as_str().to_string(),
        subtitles_scanned,
        emphasized_count: items.len(),
        skipped_already_emphasized,
        skipped_no_match,
        items,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RiserImpactComboItem {
    pub hit_sec: f64,
    pub riser_sfx_id: String,
    pub impact_sfx_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RiserImpactReport {
    pub genre: String,
    pub combos_added: usize,
    pub skipped_existing: usize,
    pub sfx_dir: String,
    pub items: Vec<RiserImpactComboItem>,
}

/// Layers a hit-point-locked tension Riser (`sfx_cinema_riser_2s.wav`) and Sub-Drop Impact
/// (`sfx_cinema_sub_drop_01.wav`) at climax cuts ("影视飓风 / 短剧 Riser + Sub-Drop 组合").
pub fn inject_riser_impact_combos(
    project: &mut TimelineProject,
    sfx_dir: &Path,
    genre: DirectorGenre,
    max_combos: usize,
) -> Result<RiserImpactReport, RenderError> {
    fs::create_dir_all(sfx_dir)?;
    let riser_path = sfx_dir.join("sfx_cinema_riser_2s.wav");
    let drop_path = sfx_dir.join("sfx_cinema_sub_drop_01.wav");
    if !riser_path.exists() || !drop_path.exists() {
        synthesize_cinema_sfx(sfx_dir).map_err(|e| RenderError::Probe(e.to_string()))?;
    }
    let riser_hit = analyze_wav(&riser_path)
        .map(|m| m.hit_point_sec)
        .unwrap_or(2.05);
    let drop_hit = analyze_wav(&drop_path)
        .map(|m| m.hit_point_sec)
        .unwrap_or(0.02);

    let (riser_db, drop_db) = match genre {
        DirectorGenre::HypeMontage | DirectorGenre::Tvc | DirectorGenre::ShortDrama => {
            (-15.0_f32, -13.5_f32)
        }
        _ => (-18.5_f32, -17.0_f32),
    };

    let cap = max_combos.clamp(1, 4);
    let total_dur = project.total_duration_sec();
    let r2 = |v: f64| (v * 100.0).round() / 100.0;

    if total_dur < 4.0 || project.video_track.len() < 2 {
        return Ok(RiserImpactReport {
            genre: genre.as_str().to_string(),
            combos_added: 0,
            skipped_existing: 0,
            sfx_dir: sfx_dir.to_string_lossy().to_string(),
            items: Vec::new(),
        });
    }

    let selected = select_climax_hit_points(project, 2.2, 5.0, cap);

    let mut skipped_existing = 0_usize;
    let mut items = Vec::new();
    for (hit_sec, reason) in selected {
        let already = project.sfx_track.iter().any(|s| {
            (s.at_sec - hit_sec).abs() <= 1.2
                && (s.source.contains("sfx_cinema_riser")
                    || s.source.contains("sfx_cinema_sub_drop"))
        });
        if already {
            skipped_existing += 1;
            continue;
        }
        let riser_id = project
            .add_sfx(
                riser_path.to_string_lossy().as_ref(),
                r2(hit_sec),
                riser_hit,
                0.0,
                None,
                riser_db,
                None,
            )
            .map_err(|e| RenderError::Timeline(e.to_string()))?;
        let drop_id = project
            .add_sfx(
                drop_path.to_string_lossy().as_ref(),
                r2(hit_sec),
                drop_hit,
                0.0,
                None,
                drop_db,
                None,
            )
            .map_err(|e| RenderError::Timeline(e.to_string()))?;
        items.push(RiserImpactComboItem {
            hit_sec: r2(hit_sec),
            riser_sfx_id: riser_id,
            impact_sfx_id: drop_id,
            reason,
        });
    }

    Ok(RiserImpactReport {
        genre: genre.as_str().to_string(),
        combos_added: items.len(),
        skipped_existing,
        sfx_dir: sfx_dir.to_string_lossy().to_string(),
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClimaxStingItem {
    pub hit_sec: f64,
    pub reason: String,
    pub music_breath_added: bool,
    pub riser_sfx_id: Option<String>,
    pub impact_sfx_id: Option<String>,
    pub visual_fx_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClimaxStingReport {
    pub genre: String,
    pub stings_added: usize,
    pub skipped_existing: usize,
    pub breath_dropouts_added: usize,
    pub sfx_combos_added: usize,
    pub visual_fx_added: usize,
    pub sfx_dir: String,
    pub items: Vec<ClimaxStingItem>,
}

/// 1-click unified climax choreography ("高潮三联爆发"): locks BGM pre-hit breath dropout,
/// hit-point-aligned Riser + Sub-Drop SFX, and restrained visual impact FX to the exact same cut frame.
pub fn inject_climax_stings(
    project: &mut TimelineProject,
    sfx_dir: &Path,
    genre: DirectorGenre,
    max_stings: usize,
    include_visual_fx: bool,
) -> Result<ClimaxStingReport, RenderError> {
    let total_dur = project.total_duration_sec();
    if total_dur < 4.0 || project.video_track.len() < 2 {
        return Ok(ClimaxStingReport {
            genre: genre.as_str().to_string(),
            stings_added: 0,
            skipped_existing: 0,
            breath_dropouts_added: 0,
            sfx_combos_added: 0,
            visual_fx_added: 0,
            sfx_dir: sfx_dir.to_string_lossy().to_string(),
            items: Vec::new(),
        });
    }

    let selected = select_climax_hit_points(project, 2.2, 5.0, max_stings.clamp(1, 4));
    fs::create_dir_all(sfx_dir)?;
    let riser_path = sfx_dir.join("sfx_cinema_riser_2s.wav");
    let drop_path = sfx_dir.join("sfx_cinema_sub_drop_01.wav");
    if !riser_path.exists() || !drop_path.exists() {
        synthesize_cinema_sfx(sfx_dir).map_err(|e| RenderError::Probe(e.to_string()))?;
    }
    let riser_hit = analyze_wav(&riser_path)
        .map(|m| m.hit_point_sec)
        .unwrap_or(2.05);
    let drop_hit = analyze_wav(&drop_path)
        .map(|m| m.hit_point_sec)
        .unwrap_or(0.02);

    let (breath_sec, drop_db, riser_db, impact_db, is_high_energy) = match genre {
        DirectorGenre::HypeMontage | DirectorGenre::Tvc | DirectorGenre::ShortDrama => {
            (0.42_f64, -24.0_f64, -15.0_f32, -13.5_f32, true)
        }
        _ => (0.35_f64, -20.0_f64, -18.5_f32, -17.0_f32, false),
    };
    let r2 = |v: f64| (v * 100.0).round() / 100.0;

    let mut stings_added = 0_usize;
    let mut skipped_existing = 0_usize;
    let mut breath_dropouts_added = 0_usize;
    let mut sfx_combos_added = 0_usize;
    let mut visual_fx_added = 0_usize;
    let mut items = Vec::new();

    for (hit_sec, reason) in selected {
        let hit_r = r2(hit_sec);

        // 1. Pre-hit BGM breath dropout
        let mut music_breath_added = false;
        for bgm in &mut project.bgm_track {
            let bgm_end = bgm.end_sec.unwrap_or(total_dur).min(total_dur);
            let bgm_span = (bgm_end - bgm.start_sec).max(0.0);
            let local_hit = hit_sec - bgm.start_sec;
            if local_hit < breath_sec + 0.35 || local_hit > bgm_span - 0.8 {
                continue;
            }
            let exists = bgm.keyframes.iter().any(|k| {
                k.property == KeyframeProperty::VolumeDb
                    && (k.time_sec - local_hit).abs() <= 1.2
                    && k.value <= -10.0
            });
            if exists {
                continue;
            }
            let t0 = (local_hit - breath_sec - 0.06).max(0.05);
            let t1 = (local_hit - breath_sec).max(t0 + 0.02);
            let t2 = (local_hit - 0.04).max(t1 + 0.08);
            let t3 = (local_hit + 0.04).min(bgm_span - 0.05);
            if t3 <= t2 + 0.01 {
                continue;
            }
            bgm.keyframes.push(Keyframe {
                time_sec: r2(t0),
                property: KeyframeProperty::VolumeDb,
                value: 0.0,
                easing: EasingKind::Linear,
            });
            bgm.keyframes.push(Keyframe {
                time_sec: r2(t1),
                property: KeyframeProperty::VolumeDb,
                value: drop_db,
                easing: EasingKind::EaseIn,
            });
            bgm.keyframes.push(Keyframe {
                time_sec: r2(t2),
                property: KeyframeProperty::VolumeDb,
                value: drop_db,
                easing: EasingKind::Linear,
            });
            bgm.keyframes.push(Keyframe {
                time_sec: r2(t3),
                property: KeyframeProperty::VolumeDb,
                value: 0.0,
                easing: EasingKind::EaseOut,
            });
            bgm.keyframes
                .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
            music_breath_added = true;
            breath_dropouts_added += 1;
        }

        // 2. Hit-point-locked Riser + Sub-Drop SFX
        let sfx_exists = project.sfx_track.iter().any(|s| {
            (s.at_sec - hit_sec).abs() <= 1.2
                && (s.source.contains("sfx_cinema_riser")
                    || s.source.contains("sfx_cinema_sub_drop"))
        });
        let (riser_sfx_id, impact_sfx_id) = if !sfx_exists {
            let rid = project
                .add_sfx(
                    riser_path.to_string_lossy().as_ref(),
                    hit_r,
                    riser_hit,
                    0.0,
                    None,
                    riser_db,
                    None,
                )
                .map_err(|e| RenderError::Timeline(e.to_string()))?;
            let did = project
                .add_sfx(
                    drop_path.to_string_lossy().as_ref(),
                    hit_r,
                    drop_hit,
                    0.0,
                    None,
                    impact_db,
                    None,
                )
                .map_err(|e| RenderError::Timeline(e.to_string()))?;
            sfx_combos_added += 1;
            (Some(rid), Some(did))
        } else {
            (None, None)
        };

        // 3. Restrained visual impact FX on the exact cut frame
        let mut visual_fx_id = None;
        if include_visual_fx && hit_sec + 0.30 < total_dur {
            let fx_exists = project.effects.iter().any(|fx| {
                (fx.start_sec - hit_sec).abs() <= 1.5
                    && matches!(
                        fx.kind,
                        kumocut_timeline::EffectKind::CameraImpact { .. }
                            | kumocut_timeline::EffectKind::ZoomPunch { .. }
                            | kumocut_timeline::EffectKind::FlashWhite { .. }
                    )
            });
            if !fx_exists {
                let fx_kind = if is_high_energy {
                    kumocut_timeline::EffectKind::CameraImpact {
                        duration_sec: 0.24,
                        intensity: 0.35,
                    }
                } else {
                    kumocut_timeline::EffectKind::ZoomPunch {
                        duration_sec: 0.22,
                        scale: 1.045,
                    }
                };
                if let Ok(fid) = project.add_effect(fx_kind, hit_r) {
                    visual_fx_id = Some(fid);
                    visual_fx_added += 1;
                }
            }
        }

        if !music_breath_added && riser_sfx_id.is_none() && visual_fx_id.is_none() {
            skipped_existing += 1;
        } else {
            stings_added += 1;
            items.push(ClimaxStingItem {
                hit_sec: hit_r,
                reason,
                music_breath_added,
                riser_sfx_id,
                impact_sfx_id,
                visual_fx_id,
            });
        }
    }

    Ok(ClimaxStingReport {
        genre: genre.as_str().to_string(),
        stings_added,
        skipped_existing,
        breath_dropouts_added,
        sfx_combos_added,
        visual_fx_added,
        sfx_dir: sfx_dir.to_string_lossy().to_string(),
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedRampItem {
    pub clip_id: String,
    pub clip_index: usize,
    pub profile: String,
    pub speed_start: f64,
    pub speed_end: f64,
    pub duration_before_sec: f64,
    pub duration_after_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedRampReport {
    pub genre: String,
    pub clips_scanned: usize,
    pub ramps_applied: usize,
    pub skipped_dialogue: usize,
    pub skipped_existing: usize,
    pub skipped_too_short: usize,
    pub total_duration_before_sec: f64,
    pub total_duration_after_sec: f64,
    pub items: Vec<SpeedRampItem>,
}

fn is_still_image_source(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp", ".bmp", ".tif", ".tiff"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// Applies idempotent, duration-preserving exponential speed-ramp choreography
/// ("影视飓风变速曲线 / 蓄力-爆发-释缓") onto eligible non-dialogue clips (`>= 1.8s`).
pub fn apply_choreographed_speed_ramps(
    project: &mut TimelineProject,
    genre: DirectorGenre,
    max_ramps: usize,
) -> SpeedRampReport {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let before_total = r2(project.total_duration_sec());
    let clips_scanned = project.video_track.len();
    if clips_scanned < 2 {
        return SpeedRampReport {
            genre: genre.as_str().to_string(),
            clips_scanned,
            ramps_applied: 0,
            skipped_dialogue: 0,
            skipped_existing: 0,
            skipped_too_short: 0,
            total_duration_before_sec: before_total,
            total_duration_after_sec: before_total,
            items: Vec::new(),
        };
    }

    let mut skipped_dialogue = 0_usize;
    let mut skipped_existing = 0_usize;
    let mut skipped_too_short = 0_usize;
    let mut eligible: Vec<usize> = Vec::new();

    // Keep clip 0 steady as the establishing/opening hook shot.
    for (idx, clip) in project.video_track.iter().enumerate().skip(1) {
        if clip.has_speed_ramp() || (clip.speed - 1.0).abs() > 0.01 {
            skipped_existing += 1;
            continue;
        }
        let raw_dur = (clip.out_sec - clip.in_sec).max(0.0);
        if is_still_image_source(&clip.source) || raw_dur < 1.80 {
            skipped_too_short += 1;
            continue;
        }
        if !clip.mute && clip.volume > 0.20 {
            skipped_dialogue += 1;
            continue;
        }
        eligible.push(idx);
    }

    let cap = max_ramps.clamp(1, 6);
    let mut chosen: Vec<usize> = Vec::new();
    for &idx in &eligible {
        if chosen.len() >= cap {
            break;
        }
        if chosen.last().is_none_or(|&prev| idx > prev + 1) {
            chosen.push(idx);
        }
    }
    if chosen.len() < cap {
        for &idx in &eligible {
            if chosen.len() >= cap {
                break;
            }
            if !chosen.contains(&idx) {
                chosen.push(idx);
            }
        }
    }
    chosen.sort_unstable();

    let mut items = Vec::new();
    for (order, &clip_idx) in chosen.iter().enumerate() {
        let (profile, v0, ve) = match genre {
            DirectorGenre::HypeMontage | DirectorGenre::Tvc => {
                if order.is_multiple_of(2) {
                    ("fast_in_slow_payoff", 1.55_f64, 0.62_f64)
                } else {
                    ("slow_build_fast_whip", 0.68_f64, 1.48_f64)
                }
            }
            DirectorGenre::ExploreVlog | DirectorGenre::Vlog | DirectorGenre::Documentary => {
                if order.is_multiple_of(2) {
                    ("cinematic_ease_in", 1.24_f64, 0.80_f64)
                } else {
                    ("cinematic_ease_out", 0.82_f64, 1.22_f64)
                }
            }
            _ => ("subtle_broll_sweep", 1.25_f64, 0.80_f64),
        };
        let clip = &mut project.video_track[clip_idx];
        let dur_before = r2(clip.duration_sec());
        clip.speed = v0;
        clip.speed_end = Some(ve);
        if clip.motion == ClipMotion::None {
            clip.motion = ClipMotion::SlowZoomIn;
        }
        let dur_after = r2(clip.duration_sec());
        items.push(SpeedRampItem {
            clip_id: clip.id.clone(),
            clip_index: clip_idx,
            profile: profile.to_string(),
            speed_start: v0,
            speed_end: ve,
            duration_before_sec: dur_before,
            duration_after_sec: dur_after,
        });
    }

    let ramps_applied = items.len();
    if ramps_applied > 0 {
        let after_total = project.total_duration_sec();
        for fx in &mut project.effects {
            if let kumocut_timeline::EffectKind::FadeOut { duration_sec } = fx.kind
                && (fx.start_sec + duration_sec - before_total).abs() <= 0.6
            {
                fx.start_sec = r2((after_total - duration_sec).max(0.0));
            }
        }
        crate::grade::clamp_tracks_to_timeline_duration(project);
    }
    let after_total_r = r2(project.total_duration_sec());

    SpeedRampReport {
        genre: genre.as_str().to_string(),
        clips_scanned,
        ramps_applied,
        skipped_dialogue,
        skipped_existing,
        skipped_too_short,
        total_duration_before_sec: before_total,
        total_duration_after_sec: after_total_r,
        items,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorSfxItem {
    pub overlay_id: String,
    pub overlay_kind: String,
    pub sfx_id: String,
    pub sfx_file: String,
    pub at_sec: f64,
    pub volume_db: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorSfxReport {
    pub overlays_scanned: usize,
    pub sfx_added: usize,
    pub skipped_existing: usize,
    pub skipped_non_tactile: usize,
    pub sfx_dir: String,
    pub items: Vec<VectorSfxItem>,
}

/// Tactile Foley Spotting ("图形动效拟音点映"): attaches restrained procedural CC0 foley
/// (soft air whoosh, shutter, subtle ping) onto `vector_overlays` entry times, idempotently.
pub fn spot_vector_sfx(
    project: &mut TimelineProject,
    sfx_dir: &Path,
    volume_db: Option<f32>,
    min_spacing_sec: f64,
) -> Result<VectorSfxReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let eff_spacing = min_spacing_sec.clamp(0.4, 4.0);
    let overlays_scanned = project.vector_overlays.len();
    if overlays_scanned == 0 {
        return Ok(VectorSfxReport {
            overlays_scanned,
            sfx_added: 0,
            skipped_existing: 0,
            skipped_non_tactile: 0,
            sfx_dir: sfx_dir.to_string_lossy().to_string(),
            items: Vec::new(),
        });
    }

    fs::create_dir_all(sfx_dir)?;
    let need_cinema = ["sfx_cinema_whoosh_soft.wav", "sfx_cinema_shutter.wav"]
        .iter()
        .any(|f| !sfx_dir.join(f).exists());
    if need_cinema {
        synthesize_cinema_sfx(sfx_dir).map_err(|e| RenderError::Probe(e.to_string()))?;
    }
    let need_starter = ["sfx_whoosh_01.wav", "sfx_ui_ping_01.wav"]
        .iter()
        .any(|f| !sfx_dir.join(f).exists());
    if need_starter {
        synthesize_starter_sfx(sfx_dir).map_err(|e| RenderError::Probe(e.to_string()))?;
    }

    let mut snaps: Vec<(String, f64, String, &'static str, f32)> = Vec::new();
    let mut skipped_non_tactile = 0_usize;
    for ov in &project.vector_overlays {
        let mapping = match ov.kind {
            VectorOverlayKind::ProgressTracker { .. } => {
                skipped_non_tactile += 1;
                None
            }
            VectorOverlayKind::HookTitleCard { .. } => {
                Some(("hook_title_card", "sfx_cinema_whoosh_soft.wav", -21.0_f32))
            }
            VectorOverlayKind::ChapterBar { .. } => {
                Some(("chapter_bar", "sfx_cinema_whoosh_soft.wav", -21.0_f32))
            }
            VectorOverlayKind::LowerThird { .. } => {
                Some(("lower_third", "sfx_cinema_whoosh_soft.wav", -21.0_f32))
            }
            VectorOverlayKind::LocationStamp { .. } => {
                Some(("location_stamp", "sfx_cinema_whoosh_soft.wav", -21.0_f32))
            }
            VectorOverlayKind::InfoCard { .. } => {
                Some(("info_card", "sfx_whoosh_01.wav", -20.0_f32))
            }
            VectorOverlayKind::QuoteCard { .. } => {
                Some(("quote_card", "sfx_whoosh_01.wav", -20.0_f32))
            }
            VectorOverlayKind::BarChart { .. } => {
                Some(("bar_chart", "sfx_cinema_shutter.wav", -20.0_f32))
            }
            VectorOverlayKind::CompareLabel { .. } => {
                Some(("compare_label", "sfx_cinema_shutter.wav", -20.0_f32))
            }
            VectorOverlayKind::StatCallout { .. } => {
                Some(("stat_callout", "sfx_ui_ping_01.wav", -19.5_f32))
            }
            VectorOverlayKind::CalloutPointer { .. } => {
                Some(("callout_pointer", "sfx_ui_ping_01.wav", -19.5_f32))
            }
            VectorOverlayKind::HighlightBox { .. } => {
                Some(("highlight_box", "sfx_ui_ping_01.wav", -19.5_f32))
            }
            VectorOverlayKind::WeChatPopup { .. } => {
                Some(("wechat_popup", "sfx_ui_ping_01.wav", -19.5_f32))
            }
            VectorOverlayKind::CharacterNameplate { .. } => {
                Some(("character_nameplate", "sfx_ui_ping_01.wav", -19.5_f32))
            }
            VectorOverlayKind::FancyCaption { .. } => {
                Some(("fancy_caption", "sfx_ui_ping_01.wav", -19.5_f32))
            }
        };
        if let Some((kind_lbl, fname, default_db)) = mapping {
            let eff_db = volume_db
                .map(|v| v.clamp(-28.0, -14.0))
                .unwrap_or(default_db);
            snaps.push((
                ov.id.clone(),
                ov.start_sec.max(0.0),
                kind_lbl.to_string(),
                fname,
                eff_db,
            ));
        }
    }
    snaps.sort_by(|a, b| a.1.total_cmp(&b.1));

    let mut skipped_existing = 0_usize;
    let mut last_spotted_at: Option<f64> = None;
    let mut items = Vec::new();
    let total_dur = project.total_duration_sec();

    for (ov_id, at_sec, ov_kind, fname, eff_db) in snaps {
        if total_dur > 0.2 && at_sec >= total_dur - 0.15 {
            continue;
        }
        let near_existing = project
            .sfx_track
            .iter()
            .any(|s| (s.at_sec - at_sec).abs() <= 0.45);
        let too_close_pass =
            last_spotted_at.is_some_and(|prev| (at_sec - prev).abs() < eff_spacing);
        if near_existing || too_close_pass {
            skipped_existing += 1;
            continue;
        }
        let fpath = sfx_dir.join(fname);
        let hit_point = analyze_wav(&fpath).map(|m| m.hit_point_sec).unwrap_or(0.05);
        let at_r = r2(at_sec);
        let sid = project
            .add_sfx(
                fpath.to_string_lossy().as_ref(),
                at_r,
                hit_point,
                0.0,
                None,
                eff_db,
                None,
            )
            .map_err(|e| RenderError::Timeline(e.to_string()))?;
        last_spotted_at = Some(at_r);
        items.push(VectorSfxItem {
            overlay_id: ov_id,
            overlay_kind: ov_kind,
            sfx_id: sid,
            sfx_file: fname.to_string(),
            at_sec: at_r,
            volume_db: eff_db,
        });
    }

    Ok(VectorSfxReport {
        overlays_scanned,
        sfx_added: items.len(),
        skipped_existing,
        skipped_non_tactile,
        sfx_dir: sfx_dir.to_string_lossy().to_string(),
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PacingCurveClipItem {
    pub clip_id: String,
    pub clip_index: usize,
    pub phase: String,
    pub duration_before_sec: f64,
    pub duration_after_sec: f64,
    pub motion_added: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PacingCurveReport {
    pub curve: String,
    pub clips_scanned: usize,
    pub clips_adjusted: usize,
    pub skipped_dialogue: usize,
    pub already_applied: bool,
    pub total_duration_before_sec: f64,
    pub total_duration_after_sec: f64,
    pub items: Vec<PacingCurveClipItem>,
}

/// Emotional pacing curve shaper ("情绪呼吸曲线 · Accelerando / Wave"):
/// tightens tension shots and breathes out on the closing release shot for wordless timelines,
/// or injects non-destructive breathing camera motion with zero duration drift when VO is present.
pub fn shape_pacing_curve(
    project: &mut TimelineProject,
    curve: &str,
) -> Result<PacingCurveReport, RenderError> {
    let norm_curve = match curve.trim().to_ascii_lowercase().as_str() {
        "" | "accelerando" => "accelerando",
        "wave" => "wave",
        other => {
            return Err(RenderError::Timeline(format!(
                "unknown pacing curve '{other}'; expected 'accelerando' or 'wave'"
            )));
        }
    };
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let before_total = r2(project.total_duration_sec());
    let clips_scanned = project.video_track.len();

    if project
        .markers
        .iter()
        .any(|m| m.label.starts_with("Pacing Curve:"))
    {
        return Ok(PacingCurveReport {
            curve: norm_curve.to_string(),
            clips_scanned,
            clips_adjusted: 0,
            skipped_dialogue: 0,
            already_applied: true,
            total_duration_before_sec: before_total,
            total_duration_after_sec: before_total,
            items: Vec::new(),
        });
    }

    if clips_scanned < 4 {
        return Ok(PacingCurveReport {
            curve: norm_curve.to_string(),
            clips_scanned,
            clips_adjusted: 0,
            skipped_dialogue: 0,
            already_applied: false,
            total_duration_before_sec: before_total,
            total_duration_after_sec: before_total,
            items: Vec::new(),
        });
    }

    let has_vo = project
        .audio_beds
        .iter()
        .any(|b| b.kind == AudioBedKind::Voiceover);
    let mut skipped_dialogue = 0_usize;
    let mut items = Vec::new();
    let n = clips_scanned;

    // Probe final clip source duration when extending wordless closing release shot.
    let final_src_dur = if !has_vo {
        let last_src = &project.video_track[n - 1].source;
        let p = Path::new(last_src);
        if p.exists() && !is_still_image_source(last_src) {
            let raw_dur = probe_media(p)
                .ok()
                .map(|i| i.duration_sec)
                .unwrap_or(project.video_track[n - 1].out_sec);
            crate::highlight::detect_active_non_blank_span(p)
                .ok()
                .flatten()
                .map(|(_, e)| e.min(raw_dur))
                .unwrap_or(raw_dur)
        } else {
            project.video_track[n - 1].out_sec
        }
    } else {
        0.0
    };

    for (i, clip) in project.video_track.iter_mut().enumerate().skip(1) {
        if !clip.mute && clip.volume > 0.20 {
            skipped_dialogue += 1;
            continue;
        }
        let dur_before = r2(clip.duration_sec());
        let mut motion_added = false;

        if has_vo {
            if clip.motion == ClipMotion::None {
                clip.motion = if i == n - 1 || i.is_multiple_of(2) {
                    ClipMotion::SlowZoomIn
                } else {
                    ClipMotion::SlowZoomOut
                };
                motion_added = true;
                items.push(PacingCurveClipItem {
                    clip_id: clip.id.clone(),
                    clip_index: i,
                    phase: "vo_motion_breath".to_string(),
                    duration_before_sec: dur_before,
                    duration_after_sec: dur_before,
                    motion_added,
                });
            } else if dur_before >= 2.8
                && (i.is_multiple_of(2) || i == n - 1)
                && !clip
                    .keyframes
                    .iter()
                    .any(|k| k.property == KeyframeProperty::Scale)
            {
                let mid = r2(dur_before * 0.5);
                clip.keyframes.push(Keyframe {
                    time_sec: 0.0,
                    property: KeyframeProperty::Scale,
                    value: 1.0,
                    easing: EasingKind::EaseInOut,
                });
                clip.keyframes.push(Keyframe {
                    time_sec: mid,
                    property: KeyframeProperty::Scale,
                    value: 1.035,
                    easing: EasingKind::EaseInOut,
                });
                clip.keyframes.push(Keyframe {
                    time_sec: dur_before,
                    property: KeyframeProperty::Scale,
                    value: 1.0,
                    easing: EasingKind::EaseInOut,
                });
                clip.keyframes
                    .sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
                items.push(PacingCurveClipItem {
                    clip_id: clip.id.clone(),
                    clip_index: i,
                    phase: "vo_scale_breath".to_string(),
                    duration_before_sec: dur_before,
                    duration_after_sec: dur_before,
                    motion_added: true,
                });
            }
            continue;
        }

        if i == n - 1 {
            let max_out = final_src_dur.max(clip.out_sec);
            let target_out = (clip.out_sec + 0.80).min(clip.in_sec + 5.0).min(max_out);
            let extended = target_out > clip.out_sec + 0.05;
            if extended {
                clip.out_sec = r2(target_out);
            }
            if clip.motion == ClipMotion::None {
                clip.motion = ClipMotion::SlowZoomIn;
                motion_added = true;
            }
            if extended || motion_added {
                items.push(PacingCurveClipItem {
                    clip_id: clip.id.clone(),
                    clip_index: i,
                    phase: "release".to_string(),
                    duration_before_sec: dur_before,
                    duration_after_sec: r2(clip.duration_sec()),
                    motion_added,
                });
            }
        } else if norm_curve == "accelerando" {
            let progress = (i - 1) as f64 / (n - 2).max(1) as f64;
            let factor = 0.94 - 0.14 * progress;
            let raw_span = (clip.out_sec - clip.in_sec).max(0.0);
            let new_span = (raw_span * factor).max(1.35).min(raw_span);
            if raw_span - new_span >= 0.05 {
                clip.out_sec = r2(clip.in_sec + new_span);
                items.push(PacingCurveClipItem {
                    clip_id: clip.id.clone(),
                    clip_index: i,
                    phase: "accelerando".to_string(),
                    duration_before_sec: dur_before,
                    duration_after_sec: r2(clip.duration_sec()),
                    motion_added: false,
                });
            }
        } else {
            // "wave": alternate tension trim and breathing hold
            if !i.is_multiple_of(2) {
                let raw_span = (clip.out_sec - clip.in_sec).max(0.0);
                let new_span = (raw_span * 0.84).max(1.35).min(raw_span);
                if raw_span - new_span >= 0.05 {
                    clip.out_sec = r2(clip.in_sec + new_span);
                    items.push(PacingCurveClipItem {
                        clip_id: clip.id.clone(),
                        clip_index: i,
                        phase: "tension".to_string(),
                        duration_before_sec: dur_before,
                        duration_after_sec: r2(clip.duration_sec()),
                        motion_added: false,
                    });
                }
            } else if clip.motion == ClipMotion::None {
                clip.motion = ClipMotion::SlowZoomIn;
                motion_added = true;
                items.push(PacingCurveClipItem {
                    clip_id: clip.id.clone(),
                    clip_index: i,
                    phase: "breath".to_string(),
                    duration_before_sec: dur_before,
                    duration_after_sec: dur_before,
                    motion_added,
                });
            }
        }
    }

    let clips_adjusted = items.len();
    if clips_adjusted > 0 {
        let after_total = project.total_duration_sec();
        for fx in &mut project.effects {
            if let kumocut_timeline::EffectKind::FadeOut { duration_sec } = fx.kind
                && (fx.start_sec + duration_sec - before_total).abs() <= 0.6
            {
                fx.start_sec = r2((after_total - duration_sec).max(0.0));
            }
        }
        crate::grade::clamp_tracks_to_timeline_duration(project);
        let _ = project.add_marker(
            0.0,
            format!("Pacing Curve: {norm_curve}"),
            Some("#38BDF8".to_string()),
            "ai",
            Some("Vox/Creator emotional pacing curve".to_string()),
        );
    }
    let after_total_r = r2(project.total_duration_sec());

    Ok(PacingCurveReport {
        curve: norm_curve.to_string(),
        clips_scanned,
        clips_adjusted,
        skipped_dialogue,
        already_applied: false,
        total_duration_before_sec: before_total,
        total_duration_after_sec: after_total_r,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayCutSnapItem {
    pub overlay_id: String,
    pub kind: String,
    pub old_start_sec: f64,
    pub old_end_sec: f64,
    pub new_start_sec: f64,
    pub new_end_sec: f64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayCutSnapReport {
    pub overlays_scanned: usize,
    pub overlays_snapped: usize,
    pub sfx_realigned: usize,
    pub items: Vec<OverlayCutSnapItem>,
}

/// Idempotently snaps editorial vector overlays to nearby shot cuts so cards don't awkwardly
/// overhang across contrasting scene changes, and re-aligns coupled tactile vector SFX.
pub fn snap_overlays_to_cuts(
    project: &mut TimelineProject,
    max_snap_sec: f64,
) -> OverlayCutSnapReport {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let max_snap = max_snap_sec.clamp(0.4, 4.0);
    let min_dur = 1.8_f64;

    let clips: Vec<(f64, f64, String)> = project
        .inspect()
        .video_clips
        .into_iter()
        .map(|c| (c.timeline_start_sec, c.timeline_end_sec, c.source))
        .collect();
    if clips.len() < 2 || project.vector_overlays.is_empty() {
        return OverlayCutSnapReport {
            overlays_scanned: project.vector_overlays.len(),
            overlays_snapped: 0,
            sfx_realigned: 0,
            items: Vec::new(),
        };
    }

    let mut cut_boundaries: Vec<(f64, bool)> = Vec::new();
    for i in 0..(clips.len() - 1) {
        let diff_src = clips[i].2 != clips[i + 1].2;
        cut_boundaries.push((clips[i].1, diff_src));
    }

    let mut overlays_scanned = 0_usize;
    let mut sfx_realigned = 0_usize;
    let mut items = Vec::new();

    for ov in &mut project.vector_overlays {
        let kind_name = match &ov.kind {
            VectorOverlayKind::InfoCard { .. } => "info_card",
            VectorOverlayKind::LowerThird { .. } => "lower_third",
            VectorOverlayKind::StatCallout { .. } => "stat_callout",
            VectorOverlayKind::QuoteCard { .. } => "quote_card",
            VectorOverlayKind::LocationStamp { .. } => "location_stamp",
            VectorOverlayKind::CompareLabel { .. } => "compare_label",
            VectorOverlayKind::CalloutPointer { .. } => "callout_pointer",
            VectorOverlayKind::HighlightBox { .. } => "highlight_box",
            VectorOverlayKind::CharacterNameplate { .. } => "character_nameplate",
            VectorOverlayKind::WeChatPopup { .. } => "wechat_popup",
            _ => continue,
        };
        overlays_scanned += 1;
        let old_s = ov.start_sec;
        let old_e = ov.end_sec;
        let mut new_s = old_s;
        let mut new_e = old_e;
        let mut reasons = Vec::new();

        // 1. Leading-cut snap: card starts 0.12..=0.85s BEFORE a source-change cut
        for &(cut_t, diff_src) in &cut_boundaries {
            if !diff_src {
                continue;
            }
            let lead_gap = cut_t - new_s;
            let cand_s = r2(cut_t + 0.12);
            if (0.12..=0.85).contains(&lead_gap) && new_e - cand_s >= min_dur {
                new_s = cand_s;
                reasons.push(format!("lead_snap@{cut_t:.2}s"));
                break;
            }
        }

        // 2. Trailing-cut trim: card overhangs shot[i] into a different-source shot by 0.15..=max_snap
        if let Some(shot_idx) = clips
            .iter()
            .position(|(cs, ce, _)| new_s >= *cs - 0.05 && new_s < *ce - 0.05)
            && shot_idx + 1 < clips.len()
            && clips[shot_idx].2 != clips[shot_idx + 1].2
        {
            let cut_t = clips[shot_idx].1;
            let overhang = new_e - cut_t;
            let cand_e = r2(cut_t - 0.08);
            if overhang >= 0.15 && overhang <= max_snap && cand_e - new_s >= min_dur {
                new_e = cand_e;
                reasons.push(format!("trail_trim@{cut_t:.2}s"));
            }
        }

        // 3. Multi-cut / unresolved cross-cut single-shot anchor
        let crossings = cut_boundaries
            .iter()
            .filter(|&&(ct, diff_src)| diff_src && ct > new_s + 0.15 && ct < new_e - 0.15)
            .count();
        if crossings >= 1
            && let Some((cs, ce)) = clips
                .iter()
                .filter(|&&(cs, ce, _)| {
                    ce > old_s + 0.1 && cs < old_e - 0.1 && (ce - 0.10) - (cs + 0.12) >= min_dur
                })
                .max_by(|a, b| {
                    let ov_a = (old_e.min(a.1) - old_s.max(a.0)).max(0.0);
                    let ov_b = (old_e.min(b.1) - old_s.max(b.0)).max(0.0);
                    ov_a.total_cmp(&ov_b)
                        .then_with(|| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
                })
                .map(|&(cs, ce, _)| (cs, ce))
        {
            let cand_s = r2(cs + 0.12);
            let max_dur = if matches!(
                ov.kind,
                VectorOverlayKind::QuoteCard { .. } | VectorOverlayKind::InfoCard { .. }
            ) {
                4.4
            } else {
                (old_e - old_s).max(min_dur)
            };
            let cand_e = r2((ce - 0.10).min(cand_s + max_dur));
            if cand_e - cand_s >= min_dur {
                new_s = cand_s;
                new_e = cand_e;
                reasons.push(format!("shot_anchor@{cs:.2}..{ce:.2}s"));
            }
        }

        if (new_s - old_s).abs() > 0.02 || (new_e - old_e).abs() > 0.02 {
            ov.start_sec = new_s;
            ov.end_sec = new_e;
            // Re-align coupled tactile vector SFX when overlay start moved
            if (new_s - old_s).abs() > 0.05 {
                for sfx in &mut project.sfx_track {
                    let is_vsfx = sfx.source.contains("sfx_cinema_whoosh_soft")
                        || sfx.source.contains("sfx_whoosh_01")
                        || sfx.source.contains("sfx_ui_ping_01");
                    if is_vsfx && (sfx.at_sec - old_s).abs() <= 0.12 {
                        sfx.at_sec = new_s;
                        sfx_realigned += 1;
                    }
                }
            }
            items.push(OverlayCutSnapItem {
                overlay_id: ov.id.clone(),
                kind: kind_name.to_string(),
                old_start_sec: old_s,
                old_end_sec: old_e,
                new_start_sec: new_s,
                new_end_sec: new_e,
                reason: reasons.join("+"),
            });
        }
    }

    let overlays_snapped = items.len();
    OverlayCutSnapReport {
        overlays_scanned,
        overlays_snapped,
        sfx_realigned,
        items,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitlePolishItem {
    pub subtitle_id: String,
    pub old_text: String,
    pub new_text: String,
    pub start_delta_sec: f64,
    pub end_delta_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitlePolishReport {
    pub subtitles_scanned: usize,
    pub text_cleaned: usize,
    pub glossary_replacements: usize,
    pub timing_nudged: usize,
    pub clamped_short_or_overlap: usize,
    pub items: Vec<SubtitlePolishItem>,
}

/// Cleans subtitle text (Traditional->Simplified + stutter trimming), applies optional user/agent
/// glossary replacements (preserving `**keyword**` markers), nudges non-word-timed subtitle starts
/// to nearby acoustic speech onsets, and enforces strict non-overlapping monotonic bounds.
pub fn polish_subtitles(
    project: &mut TimelineProject,
    glossary: &[(String, String)],
    align_to_speech: bool,
) -> Result<SubtitlePolishReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let total_dur = project.total_duration_sec();
    let subtitles_scanned = project.subtitle_track.len();
    if subtitles_scanned == 0 {
        return Ok(SubtitlePolishReport {
            subtitles_scanned: 0,
            text_cleaned: 0,
            glossary_replacements: 0,
            timing_nudged: 0,
            clamped_short_or_overlap: 0,
            items: Vec::new(),
        });
    }

    // Step B data: build timeline speech intervals once per unique source path
    let mut speech_intervals: Vec<(f64, f64)> = Vec::new();
    if align_to_speech {
        let mut cache: std::collections::HashMap<String, Vec<(f64, f64)>> =
            std::collections::HashMap::new();
        let mut probe_speech = |src: &str| -> Vec<(f64, f64)> {
            if let Some(v) = cache.get(src) {
                return v.clone();
            }
            let mut segs = crate::autocut::detect_silence_gaps(Path::new(src), -35.0, 0.25, 0.04)
                .map(|r| (r.duration_sec, r.speech_segments))
                .map(|(dur, ss)| {
                    let v = ss
                        .into_iter()
                        .map(|s| (s.start_sec, s.end_sec))
                        .collect::<Vec<_>>();
                    (dur, v)
                })
                .unwrap_or((0.0, Vec::new()));
            let covers_most = segs.0 > 0.5
                && segs.1.len() <= 1
                && segs
                    .1
                    .first()
                    .is_some_and(|&(s, e)| (e - s) > segs.0 * 0.85);
            if covers_most
                && let Ok(retry) =
                    crate::autocut::detect_silence_gaps(Path::new(src), -26.0, 0.25, 0.04)
            {
                let rv: Vec<(f64, f64)> = retry
                    .speech_segments
                    .into_iter()
                    .map(|s| (s.start_sec, s.end_sec))
                    .collect();
                let trims_lead = rv
                    .first()
                    .zip(segs.1.first())
                    .is_some_and(|(a, b)| a.0 >= b.0 + 0.20);
                if rv.len() >= 2 || trims_lead {
                    segs.1 = rv;
                }
            }
            cache.insert(src.to_string(), segs.1.clone());
            segs.1
        };

        let clips = project.inspect().video_clips;
        for (vc, raw_clip) in clips.iter().zip(project.video_track.iter()) {
            if raw_clip.mute || raw_clip.volume <= 0.05 {
                continue;
            }
            let spd = raw_clip.speed.max(0.1);
            for (ss, se) in probe_speech(&raw_clip.source) {
                let ov_s = ss.max(raw_clip.in_sec);
                let ov_e = se.min(raw_clip.out_sec);
                if ov_e > ov_s + 0.05 {
                    let tl_s = vc.timeline_start_sec + (ov_s - raw_clip.in_sec) / spd;
                    let tl_e = vc.timeline_start_sec + (ov_e - raw_clip.in_sec) / spd;
                    speech_intervals.push((tl_s, tl_e));
                }
            }
        }
        for bed in &project.audio_beds {
            if bed.kind != AudioBedKind::Voiceover {
                continue;
            }
            let b_end = bed.end_sec.unwrap_or(total_dur).min(total_dur);
            let span = (b_end - bed.start_sec).max(0.0);
            if span <= 0.05 {
                continue;
            }
            let s_in = bed.source_in_sec.max(0.0);
            let s_out = s_in + span;
            for (ss, se) in probe_speech(&bed.source) {
                let ov_s = ss.max(s_in);
                let ov_e = se.min(s_out);
                if ov_e > ov_s + 0.05 {
                    speech_intervals
                        .push((bed.start_sec + (ov_s - s_in), bed.start_sec + (ov_e - s_in)));
                }
            }
        }
        speech_intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    }

    let mut text_cleaned = 0_usize;
    let mut glossary_replacements = 0_usize;
    let mut timing_nudged = 0_usize;
    let mut clamped_short_or_overlap = 0_usize;
    let mut items = Vec::new();

    for sub in &mut project.subtitle_track {
        let old_text = sub.text.clone();
        let old_s = sub.start_sec;
        let old_e = sub.end_sec;

        // Step A: Clean Chinese ASR artifacts while preserving `**keyword**` markers
        let cleaned = crate::asr::clean_chinese_asr_text(&sub.text);
        if cleaned != sub.text {
            sub.text = cleaned;
            text_cleaned += 1;
        }
        for (from, to) in glossary {
            if !from.is_empty() && sub.text.contains(from.as_str()) {
                sub.text = sub.text.replace(from.as_str(), to.as_str());
                glossary_replacements += 1;
            }
            if !from.is_empty() {
                for w in &mut sub.words {
                    if w.text.contains(from.as_str()) {
                        w.text = w.text.replace(from.as_str(), to.as_str());
                    }
                }
            }
        }

        // Step B: Acoustic speech-onset nudge ONLY when word-level timestamps are absent
        if align_to_speech && sub.words.is_empty() && !speech_intervals.is_empty() {
            let inside = speech_intervals
                .iter()
                .any(|&(ss, se)| sub.start_sec >= ss - 0.12 && sub.start_sec <= se);
            if !inside
                && let Some(&(on_t, _)) = speech_intervals
                    .iter()
                    .find(|&&(ss, _)| ss >= sub.start_sec + 0.28 && ss <= sub.start_sec + 1.40)
            {
                let cand_s = r2((on_t - 0.08).max(sub.start_sec));
                if sub.end_sec - cand_s >= 0.65 && (cand_s - sub.start_sec).abs() > 0.02 {
                    sub.start_sec = cand_s;
                    timing_nudged += 1;
                }
            }
        }

        if sub.text != old_text
            || (sub.start_sec - old_s).abs() > 0.01
            || (sub.end_sec - old_e).abs() > 0.01
        {
            items.push(SubtitlePolishItem {
                subtitle_id: sub.id.clone(),
                old_text,
                new_text: sub.text.clone(),
                start_delta_sec: r2(sub.start_sec - old_s),
                end_delta_sec: r2(sub.end_sec - old_e),
            });
        }
    }

    // Step C: Enforce strict monotonic non-overlapping bounds
    project
        .subtitle_track
        .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    for i in 0..project.subtitle_track.len() {
        let mut changed = false;
        if total_dur > 0.3 && project.subtitle_track[i].end_sec > total_dur {
            project.subtitle_track[i].end_sec = r2(total_dur);
            changed = true;
        }
        if i + 1 < project.subtitle_track.len() {
            let next_start = project.subtitle_track[i + 1].start_sec;
            if project.subtitle_track[i].end_sec + 0.02 > next_start {
                let capped = r2((next_start - 0.02).max(project.subtitle_track[i].start_sec + 0.2));
                if capped < project.subtitle_track[i].end_sec {
                    project.subtitle_track[i].end_sec = capped;
                    changed = true;
                }
                if project.subtitle_track[i + 1].start_sec
                    < project.subtitle_track[i].end_sec + 0.02
                {
                    let new_ns = r2(project.subtitle_track[i].end_sec + 0.02);
                    if new_ns < project.subtitle_track[i + 1].end_sec - 0.15 {
                        project.subtitle_track[i + 1].start_sec = new_ns;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            clamped_short_or_overlap += 1;
        }
    }

    Ok(SubtitlePolishReport {
        subtitles_scanned,
        text_cleaned,
        glossary_replacements,
        timing_nudged,
        clamped_short_or_overlap,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutSeamSmoothItem {
    pub after_clip_index: usize,
    pub cut_time_sec: f64,
    pub delta_y: f64,
    pub action: String,
    pub transition_kind: Option<String>,
    pub brightness_delta_left: f32,
    pub brightness_delta_right: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutSeamSmoothReport {
    pub cuts_scanned: usize,
    pub harsh_seams_found: usize,
    pub transitions_added: usize,
    pub brightness_nudged: usize,
    pub skipped_existing: usize,
    pub items: Vec<CutSeamSmoothItem>,
}

/// Genre-aware idempotent luminance-seam smoother:
/// - Narrative/contemplative genres (`Documentary`, `Vlog`, `ExploreVlog`, `Explainer`, `KnowledgeTalk`):
///   inserts handle-safe `Crossfade` / `BurnBlack` dissolves across harsh luminance jumps.
/// - High-energy/hard-cut genres (`HypeMontage`, `Tvc`, `ShortDrama`, `Compare`, `PodcastClip`):
///   gently nudges brightness across the seam (protecting low-key dark shots) instead of slowing cuts;
///   `HypeMontage`/`Tvc` also add a crisp `0.18s` `FlashCut` on extreme (`>= 72`) jumps.
pub fn smooth_cut_luminance_seams(
    project: &mut TimelineProject,
    genre: DirectorGenre,
    min_delta_y: f64,
) -> Result<CutSeamSmoothReport, RenderError> {
    let thresh = min_delta_y.clamp(20.0, 90.0);
    let cont = crate::audit::audit_cut_continuity(project, None)?;
    let cuts_scanned = cont.cut_jumps.len();
    let narrative = matches!(
        genre,
        DirectorGenre::Documentary
            | DirectorGenre::Vlog
            | DirectorGenre::ExploreVlog
            | DirectorGenre::Explainer
            | DirectorGenre::KnowledgeTalk
    );

    let mut harsh_seams_found = 0_usize;
    let mut transitions_added = 0_usize;
    let mut brightness_nudged = 0_usize;
    let mut skipped_existing = 0_usize;
    let mut items = Vec::new();
    let mut dur_cache: std::collections::HashMap<String, f64> = std::collections::HashMap::new();

    for jump in cont.cut_jumps {
        if jump.delta_y < thresh {
            continue;
        }
        harsh_seams_found += 1;
        let idx = jump.after_clip_index;
        if idx + 1 >= project.video_track.len() {
            continue;
        }
        if jump.softened_by_transition
            || project
                .transitions
                .iter()
                .any(|t| t.after_clip_index == idx)
        {
            skipped_existing += 1;
            continue;
        }

        if narrative {
            let (kind, dur, kind_lbl) = if jump.delta_y >= 68.0 {
                (TransitionKind::BurnBlack, 0.40, "burn_black")
            } else {
                (TransitionKind::Crossfade, 0.38, "crossfade")
            };
            let left_dur = project.video_track[idx].duration_sec();
            let right_dur = project.video_track[idx + 1].duration_sec();
            if left_dur < dur + 0.35 || right_dur < dur + 0.35 {
                continue;
            }
            // Attempt zero-drift handle extension before adding the transition
            let half = dur * 0.5;
            let l_src = project.video_track[idx].source.clone();
            let l_max = *dur_cache.entry(l_src.clone()).or_insert_with(|| {
                probe_media(Path::new(&l_src))
                    .map(|i| i.duration_sec)
                    .unwrap_or(0.0)
            });
            if l_max > 0.25 && project.video_track[idx].out_sec + half <= l_max - 0.02 {
                project.video_track[idx].out_sec =
                    ((project.video_track[idx].out_sec + half) * 100.0).round() / 100.0;
            }
            if project.video_track[idx + 1].in_sec >= half + 0.02 {
                project.video_track[idx + 1].in_sec =
                    ((project.video_track[idx + 1].in_sec - half) * 100.0).round() / 100.0;
            }
            if project.add_transition(idx, kind, dur).is_ok() {
                transitions_added += 1;
                items.push(CutSeamSmoothItem {
                    after_clip_index: idx,
                    cut_time_sec: jump.cut_time_sec,
                    delta_y: jump.delta_y,
                    action: "transition".to_string(),
                    transition_kind: Some(kind_lbl.to_string()),
                    brightness_delta_left: 0.0,
                    brightness_delta_right: 0.0,
                });
            }
        } else {
            let lb = project.video_track[idx].brightness;
            let rb = project.video_track[idx + 1].brightness;
            if lb.abs() >= 0.04 || rb.abs() >= 0.04 {
                skipped_existing += 1;
                continue;
            }
            let step = ((jump.delta_y / 255.0) * 0.14).clamp(0.025, 0.055) as f32;
            let (mut dl, mut dr) = if jump.y_before > jump.y_after {
                (-step, step)
            } else {
                (step, -step)
            };
            // Protect dark low-key shots from milky shadow lift
            if jump.y_before < 60.0 && dl > 0.025 {
                dl = 0.025;
            }
            if jump.y_after < 60.0 && dr > 0.025 {
                dr = 0.025;
            }
            project.video_track[idx].brightness = (lb + dl).clamp(-0.12, 0.12);
            project.video_track[idx + 1].brightness = (rb + dr).clamp(-0.12, 0.12);
            brightness_nudged += 1;

            let mut added_flash: Option<String> = None;
            if matches!(genre, DirectorGenre::HypeMontage | DirectorGenre::Tvc)
                && jump.delta_y >= 72.0
                && project.video_track[idx].duration_sec() >= 0.70
                && project.video_track[idx + 1].duration_sec() >= 0.70
                && project
                    .add_transition(idx, TransitionKind::FlashCut, 0.18)
                    .is_ok()
            {
                transitions_added += 1;
                added_flash = Some("flash_cut".to_string());
            }

            items.push(CutSeamSmoothItem {
                after_clip_index: idx,
                cut_time_sec: jump.cut_time_sec,
                delta_y: jump.delta_y,
                action: if added_flash.is_some() {
                    "brightness+flash".to_string()
                } else {
                    "brightness_nudge".to_string()
                },
                transition_kind: added_flash,
                brightness_delta_left: (dl * 1000.0).round() / 1000.0,
                brightness_delta_right: (dr * 1000.0).round() / 1000.0,
            });
        }
    }

    if transitions_added > 0 {
        crate::grade::clamp_tracks_to_timeline_duration(project);
    }

    Ok(CutSeamSmoothReport {
        cuts_scanned,
        harsh_seams_found,
        transitions_added,
        brightness_nudged,
        skipped_existing,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChapterCardsReport {
    pub chapters: Vec<String>,
    pub chapter_bars_written: usize,
    pub markers_synced: usize,
    pub progress_bar_added: bool,
}

/// Idempotently builds flush cut-aligned stepping `ChapterBar` overlays (`active_index = 0..N-1`),
/// syncs timeline markers for `export_chapters_text`, and optionally attaches a bottom
/// `ProgressTracker`. Supports multi-delimiter chapter lists (`","`, `"，"`, `"\n"`, `";"`, `"；"`, `"|"`).
pub fn build_chapter_cards(
    project: &mut TimelineProject,
    chapters_raw: Option<&str>,
    include_progress_bar: bool,
    accent_color: Option<&str>,
) -> Result<ChapterCardsReport, RenderError> {
    let total_dur = project.total_duration_sec();
    if total_dur < 1.5 {
        return Ok(ChapterCardsReport {
            chapters: Vec::new(),
            chapter_bars_written: 0,
            markers_synced: 0,
            progress_bar_added: false,
        });
    }

    let parsed = chapters_raw
        .map(crate::director::parse_chapter_list)
        .unwrap_or_default();
    let chapters: Vec<String> = if !parsed.is_empty() {
        parsed
    } else {
        let from_markers: Vec<String> = project
            .markers
            .iter()
            .map(|m| m.label.trim().to_string())
            .filter(|s| !s.is_empty())
            .take(6)
            .collect();
        if from_markers.len() >= 2 {
            from_markers
        } else {
            let insp = project.inspect();
            let mut distinct_acts = 0_usize;
            let mut prev_src: Option<&str> = None;
            for c in &insp.video_clips {
                if prev_src != Some(c.source.as_str()) {
                    distinct_acts += 1;
                    prev_src = Some(c.source.as_str());
                }
            }
            let n = distinct_acts.clamp(2, 6);
            (1..=n).map(|i| format!("第{i}幕")).collect()
        }
    };

    let ch_count = chapters.len();
    let accent = accent_color
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("#D6A35D")
        .to_string();
    let is_portrait = project.canvas.height > project.canvas.width;
    let ch_y = if is_portrait { 0.08 } else { 0.06 };

    // Remove existing ChapterBar & ProgressTracker overlays for strict idempotency
    project.vector_overlays.retain(|v| {
        !matches!(
            v.kind,
            VectorOverlayKind::ChapterBar { .. } | VectorOverlayKind::ProgressTracker { .. }
        )
    });

    let insp_clips = project.inspect().video_clips;
    let cut_bounds: Vec<f64> = insp_clips.iter().map(|c| c.timeline_end_sec).collect();

    // Build source-change act starts + bilingual semantic terms (file stem + overlapping subtitles)
    let mut act_starts: Vec<(f64, String)> = Vec::new();
    let mut prev_src: Option<&str> = None;
    for c in &insp_clips {
        if prev_src != Some(c.source.as_str()) {
            act_starts.push((c.timeline_start_sec, c.source.clone()));
            prev_src = Some(c.source.as_str());
        }
    }
    let mut acts: Vec<(f64, BTreeSet<String>)> = Vec::with_capacity(act_starts.len());
    for (ai, (act_t, src)) in act_starts.iter().enumerate() {
        let act_end = act_starts.get(ai + 1).map(|x| x.0).unwrap_or(total_dur);
        let stem = Path::new(src)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let mut terms = crate::broll::extract_bilingual_terms(stem);
        for sub in &project.subtitle_track {
            if sub.end_sec > *act_t + 0.05 && sub.start_sec < act_end - 0.05 {
                terms.extend(crate::broll::extract_bilingual_terms(&sub.text));
            }
        }
        acts.push((*act_t, terms));
    }

    let ch_dur = ((total_dur - 1.2).max(1.5)) / ch_count as f64;
    let mut bounds = Vec::with_capacity(ch_count + 1);
    bounds.push(0.20_f64.min(total_dur * 0.1));
    for (ci, ch_title) in chapters.iter().enumerate().take(ch_count).skip(1) {
        let raw_t = (bounds[0] + ci as f64 * ch_dur).min(total_dur - 0.6);
        let prev_t = *bounds.last().unwrap_or(&0.20);
        let min_t = prev_t + 0.85;
        let max_t = (total_dur - 0.55 - (ch_count - 1 - ci) as f64 * 0.90).max(min_t + 0.1);

        let ch_terms = crate::broll::extract_bilingual_terms(ch_title);
        let ch_concepts: Vec<&String> = ch_terms
            .iter()
            .filter(|t| t.starts_with("concept_"))
            .collect();

        // Priority 1: semantic match to source-change act (concept match weighted 4x)
        let semantic_pick = acts
            .iter()
            .filter(|(t, _)| *t >= min_t && *t <= max_t)
            .map(|(t, act_terms)| {
                let concept_hits = ch_concepts
                    .iter()
                    .filter(|c| act_terms.contains(c.as_str()))
                    .count();
                let term_hits = ch_terms
                    .iter()
                    .filter(|term| {
                        !term.starts_with("concept_") && act_terms.contains(term.as_str())
                    })
                    .count();
                let score = concept_hits * 4 + term_hits;
                (*t, score)
            })
            .filter(|&(_, score)| score > 0)
            .max_by(|a, b| {
                a.1.cmp(&b.1)
                    .then_with(|| (b.0 - raw_t).abs().total_cmp(&(a.0 - raw_t).abs()))
            })
            .map(|(t, _)| t);

        let chosen = if let Some(t) = semantic_pick {
            t
        } else if acts.len() >= 2
            && let Some((t, _)) = acts
                .iter()
                .filter(|(t, _)| *t >= min_t && *t <= max_t && (*t - raw_t).abs() <= 3.5)
                .min_by(|a, b| (a.0 - raw_t).abs().total_cmp(&(b.0 - raw_t).abs()))
        {
            // Priority 2: nearest source-change act cut within +/- 3.5s
            *t
        } else {
            // Priority 3: nearest clip cut within +/- 2.5s, else raw proportional split
            cut_bounds
                .iter()
                .copied()
                .filter(|&ct| (ct - raw_t).abs() <= 2.5 && ct >= min_t && ct <= max_t)
                .min_by(|a, b| (a - raw_t).abs().total_cmp(&(b - raw_t).abs()))
                .unwrap_or_else(|| raw_t.clamp(min_t, max_t))
        };
        bounds.push(chosen.max(prev_t + 0.4));
    }
    bounds.push((total_dur - 0.3).max(bounds.last().copied().unwrap_or(0.20) + 0.4));

    let mut chapter_bars_written = 0_usize;
    let mut markers_synced = 0_usize;
    project
        .markers
        .retain(|m| !m.author.eq_ignore_ascii_case("auto-chapter"));
    for ci in 0..ch_count {
        let s = (bounds[ci].min(total_dur - 0.4) * 100.0).round() / 100.0;
        let e = (bounds[ci + 1].min(total_dur - 0.25) * 100.0).round() / 100.0;
        if e > s + 0.35
            && project
                .add_vector_overlay(
                    s,
                    e,
                    0.5,
                    ch_y,
                    VectorOverlayKind::ChapterBar {
                        chapters: chapters.clone(),
                        active_index: ci,
                        accent_color: accent.clone(),
                        theme: WeChatTheme::Dark,
                    },
                )
                .is_ok()
        {
            chapter_bars_written += 1;
        }
        let mk_t = if ci == 0 { 0.0 } else { s };
        let already = project
            .markers
            .iter()
            .any(|m| (m.time_sec - mk_t).abs() < 0.3 && m.label.trim() == chapters[ci].trim());
        if !already
            && project
                .add_marker(
                    mk_t,
                    chapters[ci].clone(),
                    Some(accent.clone()),
                    "auto-chapter",
                    None,
                )
                .is_ok()
        {
            markers_synced += 1;
        }
    }

    let mut progress_bar_added = false;
    if include_progress_bar
        && project
            .add_vector_overlay(
                0.0,
                total_dur,
                0.5,
                if is_portrait { 0.96 } else { 0.97 },
                VectorOverlayKind::ProgressTracker {
                    total_duration_sec: total_dur,
                    label: None,
                    accent_color: accent,
                    position_top: false,
                },
            )
            .is_ok()
    {
        progress_bar_added = true;
    }

    Ok(ChapterCardsReport {
        chapters,
        chapter_bars_written,
        markers_synced,
        progress_bar_added,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EndCardReport {
    pub headline: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub fade_out_added: bool,
    pub bgm_fade_smoothed: bool,
    pub replaced_existing: bool,
}

/// Idempotently appends a breathing closing `HookTitleCard` with smooth fade-in/out keyframes,
/// ensures a closing `EffectKind::FadeOut`, and smooths trailing BGM fade-out (>= 0.85s).
pub fn apply_breathing_end_card(
    project: &mut TimelineProject,
    headline: &str,
    subheadline: Option<&str>,
    badge: Option<&str>,
    duration_sec: f64,
    accent_color: Option<&str>,
) -> Result<EndCardReport, RenderError> {
    let total_dur = project.total_duration_sec();
    if total_dur < 3.0 {
        return Err(RenderError::Timeline(format!(
            "apply_breathing_end_card requires timeline >= 3.0s (got {total_dur:.2}s)"
        )));
    }
    let trimmed = headline.trim();
    if trimmed.is_empty() {
        return Err(RenderError::Timeline(
            "end card headline cannot be empty".to_string(),
        ));
    }

    let d = duration_sec.clamp(1.6, 4.0).min(total_dur * 0.40);
    let end_sec = ((total_dur - 0.15).max(d + 0.1) * 100.0).round() / 100.0;
    let start_sec = ((end_sec - d).max(0.0) * 100.0).round() / 100.0;
    let is_portrait = project.canvas.height > project.canvas.width;
    let y = if is_portrait { 0.42 } else { 0.44 };
    let accent = accent_color
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("#F59E0B")
        .to_string();

    let prev_len = project.vector_overlays.len();
    project.vector_overlays.retain(|v| {
        !(matches!(v.kind, VectorOverlayKind::HookTitleCard { .. })
            && v.start_sec >= total_dur * 0.55)
    });
    let replaced_existing = project.vector_overlays.len() < prev_len;

    let card_id = project
        .add_vector_overlay(
            start_sec,
            end_sec,
            0.5,
            y,
            VectorOverlayKind::HookTitleCard {
                headline: trimmed.to_string(),
                subheadline: subheadline.unwrap_or_default().trim().to_string(),
                badge: badge.unwrap_or("KUMOCUT").trim().to_string(),
                accent_color: accent,
            },
        )
        .map_err(|e| RenderError::Timeline(e.to_string()))?;
    if let Some(item) = project.vector_overlays.iter_mut().find(|v| v.id == card_id) {
        let local_dur = (end_sec - start_sec).max(0.6);
        let fi = 0.35_f64.min(local_dur * 0.30);
        let fo_start = (local_dur - 0.45).max(fi + 0.1);
        item.keyframes = vec![
            Keyframe {
                property: KeyframeProperty::Opacity,
                time_sec: 0.0,
                value: 0.0,
                easing: EasingKind::EaseOut,
            },
            Keyframe {
                property: KeyframeProperty::Opacity,
                time_sec: fi,
                value: 1.0,
                easing: EasingKind::Linear,
            },
            Keyframe {
                property: KeyframeProperty::Opacity,
                time_sec: fo_start,
                value: 1.0,
                easing: EasingKind::EaseIn,
            },
            Keyframe {
                property: KeyframeProperty::Opacity,
                time_sec: local_dur,
                value: 0.0,
                easing: EasingKind::Linear,
            },
        ];
    }

    let has_fade_out = project
        .effects
        .iter()
        .any(|fx| matches!(fx.kind, EffectKind::FadeOut { .. }) && fx.start_sec >= total_dur - 1.2);
    let mut fade_out_added = false;
    if !has_fade_out {
        let fo_dur = 0.70_f64.min(total_dur * 0.25);
        if project
            .add_effect(
                EffectKind::FadeOut {
                    duration_sec: fo_dur,
                },
                (total_dur - fo_dur).max(0.0),
            )
            .is_ok()
        {
            fade_out_added = true;
        }
    }

    let mut bgm_fade_smoothed = false;
    for bgm in &mut project.bgm_track {
        let bgm_end = bgm.end_sec.unwrap_or(total_dur);
        if bgm_end >= total_dur - 1.5 && bgm.fade_out_sec < 0.85 {
            bgm.fade_out_sec = 0.85;
            bgm_fade_smoothed = true;
        }
    }

    Ok(EndCardReport {
        headline: trimmed.to_string(),
        start_sec,
        end_sec,
        fade_out_added,
        bgm_fade_smoothed,
        replaced_existing,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveAmbienceClipItem {
    pub clip_id: String,
    pub source_name: String,
    pub measured_mean_db: f64,
    pub old_volume: f32,
    pub new_volume: f32,
    pub delta_db: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveAmbienceBalanceReport {
    pub clips_analyzed: usize,
    pub clips_leveled: usize,
    pub loudest_source_mean_db: Option<f64>,
    pub recommended_original_duck_db: Option<f32>,
    pub target_ambience_db: f64,
    pub items: Vec<LiveAmbienceClipItem>,
}

fn measure_clip_mean_volume_db(path: &Path, in_sec: f64, dur_sec: f64) -> Option<f64> {
    if !path.exists() || ensure_ffmpeg().is_err() {
        return None;
    }
    let eff_in = in_sec.max(0.0);
    let eff_dur = dur_sec.clamp(0.1, 30.0);
    let args = vec![
        "-ss".to_string(),
        format!("{eff_in:.3}"),
        "-t".to_string(),
        format!("{eff_dur:.3}"),
        "-i".to_string(),
        path.to_string_lossy().to_string(),
        "-af".to_string(),
        "volumedetect".to_string(),
        "-vn".to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];
    let out = run_command("ffmpeg", &args).ok()?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    for line in stderr.lines() {
        if let Some(idx) = line.find("mean_volume:") {
            let tail = line[idx + "mean_volume:".len()..].trim();
            let tok = tail.split_whitespace().next()?;
            if tok.contains("inf") || tok.contains("INF") {
                return None;
            }
            if let Ok(v) = tok.parse::<f64>()
                && v.is_finite()
            {
                return Some(v);
            }
        }
    }
    None
}

/// Measures unmuted video clip RMS (`mean_volume`) via FFmpeg `volumedetect`, idempotently
/// trims overly loud live camera audio (e.g. festival drums / crowds) toward `target_ambience_db`
/// with a `±1.2 dB` deadband, and deepens `original_duck_db` when voiceover coexists with loud
/// native audio. Silent or missing-audio clips are skipped gracefully.
pub fn balance_live_ambience(
    project: &mut TimelineProject,
    target_ambience_db: f64,
) -> Result<LiveAmbienceBalanceReport, RenderError> {
    let target_db = target_ambience_db.clamp(-32.0, -16.0);
    let mut cache: HashMap<(String, i64, i64), Option<f64>> = HashMap::new();
    let mut clips_analyzed = 0_usize;
    let mut clips_leveled = 0_usize;
    let mut loudest_source_mean_db: Option<f64> = None;
    let mut items = Vec::new();

    for clip in &mut project.video_track {
        if clip.mute || clip.volume <= 0.01 {
            continue;
        }
        let dur = clip.out_sec - clip.in_sec;
        if dur <= 0.08 {
            continue;
        }
        let cache_key = (
            clip.source.clone(),
            (clip.in_sec * 10.0).round() as i64,
            (dur * 10.0).round() as i64,
        );
        let raw_mean_opt = *cache.entry(cache_key).or_insert_with(|| {
            measure_clip_mean_volume_db(Path::new(&clip.source), clip.in_sec, dur)
        });
        let Some(raw_mean_db) = raw_mean_opt else {
            continue;
        };
        clips_analyzed += 1;
        loudest_source_mean_db = Some(
            loudest_source_mean_db
                .map(|cur| cur.max(raw_mean_db))
                .unwrap_or(raw_mean_db),
        );

        let old_vol = clip.volume;
        let effective_db = raw_mean_db + 20.0 * (old_vol as f64).log10();
        let delta_db = if effective_db > target_db + 1.2 {
            (target_db - effective_db).clamp(-16.0, 0.0)
        } else if effective_db < target_db - 10.0 && raw_mean_db > -45.0 && old_vol < 0.95 {
            (target_db - 6.0 - effective_db).clamp(0.0, 3.5)
        } else {
            0.0
        };
        if delta_db.abs() < 0.01 {
            continue;
        }
        let new_vol_f64 = ((old_vol as f64) * 10_f64.powf(delta_db / 20.0)).clamp(0.16, 1.0);
        let new_vol = ((new_vol_f64 * 1000.0).round() / 1000.0) as f32;
        if (new_vol - old_vol).abs() >= 0.015 {
            clip.volume = new_vol;
            clips_leveled += 1;
            let source_name = Path::new(&clip.source)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&clip.source)
                .to_string();
            items.push(LiveAmbienceClipItem {
                clip_id: clip.id.clone(),
                source_name,
                measured_mean_db: (raw_mean_db * 100.0).round() / 100.0,
                old_volume: old_vol,
                new_volume: new_vol,
                delta_db: (delta_db * 100.0).round() / 100.0,
            });
        }
    }

    let has_vo = project
        .audio_beds
        .iter()
        .any(|b| b.kind == AudioBedKind::Voiceover);
    let recommended_original_duck_db = if has_vo && let Some(loudest) = loudest_source_mean_db {
        let rec_duck = if loudest >= -18.0 {
            -13.5_f32
        } else if loudest >= -22.0 {
            -12.0_f32
        } else {
            -11.0_f32
        };
        project.original_duck_db = Some(
            project
                .original_duck_db
                .map(|cur| cur.min(rec_duck))
                .unwrap_or(rec_duck),
        );
        project.original_duck_db
    } else {
        None
    };

    Ok(LiveAmbienceBalanceReport {
        clips_analyzed,
        clips_leveled,
        loudest_source_mean_db: loudest_source_mean_db.map(|v| (v * 100.0).round() / 100.0),
        recommended_original_duck_db,
        target_ambience_db: target_db,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlaySubjectMoveItem {
    pub overlay_id: String,
    pub kind: String,
    pub old_x: f64,
    pub old_y: f64,
    pub new_x: f64,
    pub new_y: f64,
    pub old_busyness: f64,
    pub new_busyness: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubjectOverlayDodgeReport {
    pub overlays_scanned: usize,
    pub overlays_moved: usize,
    pub frames_analyzed: usize,
    pub items: Vec<OverlaySubjectMoveItem>,
}

fn region_visual_busyness(
    rgba: &[u8],
    w: u32,
    h: u32,
    norm_x: f64,
    norm_y: f64,
    box_w: f64,
    box_h: f64,
) -> f64 {
    if w < 4 || h < 4 || rgba.len() < (w as usize * h as usize * 4) {
        return 0.0;
    }
    let x0 = (((norm_x - box_w * 0.5).clamp(0.0, 0.96)) * w as f64).floor() as u32;
    let x1 = (((norm_x + box_w * 0.5).clamp(0.04, 1.0)) * w as f64)
        .ceil()
        .min((w - 1) as f64) as u32;
    let y0 = (((norm_y - box_h * 0.5).clamp(0.0, 0.96)) * h as f64).floor() as u32;
    let y1 = (((norm_y + box_h * 0.5).clamp(0.04, 1.0)) * h as f64)
        .ceil()
        .min((h - 1) as f64) as u32;
    if x1 <= x0 || y1 <= y0 {
        return 0.0;
    }
    let luma_at = |px: u32, py: u32| -> f64 {
        let off = ((py * w + px) * 4) as usize;
        0.2126 * rgba[off] as f64 + 0.7152 * rgba[off + 1] as f64 + 0.0722 * rgba[off + 2] as f64
    };
    let rgb_diff = |ax: u32, ay: u32, bx: u32, by: u32| -> f64 {
        let a = ((ay * w + ax) * 4) as usize;
        let b = ((by * w + bx) * 4) as usize;
        ((rgba[a] as f64 - rgba[b] as f64).abs()
            + (rgba[a + 1] as f64 - rgba[b + 1] as f64).abs()
            + (rgba[a + 2] as f64 - rgba[b + 2] as f64).abs())
            / 3.0
    };
    let mut sum = 0.0_f64;
    let mut count = 0_usize;
    for py in y0..y1 {
        for px in x0..x1 {
            let l = luma_at(px, py);
            let gx = (luma_at(px + 1, py) - l).abs();
            let gy = (luma_at(px, py + 1) - l).abs();
            sum += gx + gy + 0.5 * (rgb_diff(px, py, px + 1, py) + rgb_diff(px, py, px, py + 1));
            count += 1;
        }
    }
    if count == 0 { 0.0 } else { sum / count as f64 }
}

/// Samples the active video frame under each editorial overlay card and idempotently moves cards
/// away from visually busy focal subjects (logos, faces, high-contrast heroes) into calm areas
/// while avoiding collisions with `ChapterBar`, bottom subtitles, `AudioVisualizer`, and other cards.
pub fn reposition_overlays_for_subject(
    project: &mut TimelineProject,
) -> Result<SubjectOverlayDodgeReport, RenderError> {
    if project.video_track.is_empty() || project.vector_overlays.is_empty() {
        return Ok(SubjectOverlayDodgeReport {
            overlays_scanned: project.vector_overlays.len(),
            overlays_moved: 0,
            frames_analyzed: 0,
            items: Vec::new(),
        });
    }

    let is_portrait = project.canvas.height > project.canvas.width;
    let (sample_w, sample_h) = if is_portrait {
        (180_u32, 320_u32)
    } else {
        (320_u32, 180_u32)
    };
    let clips = project.inspect().video_clips;
    let mut frame_cache: HashMap<(String, i64), Option<Vec<u8>>> = HashMap::new();
    let mut frames_analyzed = 0_usize;
    let mut overlays_scanned = 0_usize;
    let mut items = Vec::new();
    let r2 = |v: f64| (v * 100.0).round() / 100.0;

    let orig_overlays = project.vector_overlays.clone();
    for i in 0..project.vector_overlays.len() {
        let ov_kind = project.vector_overlays[i].kind.clone();
        let (kind_name, is_loc, box_w, box_h) = match &ov_kind {
            VectorOverlayKind::QuoteCard { .. } => (
                "quote_card",
                false,
                if is_portrait { 0.78 } else { 0.50 },
                if is_portrait { 0.14 } else { 0.16 },
            ),
            VectorOverlayKind::InfoCard { .. } => ("info_card", false, 0.34, 0.16),
            VectorOverlayKind::StatCallout { .. } => ("stat_callout", false, 0.28, 0.14),
            VectorOverlayKind::LocationStamp { .. } => ("location_stamp", true, 0.24, 0.10),
            VectorOverlayKind::LowerThird { .. } => ("lower_third", false, 0.36, 0.12),
            VectorOverlayKind::CompareLabel { .. } => ("compare_label", false, 0.38, 0.10),
            _ => continue,
        };
        overlays_scanned += 1;

        let ov_start = project.vector_overlays[i].start_sec;
        let ov_end = project.vector_overlays[i].end_sec;
        let old_x = project.vector_overlays[i].x;
        let old_y = project.vector_overlays[i].y;
        let mid_t = (ov_start + ov_end) * 0.5;
        let Some(clip) = clips
            .iter()
            .find(|c| mid_t >= c.timeline_start_sec - 0.05 && mid_t <= c.timeline_end_sec + 0.05)
        else {
            continue;
        };
        let speed = project
            .video_track
            .iter()
            .find(|c| c.id == clip.id)
            .map(|c| c.effective_speed())
            .unwrap_or(1.0);
        let src_t = (clip.in_sec + (mid_t - clip.timeline_start_sec).max(0.0) * speed)
            .clamp(clip.in_sec, (clip.out_sec - 0.05).max(clip.in_sec));
        let cache_key = (clip.source.clone(), (src_t * 4.0).round() as i64);
        let rgba_opt = frame_cache.entry(cache_key).or_insert_with(|| {
            let p = Path::new(&clip.source);
            if !p.exists() {
                return None;
            }
            frames_analyzed += 1;
            crate::storyboard::extract_scaled_rgba_frame(p, src_t, sample_w, sample_h).ok()
        });
        let Some(rgba) = rgba_opt.as_ref() else {
            continue;
        };

        let cur_busy = region_visual_busyness(rgba, sample_w, sample_h, old_x, old_y, box_w, box_h);
        if cur_busy < 6.0 {
            continue;
        }

        let has_overlap_chapter = orig_overlays.iter().enumerate().any(|(j, other)| {
            j != i
                && matches!(other.kind, VectorOverlayKind::ChapterBar { .. })
                && other.end_sec > ov_start + 0.1
                && other.start_sec < ov_end - 0.1
        });
        let has_overlap_bottom_sub = project.subtitle_track.iter().any(|s| {
            s.end_sec > ov_start + 0.1
                && s.start_sec < ov_end - 0.1
                && matches!(
                    s.position,
                    SubtitlePosition::Bottom
                        | SubtitlePosition::BottomLeft
                        | SubtitlePosition::BottomRight
                )
        });

        let candidates: Vec<(f64, f64)> = if is_portrait {
            if is_loc {
                vec![(0.28, 0.18), (0.72, 0.18), (0.28, 0.24), (0.72, 0.24)]
            } else {
                vec![(0.50, 0.17), (0.50, 0.22), (0.50, 0.30), (0.50, 0.40)]
            }
        } else if is_loc {
            let mut c = vec![(0.18, 0.22), (0.82, 0.22)];
            if !has_overlap_chapter {
                c.push((0.18, 0.16));
                c.push((0.82, 0.16));
            }
            c
        } else {
            vec![
                (0.50, 0.22),
                (0.26, 0.22),
                (0.74, 0.22),
                (0.28, 0.24),
                (0.72, 0.24),
                (0.28, 0.48),
                (0.72, 0.48),
                (0.50, 0.48),
            ]
        };

        let mut best: Option<(f64, f64, f64)> = None;
        for (cx, cy) in candidates {
            if has_overlap_chapter && cy - box_h * 0.5 < 0.12 {
                continue;
            }
            if has_overlap_bottom_sub && cy + box_h * 0.5 > 0.72 {
                continue;
            }
            if let Some(viz) = &project.audio_visualizer {
                let vy0 = viz.y_ratio as f64 - 0.02;
                let vy1 = (viz.y_ratio + viz.height_ratio) as f64 + 0.02;
                let cy0 = cy - box_h * 0.5;
                let cy1 = cy + box_h * 0.5;
                if cy1 > vy0 && cy0 < vy1 {
                    continue;
                }
            }
            let mut probe_ov = project.vector_overlays[i].clone();
            probe_ov.x = cx;
            probe_ov.y = cy;
            let collides = project
                .vector_overlays
                .iter()
                .enumerate()
                .any(|(j, other)| {
                    j != i && crate::audit::vector_overlays_collide(&probe_ov, other)
                });
            if collides {
                continue;
            }
            let busy = region_visual_busyness(rgba, sample_w, sample_h, cx, cy, box_w, box_h);
            if best.is_none_or(|(_, _, bb)| busy < bb) {
                best = Some((cx, cy, busy));
            }
        }

        let busy_ratio = if is_portrait { 1.15 } else { 1.25 };
        let min_delta = if is_portrait { 0.045 } else { 0.08 };
        if let Some((bx, by, best_busy)) = best
            && best_busy * busy_ratio < cur_busy
            && ((bx - old_x).abs() + (by - old_y).abs()) >= min_delta
        {
            project.vector_overlays[i].x = bx;
            project.vector_overlays[i].y = by;
            items.push(OverlaySubjectMoveItem {
                overlay_id: project.vector_overlays[i].id.clone(),
                kind: kind_name.to_string(),
                old_x: r2(old_x),
                old_y: r2(old_y),
                new_x: r2(bx),
                new_y: r2(by),
                old_busyness: r2(cur_busy),
                new_busyness: r2(best_busy),
            });
        }
    }

    let overlays_moved = items.len();
    Ok(SubjectOverlayDodgeReport {
        overlays_scanned,
        overlays_moved,
        frames_analyzed,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitlePhrasingItem {
    pub subtitle_id: String,
    pub action: String,
    pub before_text: String,
    pub after_text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitlePhrasingReport {
    pub subtitles_scanned: usize,
    pub before_issues: usize,
    pub after_issues: usize,
    pub cues_rebalanced: usize,
    pub dangling_splits_fixed: usize,
    pub orphan_cues_merged: usize,
    pub phrasing_score_0_100: u32,
    pub items: Vec<SubtitlePhrasingItem>,
}

fn sub_display_units(s: &str) -> f64 {
    s.replace("**", "")
        .chars()
        .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
        .sum()
}

fn count_phrasing_issues(subs: &[kumocut_timeline::SubtitleItem], max_units: f64) -> usize {
    let mut issues = 0_usize;
    for i in 0..subs.len() {
        if i + 1 < subs.len() {
            let gap = subs[i + 1].start_sec - subs[i].end_sec;
            if gap <= 0.65
                && crate::voice::is_dangling_cjk_tail(&subs[i].text)
                && sub_display_units(&subs[i].text) <= max_units + 1.0
            {
                let next_ok = (!subs[i].words.is_empty() && subs[i + 1].words.len() >= 2)
                    || (subs[i].words.is_empty() && sub_display_units(&subs[i + 1].text) >= 4.0);
                if next_ok {
                    issues += 1;
                }
            }
        }
        if i > 0 {
            let gap = subs[i].start_sec - subs[i - 1].end_sec;
            let u_cur = sub_display_units(&subs[i].text);
            let u_prev = sub_display_units(&subs[i - 1].text);
            if u_cur <= 3.0 && gap <= 0.55 && u_prev + u_cur <= max_units + 1.5 {
                issues += 1;
            }
        }
    }
    issues
}

/// Idempotently repairs dangling CJK verb/particle subtitle splits (e.g. `"把巨大的火箭推向"` +
/// `"发射台 用克制与耐心"`) and merges tiny orphan trailing cues (`<= 3.0` units) into adjacent
/// cues when room permits, preserving exact `TimedWord` boundaries when present.
pub fn rebalance_subtitle_phrasing(project: &mut TimelineProject) -> SubtitlePhrasingReport {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let is_vert = project.canvas.height > project.canvas.width;
    let max_units = if is_vert { 13.5 } else { 21.0 };
    let subtitles_scanned = project.subtitle_track.len();
    if subtitles_scanned < 2 {
        return SubtitlePhrasingReport {
            subtitles_scanned,
            before_issues: 0,
            after_issues: 0,
            cues_rebalanced: 0,
            dangling_splits_fixed: 0,
            orphan_cues_merged: 0,
            phrasing_score_0_100: 100,
            items: Vec::new(),
        };
    }

    let before_issues = count_phrasing_issues(&project.subtitle_track, max_units);
    let mut dangling_splits_fixed = 0_usize;
    let mut orphan_cues_merged = 0_usize;
    let mut items = Vec::new();

    // Pass 1: Dangling CJK split repair across adjacent pairs
    for i in 0..(project.subtitle_track.len() - 1) {
        let gap = project.subtitle_track[i + 1].start_sec - project.subtitle_track[i].end_sec;
        if gap > 0.65 || !crate::voice::is_dangling_cjk_tail(&project.subtitle_track[i].text) {
            continue;
        }
        let u_cur = sub_display_units(&project.subtitle_track[i].text);
        if !project.subtitle_track[i].words.is_empty()
            && project.subtitle_track[i + 1].words.len() >= 2
        {
            let w0_units = sub_display_units(&project.subtitle_track[i + 1].words[0].text);
            if u_cur + w0_units <= max_units + 2.0 {
                let before_text = format!(
                    "{} | {}",
                    project.subtitle_track[i].text,
                    project.subtitle_track[i + 1].text
                );
                let w0 = project.subtitle_track[i + 1].words.remove(0);
                let new_end = r2(w0.end_sec.max(project.subtitle_track[i].end_sec));
                let next_start = r2(project.subtitle_track[i + 1].words[0]
                    .start_sec
                    .max(new_end));
                let moved_tok = w0.text.clone();
                project.subtitle_track[i].words.push(w0);
                project.subtitle_track[i].text =
                    format!("{}{}", project.subtitle_track[i].text.trim_end(), moved_tok);
                let stripped = project.subtitle_track[i + 1]
                    .text
                    .trim_start()
                    .strip_prefix(&moved_tok)
                    .map(|s| s.trim_start().to_string())
                    .unwrap_or_else(|| {
                        project.subtitle_track[i + 1]
                            .words
                            .iter()
                            .map(|w| w.text.as_str())
                            .collect::<Vec<_>>()
                            .join("")
                    });
                project.subtitle_track[i + 1].text = stripped;
                project.subtitle_track[i].end_sec = new_end;
                project.subtitle_track[i + 1].start_sec = next_start;
                let after_text = format!(
                    "{} | {}",
                    project.subtitle_track[i].text,
                    project.subtitle_track[i + 1].text
                );
                dangling_splits_fixed += 1;
                items.push(SubtitlePhrasingItem {
                    subtitle_id: project.subtitle_track[i].id.clone(),
                    action: "fix_dangling_split".to_string(),
                    before_text,
                    after_text,
                });
            }
        } else if project.subtitle_track[i].words.is_empty()
            && sub_display_units(&project.subtitle_track[i + 1].text) >= 4.0
        {
            let next_t = project.subtitle_track[i + 1].text.trim_start();
            let head_tok: String = if let Some(pos) = next_t
                .find(|c: char| c.is_whitespace() || matches!(c, '，' | ',' | '。' | '、' | '；'))
                && pos > 0
            {
                next_t[..pos].to_string()
            } else {
                next_t.chars().take(3).collect()
            };
            let rest = next_t
                .strip_prefix(&head_tok)
                .unwrap_or("")
                .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '，' | ',' | '、'))
                .to_string();
            let head_u = sub_display_units(&head_tok);
            let rest_u = sub_display_units(&rest);
            if !head_tok.is_empty() && rest_u >= 2.0 && u_cur + head_u <= max_units + 2.0 {
                let before_text = format!(
                    "{} | {}",
                    project.subtitle_track[i].text,
                    project.subtitle_track[i + 1].text
                );
                let next_s = project.subtitle_track[i + 1].start_sec;
                let next_e = project.subtitle_track[i + 1].end_sec;
                let frac = (head_u / (head_u + rest_u)).clamp(0.10, 0.55);
                let split_t = r2(next_s + (next_e - next_s) * frac);
                project.subtitle_track[i].text =
                    format!("{}{}", project.subtitle_track[i].text.trim_end(), head_tok);
                project.subtitle_track[i + 1].text = rest;
                project.subtitle_track[i].end_sec = split_t;
                project.subtitle_track[i + 1].start_sec = split_t;
                let after_text = format!(
                    "{} | {}",
                    project.subtitle_track[i].text,
                    project.subtitle_track[i + 1].text
                );
                dangling_splits_fixed += 1;
                items.push(SubtitlePhrasingItem {
                    subtitle_id: project.subtitle_track[i].id.clone(),
                    action: "fix_dangling_split".to_string(),
                    before_text,
                    after_text,
                });
            }
        }
    }

    // Pass 2: Merge tiny orphan cues (<= 3.0 units) into adjacent previous cue when space allows
    let mut i = 1_usize;
    while i < project.subtitle_track.len() {
        let gap = project.subtitle_track[i].start_sec - project.subtitle_track[i - 1].end_sec;
        let u_cur = sub_display_units(&project.subtitle_track[i].text);
        let u_prev = sub_display_units(&project.subtitle_track[i - 1].text);
        if u_cur <= 3.0 && gap <= 0.55 && u_prev + u_cur <= max_units + 1.5 {
            let tail = project.subtitle_track.remove(i);
            let before_text = format!("{} | {}", project.subtitle_track[i - 1].text, tail.text);
            let needs_space = project.subtitle_track[i - 1]
                .text
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric())
                && tail
                    .text
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric());
            project.subtitle_track[i - 1].text = if needs_space {
                format!(
                    "{} {}",
                    project.subtitle_track[i - 1].text.trim_end(),
                    tail.text.trim_start()
                )
            } else {
                format!(
                    "{}{}",
                    project.subtitle_track[i - 1].text.trim_end(),
                    tail.text.trim_start()
                )
            };
            project.subtitle_track[i - 1].end_sec =
                project.subtitle_track[i - 1].end_sec.max(tail.end_sec);
            if !project.subtitle_track[i - 1].words.is_empty() && !tail.words.is_empty() {
                project.subtitle_track[i - 1].words.extend(tail.words);
            }
            let after_text = project.subtitle_track[i - 1].text.clone();
            orphan_cues_merged += 1;
            items.push(SubtitlePhrasingItem {
                subtitle_id: project.subtitle_track[i - 1].id.clone(),
                action: "merge_orphan_cue".to_string(),
                before_text,
                after_text,
            });
            continue;
        }
        i += 1;
    }

    let after_issues = count_phrasing_issues(&project.subtitle_track, max_units);
    let phrasing_score_0_100 = (100 - after_issues as i32 * 15).clamp(0, 100) as u32;
    SubtitlePhrasingReport {
        subtitles_scanned,
        before_issues,
        after_issues,
        cues_rebalanced: dangling_splits_fixed + orphan_cues_merged,
        dangling_splits_fixed,
        orphan_cues_merged,
        phrasing_score_0_100,
        items,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FocalKenBurnsItem {
    pub clip_id: String,
    pub direction: String,
    pub focal_x: f64,
    pub focal_y: f64,
    pub max_scale: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FocalKenBurnsReport {
    pub clips_scanned: usize,
    pub clips_animated: usize,
    pub skipped_existing_keyframes: usize,
    pub items: Vec<FocalKenBurnsItem>,
}

pub(crate) fn estimate_focal_center(rgba: &[u8], w: u32, h: u32) -> (f64, f64) {
    if w < 4 || h < 4 || rgba.len() < (w as usize * h as usize * 4) {
        return (0.5, 0.5);
    }
    let luma_at = |px: u32, py: u32| -> f64 {
        let off = ((py * w + px) * 4) as usize;
        0.2126 * rgba[off] as f64 + 0.7152 * rgba[off + 1] as f64 + 0.0722 * rgba[off + 2] as f64
    };
    let mut wx_sum = 0.0_f64;
    let mut wy_sum = 0.0_f64;
    let mut w_total = 0.0_f64;
    for py in 0..(h - 1) {
        for px in 0..(w - 1) {
            let l = luma_at(px, py);
            let gx = (luma_at(px + 1, py) - l).abs();
            let gy = (luma_at(px, py + 1) - l).abs();
            let a = ((py * w + px) * 4) as usize;
            let bx = ((py * w + px + 1) * 4) as usize;
            let by = (((py + 1) * w + px) * 4) as usize;
            let cx = ((rgba[a] as f64 - rgba[bx] as f64).abs()
                + (rgba[a + 1] as f64 - rgba[bx + 1] as f64).abs()
                + (rgba[a + 2] as f64 - rgba[bx + 2] as f64).abs())
                / 3.0;
            let cy = ((rgba[a] as f64 - rgba[by] as f64).abs()
                + (rgba[a + 1] as f64 - rgba[by + 1] as f64).abs()
                + (rgba[a + 2] as f64 - rgba[by + 2] as f64).abs())
                / 3.0;
            let energy = gx + gy + 0.5 * (cx + cy);
            if energy >= 4.0 {
                let nx = (px as f64 + 0.5) / w as f64;
                let ny = (py as f64 + 0.5) / h as f64;
                wx_sum += nx * energy;
                wy_sum += ny * energy;
                w_total += energy;
            }
        }
    }
    if w_total < 1e-3 {
        (0.5, 0.5)
    } else {
        (
            (wx_sum / w_total).clamp(0.15, 0.85),
            (wy_sum / w_total).clamp(0.15, 0.85),
        )
    }
}

/// Idempotently applies subtle black-bar-free alternating `push_in` / `pull_out` Ken Burns
/// `Scale` + `X` + `Y` keyframes aimed at the visual edge-energy focal point of each `Cover` clip
/// (`dur >= 2.0s`). Skips clips that already carry `Scale`, `X`, or `Y` keyframes.
pub fn apply_focal_ken_burns(
    project: &mut TimelineProject,
    max_zoom_scale: f64,
) -> Result<FocalKenBurnsReport, RenderError> {
    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
    let zoom = r3(max_zoom_scale.clamp(1.04, 1.18));
    let max_pan = (zoom - 1.0) * 0.45;
    let mut clips_scanned = 0_usize;
    let mut clips_animated = 0_usize;
    let mut skipped_existing_keyframes = 0_usize;
    let mut items = Vec::new();

    for clip in &mut project.video_track {
        let dur = (clip.out_sec - clip.in_sec) / clip.effective_speed();
        if clip.fit_mode != FitMode::Cover || dur < 2.0 {
            continue;
        }
        clips_scanned += 1;
        let has_spatial = clip.keyframes.iter().any(|k| {
            matches!(
                k.property,
                KeyframeProperty::Scale | KeyframeProperty::X | KeyframeProperty::Y
            )
        });
        if has_spatial {
            skipped_existing_keyframes += 1;
            continue;
        }

        let p = Path::new(&clip.source);
        if !p.exists() {
            continue;
        }
        let mid_src_t = (clip.in_sec + clip.out_sec) * 0.5;
        let Ok(rgba) = crate::storyboard::extract_scaled_rgba_frame(p, mid_src_t, 320, 180) else {
            continue;
        };
        let (focal_x, focal_y) = estimate_focal_center(&rgba, 320, 180);
        let pan_x = r3(-((focal_x - 0.5) * (zoom - 1.0) * 0.90).clamp(-max_pan, max_pan));
        let pan_y = r3(-((focal_y - 0.5) * (zoom - 1.0) * 0.90).clamp(-max_pan, max_pan));

        let push_in = clips_animated.is_multiple_of(2);
        let (s0, x0, y0, s1, x1, y1, direction) = if push_in {
            (1.0, 0.0, 0.0, zoom, pan_x, pan_y, "push_in")
        } else {
            (zoom, pan_x, pan_y, 1.0, 0.0, 0.0, "pull_out")
        };

        let t_end = r3(dur);
        clip.motion = ClipMotion::None;
        clip.keyframes.extend([
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::Scale,
                value: s0,
                easing: EasingKind::EaseInOut,
            },
            Keyframe {
                time_sec: t_end,
                property: KeyframeProperty::Scale,
                value: s1,
                easing: EasingKind::EaseInOut,
            },
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::X,
                value: x0,
                easing: EasingKind::EaseInOut,
            },
            Keyframe {
                time_sec: t_end,
                property: KeyframeProperty::X,
                value: x1,
                easing: EasingKind::EaseInOut,
            },
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::Y,
                value: y0,
                easing: EasingKind::EaseInOut,
            },
            Keyframe {
                time_sec: t_end,
                property: KeyframeProperty::Y,
                value: y1,
                easing: EasingKind::EaseInOut,
            },
        ]);
        clips_animated += 1;
        items.push(FocalKenBurnsItem {
            clip_id: clip.id.clone(),
            direction: direction.to_string(),
            focal_x: r3(focal_x),
            focal_y: r3(focal_y),
            max_scale: zoom,
            pan_x,
            pan_y,
        });
    }

    Ok(FocalKenBurnsReport {
        clips_scanned,
        clips_animated,
        skipped_existing_keyframes,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClosingHeroShotReport {
    pub upgraded: bool,
    pub clip_id: String,
    pub old_source: String,
    pub new_source: String,
    pub old_in_sec: f64,
    pub old_out_sec: f64,
    pub new_in_sec: f64,
    pub new_out_sec: f64,
    pub old_score: f64,
    pub new_score: f64,
    pub fade_out_added: bool,
    pub reason: String,
}

fn ensure_closing_fade_out(project: &mut TimelineProject) -> bool {
    let total_dur = project.total_duration_sec();
    if total_dur < 3.0 {
        return false;
    }
    let has_fade = project
        .effects
        .iter()
        .any(|fx| matches!(fx.kind, EffectKind::FadeOut { .. }) && fx.start_sec >= total_dur - 1.5);
    if has_fade {
        return false;
    }
    let fo_dur = (1.0_f64).min(total_dur * 0.25);
    project
        .add_effect(
            EffectKind::FadeOut {
                duration_sec: fo_dur,
            },
            (total_dur - fo_dur).max(0.0),
        )
        .is_ok()
}

/// Zero-drift, story-locked closing-shot hero upgrade: replaces a weak or edge-intruded
/// closing clip window with a non-overlapping, higher-energy clean window (keeping exact
/// clip duration and marking `"closing-hero"` for full idempotency).
pub fn upgrade_closing_hero_shot(
    project: &mut TimelineProject,
    min_hold_sec: f64,
) -> Result<ClosingHeroShotReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    if project.video_track.is_empty() {
        return Err(RenderError::Timeline(
            "project has no video clips to inspect".to_string(),
        ));
    }

    let last_idx = project.video_track.len() - 1;
    let insp = project.inspect().video_clips;
    let (ts, te) = insp
        .get(last_idx)
        .map(|c| (c.timeline_start_sec, c.timeline_end_sec))
        .unwrap_or((0.0, 0.0));
    let clip_id = project.video_track[last_idx].id.clone();
    let old_source = project.video_track[last_idx].source.clone();
    let old_in = project.video_track[last_idx].in_sec;
    let old_out = project.video_track[last_idx].out_sec;
    let clip_dur = (old_out - old_in).max(0.1);

    let score_probe = |p: &Path, i_s: f64, o_s: f64| -> (bool, f64, f64, f64) {
        match crate::highlight::probe_clip_edge_intrusion(p, i_s, o_s) {
            Some((intr, ce, cc, cm)) => {
                let raw_energy = ce + cc * 60.0;
                let rank = raw_energy + cm.min(18.0) * 1.2 - if intr { 25.0 } else { 0.0 };
                (intr, raw_energy, rank, cm)
            }
            None => (false, 0.0, 0.0, 0.0),
        }
    };

    let (old_intr, old_energy, old_score, old_motion) =
        score_probe(Path::new(&old_source), old_in, old_out);
    let old_is_portrait = project.canvas.height > project.canvas.width;
    let old_can_ar = (project.canvas.width.max(1) as f32) / (project.canvas.height.max(1) as f32);
    let old_src_ar = probe_media(Path::new(&old_source))
        .ok()
        .and_then(|i| Some((i.width?.max(1) as f32) / (i.height?.max(1) as f32)))
        .unwrap_or(old_can_ar);
    let old_empty_sky_road = crate::storyboard::extract_scaled_rgba_frame(
        Path::new(&old_source),
        (old_in + old_out) * 0.5,
        160,
        90,
    )
    .map(|rgba| {
        if old_is_portrait
            && project.video_track[last_idx].fit_mode == FitMode::Cover
            && old_src_ar > old_can_ar + 0.15
        {
            let (xl, xr) = crate::reframe::portrait_visible_x_range(
                project.video_track[last_idx].crop_x,
                old_src_ar,
                old_can_ar,
            );
            crate::highlight::is_empty_sky_road_crop_rgba(&rgba, 160, 90, xl, xr)
                || crate::highlight::is_empty_sky_road_pixels(&rgba, 160, 90, 4)
        } else {
            crate::highlight::is_empty_sky_road_pixels(&rgba, 160, 90, 4)
        }
    })
    .unwrap_or(false);

    let mut prev_energies = Vec::new();
    let mut prev_scores = Vec::new();
    let mut prev_motions = Vec::new();
    for c in &project.video_track[..last_idx] {
        let (_, en, sc, cm) = score_probe(Path::new(&c.source), c.in_sec, c.out_sec);
        if sc > 0.0 {
            prev_energies.push(en);
            prev_scores.push(sc);
            prev_motions.push(cm);
        }
    }
    let avg_prev_energy = if prev_energies.is_empty() {
        0.0
    } else {
        prev_energies.iter().sum::<f64>() / prev_energies.len() as f64
    };
    let avg_prev = if prev_scores.is_empty() {
        0.0
    } else {
        prev_scores.iter().sum::<f64>() / prev_scores.len() as f64
    };
    let avg_prev_motion = if prev_motions.is_empty() {
        0.0
    } else {
        prev_motions.iter().sum::<f64>() / prev_motions.len() as f64
    };
    let weak_energy = old_energy < 14.0
        || (project.video_track.len() >= 2
            && old_energy < 24.0
            && avg_prev_energy > 1.0
            && old_energy < avg_prev_energy * 0.62);
    let marked = project.markers.iter().any(|m| m.author == "closing-hero");
    if marked && !old_intr && !weak_energy && !old_empty_sky_road {
        let fade_out_added = ensure_closing_fade_out(project);
        return Ok(ClosingHeroShotReport {
            upgraded: false,
            clip_id,
            old_source: old_source.clone(),
            new_source: old_source,
            old_in_sec: r2(old_in),
            old_out_sec: r2(old_out),
            new_in_sec: r2(old_in),
            new_out_sec: r2(old_out),
            old_score: r2(old_score),
            new_score: r2(old_score),
            fade_out_added,
            reason: "already_optimized".to_string(),
        });
    }

    let last_clip_ref = &project.video_track[last_idx];
    let has_cam_motion = last_clip_ref.motion != ClipMotion::None
        || last_clip_ref.keyframes.iter().any(|k| {
            matches!(
                k.property,
                KeyframeProperty::Scale | KeyframeProperty::X | KeyframeProperty::Y
            )
        });
    let static_thr = if has_cam_motion { 1.25 } else { 2.2 };
    let static_tail =
        project.video_track.len() >= 2 && old_motion < static_thr && avg_prev_motion >= 6.0;
    let needs_upgrade = old_intr
        || old_empty_sky_road
        || weak_energy
        || old_score < 16.0
        || static_tail
        || (project.video_track.len() >= 2
            && old_score < 26.0
            && avg_prev > 1.0
            && old_score < avg_prev * 0.68);
    if !needs_upgrade {
        let fade_out_added = ensure_closing_fade_out(project);
        return Ok(ClosingHeroShotReport {
            upgraded: false,
            clip_id,
            old_source: old_source.clone(),
            new_source: old_source,
            old_in_sec: r2(old_in),
            old_out_sec: r2(old_out),
            new_in_sec: r2(old_in),
            new_out_sec: r2(old_out),
            old_score: r2(old_score),
            new_score: r2(old_score),
            fade_out_added,
            reason: "closing_shot_already_strong".to_string(),
        });
    }

    if !old_intr
        && old_score >= 6.0
        && crate::face::default_face_model_path().exists()
        && Path::new(&old_source).exists()
        && !crate::render::is_still_image_path(&old_source)
        && crate::face::detect_faces_in_clip(Path::new(&old_source), old_in, old_out, 1.0, None)
            .map(|frames| frames.iter().any(|fr| !fr.faces.is_empty()))
            .unwrap_or(false)
    {
        let fade_out_added = ensure_closing_fade_out(project);
        return Ok(ClosingHeroShotReport {
            upgraded: false,
            clip_id,
            old_source: old_source.clone(),
            new_source: old_source,
            old_in_sec: r2(old_in),
            old_out_sec: r2(old_out),
            new_in_sec: r2(old_in),
            new_out_sec: r2(old_out),
            old_score: r2(old_score),
            new_score: r2(old_score),
            fade_out_added,
            reason: "dramatic_face_closeup".to_string(),
        });
    }

    // Story-coherence lock: if overlapping subtitle matches the current closing clip's source
    // terms via bilingual extraction, stay on the same source so story_score stays 100/100.
    let stem = Path::new(&old_source)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let src_terms = crate::broll::extract_bilingual_terms(stem);
    let story_locked = project.subtitle_track.iter().any(|s| {
        if s.end_sec <= ts + 0.1 || s.start_sec >= te - 0.1 {
            return false;
        }
        let sub_terms = crate::broll::extract_bilingual_terms(&s.text);
        !sub_terms.is_empty() && !src_terms.is_disjoint(&sub_terms)
    });

    let mut eligible_sources: Vec<String> = Vec::new();
    let mut seen_src = std::collections::HashSet::new();
    if story_locked {
        eligible_sources.push(old_source.clone());
    } else {
        for c in &project.video_track {
            if seen_src.insert(c.source.clone()) {
                eligible_sources.push(c.source.clone());
            }
        }
    }

    let mut best: Option<(String, f64, f64, f64, bool, f64, bool)> = None; // (src, in_sec, energy, rank_score, intr, motion, empty_sky)
    for src in eligible_sources {
        let sp = Path::new(&src);
        if !sp.exists() {
            continue;
        }
        let Ok(info) = probe_media(sp) else {
            continue;
        };
        if info.duration_sec < clip_dur + 0.3 {
            continue;
        }
        let active_span = crate::highlight::detect_active_non_blank_span(sp)
            .ok()
            .flatten()
            .unwrap_or((0.0, info.duration_sec));
        let prev_windows: Vec<(f64, f64)> = project.video_track[..last_idx]
            .iter()
            .filter(|c| c.source == src)
            .map(|c| (c.in_sec, c.out_sec))
            .collect();
        let max_prev_out = prev_windows.iter().map(|&(_, e)| e).fold(0.0_f64, f64::max);

        let Ok(hl) = crate::highlight::select_best_clip_segment(sp, clip_dur, 8, false) else {
            continue;
        };
        for w in hl.windows {
            let cs = w.start_sec;
            let ce = (cs + clip_dur).min(info.duration_sec);
            if ce - cs < clip_dur - 0.05 {
                continue;
            }
            if cs < active_span.0 - 0.05 || ce > active_span.1 + 0.05 {
                continue;
            }
            let overlaps = prev_windows
                .iter()
                .any(|&(us, ue)| !(ce + 0.35 <= us || cs >= ue + 0.35));
            if overlaps {
                continue;
            }
            let (cand_intr, cand_energy, raw_sc, cand_motion) = score_probe(sp, cs, ce);
            if raw_sc <= 0.0 {
                continue;
            }
            let asc_bonus = if !prev_windows.is_empty() && cs >= max_prev_out {
                8.0
            } else {
                0.0
            };
            let cand_empty_sky =
                crate::storyboard::extract_scaled_rgba_frame(sp, (cs + ce) * 0.5, 160, 90)
                    .map(|rgba| crate::highlight::is_empty_sky_road_pixels(&rgba, 160, 90, 4))
                    .unwrap_or(false);
            let cand_sky_pen = if cand_empty_sky { 35.0 } else { 0.0 };
            let rank = raw_sc + asc_bonus - cand_sky_pen;
            let replace = match &best {
                None => true,
                Some((_, _, best_energy, best_rank, best_intr, best_motion, best_empty_sky)) => {
                    (!cand_intr && *best_intr)
                        || (cand_intr == *best_intr
                            && ((!cand_empty_sky && *best_empty_sky)
                                || (cand_empty_sky == *best_empty_sky
                                    && ((weak_energy
                                        && cand_energy >= 24.0
                                        && *best_energy < 24.0)
                                        || ((cand_energy >= 24.0) == (*best_energy >= 24.0)
                                            && ((static_tail
                                                && cand_motion >= 4.0
                                                && *best_motion < 4.0)
                                                || (static_tail
                                                    && (cand_motion >= 4.0)
                                                        == (*best_motion >= 4.0)
                                                    && rank > *best_rank)
                                                || (!static_tail && rank > *best_rank)))))))
                }
            };
            if replace {
                best = Some((
                    src.clone(),
                    cs,
                    cand_energy,
                    rank,
                    cand_intr,
                    cand_motion,
                    cand_empty_sky,
                ));
            }
        }
    }

    let Some((best_src, best_in, best_energy, best_rank, best_intr, best_motion, best_empty_sky)) =
        best
    else {
        let fade_out_added = ensure_closing_fade_out(project);
        return Ok(ClosingHeroShotReport {
            upgraded: false,
            clip_id,
            old_source: old_source.clone(),
            new_source: old_source,
            old_in_sec: r2(old_in),
            old_out_sec: r2(old_out),
            new_in_sec: r2(old_in),
            new_out_sec: r2(old_out),
            old_score: r2(old_score),
            new_score: r2(old_score),
            fade_out_added,
            reason: "no_better_window_found".to_string(),
        });
    };

    let clears_intr = old_intr && !best_intr;
    let clears_sky = old_empty_sky_road && !best_empty_sky;
    let lifts_static = old_motion < static_thr && best_motion >= 4.0;
    let beats_score = best_rank > old_score + 4.0;
    let lifts_energy = weak_energy && (best_energy >= 24.0 || best_energy > old_energy + 4.0);
    if !clears_intr && !clears_sky && !lifts_static && !beats_score && !lifts_energy {
        let fade_out_added = ensure_closing_fade_out(project);
        return Ok(ClosingHeroShotReport {
            upgraded: false,
            clip_id,
            old_source: old_source.clone(),
            new_source: old_source,
            old_in_sec: r2(old_in),
            old_out_sec: r2(old_out),
            new_in_sec: r2(old_in),
            new_out_sec: r2(old_out),
            old_score: r2(old_score),
            new_score: r2(old_score),
            fade_out_added,
            reason: "no_significantly_stronger_window".to_string(),
        });
    }

    let new_in = r2(best_in);
    let new_out = r2(best_in + clip_dur);
    let is_portrait = project.canvas.height > project.canvas.width;
    let can_ar = (project.canvas.width.max(1) as f64) / (project.canvas.height.max(1) as f64);
    let hold_thr = min_hold_sec.clamp(1.0, 6.0);
    {
        let last = &mut project.video_track[last_idx];
        last.source = best_src.clone();
        last.in_sec = new_in;
        last.out_sec = new_out;
        let has_spatial = last.keyframes.iter().any(|k| {
            matches!(
                k.property,
                KeyframeProperty::Scale | KeyframeProperty::X | KeyframeProperty::Y
            )
        });
        if clip_dur >= hold_thr && !has_spatial {
            last.motion = ClipMotion::SlowZoomIn;
        }
        if is_portrait && last.fit_mode == FitMode::Cover {
            recenter_portrait_cover_clip(last, can_ar);
        }
    }

    let fade_out_added = ensure_closing_fade_out(project);
    let _ = project.add_marker(
        r2(ts),
        "Closing Hero Shot".to_string(),
        Some("#F59E0B".to_string()),
        "closing-hero",
        Some(format!("upgraded from {old_score:.1} to {best_rank:.1}")),
    );

    Ok(ClosingHeroShotReport {
        upgraded: true,
        clip_id,
        old_source,
        new_source: best_src,
        old_in_sec: r2(old_in),
        old_out_sec: r2(old_out),
        new_in_sec: new_in,
        new_out_sec: new_out,
        old_score: r2(old_score),
        new_score: r2(best_rank),
        fade_out_added,
        reason: "upgraded_to_hero_window".to_string(),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransitionRebalanceReport {
    pub transitions_checked: usize,
    pub upgraded_to_burn_black: usize,
    pub durations_clamped: usize,
    pub removed_excess: usize,
    pub before_score_0_100: u32,
    pub after_score_0_100: u32,
    pub notes: Vec<String>,
}

/// Idempotently rebalances timeline transitions: upgrades chromatic/luma-clashing `Crossfade`
/// transitions to crisp `BurnBlack` dips (`<= 0.40s`), clamps overly long dissolves, de-crowds
/// pairs `< 1.4s` apart, and enforces genre restraint caps.
pub fn rebalance_genre_transitions(
    project: &mut TimelineProject,
    genre: DirectorGenre,
) -> Result<TransitionRebalanceReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let before_score_0_100 = crate::audit::audit_transition_harmony(project)?.harmony_score_0_100;
    let transitions_checked = project.transitions.len();
    let mut upgraded_to_burn_black = 0_usize;
    let mut durations_clamped = 0_usize;
    let mut removed_excess = 0_usize;
    let mut notes = Vec::new();

    // 1. Upgrade clashing crossfades -> BurnBlack & clamp overly long durations
    for tr in &mut project.transitions {
        let idx = tr.after_clip_index;
        if idx + 1 >= project.video_track.len() {
            continue;
        }
        let ca = &project.video_track[idx];
        let cb = &project.video_track[idx + 1];
        if tr.kind == TransitionKind::Crossfade && is_chromatic_transition_clash(ca, cb) {
            tr.kind = TransitionKind::BurnBlack;
            if tr.duration_sec > 0.40 {
                tr.duration_sec = 0.40;
                durations_clamped += 1;
            }
            upgraded_to_burn_black += 1;
            notes.push(format!(
                "upgraded {} (after clip {}) crossfade -> burn_black",
                tr.id, idx
            ));
        }
        let min_dur = ca.duration_sec().min(cb.duration_sec()).max(0.1);
        if tr.duration_sec > 1.2 || tr.duration_sec > 0.35 * min_dur {
            let clamped = r2((0.34 * min_dur).clamp(0.15, 1.15));
            tr.duration_sec = clamped;
            durations_clamped += 1;
            notes.push(format!("clamped {} duration -> {clamped:.2}s", tr.id));
        }
    }

    // 2. De-crowd transitions spaced < 1.4s apart (prefer keeping BurnBlack)
    project.transitions.sort_by_key(|t| t.after_clip_index);
    let insp = project.inspect().video_clips;
    let mut kept: Vec<kumocut_timeline::TimelineTransition> =
        Vec::with_capacity(project.transitions.len());
    for tr in project.transitions.drain(..) {
        let cut_t = insp
            .get(tr.after_clip_index)
            .map(|c| c.timeline_end_sec)
            .unwrap_or(0.0);
        if let Some(prev) = kept.last() {
            let prev_t = insp
                .get(prev.after_clip_index)
                .map(|c| c.timeline_end_sec)
                .unwrap_or(0.0);
            if (cut_t - prev_t).abs() < 1.4 {
                if tr.kind == TransitionKind::BurnBlack && prev.kind != TransitionKind::BurnBlack {
                    let dropped = kept.pop().unwrap();
                    notes.push(format!("removed crowded transition {}", dropped.id));
                    kept.push(tr);
                } else {
                    notes.push(format!("removed crowded transition {}", tr.id));
                }
                removed_excess += 1;
                continue;
            }
        }
        kept.push(tr);
    }

    // 3. Restraint cap when >= 4 clips exist (prefer keeping BurnBlack clashes)
    if project.video_track.len() >= 4 {
        let pct = match genre {
            DirectorGenre::PodcastClip | DirectorGenre::ShortDrama => 50,
            _ => 75,
        };
        let max_tr = ((project.video_track.len() - 1) * pct / 100).max(1);
        while kept.len() > max_tr {
            let drop_pos = kept
                .iter()
                .rposition(|t| t.kind != TransitionKind::BurnBlack)
                .unwrap_or(kept.len() - 1);
            let dropped = kept.remove(drop_pos);
            removed_excess += 1;
            notes.push(format!(
                "removed surplus transition {} (cap={max_tr})",
                dropped.id
            ));
        }
    }
    project.transitions = kept;

    if durations_clamped > 0 || removed_excess > 0 {
        crate::grade::clamp_tracks_to_timeline_duration(project);
    }
    let after_score_0_100 = crate::audit::audit_transition_harmony(project)?.harmony_score_0_100;

    Ok(TransitionRebalanceReport {
        transitions_checked,
        upgraded_to_burn_black,
        durations_clamped,
        removed_excess,
        before_score_0_100,
        after_score_0_100,
        notes,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutroBreathingHoldReport {
    pub applied: bool,
    pub clip_id: String,
    pub old_total_sec: f64,
    pub new_total_sec: f64,
    pub hold_added_sec: f64,
    pub fade_out_sec: f64,
    pub bgm_extended: bool,
    pub reason: String,
}

/// Idempotently appends a gentle silent visual breathing hold to the final clip (within source
/// headroom), extends trailing BGM/ChapterBar/ProgressTracker beds, shifts tail `VolumeDb`
/// keyframes forward, and aligns a smooth closing `FadeOut` to pure cinema black.
pub fn apply_outro_breathing_hold(
    project: &mut TimelineProject,
    extra_hold_sec: f64,
    fade_sec: f64,
) -> Result<OutroBreathingHoldReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    if project.video_track.is_empty() {
        return Err(RenderError::Timeline(
            "project has no video clips to extend".to_string(),
        ));
    }

    let old_total = project.total_duration_sec();
    let last_idx = project.video_track.len() - 1;
    let clip_id = project.video_track[last_idx].id.clone();
    if project.markers.iter().any(|m| m.author == "outro-hold") {
        return Ok(OutroBreathingHoldReport {
            applied: false,
            clip_id,
            old_total_sec: r2(old_total),
            new_total_sec: r2(old_total),
            hold_added_sec: 0.0,
            fade_out_sec: 0.0,
            bgm_extended: false,
            reason: "already_applied".to_string(),
        });
    }

    let req_hold = extra_hold_sec.clamp(0.25, 2.5);
    let req_fade = fade_sec.clamp(0.5, 2.0);
    let src_path = std::path::PathBuf::from(&project.video_track[last_idx].source);
    let src_dur = probe_media(&src_path)
        .map(|i| i.duration_sec)
        .unwrap_or(0.0);
    let speed = project.video_track[last_idx].effective_speed().max(0.1);
    let old_out = project.video_track[last_idx].out_sec;
    let old_clip_dur = project.video_track[last_idx].duration_sec();
    let add_src = if src_dur <= 0.25 {
        req_hold * speed
    } else {
        let headroom = (src_dur - 0.05 - old_out).max(0.0);
        (req_hold * speed).min(headroom)
    };

    if add_src > 0.02 {
        let last = &mut project.video_track[last_idx];
        last.out_sec = r2(old_out + add_src);
        let new_clip_dur = last.duration_sec();
        let delta_clip_dur = (new_clip_dur - old_clip_dur).max(0.0);
        if delta_clip_dur > 0.01 {
            for kf in &mut last.keyframes {
                if kf.property == KeyframeProperty::VolumeDb && kf.time_sec >= old_clip_dur - 1.6 {
                    kf.time_sec = r2(kf.time_sec + delta_clip_dur);
                }
            }
        }
    }

    let new_total = project.total_duration_sec();
    let hold_added_sec = r2((new_total - old_total).max(0.0));
    let mut bgm_extended = false;
    for bgm in &mut project.bgm_track {
        if bgm.end_sec.is_some_and(|e| e >= old_total - 0.5) {
            bgm.end_sec = Some(r2(new_total));
            bgm_extended = true;
        }
        bgm.fade_out_sec = bgm.fade_out_sec.max(req_fade);
    }

    for ov in &mut project.vector_overlays {
        if matches!(
            ov.kind,
            VectorOverlayKind::ChapterBar { .. } | VectorOverlayKind::ProgressTracker { .. }
        ) && ov.end_sec >= old_total - 0.6
        {
            ov.end_sec = r2((new_total - 0.30).max(ov.start_sec + 0.5));
        }
    }

    let eff_fade = r2(req_fade.min(new_total * 0.25));
    let new_fade_start = r2((new_total - eff_fade).max(0.0));
    let mut updated_fade = false;
    for fx in &mut project.effects {
        if let EffectKind::FadeOut { duration_sec } = &mut fx.kind
            && fx.start_sec >= old_total - 2.0
        {
            *duration_sec = eff_fade;
            fx.start_sec = new_fade_start;
            updated_fade = true;
        }
    }
    if !updated_fade {
        let _ = project.add_effect(
            EffectKind::FadeOut {
                duration_sec: eff_fade,
            },
            new_fade_start,
        );
    }

    let _ = project.add_marker(
        r2(old_total),
        "Outro Breathing Hold".to_string(),
        Some("#38BDF8".to_string()),
        "outro-hold",
        Some(format!("+{hold_added_sec:.2}s hold, {eff_fade:.2}s fade")),
    );

    Ok(OutroBreathingHoldReport {
        applied: true,
        clip_id,
        old_total_sec: r2(old_total),
        new_total_sec: r2(new_total),
        hold_added_sec,
        fade_out_sec: eff_fade,
        bgm_extended,
        reason: "applied_breathing_hold".to_string(),
    })
}

fn recenter_portrait_cover_clip(clip: &mut kumocut_timeline::VideoClip, can_ar: f64) -> bool {
    if can_ar >= 0.95 || clip.fit_mode != FitMode::Cover {
        return false;
    }
    let sp = Path::new(&clip.source);
    let Ok(info) = probe_media(sp) else {
        return false;
    };
    let Ok((traj, used_neural)) = crate::reframe::probe_subject_trajectory_with_flag(
        sp,
        clip.in_sec,
        clip.out_sec,
        4.0,
        crate::reframe::ReframeMode::Auto,
    ) else {
        return false;
    };
    if traj.samples.is_empty() {
        return false;
    }
    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
    let src_ar =
        (info.width.unwrap_or(16).max(1) as f64) / (info.height.unwrap_or(9).max(1) as f64);
    let vis_frac = (can_ar / src_ar).clamp(0.10, 1.0);
    let half_pan = ((1.0 - vis_frac) * 0.5).max(0.18);
    let max_cx = if used_neural { 0.88 } else { 0.78 };

    let exact_vals: Vec<(f64, f64)> = traj
        .samples
        .iter()
        .map(|s| {
            let fx = (s.crop_x as f64 + 1.0) * 0.5;
            let exact_cx = ((fx - 0.5) / half_pan).clamp(-max_cx, max_cx);
            (s.time_sec, r3(exact_cx))
        })
        .collect();
    let mean = exact_vals.iter().map(|&(_, v)| v).sum::<f64>() / exact_vals.len() as f64;
    let min_v = exact_vals
        .iter()
        .map(|&(_, v)| v)
        .fold(f64::INFINITY, f64::min);
    let max_v = exact_vals
        .iter()
        .map(|&(_, v)| v)
        .fold(f64::NEG_INFINITY, f64::max);

    clip.crop_x = r3(mean) as f32;
    clip.keyframes
        .retain(|k| k.property != KeyframeProperty::CropX);

    if (max_v - min_v) >= 0.14 && exact_vals.len() >= 2 {
        let mut last_emitted_v = exact_vals[0].1;
        let mut last_emitted_t = exact_vals[0].0;
        clip.keyframes.push(kumocut_timeline::Keyframe {
            time_sec: r3(exact_vals[0].0),
            property: KeyframeProperty::CropX,
            value: exact_vals[0].1,
            easing: kumocut_timeline::EasingKind::EaseInOut,
        });
        for &(t, v) in exact_vals.iter().skip(1) {
            let delta = (v - last_emitted_v).abs();
            if delta > 0.40 {
                let hold_t = r3((t - 0.033).max(last_emitted_t + 0.001));
                if hold_t > last_emitted_t + 0.002 && hold_t < t {
                    clip.keyframes.push(kumocut_timeline::Keyframe {
                        time_sec: hold_t,
                        property: KeyframeProperty::CropX,
                        value: last_emitted_v,
                        easing: kumocut_timeline::EasingKind::Linear,
                    });
                }
                clip.keyframes.push(kumocut_timeline::Keyframe {
                    time_sec: r3(t),
                    property: KeyframeProperty::CropX,
                    value: v,
                    easing: kumocut_timeline::EasingKind::Linear,
                });
                last_emitted_v = v;
                last_emitted_t = t;
            } else if delta > 0.06 {
                clip.keyframes.push(kumocut_timeline::Keyframe {
                    time_sec: r3(t),
                    property: KeyframeProperty::CropX,
                    value: v,
                    easing: kumocut_timeline::EasingKind::EaseInOut,
                });
                last_emitted_v = v;
                last_emitted_t = t;
            }
        }
        if let Some(&(last_t, last_v)) = exact_vals.last()
            && (last_t - last_emitted_t).abs() > 0.02
        {
            clip.keyframes.push(kumocut_timeline::Keyframe {
                time_sec: r3(last_t),
                property: KeyframeProperty::CropX,
                value: last_v,
                easing: kumocut_timeline::EasingKind::EaseInOut,
            });
        }
    }
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotBoundaryCleanItem {
    pub clip_id: String,
    pub kind: String,
    pub old_in_sec: f64,
    pub old_out_sec: f64,
    pub new_in_sec: f64,
    pub new_out_sec: f64,
    pub portrait_recentered: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotBoundaryCleanReport {
    pub clips_scanned: usize,
    pub clips_slipped: usize,
    pub portrait_recentered: usize,
    pub before_score_0_100: u32,
    pub after_score_0_100: u32,
    pub items: Vec<ShotBoundaryCleanItem>,
}

/// Zero-drift idempotent cleaner that slips clip handles cleanly past internal flash heads or
/// tails (`0.18..=1.35s`) while preserving exact clip duration and avoiding same-source overlaps.
/// On portrait timelines, re-runs dynamic exact-aspect `CropX` recentering on slipped clips.
pub fn clean_shot_boundaries(
    project: &mut TimelineProject,
    scene_threshold: f64,
) -> Result<ShotBoundaryCleanReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let thr = scene_threshold.clamp(0.10, 0.70);
    let before_score_0_100 =
        crate::audit::audit_shot_boundaries(project, thr)?.boundary_score_0_100;
    let can_ar = (project.canvas.width.max(1) as f64) / (project.canvas.height.max(1) as f64);
    let spans = project.inspect().video_clips;

    let mut clips_scanned = 0_usize;
    let mut clips_slipped = 0_usize;
    let mut portrait_recentered = 0_usize;
    let mut items = Vec::new();

    for idx in 0..project.video_track.len() {
        let clip_id = project.video_track[idx].id.clone();
        let src = project.video_track[idx].source.clone();
        let old_in = project.video_track[idx].in_sec;
        let old_out = project.video_track[idx].out_sec;
        let dur = old_out - old_in;
        let sp = Path::new(&src);
        if crate::render::is_still_image_path(&src) || !sp.exists() || dur < 1.0 {
            continue;
        }
        clips_scanned += 1;
        let Ok(info) = probe_media(sp) else {
            continue;
        };
        let media_dur = info.duration_sec;
        let cuts =
            crate::autocut::detect_scene_cuts_in_range_with_margin(sp, old_in, old_out, thr, 0.18)?;
        if cuts.is_empty() {
            continue;
        }

        let other_windows: Vec<(f64, f64)> = project
            .video_track
            .iter()
            .enumerate()
            .filter(|(i, c)| *i != idx && c.source == src)
            .map(|(_, c)| (c.in_sec, c.out_sec))
            .collect();

        let window_ok = |cand_in: f64, cand_out: f64| -> bool {
            if cand_in < 0.0 || cand_out > media_dur - 0.05 || (cand_out - cand_in) < dur - 0.05 {
                return false;
            }
            if other_windows
                .iter()
                .any(|&(os, oe)| !(cand_out + 0.25 <= os || cand_in >= oe + 0.25))
            {
                return false;
            }
            let Ok(cand_cuts) = crate::autocut::detect_scene_cuts_in_range_with_margin(
                sp, cand_in, cand_out, thr, 0.18,
            ) else {
                return false;
            };
            let bad_head = cand_cuts.first().is_some_and(|&f| {
                let ho = f - cand_in;
                (0.18..=1.35).contains(&ho) && (cand_out - f) >= 0.75
            });
            let bad_tail = cand_cuts.last().is_some_and(|&l| {
                let to = cand_out - l;
                (0.18..=1.35).contains(&to) && (l - cand_in) >= 0.75
            });
            !bad_head && !bad_tail
        };

        let mut slipped: Option<(f64, f64, &str)> = None;
        if let Some(&first) = cuts.first() {
            let head_off = first - old_in;
            if (0.18..=1.35).contains(&head_off) && (old_out - first) >= 0.75 {
                let fwd_in = r2(first + 0.08);
                let fwd_out = r2(fwd_in + dur);
                if window_ok(fwd_in, fwd_out) {
                    slipped = Some((fwd_in, fwd_out, "flash_head_forward"));
                } else {
                    let bwd_out = r2(first - 0.08);
                    let bwd_in = r2(bwd_out - dur);
                    if window_ok(bwd_in, bwd_out) {
                        slipped = Some((bwd_in, bwd_out, "flash_head_backward"));
                    }
                }
            }
        }
        if slipped.is_none()
            && let Some(&last) = cuts.last()
        {
            let tail_off = old_out - last;
            if (0.18..=1.35).contains(&tail_off) && (last - old_in) >= 0.75 {
                let bwd_out = r2(last - 0.08);
                let bwd_in = r2(bwd_out - dur);
                if window_ok(bwd_in, bwd_out) {
                    slipped = Some((bwd_in, bwd_out, "flash_tail_backward"));
                }
            }
        }
        if slipped.is_none()
            && let Some(&last) = cuts.last()
        {
            let fwd_in = r2(last + 0.08);
            let fwd_out = r2(fwd_in + dur);
            if window_ok(fwd_in, fwd_out) {
                slipped = Some((fwd_in, fwd_out, "flash_cluster_forward"));
            }
        }
        if slipped.is_none() {
            let search_lo = (old_in - 18.0).max(0.0);
            let search_hi = (old_out + 18.0).min(media_dur);
            let mut cands: Vec<f64> = Vec::new();
            if let Ok(near_cuts) = crate::autocut::detect_scene_cuts_in_range_with_margin(
                sp, search_lo, search_hi, thr, 0.18,
            ) {
                for c in near_cuts {
                    cands.push(r2(c + 0.08));
                    cands.push(r2(c - dur - 0.08));
                }
            }
            for k in 1..=6 {
                let step = 2.5 * (k as f64);
                cands.push(r2(old_in + step));
                cands.push(r2(old_in - step));
            }
            cands.sort_by(|a, b| (a - old_in).abs().total_cmp(&(b - old_in).abs()));
            for cand_in in cands {
                let cand_out = r2(cand_in + dur);
                if window_ok(cand_in, cand_out) {
                    slipped = Some((cand_in, cand_out, "nearby_cut_aligned"));
                    break;
                }
            }
        }

        if let Some((new_in, new_out, kind)) = slipped {
            let delta = new_in - old_in;
            let clip_speed = project.video_track[idx].effective_speed().max(0.1);
            project.video_track[idx].in_sec = new_in;
            project.video_track[idx].out_sec = new_out;
            if let Some(span) = spans.get(idx) {
                let ts = span.timeline_start_sec;
                let te = span.timeline_end_sec;
                let shift_tl = -delta / clip_speed;
                project.subtitle_track.retain_mut(|sub| {
                    if sub.source != kumocut_timeline::SubtitleSource::LiveDialogue {
                        return true;
                    }
                    let mid = (sub.start_sec + sub.end_sec) * 0.5;
                    if mid < ts - 0.05 || mid > te + 0.05 {
                        return true;
                    }
                    sub.start_sec = (sub.start_sec + shift_tl).clamp(ts, te);
                    sub.end_sec = (sub.end_sec + shift_tl).clamp(ts, te);
                    for w in &mut sub.words {
                        w.start_sec = (w.start_sec + shift_tl).clamp(ts, te);
                        w.end_sec = (w.end_sec + shift_tl).clamp(w.start_sec, te);
                    }
                    sub.end_sec - sub.start_sec >= 0.25
                });
            }
            let recentered = recenter_portrait_cover_clip(&mut project.video_track[idx], can_ar);
            if recentered {
                portrait_recentered += 1;
            }
            clips_slipped += 1;
            items.push(ShotBoundaryCleanItem {
                clip_id,
                kind: kind.to_string(),
                old_in_sec: r2(old_in),
                old_out_sec: r2(old_out),
                new_in_sec: new_in,
                new_out_sec: new_out,
                portrait_recentered: recentered,
            });
        }
    }

    let after_score_0_100 = crate::audit::audit_shot_boundaries(project, thr)?.boundary_score_0_100;

    Ok(ShotBoundaryCleanReport {
        clips_scanned,
        clips_slipped,
        portrait_recentered,
        before_score_0_100,
        after_score_0_100,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotColorMatchItem {
    pub clip_id: String,
    pub old_brightness: f32,
    pub new_brightness: f32,
    pub old_saturation: f32,
    pub new_saturation: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotColorMatchReport {
    pub clips_scanned: usize,
    pub clips_adjusted: usize,
    pub target_luma: f64,
    pub target_saturation: f64,
    pub before_score_0_100: u32,
    pub after_score_0_100: u32,
    pub items: Vec<ShotColorMatchItem>,
}

/// Gently harmonizes multi-camera exposure and saturation toward timeline medians while
/// protecting intentional low-key dark shots (`raw y_avg < 62.0`, max brightness `0.025`).
pub fn match_shot_color_consistency(
    project: &mut TimelineProject,
    strength: f64,
) -> Result<ShotColorMatchReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
    let s = strength.clamp(0.15, 1.0);
    let before = crate::audit::audit_color_consistency(project)?;
    let before_score_0_100 = before.color_score_0_100;
    if project.markers.iter().any(|m| m.author == "color-match") && before_score_0_100 == 100 {
        return Ok(ShotColorMatchReport {
            clips_scanned: before.clips_checked,
            clips_adjusted: 0,
            target_luma: before.median_luma,
            target_saturation: before.median_saturation,
            before_score_0_100,
            after_score_0_100: before_score_0_100,
            items: Vec::new(),
        });
    }

    let mut probed = Vec::new();
    for (idx, clip) in project.video_track.iter().enumerate() {
        let dur = clip.out_sec - clip.in_sec;
        let path = Path::new(&clip.source);
        if crate::render::is_still_image_path(&clip.source) || !path.exists() || dur < 0.25 {
            continue;
        }
        if let Ok(st) = crate::audit::probe_clip_color_stats(path, clip.in_sec, clip.out_sec) {
            let eff_y = (st.y_avg + (clip.brightness as f64) * 180.0).clamp(0.0, 255.0);
            let eff_sat = (st.sat_avg * (clip.saturation as f64).max(0.0)).clamp(0.0, 255.0);
            probed.push((idx, st.y_avg, st.sat_avg, eff_y, eff_sat));
        }
    }
    let clips_scanned = probed.len();
    let any_oversat = probed.iter().any(|p| p.4 > 52.0);
    if clips_scanned < 2 && !any_oversat {
        return Ok(ShotColorMatchReport {
            clips_scanned,
            clips_adjusted: 0,
            target_luma: before.median_luma,
            target_saturation: before.median_saturation,
            before_score_0_100,
            after_score_0_100: before_score_0_100,
            items: Vec::new(),
        });
    }

    let target_luma = r2(before.median_luma.clamp(68.0, 118.0));
    let target_saturation = r2(before.median_saturation.clamp(12.0, 26.0));
    let mut clash_indices = std::collections::HashSet::new();
    for pair in probed.windows(2) {
        let (a_idx, _, _, _, a_sat) = pair[0];
        let (b_idx, _, _, _, b_sat) = pair[1];
        if b_idx != a_idx + 1 {
            continue;
        }
        let separated = project
            .transitions
            .iter()
            .any(|t| t.after_clip_index == a_idx && t.kind == TransitionKind::BurnBlack);
        if !separated && (a_sat - b_sat).abs() > 22.0 {
            clash_indices.insert(a_idx);
            clash_indices.insert(b_idx);
        }
    }

    let mut clips_adjusted = 0_usize;
    let mut items = Vec::new();
    for &(idx, raw_y, raw_sat, eff_y, eff_sat) in &probed {
        let clip = &mut project.video_track[idx];
        let old_b = clip.brightness;
        let old_sat = clip.saturation;
        let mut new_b = old_b as f64;
        let mut new_sat = old_sat as f64;

        let is_low_key = raw_y < 62.0;
        if clips_scanned >= 2 && eff_y > before.median_luma + 38.0 && raw_y >= 95.0 {
            let outlier_target = (before.median_luma + 32.0).min(target_luma).max(52.0);
            let pull_b = ((outlier_target - raw_y) / 180.0).clamp(-0.22, 0.10);
            if pull_b < new_b {
                new_b = pull_b;
            }
        } else if clips_scanned >= 2
            && (eff_y - target_luma).abs() > 26.0
            && !(is_low_key && eff_y <= target_luma)
        {
            let delta_b = ((target_luma - eff_y) / 180.0) * (s * 0.85);
            new_b = (new_b + delta_b).clamp(-0.10, 0.10);
        }
        if is_low_key && new_b > 0.025 {
            new_b = 0.025;
        }

        let needs_sat = eff_sat > 52.0
            || (raw_sat > 1.0
                && (eff_sat - target_saturation).abs() > 8.0
                && (clash_indices.contains(&idx)
                    || before.ungraded_multi_camera
                    || before.saturation_spread > 24.0));
        if needs_sat {
            let desired_sat = (eff_sat + (target_saturation - eff_sat) * s).clamp(3.0, 44.0);
            let min_mult = if eff_sat > 52.0 { 0.55 } else { 0.74 };
            new_sat = (desired_sat / raw_sat.max(1.0)).clamp(min_mult, 1.28);
        }

        let nb_r = r3(new_b) as f32;
        let ns_r = r3(new_sat) as f32;
        if (nb_r - old_b).abs() >= 0.008 || (ns_r - old_sat).abs() >= 0.008 {
            clip.brightness = nb_r;
            clip.saturation = ns_r;
            clips_adjusted += 1;
            items.push(ShotColorMatchItem {
                clip_id: clip.id.clone(),
                old_brightness: old_b,
                new_brightness: nb_r,
                old_saturation: old_sat,
                new_saturation: ns_r,
            });
        }
    }

    if clips_adjusted > 0 && !project.markers.iter().any(|m| m.author == "color-match") {
        let _ = project.add_marker(
            0.0,
            "Color Match".to_string(),
            Some("#38BDF8".to_string()),
            "color-match",
            Some(format!("harmonized {clips_adjusted} clip(s)")),
        );
    }

    let after_score_0_100 = crate::audit::audit_color_consistency(project)?.color_score_0_100;
    Ok(ShotColorMatchReport {
        clips_scanned,
        clips_adjusted,
        target_luma,
        target_saturation,
        before_score_0_100,
        after_score_0_100,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakedTextCleanItem {
    pub clip_id: String,
    pub zone: String,
    pub old_in_sec: f64,
    pub old_out_sec: f64,
    pub new_in_sec: f64,
    pub new_out_sec: f64,
    pub portrait_recentered: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakedTextCleanReport {
    pub clips_scanned: usize,
    pub clips_cleaned: usize,
    pub portrait_recentered: usize,
    pub before_score_0_100: u32,
    pub after_score_0_100: u32,
    pub items: Vec<BakedTextCleanItem>,
}

/// Zero-drift idempotent cleaner that slips clips containing burned-in subtitles or lower-third
/// chyrons to the highest-energy clean window within the same source without overlapping siblings.
pub fn clean_baked_text_windows(
    project: &mut TimelineProject,
    samples_per_clip: usize,
) -> Result<BakedTextCleanReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let n = samples_per_clip.clamp(1, 5);
    let before = crate::audit::audit_baked_text_collisions(project, n)?;
    let before_score_0_100 = before.baked_text_score_0_100;
    if before.issues.is_empty() {
        return Ok(BakedTextCleanReport {
            clips_scanned: before.clips_checked,
            clips_cleaned: 0,
            portrait_recentered: 0,
            before_score_0_100,
            after_score_0_100: before_score_0_100,
            items: Vec::new(),
        });
    }

    let flagged: HashMap<String, String> = before
        .issues
        .iter()
        .map(|i| (i.clip_id.clone(), i.zone.clone()))
        .collect();
    let can_ar = (project.canvas.width.max(1) as f64) / (project.canvas.height.max(1) as f64);

    let is_window_clean = |sp: &Path, cand_in: f64, cand_out: f64| -> bool {
        crate::audit::clip_has_baked_text(sp, cand_in, cand_out, n).is_none()
    };

    let mut clips_cleaned = 0_usize;
    let mut portrait_recentered = 0_usize;
    let mut items = Vec::new();

    for idx in 0..project.video_track.len() {
        let clip_id = project.video_track[idx].id.clone();
        let Some(zone) = flagged.get(&clip_id).cloned() else {
            continue;
        };
        let src = project.video_track[idx].source.clone();
        let old_in = project.video_track[idx].in_sec;
        let old_out = project.video_track[idx].out_sec;
        let dur = (old_out - old_in).max(0.1);
        let sp = Path::new(&src);
        if crate::render::is_still_image_path(&src) || !sp.exists() {
            continue;
        }
        let Ok(info) = probe_media(sp) else {
            continue;
        };
        let media_dur = info.duration_sec;
        if media_dur < dur + 0.35 {
            continue;
        }
        let other_windows: Vec<(f64, f64)> = project
            .video_track
            .iter()
            .enumerate()
            .filter(|(i, c)| *i != idx && c.source == src)
            .map(|(_, c)| (c.in_sec, c.out_sec))
            .collect();

        let mut cand_starts: Vec<f64> = Vec::new();
        if let Ok(hl) = crate::highlight::select_best_clip_segment(sp, dur, 10, false) {
            for w in hl.windows {
                if cand_starts.iter().all(|&s| (s - w.start_sec).abs() >= 0.5) {
                    cand_starts.push(w.start_sec);
                }
            }
        }
        let max_start = (media_dur - dur - 0.05).max(0.0);
        let lo = max_start * 0.08;
        let hi = max_start * 0.90;
        if hi > lo + 0.2 {
            for k in 0..10 {
                let s = lo + (hi - lo) * (k as f64) / 9.0;
                if cand_starts.iter().all(|&prev| (prev - s).abs() >= 0.5) {
                    cand_starts.push(s);
                }
            }
        }

        let mut best: Option<(f64, f64)> = None; // (start_sec, rank_score)
        for raw_start in cand_starts {
            let cs = r2(raw_start.clamp(0.0, max_start));
            let ce = r2((cs + dur).min(media_dur - 0.05));
            if (ce - cs) < dur - 0.05 {
                continue;
            }
            if (cs - old_in).abs() < 0.4 {
                continue;
            }
            if other_windows
                .iter()
                .any(|&(os, oe)| !(ce + 0.25 <= os || cs >= oe + 0.25))
            {
                continue;
            }
            if !is_window_clean(sp, cs, ce) {
                continue;
            }
            let rank = match crate::highlight::probe_clip_edge_intrusion(sp, cs, ce) {
                Some((intr, e_val, cc, cm)) => {
                    e_val + cc * 60.0 + cm.min(18.0) * 1.2 - if intr { 25.0 } else { 0.0 }
                }
                None => 0.0,
            };
            if best.is_none_or(|(_, bs)| rank > bs) {
                best = Some((cs, rank));
            }
        }

        if let Some((new_in, _)) = best {
            let new_out = r2((new_in + dur).min(media_dur));
            project.video_track[idx].in_sec = new_in;
            project.video_track[idx].out_sec = new_out;
            let recentered = recenter_portrait_cover_clip(&mut project.video_track[idx], can_ar);
            if recentered {
                portrait_recentered += 1;
            }
            clips_cleaned += 1;
            items.push(BakedTextCleanItem {
                clip_id,
                zone,
                old_in_sec: r2(old_in),
                old_out_sec: r2(old_out),
                new_in_sec: new_in,
                new_out_sec: new_out,
                portrait_recentered: recentered,
            });
        }
    }

    let after_score_0_100 =
        crate::audit::audit_baked_text_collisions(project, n)?.baked_text_score_0_100;
    Ok(BakedTextCleanReport {
        clips_scanned: before.clips_checked,
        clips_cleaned,
        portrait_recentered,
        before_score_0_100,
        after_score_0_100,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EyeTraceOptItem {
    pub clip_id: String,
    pub action: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EyeTraceOptReport {
    pub clips_scanned: usize,
    pub clips_optimized: usize,
    pub two_shots_reframed: usize,
    pub openings_cleared: usize,
    pub before_score_0_100: u32,
    pub after_score_0_100: u32,
    pub items: Vec<EyeTraceOptItem>,
}

/// Idempotently frames portrait 2-shots to keep both prominent faces unclipped via exact
/// aspect-aware `crop_x` math and slips opening clips off fast lower-band foreground obstructions.
pub fn optimize_eyetrace_framing(
    project: &mut TimelineProject,
) -> Result<EyeTraceOptReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let r3 = |v: f32| (v * 1000.0).round() / 1000.0;
    let before = crate::audit::audit_eyetrace_framing(project)?;
    let before_score_0_100 = before.eyetrace_score_0_100;
    if before.issues.is_empty()
        || (project.markers.iter().any(|m| m.author == "eyetrace-opt") && before_score_0_100 == 100)
    {
        return Ok(EyeTraceOptReport {
            clips_scanned: before.clips_checked,
            clips_optimized: 0,
            two_shots_reframed: 0,
            openings_cleared: 0,
            before_score_0_100,
            after_score_0_100: before_score_0_100,
            items: Vec::new(),
        });
    }

    let can_ar = (project.canvas.width.max(1) as f32) / (project.canvas.height.max(1) as f32);
    let can_ar_f64 = can_ar as f64;
    let face_edge_ids: std::collections::HashSet<String> = before
        .issues
        .iter()
        .filter(|i| i.code == "face_edge_clipped")
        .map(|i| i.clip_id.clone())
        .collect();
    let clear_opening = before
        .issues
        .iter()
        .any(|i| i.code == "opening_foreground_obstruction");

    let mut clips_optimized = 0_usize;
    let mut two_shots_reframed = 0_usize;
    let mut openings_cleared = 0_usize;
    let mut items = Vec::new();

    // 1. Dual-face 2-shot reframing with exact aspect-aware crop_x
    for clip in &mut project.video_track {
        if !face_edge_ids.contains(&clip.id) {
            continue;
        }
        let sp = Path::new(&clip.source);
        if !sp.exists() {
            continue;
        }
        let src_ar = probe_media(sp)
            .ok()
            .and_then(|info| Some((info.width?.max(1) as f32) / (info.height?.max(1) as f32)))
            .unwrap_or(can_ar);
        if src_ar <= can_ar + 0.05 {
            continue;
        }
        let vis_w = (can_ar / src_ar).clamp(0.15, 0.99);
        let Ok(frames) =
            crate::face::detect_faces_in_clip(sp, clip.in_sec, clip.out_sec, 2.0, None)
        else {
            continue;
        };
        if frames.is_empty() {
            continue;
        }

        let mut samples: Vec<(f64, f32)> = Vec::with_capacity(frames.len());
        let mut last_cx = clip.crop_x;
        for fr in &frames {
            let cx = if let Some((_, _, mid_x)) =
                crate::reframe::prominent_two_shot_union(&fr.faces, vis_w * 0.85)
            {
                crate::reframe::exact_portrait_crop_x(mid_x, src_ar, can_ar)
            } else if let Some(best) = fr.faces.iter().max_by(|a, b| {
                let area_a = (a.bbox_norm[2] - a.bbox_norm[0]).max(0.0)
                    * (a.bbox_norm[3] - a.bbox_norm[1]).max(0.0);
                let area_b = (b.bbox_norm[2] - b.bbox_norm[0]).max(0.0)
                    * (b.bbox_norm[3] - b.bbox_norm[1]).max(0.0);
                let sa = a.score + a.mouth_motion * 1.5 + area_a.sqrt();
                let sb = b.score + b.mouth_motion * 1.5 + area_b.sqrt();
                sa.total_cmp(&sb)
            }) {
                let fcx = (best.bbox_norm[0] + best.bbox_norm[2]) * 0.5;
                crate::reframe::exact_portrait_crop_x(fcx, src_ar, can_ar)
            } else {
                last_cx
            };
            last_cx = cx;
            samples.push((fr.time_sec, r3(cx)));
        }

        let mean_cx = r3(samples.iter().map(|s| s.1).sum::<f32>() / samples.len() as f32);
        clip.crop_x = mean_cx;
        clip.keyframes
            .retain(|k| k.property != KeyframeProperty::CropX);

        let mut kfs: Vec<Keyframe> = vec![Keyframe {
            time_sec: samples[0].0,
            property: KeyframeProperty::CropX,
            value: samples[0].1 as f64,
            easing: EasingKind::EaseInOut,
        }];
        let mut prev_v = samples[0].1;
        for &(t, v) in samples.iter().skip(1) {
            if (v - prev_v).abs() >= 0.06 {
                let is_snap = (v - prev_v).abs() > 0.35;
                if is_snap && t - kfs.last().unwrap().time_sec > 0.06 {
                    kfs.push(Keyframe {
                        time_sec: ((t - 0.033) * 1000.0).round() / 1000.0,
                        property: KeyframeProperty::CropX,
                        value: prev_v as f64,
                        easing: EasingKind::Linear,
                    });
                }
                kfs.push(Keyframe {
                    time_sec: t,
                    property: KeyframeProperty::CropX,
                    value: v as f64,
                    easing: if is_snap {
                        EasingKind::Linear
                    } else {
                        EasingKind::EaseInOut
                    },
                });
                prev_v = v;
            }
        }
        if kfs.len() >= 2 {
            let last_s = samples.last().copied().unwrap();
            if (last_s.0 - kfs.last().unwrap().time_sec).abs() > 0.05 {
                kfs.push(Keyframe {
                    time_sec: last_s.0,
                    property: KeyframeProperty::CropX,
                    value: last_s.1 as f64,
                    easing: EasingKind::EaseInOut,
                });
            }
            clip.keyframes.extend(kfs);
        }

        two_shots_reframed += 1;
        clips_optimized += 1;
        items.push(EyeTraceOptItem {
            clip_id: clip.id.clone(),
            action: "two_shot_reframe".to_string(),
            detail: format!("exact crop_x={mean_cx:.3}"),
        });
    }

    // 2. Clear opening fast-moving foreground obstruction (zero drift, non-overlapping)
    if clear_opening && !project.video_track.is_empty() {
        let clip_id = project.video_track[0].id.clone();
        let src = project.video_track[0].source.clone();
        let old_in = project.video_track[0].in_sec;
        let old_out = project.video_track[0].out_sec;
        let dur = (old_out - old_in).max(0.1);
        let sp = Path::new(&src);
        if let Ok(info) = probe_media(sp) {
            let media_dur = info.duration_sec;
            let other_windows: Vec<(f64, f64)> = project
                .video_track
                .iter()
                .enumerate()
                .filter(|(i, c)| *i != 0 && c.source == src)
                .map(|(_, c)| (c.in_sec, c.out_sec))
                .collect();
            for offset in [1.4_f64, 1.8, 2.2, 2.6, 3.0] {
                let cs = r2(old_in + offset);
                let ce = r2(cs + dur);
                if ce > media_dur - 0.05 {
                    continue;
                }
                if other_windows
                    .iter()
                    .any(|&(os, oe)| !(ce + 0.25 <= os || cs >= oe + 0.25))
                {
                    continue;
                }
                if crate::audit::has_opening_foreground_obstruction(sp, cs, ce) {
                    continue;
                }
                if crate::audit::clip_has_baked_text(sp, cs, ce, 3).is_some() {
                    continue;
                }
                project.video_track[0].in_sec = cs;
                project.video_track[0].out_sec = ce;
                let _ = recenter_portrait_cover_clip(&mut project.video_track[0], can_ar_f64);
                openings_cleared += 1;
                clips_optimized += 1;
                items.push(EyeTraceOptItem {
                    clip_id: clip_id.clone(),
                    action: "clear_opening_obstruction".to_string(),
                    detail: format!("[{old_in:.2}..{old_out:.2}] -> [{cs:.2}..{ce:.2}]"),
                });
                break;
            }
        }
    }

    if clips_optimized > 0 && !project.markers.iter().any(|m| m.author == "eyetrace-opt") {
        let _ = project.add_marker(
            0.0,
            "EyeTrace Optimize".to_string(),
            Some("#38BDF8".to_string()),
            "eyetrace-opt",
            Some(format!("optimized {clips_optimized} clip(s)")),
        );
    }

    let after_score_0_100 = crate::audit::audit_eyetrace_framing(project)?.eyetrace_score_0_100;
    Ok(EyeTraceOptReport {
        clips_scanned: before.clips_checked,
        clips_optimized,
        two_shots_reframed,
        openings_cleared,
        before_score_0_100,
        after_score_0_100,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleHygieneHealReport {
    pub subtitles_checked: usize,
    pub texts_cleaned: usize,
    pub duplicate_subs_suppressed: usize,
    pub narration_subs_lifted: usize,
    pub scrim_enabled: bool,
    pub before_score_0_100: u32,
    pub after_score_0_100: u32,
}

/// Idempotently cleans Whisper stage-direction/CC noise, suppresses duplicate `LiveDialogue`
/// subtitles over native burned-in captions (lifting narration/manual captions to `Top`),
/// and enables explicit lower-third glare scrim when bottom subtitles sit over bright frames.
pub fn heal_subtitle_hygiene(
    project: &mut TimelineProject,
) -> Result<SubtitleHygieneHealReport, RenderError> {
    let before = crate::audit::audit_subtitle_hygiene(project)?;
    let subtitles_checked = before.subtitles_checked;
    let double_ids: std::collections::HashSet<String> = before
        .issues
        .iter()
        .filter(|i| i.code == "double_subtitle_collision")
        .map(|i| i.subtitle_id.clone())
        .collect();

    let mut texts_cleaned = 0_usize;
    let mut duplicate_subs_suppressed = 0_usize;
    let mut narration_subs_lifted = 0_usize;
    let mut kept = Vec::with_capacity(project.subtitle_track.len());

    for mut sub in std::mem::take(&mut project.subtitle_track) {
        let cleaned = crate::asr::clean_chinese_asr_text(&sub.text);
        if cleaned != sub.text.trim() {
            sub.text = cleaned;
            texts_cleaned += 1;
        }
        let has_content = sub
            .text
            .chars()
            .any(|c| c.is_alphanumeric() || ('\u{4E00}'..='\u{9FFF}').contains(&c));
        if !has_content {
            continue;
        }
        if double_ids.contains(&sub.id) {
            if sub.source == kumocut_timeline::SubtitleSource::LiveDialogue {
                duplicate_subs_suppressed += 1;
                continue;
            }
            sub.position = kumocut_timeline::SubtitlePosition::Top;
            narration_subs_lifted += 1;
        }
        kept.push(sub);
    }
    project.subtitle_track = kept;

    let mut scrim_enabled = false;
    if before.unscrimmed_glare_count > 0 && !project.subtitle_scrim {
        project.subtitle_scrim = true;
        scrim_enabled = true;
    }

    // Trim short LiveDialogue holdovers (<=4.5 units held >2.6s) and breathe fast lines (<=9.2 units/s)
    project
        .subtitle_track
        .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let tl_dur = project.total_duration_sec();
    let sub_len = project.subtitle_track.len();
    for i in 0..sub_len {
        let stripped = project.subtitle_track[i].text.replace("**", "");
        let units = crate::audit::weighted_text_units(&stripped);
        let dur =
            (project.subtitle_track[i].end_sec - project.subtitle_track[i].start_sec).max(0.01);
        if project.subtitle_track[i].source == kumocut_timeline::SubtitleSource::LiveDialogue
            && units <= 4.5
            && dur > 2.6
        {
            project.subtitle_track[i].end_sec =
                ((project.subtitle_track[i].start_sec + 2.4) * 100.0).round() / 100.0;
        }
    }
    for i in 0..sub_len {
        let stripped = project.subtitle_track[i].text.replace("**", "");
        let units = crate::audit::weighted_text_units(&stripped);
        let cur_s = project.subtitle_track[i].start_sec;
        let cur_e = project.subtitle_track[i].end_sec;
        let dur = (cur_e - cur_s).max(0.01);
        if units / dur > 9.3 {
            let needed = (units / 9.1).max(dur);
            let next_start = project
                .subtitle_track
                .get(i + 1)
                .map(|s| s.start_sec)
                .unwrap_or(tl_dur);
            let prev_end = if i > 0 {
                project.subtitle_track[i - 1].end_sec
            } else {
                0.0
            };
            let max_end = (next_start - 0.04)
                .min((tl_dur - 0.12).max(cur_e))
                .max(cur_e);
            let mut new_e = (cur_s + needed).min(max_end);
            let mut new_s = cur_s;
            if units / (new_e - new_s).max(0.01) > 9.2 {
                let min_start = (prev_end + 0.04).max(0.0).min(cur_s);
                new_s = (new_e - needed).max(min_start);
            }
            new_s = (new_s * 100.0).round() / 100.0;
            new_e = (new_e * 100.0).round() / 100.0;
            if new_e > new_s + 0.2 {
                project.subtitle_track[i].start_sec = new_s;
                project.subtitle_track[i].end_sec = new_e;
            }
        }
    }

    // Wrap overlong single-line subtitles into balanced 2-line captions without breaking **bold** spans
    let is_vert = project.canvas.height > project.canvas.width;
    let max_line_units = if is_vert { 13.5 } else { 21.0 };
    for sub in &mut project.subtitle_track {
        if let Some(wrapped) = balance_wrap_subtitle_line(&sub.text, max_line_units) {
            sub.text = wrapped;
        }
    }

    let after_score_0_100 = crate::audit::audit_subtitle_hygiene(project)?.hygiene_score_0_100;
    Ok(SubtitleHygieneHealReport {
        subtitles_checked,
        texts_cleaned,
        duplicate_subs_suppressed,
        narration_subs_lifted,
        scrim_enabled,
        before_score_0_100: before.hygiene_score_0_100,
        after_score_0_100,
    })
}

fn balance_wrap_subtitle_line(text: &str, max_units: f64) -> Option<String> {
    const PROTECTED_COMPOUNDS: &[&str] = &[
        "服务器成本",
        "服务器",
        "成本",
        "直接",
        "压低",
        "各条线",
        "条线",
        "上个月底",
        "上个月",
        "月底",
        "助理",
        "清单",
        "交接",
        "报告",
        "公司",
        "上市",
        "项目",
        "时间",
        "世界",
        "问题",
        "工作",
        "系统",
        "数据",
        "视频",
        "剪辑",
        "画面",
        "镜头",
        "声音",
        "字幕",
        "音乐",
        "节奏",
        "故事",
        "情绪",
        "结构",
        "方法",
        "方案",
        "结果",
        "原因",
        "影响",
        "机会",
        "选择",
        "决定",
        "发现",
        "开始",
        "结束",
        "现在",
        "已经",
        "正在",
        "可以",
        "应该",
        "需要",
        "必须",
        "知道",
        "觉得",
        "认为",
        "希望",
        "火箭",
        "发射场",
        "发射",
        "海岸线",
        "山手线",
        "纪录片",
        "短剧",
        "播客",
        "人工智能",
        "机器人",
        "未来",
        "科技",
        "人类",
        "大家",
        "我们",
        "你们",
        "他们",
        "自己",
        "所有",
        "一切",
        "什么",
        "为什么",
        "怎么",
        "哪里",
        "这样",
        "那样",
        "但是",
        "不过",
        "因为",
        "所以",
        "如果",
        "虽然",
        "而且",
        "或者",
        "以及",
        "关于",
        "通过",
        "进行",
        "完成",
        "实现",
        "提升",
        "降低",
        "优化",
        "测试",
        "检查",
        "准备",
        "离开",
        "回来",
        "过去",
        "以后",
        "之前",
        "之后",
        "这里",
        "那里",
        "今天",
        "明天",
        "昨天",
        "老板",
        "同事",
        "朋友",
        "家人",
        "客户",
        "用户",
        "产品",
        "团队",
        "部门",
        "领导",
        "经理",
        "总监",
        "周总",
        "陈哥",
        "成哥",
        "邮件",
        "抄送",
        "急事",
        "人效",
    ];
    const PHRASE_STARTERS: &[&str] = &[
        "直接", "正在", "已经", "开始", "立刻", "马上", "突然", "但是", "不过", "而且", "所以",
        "因为", "如果", "然后", "接着", "最后", "其实", "还是", "只是", "并且",
    ];

    let orig_max = text
        .replace("**", "")
        .split('\n')
        .map(crate::audit::weighted_text_units)
        .fold(0.0_f64, f64::max);
    if orig_max <= max_units {
        return None;
    }
    let flat = text.replace('\n', " ");
    let flat = flat.trim();
    let bytes = flat.as_bytes();

    // Collect protected byte intervals strictly forbidding mid-word splits.
    let mut protected_spans: Vec<(usize, usize)> = Vec::new();
    for term in PROTECTED_COMPOUNDS {
        let mut search_from = 0_usize;
        while let Some(rel) = flat[search_from..].find(term) {
            let s = search_from + rel;
            let e = s + term.len();
            protected_spans.push((s, e));
            search_from = s + term.chars().next().map(char::len_utf8).unwrap_or(1);
        }
    }

    let is_ascii_token = |c: char| c.is_ascii_alphanumeric() || matches!(c, '%' | '.');

    let mut in_bold = false;
    let mut i = 0_usize;
    let mut best: Option<(usize, f64, f64)> = None; // (split_idx, adjusted_cost, true_max)
    while i < bytes.len() {
        if flat[i..].starts_with("**") {
            in_bold = !in_bold;
            i += 2;
            continue;
        }
        let ch = flat[i..].chars().next()?;
        let next_i = i + ch.len_utf8();
        if !in_bold && next_i < bytes.len() && !flat[next_i..].starts_with("**") {
            let left = flat[..next_i].trim();
            let right = flat[next_i..].trim();
            if !left.is_empty() && !right.is_empty() {
                let lu = crate::audit::weighted_text_units(&left.replace("**", ""));
                let ru = crate::audit::weighted_text_units(&right.replace("**", ""));
                let true_max = lu.max(ru);
                let punct_bonus = if matches!(
                    ch,
                    ' ' | '，'
                        | ','
                        | '。'
                        | '、'
                        | '；'
                        | ';'
                        | '：'
                        | ':'
                        | '！'
                        | '!'
                        | '？'
                        | '?'
                ) {
                    0.9
                } else {
                    0.0
                };
                let inside_compound = protected_spans
                    .iter()
                    .any(|&(s, e)| next_i > s && next_i < e);
                let next_ch = flat[next_i..].chars().next();
                let inside_ascii = is_ascii_token(ch) && next_ch.is_some_and(is_ascii_token);
                let compound_penalty = if inside_compound { 1.8 } else { 0.0 };
                let ascii_penalty = if inside_ascii { 4.0 } else { 0.0 };
                let phrase_bonus = if !inside_compound
                    && (matches!(
                        ch,
                        '的' | '了'
                            | '着'
                            | '过'
                            | '把'
                            | '被'
                            | '给'
                            | '让'
                            | '向'
                            | '从'
                            | '在'
                            | '到'
                            | '对'
                            | '与'
                            | '和'
                            | '跟'
                            | '或'
                            | '找'
                            | '去'
                            | '来'
                            | '看'
                            | '说'
                            | '问'
                            | '想'
                            | '做'
                            | '用'
                            | '得'
                            | '地'
                    ) || PHRASE_STARTERS.iter().any(|p| right.starts_with(p)))
                {
                    0.45
                } else {
                    0.0
                };
                let overflow_penalty = if true_max > max_units {
                    (true_max - max_units) * 3.0
                } else {
                    0.0
                };
                let adj = true_max + overflow_penalty + compound_penalty + ascii_penalty
                    - punct_bonus
                    - phrase_bonus
                    + (lu - ru).abs() * 0.05;
                if best.is_none_or(|(_, ba, _)| adj < ba) {
                    best = Some((next_i, adj, true_max));
                }
            }
        }
        i = next_i;
    }
    let (split_at, _, best_max) = best?;
    if best_max < orig_max {
        Some(format!(
            "{}\n{}",
            flat[..split_at].trim(),
            flat[split_at..].trim()
        ))
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlankFrameCleanItem {
    pub clip_id: String,
    pub action: String,
    pub old_in_sec: f64,
    pub old_out_sec: f64,
    pub new_in_sec: Option<f64>,
    pub new_out_sec: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlankFrameCleanReport {
    pub clips_scanned: usize,
    pub clips_trimmed: usize,
    pub clips_relocated: usize,
    pub clips_removed: usize,
    pub before_score_0_100: u32,
    pub after_score_0_100: u32,
    pub items: Vec<BlankFrameCleanItem>,
}

/// Idempotently trims, relocates, or removes clips sitting on dead-black/dead-white slates.
pub fn clean_blank_frames(
    project: &mut TimelineProject,
) -> Result<BlankFrameCleanReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let before = crate::audit::audit_blank_frames(project)?;
    if before.issues.is_empty() {
        return Ok(BlankFrameCleanReport {
            clips_scanned: before.clips_checked,
            clips_trimmed: 0,
            clips_relocated: 0,
            clips_removed: 0,
            before_score_0_100: before.blank_frame_score_0_100,
            after_score_0_100: before.blank_frame_score_0_100,
            items: Vec::new(),
        });
    }

    let mut span_cache: HashMap<String, Option<(f64, f64)>> = HashMap::new();
    let mut clips_trimmed = 0_usize;
    let mut clips_relocated = 0_usize;
    let mut clips_removed = 0_usize;
    let mut items = Vec::new();
    let mut to_remove: Vec<usize> = Vec::new();

    for issue in &before.issues {
        let Some(idx) = project
            .video_track
            .iter()
            .position(|c| c.id == issue.clip_id)
        else {
            continue;
        };
        let src = project.video_track[idx].source.clone();
        let old_in = project.video_track[idx].in_sec;
        let old_out = project.video_track[idx].out_sec;
        let dur = (old_out - old_in).max(0.1);
        let active = *span_cache.entry(src.clone()).or_insert_with(|| {
            crate::highlight::detect_active_non_blank_span(Path::new(&src))
                .ok()
                .flatten()
        });
        let other_windows: Vec<(f64, f64)> = project
            .video_track
            .iter()
            .enumerate()
            .filter(|(i, c)| *i != idx && !to_remove.contains(i) && c.source == src)
            .map(|(_, c)| (c.in_sec, c.out_sec))
            .collect();
        let overlaps_other = |cs: f64, ce: f64| -> bool {
            other_windows
                .iter()
                .any(|&(os, oe)| !(ce + 0.20 <= os || cs >= oe + 0.20))
        };

        let Some((raw_s, raw_e)) = active else {
            if project.video_track.len().saturating_sub(to_remove.len()) > 1 {
                to_remove.push(idx);
                clips_removed += 1;
                items.push(BlankFrameCleanItem {
                    clip_id: issue.clip_id.clone(),
                    action: "removed_dead_black_clip".to_string(),
                    old_in_sec: r2(old_in),
                    old_out_sec: r2(old_out),
                    new_in_sec: None,
                    new_out_sec: None,
                });
            }
            continue;
        };
        let act_s = raw_s + 0.08;
        let act_e = (raw_e - 0.08).max(act_s);

        if issue.code == "blank_leader" || issue.code == "blank_tail" {
            let shifted_in = if issue.code == "blank_leader" {
                r2(act_s.max(old_in))
            } else {
                r2((act_e - dur).max(act_s))
            };
            let shifted_out = r2(shifted_in + dur);
            if shifted_out <= act_e + 0.02 && !overlaps_other(shifted_in, shifted_out) {
                project.video_track[idx].in_sec = shifted_in;
                project.video_track[idx].out_sec = shifted_out;
                clips_trimmed += 1;
                items.push(BlankFrameCleanItem {
                    clip_id: issue.clip_id.clone(),
                    action: "trimmed_blank_edge".to_string(),
                    old_in_sec: r2(old_in),
                    old_out_sec: r2(old_out),
                    new_in_sec: Some(shifted_in),
                    new_out_sec: Some(shifted_out),
                });
            } else {
                let trim_in = r2(old_in.max(act_s));
                let trim_out = r2(old_out.min(act_e));
                if trim_out - trim_in >= 0.75 {
                    project.video_track[idx].in_sec = trim_in;
                    project.video_track[idx].out_sec = trim_out;
                    clips_trimmed += 1;
                    items.push(BlankFrameCleanItem {
                        clip_id: issue.clip_id.clone(),
                        action: "trimmed_blank_edge".to_string(),
                        old_in_sec: r2(old_in),
                        old_out_sec: r2(old_out),
                        new_in_sec: Some(trim_in),
                        new_out_sec: Some(trim_out),
                    });
                } else if project.video_track.len().saturating_sub(to_remove.len()) > 1 {
                    to_remove.push(idx);
                    clips_removed += 1;
                    items.push(BlankFrameCleanItem {
                        clip_id: issue.clip_id.clone(),
                        action: "removed_dead_black_clip".to_string(),
                        old_in_sec: r2(old_in),
                        old_out_sec: r2(old_out),
                        new_in_sec: None,
                        new_out_sec: None,
                    });
                }
            }
        } else {
            let mut found: Option<(f64, f64)> = None;
            for target_len in [dur, (dur * 0.75).max(1.0)] {
                let mut cursor = act_s;
                while cursor + target_len <= act_e + 0.02 {
                    let cs = r2(cursor);
                    let ce = r2((cursor + target_len).min(act_e));
                    if ce - cs >= 0.75 && !overlaps_other(cs, ce) {
                        found = Some((cs, ce));
                        break;
                    }
                    cursor += 0.5;
                }
                if found.is_some() {
                    break;
                }
            }
            if let Some((ns, ne)) = found {
                project.video_track[idx].in_sec = ns;
                project.video_track[idx].out_sec = ne;
                clips_relocated += 1;
                items.push(BlankFrameCleanItem {
                    clip_id: issue.clip_id.clone(),
                    action: "relocated_from_blank".to_string(),
                    old_in_sec: r2(old_in),
                    old_out_sec: r2(old_out),
                    new_in_sec: Some(ns),
                    new_out_sec: Some(ne),
                });
            } else if project.video_track.len().saturating_sub(to_remove.len()) > 1 {
                to_remove.push(idx);
                clips_removed += 1;
                items.push(BlankFrameCleanItem {
                    clip_id: issue.clip_id.clone(),
                    action: "removed_dead_black_clip".to_string(),
                    old_in_sec: r2(old_in),
                    old_out_sec: r2(old_out),
                    new_in_sec: None,
                    new_out_sec: None,
                });
            }
        }
    }

    if !to_remove.is_empty() {
        to_remove.sort_unstable();
        to_remove.dedup();
        for idx in to_remove.into_iter().rev() {
            if idx < project.video_track.len() {
                project.video_track.remove(idx);
            }
        }
        let max_tr_idx = project.video_track.len().saturating_sub(1);
        project
            .transitions
            .retain(|t| t.after_clip_index < max_tr_idx);
    }
    if clips_trimmed > 0 || clips_relocated > 0 || clips_removed > 0 {
        crate::grade::clamp_tracks_to_timeline_duration(project);
    }

    let after_score_0_100 = crate::audit::audit_blank_frames(project)?.blank_frame_score_0_100;
    Ok(BlankFrameCleanReport {
        clips_scanned: before.clips_checked,
        clips_trimmed,
        clips_relocated,
        clips_removed,
        before_score_0_100: before.blank_frame_score_0_100,
        after_score_0_100,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechCutCleanItem {
    pub clip_id: String,
    pub boundary: String,
    pub old_sec: f64,
    pub new_sec: f64,
    pub shift_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechCutCleanReport {
    pub clips_scanned: usize,
    pub heads_cleaned: usize,
    pub tails_cleaned: usize,
    pub outro_cleaned: usize,
    pub before_score_0_100: u32,
    pub after_score_0_100: u32,
    pub items: Vec<SpeechCutCleanItem>,
}

/// Idempotently snaps mid-word dialogue clip heads, tails, and abrupt outros to clean
/// speech-band silence valleys while keeping `LiveDialogue` subtitles lip-synced.
pub fn clean_speech_cuts(
    project: &mut TimelineProject,
) -> Result<SpeechCutCleanReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let before = crate::audit::audit_speech_cuts(project)?;
    if before.issues.is_empty() {
        return Ok(SpeechCutCleanReport {
            clips_scanned: before.clips_checked,
            heads_cleaned: 0,
            tails_cleaned: 0,
            outro_cleaned: 0,
            before_score_0_100: before.speech_cut_score_0_100,
            after_score_0_100: before.speech_cut_score_0_100,
            items: Vec::new(),
        });
    }

    let find_valley = |env: &[f64],
                       env_start: f64,
                       target_t: f64,
                       lo_t: f64,
                       hi_t: f64,
                       active_db: f64,
                       boundary_db: f64,
                       prefer_backward: bool|
     -> Option<f64> {
        if hi_t <= lo_t + 0.04 || env.len() < 5 {
            return None;
        }
        let quiet_thr = (active_db - 18.0).max(-40.0);
        let lo_i = (((lo_t - env_start) / 0.025).floor().max(0.0) as usize).min(env.len() - 1);
        let hi_i = (((hi_t - env_start) / 0.025).ceil().max(0.0) as usize).min(env.len() - 1);
        if hi_i <= lo_i + 2 {
            return None;
        }

        let mut runs: Vec<f64> = Vec::new();
        let mut cur_start: Option<usize> = None;
        for (i, &db) in env.iter().enumerate().take(hi_i + 1).skip(lo_i) {
            if db <= quiet_thr {
                if cur_start.is_none() {
                    cur_start = Some(i);
                }
            } else if let Some(rs) = cur_start.take()
                && i - rs >= 3
            {
                let mid = (rs + i - 1) as f64 * 0.5;
                runs.push(env_start + mid * 0.025);
            }
        }
        if let Some(rs) = cur_start
            && hi_i + 1 - rs >= 3
        {
            let mid = (rs + hi_i) as f64 * 0.5;
            runs.push(env_start + mid * 0.025);
        }

        if prefer_backward {
            let bwd = runs
                .iter()
                .copied()
                .filter(|&t| t <= target_t - 0.05)
                .min_by(|a, b| (target_t - a).abs().total_cmp(&(target_t - b).abs()));
            if bwd.is_some() {
                return bwd;
            }
        }
        if let Some(best_run) = runs
            .iter()
            .copied()
            .min_by(|a, b| (a - target_t).abs().total_cmp(&(b - target_t).abs()))
        {
            return Some(best_run);
        }

        let fallback_thr = (active_db - 12.0).min(boundary_db - 5.0);
        let mut best_smooth: Option<(f64, f64)> = None;
        for i in (lo_i + 1)..hi_i {
            let sm = (env[i - 1] + env[i] + env[i + 1]) / 3.0;
            if sm <= fallback_thr {
                let t = env_start + i as f64 * 0.025;
                if best_smooth.is_none_or(|(_, bs)| sm < bs) {
                    best_smooth = Some((t, sm));
                }
            }
        }
        best_smooth.map(|(t, _)| t)
    };

    let mut heads_cleaned = 0_usize;
    let mut tails_cleaned = 0_usize;
    let mut outro_cleaned = 0_usize;
    let mut items = Vec::new();
    let mut span_cache: HashMap<String, Option<(f64, f64)>> = HashMap::new();

    for issue in &before.issues {
        let Some(idx) = project
            .video_track
            .iter()
            .position(|c| c.id == issue.clip_id)
        else {
            continue;
        };
        let insp = project.inspect().video_clips;
        let (ts, te) = insp
            .get(idx)
            .map(|c| (c.timeline_start_sec, c.timeline_end_sec))
            .unwrap_or((0.0, 0.0));
        let src = project.video_track[idx].source.clone();
        let old_in = project.video_track[idx].in_sec;
        let old_out = project.video_track[idx].out_sec;
        let speed = project.video_track[idx].effective_speed().max(0.1);
        let sp = Path::new(&src);
        let Ok(info) = probe_media(sp) else {
            continue;
        };
        let active_span = *span_cache.entry(src.clone()).or_insert_with(|| {
            crate::highlight::detect_active_non_blank_span(sp)
                .ok()
                .flatten()
        });
        let (mut safe_min_in, mut safe_max_out) = active_span.unwrap_or((0.0, info.duration_sec));
        safe_max_out = safe_max_out.min(info.duration_sec);
        for (k, sib) in project.video_track.iter().enumerate() {
            if k == idx || sib.source != src {
                continue;
            }
            if sib.out_sec <= old_in + 0.01 {
                safe_min_in = safe_min_in.max((sib.out_sec + 0.15).min(old_in));
            }
            if sib.in_sec >= old_out - 0.01 {
                safe_max_out = safe_max_out.min((sib.in_sec - 0.15).max(old_out));
            }
        }
        let active_db = crate::audit::clip_speech_ceiling_db(sp, old_in, old_out).unwrap_or(-20.0);

        match issue.code.as_str() {
            "truncated_speech_head" => {
                let lo_t = (old_in - 1.00).max(safe_min_in);
                let hi_t = (old_in + 0.90).min(old_out - 1.2).max(lo_t);
                let env_s = lo_t;
                let Some(env) = crate::audit::probe_speech_band_envelope(sp, env_s, hi_t - env_s)
                else {
                    continue;
                };
                if let Some(cand) = find_valley(
                    &env,
                    env_s,
                    old_in,
                    lo_t,
                    hi_t,
                    active_db,
                    issue.boundary_db,
                    false,
                ) {
                    let new_in = r2(cand.clamp(safe_min_in, (old_out - 1.2).max(safe_min_in)));
                    if (new_in - old_in).abs() >= 0.04 && old_out - new_in >= 1.2 {
                        let shift_tl = (new_in - old_in) / speed;
                        project.video_track[idx].in_sec = new_in;
                        let mut kept_subs = Vec::with_capacity(project.subtitle_track.len());
                        for mut sub in std::mem::take(&mut project.subtitle_track) {
                            let mid = (sub.start_sec + sub.end_sec) * 0.5;
                            if sub.source == kumocut_timeline::SubtitleSource::LiveDialogue
                                && mid >= ts - 0.02
                            {
                                sub.start_sec = r2((sub.start_sec - shift_tl).max(0.0));
                                sub.end_sec = r2(sub.end_sec - shift_tl);
                                if sub.end_sec <= sub.start_sec + 0.12 {
                                    continue;
                                }
                            }
                            kept_subs.push(sub);
                        }
                        project.subtitle_track = kept_subs;
                        heads_cleaned += 1;
                        items.push(SpeechCutCleanItem {
                            clip_id: issue.clip_id.clone(),
                            boundary: "head".to_string(),
                            old_sec: r2(old_in),
                            new_sec: new_in,
                            shift_sec: r2(new_in - old_in),
                        });
                    }
                }
            }
            "truncated_speech_tail" | "abrupt_speech_outro" => {
                let is_outro = issue.code == "abrupt_speech_outro";
                let lo_t = (old_out - if is_outro { 1.50 } else { 0.90 }).max(old_in + 1.2);
                let hi_t = (old_out + 0.75).min(safe_max_out).max(lo_t);
                let env_s = lo_t;
                let Some(env) = crate::audit::probe_speech_band_envelope(sp, env_s, hi_t - env_s)
                else {
                    continue;
                };
                if let Some(cand) = find_valley(
                    &env,
                    env_s,
                    old_out,
                    lo_t,
                    hi_t,
                    active_db,
                    issue.boundary_db,
                    is_outro,
                ) {
                    let new_out = r2(cand.clamp((old_in + 1.2).min(safe_max_out), safe_max_out));
                    if (new_out - old_out).abs() >= 0.04 && new_out - old_in >= 1.2 {
                        let shift_tl = (new_out - old_out) / speed;
                        let new_te = te + shift_tl;
                        project.video_track[idx].out_sec = new_out;
                        let mut kept_subs = Vec::with_capacity(project.subtitle_track.len());
                        for mut sub in std::mem::take(&mut project.subtitle_track) {
                            let mid = (sub.start_sec + sub.end_sec) * 0.5;
                            if sub.source == kumocut_timeline::SubtitleSource::LiveDialogue {
                                if mid > te + 0.02 {
                                    sub.start_sec = r2((sub.start_sec + shift_tl).max(0.0));
                                    sub.end_sec = r2(sub.end_sec + shift_tl);
                                } else if mid >= ts - 0.02 && sub.end_sec > new_te {
                                    sub.end_sec = r2(new_te.max(sub.start_sec + 0.12));
                                    if sub.start_sec >= new_te - 0.12 {
                                        continue;
                                    }
                                }
                            }
                            kept_subs.push(sub);
                        }
                        project.subtitle_track = kept_subs;
                        if is_outro {
                            outro_cleaned += 1;
                        } else {
                            tails_cleaned += 1;
                        }
                        items.push(SpeechCutCleanItem {
                            clip_id: issue.clip_id.clone(),
                            boundary: if is_outro { "outro" } else { "tail" }.to_string(),
                            old_sec: r2(old_out),
                            new_sec: new_out,
                            shift_sec: r2(new_out - old_out),
                        });
                    }
                }
            }
            _ => {}
        }
    }

    if heads_cleaned + tails_cleaned + outro_cleaned > 0 {
        crate::grade::clamp_tracks_to_timeline_duration(project);
    }

    let after_score_0_100 = crate::audit::audit_speech_cuts(project)?.speech_cut_score_0_100;
    Ok(SpeechCutCleanReport {
        clips_scanned: before.clips_checked,
        heads_cleaned,
        tails_cleaned,
        outro_cleaned,
        before_score_0_100: before.speech_cut_score_0_100,
        after_score_0_100,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TitleFramingFixItem {
    pub clip_id: String,
    pub old_fit_mode: String,
    pub new_fit_mode: String,
    pub title_span_x: [f32; 2],
    pub clipped_ratio: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TitleFramingFixReport {
    pub clips_scanned: usize,
    pub clips_fixed: usize,
    pub before_score_0_100: u32,
    pub after_score_0_100: u32,
    pub items: Vec<TitleFramingFixItem>,
}

/// Idempotently preserves wide horizontal landscape title/credit cards on narrower canvases
/// by upgrading clipped `Cover` clips to `BlurFill`, clearing crop keyframes, and softening
/// handheld shake to gentle `SlowZoomIn`.
pub fn fix_title_framing(
    project: &mut TimelineProject,
) -> Result<TitleFramingFixReport, RenderError> {
    let before = crate::audit::audit_title_framing(project)?;
    let mut clips_fixed = 0_usize;
    let mut items = Vec::new();

    for issue in &before.issues {
        if issue.code != "wide_title_clipped" {
            continue;
        }
        let Some(clip) = project
            .video_track
            .iter_mut()
            .find(|c| c.id == issue.clip_id)
        else {
            continue;
        };
        if clip.fit_mode == FitMode::BlurFill {
            continue;
        }
        let old_fit = format!("{:?}", clip.fit_mode).to_ascii_lowercase();
        clip.fit_mode = FitMode::BlurFill;
        clip.keyframes.retain(|k| {
            !matches!(
                k.property,
                KeyframeProperty::CropX | KeyframeProperty::CropY
            )
        });
        clip.crop_x = 0.0;
        clip.crop_y = 0.0;
        if clip.motion == ClipMotion::Handheld {
            clip.motion = ClipMotion::SlowZoomIn;
        }
        clips_fixed += 1;
        items.push(TitleFramingFixItem {
            clip_id: clip.id.clone(),
            old_fit_mode: old_fit,
            new_fit_mode: "blur_fill".to_string(),
            title_span_x: [issue.title_left_x, issue.title_right_x],
            clipped_ratio: issue.clipped_ratio,
        });
    }

    let after_score_0_100 = crate::audit::audit_title_framing(project)?.title_framing_score_0_100;
    Ok(TitleFramingFixReport {
        clips_scanned: before.clips_checked,
        clips_fixed,
        before_score_0_100: before.title_framing_score_0_100,
        after_score_0_100,
        items,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogueOverlapCleanItem {
    pub clip_id: String,
    pub kind: String,
    pub old_sec: f64,
    pub new_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DialogueOverlapCleanReport {
    pub boundaries_scanned: usize,
    pub j_cuts_trimmed: usize,
    pub l_cuts_trimmed: usize,
    pub before_score_0_100: u32,
    pub after_score_0_100: u32,
    pub items: Vec<DialogueOverlapCleanItem>,
}

/// Idempotently trims colliding J-cut / L-cut audio overlaps down to the largest safe value
/// where simultaneous active speech frames (`220–3200 Hz`) drop to `<= 1` (25ms).
pub fn clean_dialogue_overlaps(
    project: &mut TimelineProject,
) -> Result<DialogueOverlapCleanReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let before = crate::audit::audit_dialogue_overlaps(project)?;
    let mut j_cuts_trimmed = 0_usize;
    let mut l_cuts_trimmed = 0_usize;
    let mut items = Vec::new();

    for issue in &before.issues {
        match issue.code.as_str() {
            "j_cut_speech_clash" => {
                let Some(cur_idx) = project
                    .video_track
                    .iter()
                    .position(|c| c.id == issue.clip_id)
                else {
                    continue;
                };
                let Some(prev_idx) = project
                    .video_track
                    .iter()
                    .position(|c| c.id == issue.neighbor_clip_id)
                else {
                    continue;
                };
                let prev = &project.video_track[prev_idx];
                let cur = &project.video_track[cur_idx];
                let old_lead = cur.audio_lead_sec;
                let cur_lag = cur.audio_lag_sec;
                let prev_path = Path::new(&prev.source);
                let cur_path = Path::new(&cur.source);
                let (Some((pp85, _)), Some((cp85, _))) = (
                    crate::audit::clip_speech_stats_db(prev_path, prev.in_sec, prev.out_sec),
                    crate::audit::clip_speech_stats_db(cur_path, cur.in_sec, cur.out_sec),
                ) else {
                    continue;
                };
                let prev_hot = (pp85 - 10.0).max(-28.0);
                let cur_hot = (cp85 - 10.0).max(-28.0);
                let max_ov = old_lead
                    .min((prev.out_sec - prev.in_sec).max(0.0))
                    .min(cur.in_sec.max(0.0));
                let (Some(env_prev), Some(env_cur)) = (
                    crate::audit::probe_speech_band_envelope(
                        prev_path,
                        (prev.out_sec - max_ov).max(0.0),
                        max_ov,
                    ),
                    crate::audit::probe_speech_band_envelope(
                        cur_path,
                        (cur.in_sec - max_ov).max(0.0),
                        max_ov,
                    ),
                ) else {
                    continue;
                };
                let mut new_lead = 0.0_f64;
                let mut cand = old_lead;
                while cand >= 0.08 {
                    let frames = ((cand / 0.025).round() as usize)
                        .min(env_prev.len())
                        .min(env_cur.len());
                    let p_start = env_prev.len().saturating_sub(frames);
                    let c_start = env_cur.len().saturating_sub(frames);
                    let clash = (0..frames)
                        .filter(|&k| {
                            env_prev[p_start + k] > prev_hot && env_cur[c_start + k] > cur_hot
                        })
                        .count();
                    if clash <= 1 {
                        new_lead = r2(cand);
                        break;
                    }
                    cand -= 0.025;
                }
                let cur_id = cur.id.clone();
                if (new_lead - old_lead).abs() >= 0.01
                    && project
                        .set_clip_audio_overlap(&cur_id, new_lead, cur_lag)
                        .is_ok()
                {
                    j_cuts_trimmed += 1;
                    items.push(DialogueOverlapCleanItem {
                        clip_id: cur_id,
                        kind: "j_cut".to_string(),
                        old_sec: r2(old_lead),
                        new_sec: new_lead,
                    });
                }
            }
            "l_cut_speech_clash" => {
                let Some(prev_idx) = project
                    .video_track
                    .iter()
                    .position(|c| c.id == issue.clip_id)
                else {
                    continue;
                };
                let Some(cur_idx) = project
                    .video_track
                    .iter()
                    .position(|c| c.id == issue.neighbor_clip_id)
                else {
                    continue;
                };
                let prev = &project.video_track[prev_idx];
                let cur = &project.video_track[cur_idx];
                let old_lag = prev.audio_lag_sec;
                let prev_lead = prev.audio_lead_sec;
                let prev_path = Path::new(&prev.source);
                let cur_path = Path::new(&cur.source);
                let Ok(prev_info) = probe_media(prev_path) else {
                    continue;
                };
                let (Some((pp85, _)), Some((cp85, _))) = (
                    crate::audit::clip_speech_stats_db(prev_path, prev.in_sec, prev.out_sec),
                    crate::audit::clip_speech_stats_db(cur_path, cur.in_sec, cur.out_sec),
                ) else {
                    continue;
                };
                let prev_hot = (pp85 - 10.0).max(-28.0);
                let cur_hot = (cp85 - 10.0).max(-28.0);
                let max_ov = old_lag
                    .min((prev_info.duration_sec - prev.out_sec).max(0.0))
                    .min((cur.out_sec - cur.in_sec).max(0.0));
                let (Some(env_prev), Some(env_cur)) = (
                    crate::audit::probe_speech_band_envelope(prev_path, prev.out_sec, max_ov),
                    crate::audit::probe_speech_band_envelope(cur_path, cur.in_sec, max_ov),
                ) else {
                    continue;
                };
                let mut new_lag = 0.0_f64;
                let mut cand = old_lag;
                while cand >= 0.08 {
                    let frames = ((cand / 0.025).round() as usize)
                        .min(env_prev.len())
                        .min(env_cur.len());
                    let clash = (0..frames)
                        .filter(|&k| env_prev[k] > prev_hot && env_cur[k] > cur_hot)
                        .count();
                    if clash <= 1 {
                        new_lag = r2(cand);
                        break;
                    }
                    cand -= 0.025;
                }
                let prev_id = prev.id.clone();
                if (new_lag - old_lag).abs() >= 0.01
                    && project
                        .set_clip_audio_overlap(&prev_id, prev_lead, new_lag)
                        .is_ok()
                {
                    l_cuts_trimmed += 1;
                    items.push(DialogueOverlapCleanItem {
                        clip_id: prev_id,
                        kind: "l_cut".to_string(),
                        old_sec: r2(old_lag),
                        new_sec: new_lag,
                    });
                }
            }
            _ => {}
        }
    }

    let after_score_0_100 = crate::audit::audit_dialogue_overlaps(project)?.overlap_score_0_100;
    Ok(DialogueOverlapCleanReport {
        boundaries_scanned: before.boundaries_checked,
        j_cuts_trimmed,
        l_cuts_trimmed,
        before_score_0_100: before.overlap_score_0_100,
        after_score_0_100,
        items,
    })
}
