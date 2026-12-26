use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use kumocut_timeline::{
    AudioBedClip, AudioBedKind, ProtectedZoneKind, SubtitleAnimation, SubtitleItem,
    SubtitlePosition, SubtitleSource, SubtitleStyle, TimelineProject, VoicePolishPreset,
};

use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;
use crate::render::{RenderOptions, RenderResult, render_project};
use crate::voice::{VoiceSynthOptions, synthesize_voiceover};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NarrationGap {
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GapPlanReport {
    pub total_duration_sec: f64,
    pub protected_duration_sec: f64,
    pub reserved_ambient_sec: f64,
    pub max_narration_budget_sec: f64,
    pub seeded_zones_added: usize,
    pub gaps: Vec<NarrationGap>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NarrationSynthReport {
    pub seg_id: String,
    pub audio_path: String,
    pub audio_duration_sec: f64,
    pub slot_duration_sec: f64,
    pub overflow_sec: f64,
    pub cache_hit: bool,
    pub text_hash: String,
    pub backend_used: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocuAuditIssue {
    pub severity: String,
    pub code: String,
    pub item_id: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocuAuditReport {
    pub total_duration_sec: f64,
    pub protected_duration_sec: f64,
    pub narration_duration_sec: f64,
    pub narration_coverage_ratio: f64,
    pub breathing_room_ratio: f64,
    pub warning_count: usize,
    pub error_count: usize,
    pub issues: Vec<DocuAuditIssue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocuBundleReport {
    pub out_dir: String,
    pub video_path: String,
    pub dialogue_srt: String,
    pub narration_srt: String,
    pub combined_srt: String,
    pub script_txt: String,
    pub narration_stem_wav: String,
    pub render: RenderResult,
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Computes a stable SHA-256 cache key for a narration segment so editing one line
/// never triggers re-synthesis of unchanged segments.
pub fn narration_cache_key(text: &str, voice_name: &str, voice_rate: &str) -> String {
    let mut h = Sha256::new();
    h.update(voice_name.trim().as_bytes());
    h.update(b"\0");
    h.update(voice_rate.trim().as_bytes());
    h.update(b"\0");
    h.update(text.trim().as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn merge_intervals(mut intervals: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    if intervals.is_empty() {
        return Vec::new();
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = vec![intervals[0]];
    for (s, e) in intervals.into_iter().skip(1) {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 + 0.01 {
                last.1 = last.1.max(e);
            } else {
                merged.push((s, e));
            }
        }
    }
    merged
}

/// Identifies safe candidate narration windows respecting `protected_zones` while
/// preserving at least `reserve_ambient_ratio` (default `0.28`) breathing room.
/// If `protected_zones` is empty, auto-seeds `LiveDialogue` zones from non-AI subtitles.
pub fn plan_documentary_gaps(
    project: &mut TimelineProject,
    min_gap_sec: f64,
    speech_pad_sec: f64,
    reserve_ambient_ratio: f64,
) -> GapPlanReport {
    let total_dur = project.total_duration_sec().max(0.0);
    let min_gap = min_gap_sec.max(0.5);
    let pad = speech_pad_sec.max(0.0);
    let ambient_ratio = reserve_ambient_ratio.clamp(0.0, 0.85);

    let mut seeded = 0_usize;
    if project.protected_zones.is_empty() {
        let seeds: Vec<(f64, f64, String)> = project
            .subtitle_track
            .iter()
            .filter(|s| s.source != SubtitleSource::AiNarration && s.end_sec > s.start_sec)
            .map(|s| (s.start_sec, s.end_sec, s.text.clone()))
            .collect();
        for (st, en, label) in seeds {
            let short_lbl: String = label.chars().take(24).collect();
            if project
                .add_protected_zone(
                    st,
                    en.min(total_dur.max(en)),
                    ProtectedZoneKind::LiveDialogue,
                    Some(short_lbl),
                    false,
                )
                .is_ok()
            {
                seeded += 1;
            }
        }
    }

    let padded: Vec<(f64, f64)> = project
        .protected_zones
        .iter()
        .map(|pz| {
            (
                (pz.start_sec - pad).max(0.0),
                (pz.end_sec + pad).min(total_dur),
            )
        })
        .filter(|(s, e)| *e > *s)
        .collect();
    let merged = merge_intervals(padded);
    let protected_dur: f64 = merged.iter().map(|(s, e)| e - s).sum();

    let mut raw_gaps: Vec<NarrationGap> = Vec::new();
    let mut cursor = 0.0_f64;
    for (s, e) in &merged {
        if *s - cursor >= min_gap {
            raw_gaps.push(NarrationGap {
                start_sec: round3(cursor),
                end_sec: round3(*s),
                duration_sec: round3(*s - cursor),
            });
        }
        cursor = cursor.max(*e);
    }
    if total_dur - cursor >= min_gap {
        raw_gaps.push(NarrationGap {
            start_sec: round3(cursor),
            end_sec: round3(total_dur),
            duration_sec: round3(total_dur - cursor),
        });
    }

    let reserved_ambient_sec = round3(total_dur * ambient_ratio);
    let max_budget = (total_dur - protected_dur - reserved_ambient_sec).max(0.0);

    // Cap returned candidate windows softly so cumulative suggestions stay within budget
    let mut used = 0.0_f64;
    let mut gaps = Vec::new();
    for g in raw_gaps {
        if used >= max_budget {
            break;
        }
        let remain = max_budget - used;
        let dur = g.duration_sec.min(remain);
        if dur >= min_gap {
            gaps.push(NarrationGap {
                start_sec: g.start_sec,
                end_sec: round3(g.start_sec + dur),
                duration_sec: round3(dur),
            });
            used += dur;
        }
    }

    GapPlanReport {
        total_duration_sec: round3(total_dur),
        protected_duration_sec: round3(protected_dur),
        reserved_ambient_sec,
        max_narration_budget_sec: round3(max_budget),
        seeded_zones_added: seeded,
        gaps,
    }
}

/// Hash-cached synthesis of a single `NarrationSegment`.
/// Never chops overflow narration audio; instead reports `overflow_sec` for editorial review.
pub fn synth_narration_segment(
    project: &mut TimelineProject,
    seg_id: &str,
    cache_dir: &Path,
    allow_offline_tts: bool,
) -> Result<NarrationSynthReport, RenderError> {
    let Some(seg_idx) = project
        .narration_segments
        .iter()
        .position(|s| s.id == seg_id)
    else {
        return Err(RenderError::Timeline(format!(
            "narration segment not found: {seg_id}"
        )));
    };
    let seg_snap = project.narration_segments[seg_idx].clone();
    let hash = narration_cache_key(&seg_snap.text, &seg_snap.voice_name, &seg_snap.voice_rate);
    let hash12 = &hash[..12];
    let slot_dur = (seg_snap.end_sec - seg_snap.start_sec).max(0.05);

    let (audio_path, audio_dur, cache_hit, backend_used) = if seg_snap.text_hash.as_deref()
        == Some(hash.as_str())
        && let Some(existing) = seg_snap.audio_path.as_deref()
        && Path::new(existing).is_file()
    {
        let dur = seg_snap
            .audio_duration_sec
            .unwrap_or_else(|| {
                probe_media(Path::new(existing))
                    .map(|m| m.duration_sec)
                    .unwrap_or(slot_dur)
            })
            .max(0.05);
        (PathBuf::from(existing), dur, true, "cache".to_string())
    } else {
        fs::create_dir_all(cache_dir)?;
        let out_wav = cache_dir.join(format!("narr_{seg_id}_{hash12}.wav"));
        let res = synthesize_voiceover(&VoiceSynthOptions {
            text: seg_snap.text.clone(),
            voice: seg_snap.voice_name.clone(),
            rate: seg_snap.voice_rate.clone(),
            pitch: "+0Hz".to_string(),
            out_wav: out_wav.clone(),
            out_vtt: None,
            allow_offline_fallback: allow_offline_tts,
        })?;
        let dur = probe_media(&out_wav)
            .map(|m| m.duration_sec)
            .unwrap_or(res.duration_sec)
            .max(0.05);
        (out_wav, dur, false, res.backend)
    };

    let audio_path_str = audio_path.to_string_lossy().to_string();
    let old_audio_path = seg_snap.audio_path.clone();
    let old_text = seg_snap.text.clone();
    let seg_start = seg_snap.start_sec;
    let prefix_marker = format!("narr_{seg_id}_");

    {
        let seg = &mut project.narration_segments[seg_idx];
        seg.text_hash = Some(hash.clone());
        seg.audio_path = Some(audio_path_str.clone());
        seg.audio_duration_sec = Some(round3(audio_dur));
    }

    // Sync AudioBedClip without chopping overflow audio
    project.audio_beds.retain(|b| {
        let matches_old = old_audio_path.as_deref() == Some(b.source.as_str());
        let matches_prefix = b.source.contains(&prefix_marker);
        !(matches_old || matches_prefix)
    });
    let bed_id = project.alloc_id("bed");
    project.audio_beds.push(AudioBedClip {
        id: bed_id,
        source: audio_path_str.clone(),
        kind: AudioBedKind::Voiceover,
        source_in_sec: 0.0,
        start_sec: seg_start,
        end_sec: Some(round3(seg_start + audio_dur)),
        volume_db: 0.5,
        loop_audio: false,
        fade_in_sec: 0.04,
        fade_out_sec: 0.10,
        voice_polish: true,
        voice_preset: VoicePolishPreset::BroadcastWarm,
        keyframes: Vec::new(),
    });

    // Sync AiNarration subtitle cue
    project.subtitle_track.retain(|s| {
        if s.source != SubtitleSource::AiNarration {
            return true;
        }
        let near_start = (s.start_sec - seg_start).abs() <= 0.15;
        let same_text = s.text == old_text;
        !(near_start || same_text)
    });
    let sub_id = project.alloc_id("sub");
    project.subtitle_track.push(SubtitleItem {
        id: sub_id,
        start_sec: seg_start,
        end_sec: round3(seg_start + audio_dur.max(0.4)),
        text: seg_snap.text,
        style: SubtitleStyle::Cinema,
        position: SubtitlePosition::Bottom,
        animation: SubtitleAnimation::None,
        fade_in_ms: Some(140),
        fade_out_ms: Some(180),
        words: Vec::new(),
        source: SubtitleSource::AiNarration,
        secondary_text: None,
    });
    project
        .subtitle_track
        .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

    let overflow_sec = (audio_dur - slot_dur).max(0.0);
    Ok(NarrationSynthReport {
        seg_id: seg_id.to_string(),
        audio_path: audio_path_str,
        audio_duration_sec: round3(audio_dur),
        slot_duration_sec: round3(slot_dur),
        overflow_sec: round3(overflow_sec),
        cache_hit,
        text_hash: hash,
        backend_used,
    })
}

/// Audits documentary editorial invariants: protected-zone collisions, audio overflow,
/// excessive narration density (>72% violates >=28% breathing room), unverified facts, and subtitle bounds.
pub fn audit_documentary(project: &TimelineProject) -> DocuAuditReport {
    let total_dur = project.total_duration_sec().max(0.0);
    let mut issues = Vec::new();

    let protected_merged = merge_intervals(
        project
            .protected_zones
            .iter()
            .filter(|z| z.end_sec > z.start_sec)
            .map(|z| (z.start_sec, z.end_sec))
            .collect(),
    );
    let protected_dur: f64 = protected_merged.iter().map(|(s, e)| e - s).sum();

    let mut narration_spans: Vec<(f64, f64)> = Vec::new();
    for seg in &project.narration_segments {
        let slot_dur = (seg.end_sec - seg.start_sec).max(0.0);
        let eff_end = seg
            .audio_duration_sec
            .map(|ad| seg.start_sec + ad)
            .unwrap_or(seg.end_sec);
        narration_spans.push((seg.start_sec, eff_end));

        for pz in &project.protected_zones {
            let ov = eff_end.min(pz.end_sec) - seg.start_sec.max(pz.start_sec);
            if ov > 0.05 {
                issues.push(DocuAuditIssue {
                    severity: "error".to_string(),
                    code: "protected_zone_collision".to_string(),
                    item_id: Some(seg.id.clone()),
                    message: format!(
                        "narration '{}' overlaps protected zone '{}' ({:?}) by {:.2}s",
                        seg.id, pz.id, pz.kind, ov
                    ),
                });
            }
        }

        if let Some(ad) = seg.audio_duration_sec
            && ad > slot_dur + 0.15
        {
            issues.push(DocuAuditIssue {
                severity: "warning".to_string(),
                code: "narration_overflow".to_string(),
                item_id: Some(seg.id.clone()),
                message: format!(
                    "narration '{}' audio ({:.2}s) overflows slot ({:.2}s) by +{:.2}s",
                    seg.id,
                    ad,
                    slot_dur,
                    ad - slot_dur
                ),
            });
        }

        if !seg.fact_checked {
            issues.push(DocuAuditIssue {
                severity: "warning".to_string(),
                code: "unverified_fact".to_string(),
                item_id: Some(seg.id.clone()),
                message: format!("narration '{}' is not marked fact_checked", seg.id),
            });
        }
    }

    let narr_merged = merge_intervals(narration_spans);
    let narr_dur: f64 = narr_merged.iter().map(|(s, e)| e - s).sum();
    let coverage = if total_dur > 0.0 {
        (narr_dur / total_dur).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let breathing_room = (1.0 - coverage).clamp(0.0, 1.0);
    if total_dur > 0.0 && coverage > 0.72 {
        issues.push(DocuAuditIssue {
            severity: "warning".to_string(),
            code: "excessive_narration_density".to_string(),
            item_id: None,
            message: format!(
                "narration covers {:.1}% of timeline (>72% limit; only {:.1}% breathing room left)",
                coverage * 100.0,
                breathing_room * 100.0
            ),
        });
    }

    for sub in &project.subtitle_track {
        if sub.end_sec <= sub.start_sec {
            issues.push(DocuAuditIssue {
                severity: "error".to_string(),
                code: "invalid_subtitle_range".to_string(),
                item_id: Some(sub.id.clone()),
                message: format!(
                    "subtitle '{}' has invalid range [{:.2}, {:.2}]",
                    sub.id, sub.start_sec, sub.end_sec
                ),
            });
        } else if total_dur > 0.0 && sub.end_sec > total_dur + 0.5 {
            issues.push(DocuAuditIssue {
                severity: "warning".to_string(),
                code: "subtitle_out_of_bounds".to_string(),
                item_id: Some(sub.id.clone()),
                message: format!(
                    "subtitle '{}' ends at {:.2}s past timeline end {:.2}s",
                    sub.id, sub.end_sec, total_dur
                ),
            });
        }
    }

    let error_count = issues.iter().filter(|i| i.severity == "error").count();
    let warning_count = issues.iter().filter(|i| i.severity == "warning").count();

    DocuAuditReport {
        total_duration_sec: round3(total_dur),
        protected_duration_sec: round3(protected_dur),
        narration_duration_sec: round3(narr_dur),
        narration_coverage_ratio: round3(coverage),
        breathing_room_ratio: round3(breathing_room),
        warning_count,
        error_count,
        issues,
    }
}

fn format_srt_time(sec: f64) -> String {
    let total_ms = (sec.max(0.0) * 1000.0).round() as u64;
    let h = total_ms / 3_600_000;
    let m = (total_ms % 3_600_000) / 60_000;
    let s = (total_ms % 60_000) / 1000;
    let ms = total_ms % 1000;
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

fn format_srt(items: &[&SubtitleItem]) -> String {
    let mut out = String::new();
    for (idx, item) in items.iter().enumerate() {
        let _ = writeln!(out, "{}", idx + 1);
        let _ = writeln!(
            out,
            "{} --> {}",
            format_srt_time(item.start_sec),
            format_srt_time(item.end_sec)
        );
        let _ = writeln!(out, "{}", item.text.trim());
        let _ = writeln!(out);
    }
    out
}

fn format_docu_script(project: &TimelineProject) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# {}", project.name);
    let _ = writeln!(
        out,
        "Mode: {:?} | Style: {:?} | ReverseDuckDb: {:?}",
        project.docu_mode, project.docu_style, project.original_duck_db
    );
    let _ = writeln!(out, "Duration: {:.2}s", project.total_duration_sec());
    let _ = writeln!(out);

    let _ = writeln!(
        out,
        "## Protected Zones ({})",
        project.protected_zones.len()
    );
    for pz in &project.protected_zones {
        let _ = writeln!(
            out,
            "- [{}] {:.2}s - {:.2}s | {:?} | lock={} | {}",
            pz.id,
            pz.start_sec,
            pz.end_sec,
            pz.kind,
            pz.locked,
            pz.label.as_deref().unwrap_or("")
        );
    }
    let _ = writeln!(out);

    let _ = writeln!(
        out,
        "## Narration Segments ({})",
        project.narration_segments.len()
    );
    for ns in &project.narration_segments {
        let _ = writeln!(
            out,
            "- [{}] v{} {:.2}s - {:.2}s | audio={:?}s | lock={} | verified={} | {}",
            ns.id,
            ns.version,
            ns.start_sec,
            ns.end_sec,
            ns.audio_duration_sec,
            ns.locked,
            ns.fact_checked,
            ns.text
        );
        if let Some(ev) = &ns.evidence_note {
            let _ = writeln!(out, "  evidence: {ev}");
        }
    }
    out
}

fn export_narration_stem_wav(project: &TimelineProject, out_wav: &Path) -> Result<(), RenderError> {
    ensure_ffmpeg()?;
    let total_dur = project.total_duration_sec().max(0.5);
    let valid: Vec<&kumocut_timeline::NarrationSegment> = project
        .narration_segments
        .iter()
        .filter(|s| {
            s.audio_path
                .as_deref()
                .is_some_and(|p| Path::new(p).is_file())
        })
        .collect();

    if valid.is_empty() {
        let args = vec![
            "-y".to_string(),
            "-f".to_string(),
            "lavfi".to_string(),
            "-i".to_string(),
            format!("anullsrc=r=48000:cl=stereo:d={total_dur:.4}"),
            "-c:a".to_string(),
            "pcm_s16le".to_string(),
            out_wav.to_string_lossy().to_string(),
        ];
        run_command("ffmpeg", &args)?;
        return Ok(());
    }

    let mut args = vec!["-y".to_string()];
    let mut filter_parts = Vec::new();
    let mut mix_labels = Vec::new();

    for (i, seg) in valid.iter().enumerate() {
        let path = seg.audio_path.as_deref().unwrap();
        args.push("-i".to_string());
        args.push(path.to_string());
        let delay_ms = (seg.start_sec.max(0.0) * 1000.0).round() as u64;
        let lbl = format!("ns{i}");
        let chain = if delay_ms > 0 {
            format!(
                "[{i}:a]aformat=sample_rates=48000:channel_layouts=stereo,adelay={delay_ms}:all=1,aresample=async=1:first_pts=0,apad,atrim=0:{total_dur:.4},asetpts=PTS-STARTPTS[{lbl}]"
            )
        } else {
            format!(
                "[{i}:a]aformat=sample_rates=48000:channel_layouts=stereo,apad,atrim=0:{total_dur:.4},asetpts=PTS-STARTPTS[{lbl}]"
            )
        };
        filter_parts.push(chain);
        mix_labels.push(format!("[{lbl}]"));
    }

    if mix_labels.len() == 1 {
        filter_parts.push(format!("{}anull[astem]", mix_labels[0]));
    } else {
        filter_parts.push(format!(
            "{}amix=inputs={}:duration=first:dropout_transition=0:normalize=0,atrim=0:{total_dur:.4}[astem]",
            mix_labels.join(""),
            mix_labels.len()
        ));
    }

    args.extend([
        "-filter_complex".to_string(),
        filter_parts.join(";"),
        "-map".to_string(),
        "[astem]".to_string(),
        "-c:a".to_string(),
        "pcm_s16le".to_string(),
        "-ar".to_string(),
        "48000".to_string(),
        "-ac".to_string(),
        "2".to_string(),
        out_wav.to_string_lossy().to_string(),
    ]);
    run_command("ffmpeg", &args)?;
    Ok(())
}

/// Exports a full DocuStudio delivery bundle: `final.mp4`, `dialogue.srt`, `narration.srt`,
/// `combined.srt`, `script.txt`, and `narration_stem.wav`.
pub fn export_documentary_bundle(
    project: &TimelineProject,
    out_dir: &Path,
    mut render_opts: RenderOptions,
) -> Result<DocuBundleReport, RenderError> {
    fs::create_dir_all(out_dir)?;
    let video_path = out_dir.join("final.mp4");
    render_opts.output_path = video_path.clone();
    let render = render_project(project, &render_opts)?;

    let mut all_subs: Vec<&SubtitleItem> = project.subtitle_track.iter().collect();
    all_subs.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let dialogue_subs: Vec<&SubtitleItem> = all_subs
        .iter()
        .copied()
        .filter(|s| s.source != SubtitleSource::AiNarration)
        .collect();
    let narration_subs: Vec<&SubtitleItem> = all_subs
        .iter()
        .copied()
        .filter(|s| s.source == SubtitleSource::AiNarration)
        .collect();

    let dialogue_srt = out_dir.join("dialogue.srt");
    let narration_srt = out_dir.join("narration.srt");
    let combined_srt = out_dir.join("combined.srt");
    let script_txt = out_dir.join("script.txt");
    let stem_wav = out_dir.join("narration_stem.wav");

    fs::write(&dialogue_srt, format_srt(&dialogue_subs))?;
    fs::write(&narration_srt, format_srt(&narration_subs))?;
    fs::write(&combined_srt, format_srt(&all_subs))?;
    fs::write(&script_txt, format_docu_script(project))?;
    export_narration_stem_wav(project, &stem_wav)?;

    Ok(DocuBundleReport {
        out_dir: out_dir.to_string_lossy().to_string(),
        video_path: video_path.to_string_lossy().to_string(),
        dialogue_srt: dialogue_srt.to_string_lossy().to_string(),
        narration_srt: narration_srt.to_string_lossy().to_string(),
        combined_srt: combined_srt.to_string_lossy().to_string(),
        script_txt: script_txt.to_string_lossy().to_string(),
        narration_stem_wav: stem_wav.to_string_lossy().to_string(),
        render,
    })
}
