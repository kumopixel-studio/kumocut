use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use kumocut_timeline::{
    AudioBedKind, AudioBedParams, AudioVisualizerConfig, AudioVisualizerStyle, ClipMotion,
    DuckingParams, EffectKind, FitMode, ProjectPreset, SidechainSource, SubtitleAnimation,
    SubtitlePosition, SubtitleStyle, TimelineProject, VectorOverlayKind, WeChatTheme,
};

use crate::audit::{
    CutContinuityReport, audit_cut_continuity, probe_clip_color_stats, snap_timeline_to_beats,
};
use crate::ffmpeg::RenderError;
use crate::grade::auto_grade_project;
use crate::ingest::{IngestOptions, ingest_media};
use crate::probe::probe_media;
use crate::reframe::auto_reframe_project;
use crate::render::{RenderBackend, RenderOptions, render_project};
use crate::voice::{VoiceSegment, VoiceSynthOptions, synthesize_voiceover};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DirectorGenre {
    #[default]
    Explainer,
    Tvc,
    ShortDrama,
    Vlog,
    Compare,
    HypeMontage,
    PodcastClip,
    Documentary,
    KnowledgeTalk,
    ExploreVlog,
}

impl DirectorGenre {
    pub const ALL: [DirectorGenre; 10] = [
        Self::Explainer,
        Self::Tvc,
        Self::ShortDrama,
        Self::Vlog,
        Self::Compare,
        Self::HypeMontage,
        Self::PodcastClip,
        Self::Documentary,
        Self::KnowledgeTalk,
        Self::ExploreVlog,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Explainer => "explainer",
            Self::Tvc => "tvc",
            Self::ShortDrama => "short_drama",
            Self::Vlog => "vlog",
            Self::Compare => "compare",
            Self::HypeMontage => "hype_montage",
            Self::PodcastClip => "podcast_clip",
            Self::Documentary => "documentary",
            Self::KnowledgeTalk => "knowledge_talk",
            Self::ExploreVlog => "explore_vlog",
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Explainer => "深度解说",
            Self::Tvc => "品牌广告",
            Self::ShortDrama => "竖屏短剧",
            Self::Vlog => "治愈 Vlog",
            Self::Compare => "硬核对比",
            Self::HypeMontage => "高燃卡点",
            Self::PodcastClip => "播客切片",
            Self::Documentary => "人文纪录",
            Self::KnowledgeTalk => "知识口播",
            Self::ExploreVlog => "探索纪实",
        }
    }

    pub fn recommended_preset(self) -> ProjectPreset {
        match self {
            Self::ShortDrama | Self::PodcastClip => ProjectPreset::ShortDrama9x16,
            _ => ProjectPreset::Landscape16x9,
        }
    }

    pub fn default_target_lufs(self) -> f64 {
        match self {
            Self::Tvc | Self::HypeMontage => -14.0,
            _ => -16.0,
        }
    }

    pub fn is_beat_driven(self) -> bool {
        matches!(self, Self::Tvc | Self::HypeMontage)
    }
}

impl FromStr for DirectorGenre {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "explainer" | "explain" => Ok(Self::Explainer),
            "tvc" | "ad" | "commercial" => Ok(Self::Tvc),
            "short_drama" | "drama" | "shortdrama" => Ok(Self::ShortDrama),
            "vlog" | "travel" => Ok(Self::Vlog),
            "compare" | "vs" | "review" => Ok(Self::Compare),
            "hype_montage" | "hype" | "amv" | "montage" | "beat" => Ok(Self::HypeMontage),
            "podcast_clip" | "podcast" | "clip" => Ok(Self::PodcastClip),
            "documentary" | "doc" => Ok(Self::Documentary),
            "knowledge_talk" | "knowledge" | "talk" | "edu" => Ok(Self::KnowledgeTalk),
            "explore_vlog" | "explore" | "quest" => Ok(Self::ExploreVlog),
            other => Err(format!(
                "unknown director genre '{other}' (expected one of: explainer, tvc, short_drama, vlog, compare, hype_montage, podcast_clip, documentary, knowledge_talk, explore_vlog)"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaLibraryEntry {
    pub path: String,
    pub duration_sec: f64,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
    pub y_avg: Option<f64>,
    pub sat_avg: Option<f64>,
    pub suggested_role: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaLibraryReport {
    pub count: usize,
    pub total_duration_sec: f64,
    pub entries: Vec<MediaLibraryEntry>,
}

/// Inspects a batch of video clips, probes color/duration/audio, and assigns editing roles
/// (`hook`, `hero`, `broll`, `outro`) while flagging dark/bright/low-contrast outliers.
pub fn analyze_media_library(paths: &[PathBuf]) -> Result<MediaLibraryReport, RenderError> {
    let mut entries = Vec::with_capacity(paths.len());
    let mut total_dur = 0.0_f64;

    for (idx, p) in paths.iter().enumerate() {
        let info = probe_media(p)?;
        let sample_end = info.duration_sec.clamp(0.2, 4.0);
        let sample_start = if info.duration_sec > 2.5 { 0.5 } else { 0.0 };
        let color_opt = probe_clip_color_stats(p, sample_start, sample_end).ok();
        let (y_avg, sat_avg) = match &color_opt {
            Some(c) => (
                Some((c.y_avg * 100.0).round() / 100.0),
                Some((c.sat_avg * 100.0).round() / 100.0),
            ),
            None => (None, None),
        };

        let mut notes = Vec::new();
        if let Some(y) = y_avg {
            if y < 32.0 {
                notes.push("low-key / very dark frame — pair gently or boost contrast".to_string());
            } else if y > 185.0 {
                notes.push("very bright frame — keep caption stroke strong".to_string());
            }
        }
        let w = info.width.unwrap_or(0);
        let h = info.height.unwrap_or(0);
        if w > 0 && h > 0 && h > w {
            notes.push("native portrait 9:16".to_string());
        } else if w > h {
            notes.push("landscape 16:9 (auto-reframe safe for vertical)".to_string());
        }

        let role = if idx == 0 {
            "hook"
        } else if idx + 1 == paths.len() && paths.len() >= 3 {
            "outro"
        } else if y_avg.is_some_and(|y| (65.0..=145.0).contains(&y)) {
            "hero"
        } else {
            "broll"
        };

        total_dur += info.duration_sec;
        entries.push(MediaLibraryEntry {
            path: p.to_string_lossy().to_string(),
            duration_sec: (info.duration_sec * 100.0).round() / 100.0,
            width: w,
            height: h,
            has_audio: info.has_audio,
            y_avg,
            sat_avg,
            suggested_role: role.to_string(),
            notes,
        });
    }

    Ok(MediaLibraryReport {
        count: entries.len(),
        total_duration_sec: (total_dur * 100.0).round() / 100.0,
        entries,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectorAutoEditOptions {
    pub project_name: String,
    pub genre: DirectorGenre,
    pub media_paths: Vec<PathBuf>,
    #[serde(default)]
    pub media_descriptions: Vec<String>,
    #[serde(default)]
    pub voice_text: Option<String>,
    #[serde(default)]
    pub voice_name: Option<String>,
    #[serde(default)]
    pub voice_rate: Option<String>,
    #[serde(default)]
    pub bgm_path: Option<PathBuf>,
    #[serde(default)]
    pub bgm_source_in_sec: f64,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub subtitle_author: Option<String>,
    #[serde(default)]
    pub chapters: Vec<String>,
    #[serde(default)]
    pub quote_highlight: Option<String>,
    #[serde(default)]
    pub target_duration_sec: Option<f64>,
    pub work_dir: PathBuf,
    #[serde(default = "default_true")]
    pub allow_offline_tts: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectorAutoEditReport {
    pub project_name: String,
    pub genre: String,
    pub total_duration_sec: f64,
    pub clip_count: usize,
    pub subtitle_count: usize,
    pub vo_backend: Option<String>,
    pub vo_duration_sec: Option<f64>,
    pub snapped_beats: usize,
    pub reframed_clips: usize,
    pub graded_clips: usize,
    pub warnings_after_polish: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectorPolishReport {
    pub before_warnings: usize,
    pub after_warnings: usize,
    pub snapped_beats: usize,
    pub reframed_clips: usize,
    pub graded_clips: usize,
    pub seams_softened: usize,
    pub voice_polish_applied: usize,
    pub ducking_added: bool,
    pub audit_after: CutContinuityReport,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectorReviewPackReport {
    pub proxy_path: String,
    pub report_json_path: String,
    pub total_duration_sec: f64,
    pub clip_count: usize,
    pub subtitle_count: usize,
    pub vector_overlay_count: usize,
    pub warning_count: usize,
    pub audio_clipping: Option<bool>,
    pub audio_too_quiet: Option<bool>,
}

fn count_audit_warnings(rep: &CutContinuityReport) -> usize {
    rep.cut_jumps.iter().filter(|j| j.warning).count()
        + rep.pacing_warnings.len()
        + rep.subtitle_warnings.len()
        + rep.probe_warnings.len()
}

fn split_chinese_clauses(text: &str, max_chars: usize) -> Vec<String> {
    let mut clauses = Vec::new();
    let mut buf = String::new();
    for ch in text.chars() {
        buf.push(ch);
        let len = buf.chars().count();
        let hard_stop = matches!(
            ch,
            '。' | '！' | '？' | '；' | '!' | '?' | ';' | '：' | ':' | '\n'
        );
        let soft_stop = matches!(ch, '，' | ',' | '、') && len >= 4;
        if hard_stop || soft_stop {
            let trimmed = buf
                .trim()
                .trim_end_matches(['。', '，', ',', '；', ';', '：', ':', '、', '\n'])
                .trim();
            if !trimmed.is_empty() {
                clauses.push(trimmed.to_string());
            }
            buf.clear();
        }
    }
    let tail = buf
        .trim()
        .trim_end_matches(['。', '，', ',', '；', ';', '：', ':', '、', '\n'])
        .trim();
    if !tail.is_empty() {
        clauses.push(tail.to_string());
    }
    // Only keep clauses readable: let subtitle_ass balanced wrapper handle 13..22 chars;
    // split cleanly near midpoint only when a clause is genuinely very long.
    let mut out = Vec::new();
    let hard_cap = (max_chars + 6).max(18);
    for c in clauses {
        let chars: Vec<char> = c.chars().collect();
        if chars.len() <= hard_cap {
            out.push(c);
        } else {
            let mid = chars.len() / 2;
            out.push(chars[..mid].iter().collect());
            out.push(chars[mid..].iter().collect());
        }
    }
    if out.is_empty() && !text.trim().is_empty() {
        out.push(text.trim().to_string());
    }
    out
}

/// Splits a raw chapter string on ASCII/CJK commas, newlines, semicolons, or pipes.
pub fn parse_chapter_list(raw: &str) -> Vec<String> {
    raw.split([',', '，', '\n', '\r', ';', '；', '|'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// Automatically plans, voices, sequences, packages, reframes, grades, and audits a complete
/// multi-track `TimelineProject` tailored to `opts.genre`.
pub fn director_auto_edit(
    opts: &DirectorAutoEditOptions,
) -> Result<(TimelineProject, DirectorAutoEditReport), RenderError> {
    if opts.media_paths.is_empty() {
        return Err(RenderError::Timeline(
            "director_auto_edit requires at least one media path".to_string(),
        ));
    }
    fs::create_dir_all(&opts.work_dir)?;
    let resolved_chapters: Vec<String> = opts
        .chapters
        .iter()
        .flat_map(|s| parse_chapter_list(s))
        .collect();

    let preset = opts.genre.recommended_preset();
    let mut project = TimelineProject::new_with_preset(&opts.project_name, preset);
    project.target_lufs = Some(opts.genre.default_target_lufs());

    // 1. Optional neural voiceover synthesis with VTT segment cues
    let mut vo_backend = None;
    let mut vo_dur_opt = None;
    let mut vo_segments: Vec<VoiceSegment> = Vec::new();
    let vo_start = match opts.genre {
        DirectorGenre::Documentary | DirectorGenre::Vlog => 1.20,
        _ => 0.35,
    };

    if let Some(raw_text) = opts
        .voice_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let wav_path = opts.work_dir.join("director_vo.wav");
        let vtt_path = opts.work_dir.join("director_vo.vtt");
        let default_voice = match opts.genre {
            DirectorGenre::PodcastClip | DirectorGenre::Vlog | DirectorGenre::Documentary => {
                "zh-CN-XiaoxiaoNeural"
            }
            DirectorGenre::Compare | DirectorGenre::KnowledgeTalk => "zh-CN-YunxiNeural",
            _ => "zh-CN-YunjianNeural",
        };
        let mut synth_opts = VoiceSynthOptions::new(raw_text, &wav_path);
        synth_opts.voice = opts
            .voice_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| default_voice.to_string());
        synth_opts.rate = opts
            .voice_rate
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if opts.genre == DirectorGenre::PodcastClip {
                    "+4%".to_string()
                } else {
                    "+0%".to_string()
                }
            });
        synth_opts.out_vtt = Some(vtt_path);
        synth_opts.allow_offline_fallback = opts.allow_offline_tts;
        let vres = synthesize_voiceover(&synth_opts)?;
        vo_backend = Some(vres.backend.clone());
        vo_dur_opt = Some(vres.duration_sec);
        vo_segments = vres.segments.clone();

        project
            .add_audio_bed(AudioBedParams {
                source: vres.wav_path,
                kind: AudioBedKind::Voiceover,
                source_in_sec: 0.0,
                start_sec: vo_start,
                end_sec: None,
                volume_db: 0.0,
                loop_audio: false,
                fade_in_sec: 0.05,
                fade_out_sec: 0.14,
                voice_polish: true,
                voice_preset: match opts.genre {
                    DirectorGenre::PodcastClip => {
                        kumocut_timeline::VoicePolishPreset::PodcastStudio
                    }
                    DirectorGenre::Documentary | DirectorGenre::Vlog => {
                        kumocut_timeline::VoicePolishPreset::BroadcastWarm
                    }
                    _ => kumocut_timeline::VoicePolishPreset::BroadcastWarm,
                },
            })
            .map_err(|e| RenderError::Timeline(e.to_string()))?;
    }

    // 2. Determine target timeline duration (clamp extreme VO-free dead tails)
    let target_dur = if let Some(vd) = vo_dur_opt {
        let max_outro = match opts.genre {
            DirectorGenre::Documentary | DirectorGenre::Vlog | DirectorGenre::ExploreVlog => 4.2,
            DirectorGenre::PodcastClip => 1.8,
            _ => 2.8,
        };
        if let Some(td) = opts.target_duration_sec.filter(|&d| d > 1.0) {
            let hard_cap = vo_start + vd + max_outro;
            if td > hard_cap + 1.5 { hard_cap } else { td }
        } else {
            vo_start + vd + 1.5
        }
    } else if let Some(td) = opts.target_duration_sec.filter(|&d| d > 1.0) {
        td
    } else {
        match opts.genre {
            DirectorGenre::HypeMontage | DirectorGenre::Tvc => 28.0,
            _ => 34.0,
        }
    };

    // 3. Probe media files and assemble genre-paced video track
    let mut probed = Vec::with_capacity(opts.media_paths.len());
    for p in &opts.media_paths {
        probed.push((p.clone(), probe_media(p)?));
    }

    let base_shot_len: f64 = match opts.genre {
        DirectorGenre::HypeMontage => 2.1,
        DirectorGenre::Tvc => 2.4,
        DirectorGenre::ShortDrama => 3.5,
        DirectorGenre::PodcastClip => 4.0,
        DirectorGenre::Documentary | DirectorGenre::Vlog | DirectorGenre::ExploreVlog => 4.6,
        _ => 3.9,
    };

    const PACE_WAVE: [f64; 5] = [1.18, 0.78, 1.06, 0.84, 1.14];
    // Precompute spoken sentence-final boundaries & full sentence spans (terminal punctuation or >=0.42s breath pause).
    let mut sentence_ends: Vec<f64> = Vec::new();
    let mut sentence_spans: Vec<(f64, f64, String)> = Vec::new();
    let mut sent_start: Option<f64> = None;
    let mut sent_parts: Vec<&str> = Vec::new();
    for (i, seg) in vo_segments.iter().enumerate() {
        if sent_start.is_none() {
            sent_start = Some(vo_start + seg.start_sec);
        }
        sent_parts.push(seg.text.as_str());
        let is_last = i + 1 == vo_segments.len();
        let has_pause = vo_segments
            .get(i + 1)
            .is_some_and(|next| next.start_sec - seg.end_sec >= 0.42);
        let has_punct = seg
            .text
            .trim_end()
            .ends_with(['。', '！', '？', '!', '?', '.']);
        if is_last || has_pause || has_punct {
            let end_t = vo_start + seg.end_sec + 0.08;
            sentence_ends.push(end_t);
            let start_t = sent_start.take().unwrap_or(vo_start + seg.start_sec);
            sentence_spans.push((start_t, end_t.max(start_t + 0.2), sent_parts.join(" ")));
            sent_parts.clear();
        }
    }

    // Optional bilingual semantic B-roll plan indexed by timeline timestamps.
    let semantic_spans: Vec<(f64, f64, usize)> = if !vo_segments.is_empty() && probed.len() > 1 {
        let candidates: Vec<crate::broll::BrollCandidate> = probed
            .iter()
            .enumerate()
            .map(|(i, (p, info))| crate::broll::BrollCandidate {
                id: i.to_string(),
                path: p.to_string_lossy().to_string(),
                description: opts.media_descriptions.get(i).cloned().unwrap_or_default(),
                tags: Vec::new(),
                duration_sec: info.duration_sec,
            })
            .collect();
        let mut beats = Vec::new();
        if vo_segments.len() >= 2 {
            // Use exact acoustic segment timestamps from VTT/WordBoundary (edge-tts strips
            // punctuation and uses 0.2-0.35s breath pauses shorter than sentence_spans' 0.42s).
            for (si, seg) in vo_segments.iter().enumerate() {
                let ss = if si == 0 {
                    0.0
                } else {
                    vo_start + seg.start_sec
                };
                let se = vo_segments
                    .get(si + 1)
                    .map(|n| vo_start + n.start_sec)
                    .unwrap_or(vo_start + seg.end_sec + 0.08)
                    .max(ss + 0.25);
                let clauses = crate::broll::split_text_into_semantic_clauses(&seg.text, ss, se);
                if clauses.len() >= 2 {
                    for (ci, (cs, ce, ctxt)) in clauses.into_iter().enumerate() {
                        beats.push(crate::broll::BrollBeatQuery {
                            beat_id: format!("s{si}_c{ci}"),
                            text: ctxt,
                            start_sec: cs,
                            end_sec: ce,
                        });
                    }
                } else {
                    beats.push(crate::broll::BrollBeatQuery {
                        beat_id: format!("s{si}"),
                        text: seg.text.clone(),
                        start_sec: ss,
                        end_sec: se,
                    });
                }
            }
        } else if !sentence_spans.is_empty() {
            let split_thresh = (base_shot_len * 2.2).max(5.0);
            for (si, (ss, se, txt)) in sentence_spans.iter().enumerate() {
                let clauses = crate::broll::split_text_into_semantic_clauses(txt, *ss, *se);
                if clauses.len() >= 2 {
                    for (ci, (cs, ce, ctxt)) in clauses.into_iter().enumerate() {
                        beats.push(crate::broll::BrollBeatQuery {
                            beat_id: format!("s{si}_c{ci}"),
                            text: ctxt,
                            start_sec: cs,
                            end_sec: ce,
                        });
                    }
                } else if se - ss > split_thresh {
                    let mid = (ss + se) * 0.5;
                    beats.push(crate::broll::BrollBeatQuery {
                        beat_id: format!("s{si}_a"),
                        text: txt.clone(),
                        start_sec: *ss,
                        end_sec: mid,
                    });
                    beats.push(crate::broll::BrollBeatQuery {
                        beat_id: format!("s{si}_b"),
                        text: txt.clone(),
                        start_sec: mid,
                        end_sec: *se,
                    });
                } else {
                    beats.push(crate::broll::BrollBeatQuery {
                        beat_id: format!("s{si}"),
                        text: txt.clone(),
                        start_sec: *ss,
                        end_sec: *se,
                    });
                }
            }
        } else {
            let mut bt = 0.0_f64;
            let mut bi = 0_usize;
            while bt < target_dur - 0.15 && bi < 40 {
                let slot_dur = (base_shot_len * PACE_WAVE[bi % PACE_WAVE.len()])
                    .max(1.2)
                    .min((target_dur - bt).max(0.5));
                let b_end = bt + slot_dur;
                let mut text_joined: String = vo_segments
                    .iter()
                    .filter(|seg| {
                        let mid = vo_start + (seg.start_sec + seg.end_sec) * 0.5;
                        mid >= bt && mid < b_end
                    })
                    .map(|seg| seg.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                if text_joined.is_empty()
                    && let Some(nearest) = vo_segments.iter().min_by(|a, b| {
                        let slot_mid = (bt + b_end) * 0.5;
                        let da = (vo_start + (a.start_sec + a.end_sec) * 0.5 - slot_mid).abs();
                        let db = (vo_start + (b.start_sec + b.end_sec) * 0.5 - slot_mid).abs();
                        da.total_cmp(&db)
                    })
                {
                    text_joined = nearest.text.clone();
                }
                beats.push(crate::broll::BrollBeatQuery {
                    beat_id: format!("b{bi}"),
                    text: text_joined,
                    start_sec: bt,
                    end_sec: b_end,
                });
                bt = b_end;
                bi += 1;
            }
        }
        let matched = crate::broll::match_broll_to_script(&beats, &candidates);
        if matched.iter().any(|a| a.score > 0.0) {
            beats
                .iter()
                .zip(matched)
                .filter_map(|(b, a)| {
                    a.candidate_id
                        .parse::<usize>()
                        .ok()
                        .map(|ci| (b.start_sec, b.end_sec, ci))
                })
                .collect()
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let mut semantic_switch_times: Vec<f64> = Vec::new();
    for pair in semantic_spans.windows(2) {
        if pair[0].2 != pair[1].2 {
            semantic_switch_times.push(pair[1].0);
        }
    }

    let mut cur_t = 0.0_f64;
    let mut idx = 0_usize;
    let mut used_windows: Vec<Vec<(f64, f64)>> = vec![Vec::new(); probed.len()];
    let mut used_sigs: Vec<Vec<Vec<u8>>> = vec![Vec::new(); probed.len()];
    let mut hl_cache: Vec<Option<crate::highlight::HighlightSelectionReport>> =
        vec![None; probed.len()];
    let active_spans: Vec<(f64, f64)> = probed
        .iter()
        .map(|(p, info)| {
            if info.duration_sec <= 0.25 {
                (0.0, info.duration_sec)
            } else {
                crate::highlight::detect_active_non_blank_span(p)
                    .ok()
                    .flatten()
                    .unwrap_or((0.0, info.duration_sec))
            }
        })
        .collect();
    let wordless_montage = vo_segments.is_empty()
        && matches!(opts.genre, DirectorGenre::HypeMontage | DirectorGenre::Tvc);
    let chronological_montage = wordless_montage && semantic_spans.is_empty() && probed.len() >= 3;
    let base_shot_len = if chronological_montage
        && probed
            .last()
            .map(|(_, info)| info.duration_sec)
            .unwrap_or(99.0)
            < 9.0
    {
        base_shot_len * 1.08
    } else {
        base_shot_len
    };
    let est_slots = (target_dur / base_shot_len)
        .round()
        .max(probed.len() as f64) as usize;
    while cur_t < target_dur - 0.15 {
        let slot_rem = target_dur - cur_t;
        if (slot_rem < 0.90 || (slot_rem <= 4.80 && idx >= probed.len()))
            && let Some(prev) = project.video_track.last_mut()
        {
            let max_d = probed
                .iter()
                .find(|(pp, _)| pp.to_string_lossy() == prev.source)
                .map(|(_, info)| info.duration_sec)
                .unwrap_or(prev.out_sec);
            let prev_len = (prev.out_sec - prev.in_sec).max(0.0);
            let ext_rem = match opts.genre {
                DirectorGenre::HypeMontage => slot_rem.min((5.0 - prev_len).max(0.0)),
                DirectorGenre::Documentary
                | DirectorGenre::ExploreVlog
                | DirectorGenre::Explainer
                | DirectorGenre::PodcastClip => slot_rem.min((6.2 - prev_len).max(0.0)),
                _ => slot_rem,
            };
            if max_d <= 0.25 {
                prev.out_sec = ((prev.out_sec + ext_rem) * 100.0).round() / 100.0;
                if opts.genre == DirectorGenre::HypeMontage && prev.out_sec - prev.in_sec > 3.5 {
                    prev.motion = ClipMotion::SlowZoomIn;
                }
                if ext_rem >= slot_rem - 0.15 || (ext_rem <= 0.01 && slot_rem < 0.90) {
                    break;
                }
                cur_t += ext_rem;
            } else {
                let src_idx_opt = probed
                    .iter()
                    .position(|(pp, _)| pp.to_string_lossy() == prev.source);
                let (mut safe_min_in, mut safe_max_out) = src_idx_opt
                    .map(|si| active_spans[si])
                    .unwrap_or((0.0_f64, max_d));
                if let Some(si) = src_idx_opt
                    && used_windows[si].len() > 1
                {
                    let prev_count = used_windows[si].len() - 1;
                    for &(us, ue) in &used_windows[si][..prev_count] {
                        if ue <= prev.in_sec + 0.01 {
                            safe_min_in = safe_min_in.max((ue + 0.25).min(prev.in_sec));
                        }
                        if us >= prev.out_sec - 0.01 {
                            safe_max_out = safe_max_out.min((us - 0.25).max(prev.out_sec));
                        }
                    }
                }
                let headroom = (safe_max_out - prev.out_sec).max(0.0);
                let add_out = headroom.min(ext_rem);
                let pull = (ext_rem - add_out)
                    .max(0.0)
                    .min((prev.in_sec - safe_min_in).max(0.0));
                let added = add_out + pull;
                if added > 0.01 {
                    prev.in_sec = ((prev.in_sec - pull).max(safe_min_in) * 100.0).round() / 100.0;
                    prev.out_sec =
                        ((prev.out_sec + add_out).min(safe_max_out) * 100.0).round() / 100.0;
                    if let Some(si) = src_idx_opt
                        && let Some(last_w) = used_windows[si].last_mut()
                    {
                        *last_w = (prev.in_sec, prev.out_sec);
                    }
                    if opts.genre == DirectorGenre::HypeMontage && prev.out_sec - prev.in_sec > 3.5
                    {
                        prev.motion = ClipMotion::SlowZoomIn;
                    }
                    if added >= slot_rem - 0.15 {
                        break;
                    }
                    cur_t += added;
                    continue;
                }
                if slot_rem < 0.90 {
                    break;
                }
            }
        }
        let mut tentative_len = (base_shot_len * PACE_WAVE[idx % PACE_WAVE.len()])
            .max(1.2)
            .min(slot_rem);
        if opts.genre == DirectorGenre::ShortDrama && vo_dur_opt.is_none() && idx == 0 {
            tentative_len = tentative_len.min(2.60);
        }
        let next_sem_switch = if !semantic_switch_times.is_empty() {
            semantic_switch_times.iter().copied().find(|&sw| {
                sw >= cur_t + 1.25 && sw <= cur_t + tentative_len + 1.20 && sw <= target_dur - 1.20
            })
        } else {
            None
        };
        if let Some(sw) = next_sem_switch {
            tentative_len = (sw - cur_t).max(1.25).min(slot_rem);
        }
        let semantic_hit = if !semantic_spans.is_empty() {
            let probe_t = (cur_t + 0.65).min((target_dur - 0.1).max(0.0));
            semantic_spans
                .iter()
                .find(|&&(s, e, _)| probe_t >= s && probe_t < e)
                .or_else(|| {
                    semantic_spans.iter().min_by(|a, b| {
                        let da = ((a.0 + a.1) * 0.5 - probe_t).abs();
                        let db = ((b.0 + b.1) * 0.5 - probe_t).abs();
                        da.total_cmp(&db)
                    })
                })
                .map(|&(_, _, ci)| ci % probed.len())
        } else {
            None
        };
        let max_act_idx = project
            .video_track
            .iter()
            .filter_map(|c| {
                probed
                    .iter()
                    .position(|(pp, _)| pp.to_string_lossy() == c.source)
            })
            .max()
            .unwrap_or(0);
        let mut chosen_idx = if let Some(s_idx) = semantic_hit {
            s_idx
        } else if chronological_montage {
            (((idx * probed.len()) / est_slots.max(probed.len())).min(probed.len() - 1))
                .max(max_act_idx)
        } else {
            idx % probed.len()
        };
        // Skip stationary/tripod sources that have no remaining perceptually distinct shots.
        let mut held_final: Option<(usize, f64, f64, f64)> = None;
        let mut end_final_act = false;
        if !used_windows[chosen_idx].is_empty() && probed.len() >= 2 {
            let has_vis_cand = |si: usize,
                                hl_c: &mut [Option<
                crate::highlight::HighlightSelectionReport,
            >]|
             -> bool {
                let (sp, sinfo) = &probed[si];
                if sinfo.duration_sec <= 0.25 {
                    return false;
                }
                if used_windows[si].is_empty() {
                    return true;
                }
                let s_len = tentative_len.min(sinfo.duration_sec.max(0.5));
                if hl_c[si].is_none() && sinfo.duration_sec > s_len * 2.0 {
                    hl_c[si] = if wordless_montage {
                        crate::highlight::select_best_clip_segment_with_face_weight(
                            sp, s_len, 8, -0.35,
                        )
                        .ok()
                    } else {
                        crate::highlight::select_best_clip_segment(sp, s_len, 8, false).ok()
                    };
                }
                let Some(hl) = hl_c[si].as_ref() else {
                    return false;
                };
                let max_d = sinfo.duration_sec.max(0.5);
                hl.windows.iter().any(|w| {
                    let cs = w.start_sec.min((max_d - s_len).max(0.0));
                    let ce = (cs + s_len).min(max_d);
                    let time_ok = used_windows[si]
                        .iter()
                        .all(|&(us, ue)| ce + 0.25 <= us || cs >= ue + 0.25);
                    let vis_ok = w.frame_sig.is_empty()
                        || used_sigs[si].iter().all(|prev| {
                            crate::highlight::shot_signature_distance(&w.frame_sig, prev) >= 16.0
                        });
                    time_ok && vis_ok
                })
            };
            if !has_vis_cand(chosen_idx, &mut hl_cache) {
                let mut picked = None;
                if chronological_montage {
                    for alt in (chosen_idx + 1)..probed.len() {
                        if has_vis_cand(alt, &mut hl_cache) {
                            picked = Some(alt);
                            break;
                        }
                    }
                    if picked.is_none() && chosen_idx + 1 == probed.len() {
                        if slot_rem <= 6.5 && cur_t >= target_dur * 0.65 {
                            end_final_act = true;
                        } else {
                            for alt in 0..chosen_idx {
                                if has_vis_cand(alt, &mut hl_cache) {
                                    picked = Some(alt);
                                    break;
                                }
                            }
                        }
                    }
                } else {
                    for alt in (chosen_idx + 1..probed.len()).chain(0..chosen_idx) {
                        if has_vis_cand(alt, &mut hl_cache) {
                            picked = Some(alt);
                            break;
                        }
                    }
                }
                if end_final_act {
                    break;
                }
                if let Some(alt) = picked {
                    chosen_idx = alt;
                }
            }
            // Stricter source-diversity balancing: never stack >=2 consecutive shots or let one
            // long clip dominate shorter clips that still have unused distinct footage.
            let max_unused_gap = |si: usize, req_len: f64| -> Option<f64> {
                let dur = probed[si].1.duration_sec;
                if dur <= 0.25 {
                    return None;
                }
                let (act_s, act_e) = active_spans[si];
                let mut used_s = used_windows[si].clone();
                used_s.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut best = 0.0_f64;
                let mut cur = act_s;
                for &(us, ue) in &used_s {
                    let g = (us - 0.25 - cur).max(0.0);
                    if g > best {
                        best = g;
                    }
                    cur = cur.max(ue + 0.25);
                }
                let tail = (act_e - cur).max(0.0);
                if tail > best {
                    best = tail;
                }
                (best >= req_len).then_some(best)
            };
            let prev_src_idx = project.video_track.last().and_then(|last| {
                probed
                    .iter()
                    .position(|(pp, _)| pp.to_string_lossy() == last.source)
            });
            let target_src = probed[chosen_idx].0.to_string_lossy();
            let consec = project
                .video_track
                .iter()
                .rev()
                .take_while(|c| c.source == target_src.as_ref())
                .count();
            let keep_semantic =
                semantic_hit == Some(chosen_idx) && used_windows[chosen_idx].is_empty();
            let pick_least_used_alt =
                |req_len: f64,
                 exclude: usize,
                 avoid_prev: bool,
                 used_w: &[Vec<(f64, f64)>],
                 hl_c: &mut [Option<crate::highlight::HighlightSelectionReport>]|
                 -> Option<usize> {
                    let mut cands: Vec<(bool, usize, f64, usize)> = Vec::new();
                    for (alt, alt_used) in used_w.iter().enumerate().take(probed.len()) {
                        if alt == exclude || (avoid_prev && Some(alt) == prev_src_idx) {
                            continue;
                        }
                        if let Some(gap) = max_unused_gap(alt, req_len) {
                            let vis_ok = has_vis_cand(alt, hl_c);
                            cands.push((vis_ok, alt_used.len(), gap, alt));
                        }
                    }
                    cands.sort_by(|a, b| {
                        b.0.cmp(&a.0)
                            .then_with(|| a.1.cmp(&b.1))
                            .then_with(|| b.2.total_cmp(&a.2))
                    });
                    cands.first().map(|x| x.3)
                };
            let req_div = tentative_len.min(2.2);
            let chosen_overused = !chronological_montage
                && used_windows[chosen_idx].len() >= 2
                && (0..probed.len()).any(|alt| {
                    alt != chosen_idx
                        && Some(alt) != prev_src_idx
                        && used_windows[alt].len() < used_windows[chosen_idx].len()
                        && max_unused_gap(alt, req_div).is_some()
                });
            let cur_src_s = probed[chosen_idx].0.to_string_lossy();
            let rem_fwd_cap: f64 = ((chosen_idx + 1)..probed.len())
                .map(|j| (probed[j].1.duration_sec * 0.72).min(6.0))
                .sum();
            let consec_dur: f64 = project
                .video_track
                .iter()
                .rev()
                .take_while(|c| c.source == cur_src_s.as_ref())
                .map(|c| (c.out_sec - c.in_sec).max(0.0))
                .sum();
            let hold_before_short_tail = chosen_idx + 1 < probed.len()
                && slot_rem > rem_fwd_cap + 1.2
                && consec < 3
                && consec_dur + tentative_len < 8.2
                && max_unused_gap(chosen_idx, req_div).is_some()
                && has_vis_cand(chosen_idx, &mut hl_cache);
            if !keep_semantic && chronological_montage && consec >= 2 && !hold_before_short_tail {
                let mut fwd_cands: Vec<(bool, f64, usize)> = Vec::new();
                for alt in (chosen_idx + 1)..probed.len() {
                    if let Some(gap) = max_unused_gap(alt, req_div) {
                        fwd_cands.push((has_vis_cand(alt, &mut hl_cache), gap, alt));
                    }
                }
                fwd_cands.sort_by(|a, b| {
                    b.0.cmp(&a.0)
                        .then_with(|| a.2.cmp(&b.2))
                        .then_with(|| b.1.total_cmp(&a.1))
                });
                if let Some(alt) = fwd_cands.first().map(|x| x.2) {
                    chosen_idx = alt;
                } else {
                    let mut held = false;
                    if chosen_idx + 1 == probed.len() {
                        let max_d = probed[chosen_idx].1.duration_sec;
                        let last_src = probed[chosen_idx].0.to_string_lossy();
                        if max_d > 0.25
                            && let Some(prev) = project.video_track.last_mut()
                            && prev.source == last_src.as_ref()
                        {
                            let prev_dur = (prev.out_sec - prev.in_sec).max(0.0);
                            let (mut safe_min_in, mut safe_max_out) = active_spans[chosen_idx];
                            if used_windows[chosen_idx].len() > 1 {
                                let prev_count = used_windows[chosen_idx].len() - 1;
                                for &(us, ue) in &used_windows[chosen_idx][..prev_count] {
                                    if ue <= prev.in_sec + 0.01 {
                                        safe_min_in = safe_min_in.max((ue + 0.25).min(prev.in_sec));
                                    }
                                    if us >= prev.out_sec - 0.01 {
                                        safe_max_out =
                                            safe_max_out.min((us - 0.25).max(prev.out_sec));
                                    }
                                }
                            }
                            let ext_target = slot_rem.min((5.0 - prev_dur).max(0.0));
                            let add_out = (safe_max_out - prev.out_sec).max(0.0).min(ext_target);
                            let pull = (ext_target - add_out)
                                .max(0.0)
                                .min((prev.in_sec - safe_min_in).max(0.0));
                            let added = add_out + pull;
                            if added >= 0.25 {
                                prev.in_sec =
                                    ((prev.in_sec - pull).max(safe_min_in) * 100.0).round() / 100.0;
                                prev.out_sec = ((prev.out_sec + add_out).min(safe_max_out) * 100.0)
                                    .round()
                                    / 100.0;
                                if prev.out_sec - prev.in_sec > 3.0
                                    && prev.motion == ClipMotion::None
                                {
                                    prev.motion = ClipMotion::SlowZoomIn;
                                }
                                held_final = Some((chosen_idx, prev.in_sec, prev.out_sec, added));
                                held = true;
                            }
                        }
                    }
                    if !held {
                        if chosen_idx + 1 == probed.len()
                            && max_unused_gap(chosen_idx, req_div).is_none()
                            && slot_rem <= 6.5
                            && cur_t >= target_dur * 0.65
                        {
                            end_final_act = true;
                        } else if let Some(alt) = pick_least_used_alt(
                            req_div,
                            chosen_idx,
                            true,
                            &used_windows,
                            &mut hl_cache,
                        )
                        .or_else(|| {
                            pick_least_used_alt(
                                req_div,
                                chosen_idx,
                                false,
                                &used_windows,
                                &mut hl_cache,
                            )
                        }) {
                            chosen_idx = alt;
                        }
                    }
                }
            } else if !keep_semantic
                && !hold_before_short_tail
                && (consec >= 2
                    || (!chronological_montage && prev_src_idx == Some(chosen_idx))
                    || chosen_overused)
                && let Some(alt) =
                    pick_least_used_alt(req_div, chosen_idx, true, &used_windows, &mut hl_cache)
                        .or_else(|| {
                            pick_least_used_alt(
                                req_div,
                                chosen_idx,
                                false,
                                &used_windows,
                                &mut hl_cache,
                            )
                        })
            {
                chosen_idx = alt;
            }
            // Tier 2: if chosen source has no unused temporal gap >= tentative_len,
            // switch to whichever other source has the largest remaining temporal headroom.
            let chosen_exhausted = !end_final_act
                && held_final.is_none()
                && max_unused_gap(chosen_idx, tentative_len).is_none();
            let chosen_vis_ok = has_vis_cand(chosen_idx, &mut hl_cache);
            if chosen_exhausted {
                if chronological_montage
                    && chosen_idx + 1 == probed.len()
                    && slot_rem <= 6.5
                    && cur_t >= target_dur * 0.65
                {
                    end_final_act = true;
                } else {
                    let fwd_best = if chronological_montage {
                        let fwd_vis = ((chosen_idx + 1)..probed.len())
                            .filter(|&alt| has_vis_cand(alt, &mut hl_cache))
                            .filter_map(|alt| max_unused_gap(alt, tentative_len).map(|g| (alt, g)))
                            .min_by_key(|&(alt, _)| alt);
                        fwd_vis.or_else(|| {
                            ((chosen_idx + 1)..probed.len())
                                .filter_map(|alt| {
                                    max_unused_gap(alt, tentative_len).map(|g| (alt, g))
                                })
                                .min_by_key(|&(alt, _)| alt)
                        })
                    } else {
                        None
                    };
                    let best_vis_diff = fwd_best.or_else(|| {
                        (0..probed.len())
                            .filter(|&alt| {
                                alt != chosen_idx
                                    && Some(alt) != prev_src_idx
                                    && has_vis_cand(alt, &mut hl_cache)
                            })
                            .filter_map(|alt| max_unused_gap(alt, tentative_len).map(|g| (alt, g)))
                            .max_by(|a, b| a.1.total_cmp(&b.1))
                    });
                    let best_diff = best_vis_diff.or_else(|| {
                        (0..probed.len())
                            .filter(|&alt| alt != chosen_idx && Some(alt) != prev_src_idx)
                            .filter_map(|alt| max_unused_gap(alt, tentative_len).map(|g| (alt, g)))
                            .max_by(|a, b| a.1.total_cmp(&b.1))
                    });
                    let best_alt = best_diff.or_else(|| {
                        (0..probed.len())
                            .filter(|&alt| alt != chosen_idx)
                            .filter_map(|alt| max_unused_gap(alt, tentative_len).map(|g| (alt, g)))
                            .max_by(|a, b| a.1.total_cmp(&b.1))
                    });
                    if let Some((alt, _)) = best_alt {
                        chosen_idx = alt;
                    }
                }
            } else if !chronological_montage
                && prev_src_idx == Some(chosen_idx)
                && !chosen_vis_ok
                && probed.len() >= 2
            {
                let req_alt = tentative_len.min(2.2);
                let best_vis_alt = (0..probed.len())
                    .filter(|&alt| alt != chosen_idx && has_vis_cand(alt, &mut hl_cache))
                    .filter_map(|alt| max_unused_gap(alt, req_alt).map(|g| (alt, g)))
                    .max_by(|a, b| a.1.total_cmp(&b.1));
                let best_alt = best_vis_alt.or_else(|| {
                    (0..probed.len())
                        .filter(|&alt| alt != chosen_idx)
                        .filter_map(|alt| max_unused_gap(alt, req_alt).map(|g| (alt, g)))
                        .max_by(|a, b| a.1.total_cmp(&b.1))
                });
                if let Some((alt, _)) = best_alt {
                    chosen_idx = alt;
                }
            }
            if prev_src_idx == Some(chosen_idx) && !has_vis_cand(chosen_idx, &mut hl_cache) {
                let target_src = probed[chosen_idx].0.to_string_lossy();
                let consec = project
                    .video_track
                    .iter()
                    .rev()
                    .take_while(|c| c.source == target_src.as_ref())
                    .count();
                let max_d = probed[chosen_idx].1.duration_sec;
                if consec >= 2
                    && max_d > 0.25
                    && let Some(prev) = project.video_track.last_mut()
                {
                    let prev_dur = (prev.out_sec - prev.in_sec).max(0.0);
                    if prev_dur < 8.5 {
                        let (mut safe_min_in, mut safe_max_out) = active_spans[chosen_idx];
                        if used_windows[chosen_idx].len() > 1 {
                            let prev_count = used_windows[chosen_idx].len() - 1;
                            for &(us, ue) in &used_windows[chosen_idx][..prev_count] {
                                if ue <= prev.in_sec + 0.01 {
                                    safe_min_in = safe_min_in.max((ue + 0.25).min(prev.in_sec));
                                }
                                if us >= prev.out_sec - 0.01 {
                                    safe_max_out = safe_max_out.min((us - 0.25).max(prev.out_sec));
                                }
                            }
                        }
                        let ext_target = tentative_len.min((8.5 - prev_dur).max(0.0));
                        let add_out = (safe_max_out - prev.out_sec).max(0.0).min(ext_target);
                        let pull = (ext_target - add_out)
                            .max(0.0)
                            .min((prev.in_sec - safe_min_in).max(0.0));
                        let added = add_out + pull;
                        if added > 0.01 {
                            prev.in_sec =
                                ((prev.in_sec - pull).max(safe_min_in) * 100.0).round() / 100.0;
                            prev.out_sec = ((prev.out_sec + add_out).min(safe_max_out) * 100.0)
                                .round()
                                / 100.0;
                            if let Some(last_w) = used_windows[chosen_idx].last_mut() {
                                *last_w = (prev.in_sec, prev.out_sec);
                            }
                            if prev.out_sec - prev.in_sec > 3.5 {
                                prev.motion = ClipMotion::SlowZoomIn;
                            }
                            cur_t += added;
                            continue;
                        }
                    }
                }
            }
        }
        if end_final_act {
            break;
        }
        if let Some((h_idx, h_in, h_out, added)) = held_final {
            if let Some(last_w) = used_windows[h_idx].last_mut() {
                *last_w = (h_in, h_out);
            }
            cur_t += added;
            if target_dur - cur_t <= 0.85 {
                break;
            }
            continue;
        }
        let (ref p, ref info) = probed[chosen_idx];
        let is_still = info.duration_sec <= 0.25;
        if vo_segments.is_empty() && !is_still && project.video_track.len() >= 2 {
            let any_unused_gap = (0..probed.len()).any(|si| {
                let (as_, ae_) = active_spans[si];
                if probed[si].1.duration_sec <= 0.25 {
                    return false;
                }
                let mut us = used_windows[si].clone();
                us.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut cur = as_;
                for &(a, b) in &us {
                    if a - 0.25 - cur >= 1.2 {
                        return true;
                    }
                    cur = cur.max(b + 0.25);
                }
                ae_ - cur >= 1.2
            });
            if !any_unused_gap {
                break;
            }
        }
        let mut varied_len = (base_shot_len * PACE_WAVE[idx % PACE_WAVE.len()]).max(1.2);
        if opts.genre == DirectorGenre::ShortDrama && vo_dur_opt.is_none() && idx == 0 {
            varied_len = varied_len.min(2.60);
        }
        let mut shot_len = if let Some(sw) = next_sem_switch {
            (sw - cur_t).max(1.25).min(slot_rem)
        } else {
            varied_len.min(slot_rem)
        };
        if next_sem_switch.is_none() && !vo_segments.is_empty() && slot_rem > 2.2 {
            let remaining_distinct = probed.len().saturating_sub(idx + 1);
            let min_reserve = remaining_distinct as f64 * 2.1;
            let max_allowed_len = (slot_rem - min_reserve).max(1.80);
            let tentative_end = cur_t + shot_len;
            let snapped_end = sentence_ends
                .iter()
                .copied()
                .filter(|&seg_end| {
                    let cand_len = seg_end - cur_t;
                    (seg_end - tentative_end).abs() <= 2.40
                        && cand_len >= 2.20
                        && cand_len <= max_allowed_len
                        && (is_still || cand_len <= info.duration_sec)
                })
                .min_by(|a, b| {
                    (a - tentative_end)
                        .abs()
                        .total_cmp(&(b - tentative_end).abs())
                })
                .or_else(|| {
                    vo_segments
                        .iter()
                        .map(|seg| vo_start + seg.end_sec + 0.08)
                        .filter(|&seg_end| {
                            let cand_len = seg_end - cur_t;
                            (seg_end - tentative_end).abs() <= 1.10
                                && cand_len >= 1.80
                                && cand_len <= max_allowed_len
                                && (is_still || cand_len <= info.duration_sec)
                        })
                        .min_by(|a, b| {
                            (a - tentative_end)
                                .abs()
                                .total_cmp(&(b - tentative_end).abs())
                        })
                });
            if let Some(best_seg_end) = snapped_end {
                shot_len = best_seg_end - cur_t;
            } else if !is_still
                && info.duration_sec > shot_len + 0.5
                && info.duration_sec <= 7.5
                && let Some(next_sent) = sentence_ends
                    .iter()
                    .copied()
                    .find(|&e| e > cur_t + shot_len + 0.35)
            {
                shot_len = (next_sent - cur_t)
                    .min(info.duration_sec - 0.10)
                    .min(max_allowed_len)
                    .max(shot_len);
            }
        }
        let (in_s, out_s) = if is_still {
            (0.0, shot_len.max(1.0))
        } else {
            let (act_s, act_e) = active_spans[chosen_idx];
            let max_d = act_e.max(act_s + 0.5).min(info.duration_sec.max(0.5));
            let active_len = (max_d - act_s).max(0.5);
            shot_len = shot_len.min(active_len);
            if hl_cache[chosen_idx].is_none() && info.duration_sec > shot_len * 2.0 {
                hl_cache[chosen_idx] = if wordless_montage {
                    crate::highlight::select_best_clip_segment_with_face_weight(
                        p, shot_len, 8, -0.35,
                    )
                    .ok()
                } else {
                    crate::highlight::select_best_clip_segment(p, shot_len, 8, false).ok()
                };
            }
            let used = &used_windows[chosen_idx];
            let prev_sigs = &used_sigs[chosen_idx];
            let min_sep = (active_len * 0.15).clamp(3.0, 18.0).min(active_len * 0.25);
            let is_distinct = |cand_s: f64, require_sep: bool| -> bool {
                let cand_e = (cand_s + shot_len).min(max_d);
                cand_s >= act_s - 0.01
                    && used.iter().all(|&(us, ue)| {
                        let pad = if require_sep { 0.5 } else { 0.25 };
                        let no_overlap = cand_e + pad <= us || cand_s >= ue + pad;
                        let far_enough = !require_sep || (cand_s - us).abs() >= min_sep;
                        no_overlap && far_enough
                    })
            };
            let is_vis_distinct = |sig: &[u8]| -> bool {
                sig.is_empty()
                    || prev_sigs
                        .iter()
                        .all(|prev| crate::highlight::shot_signature_distance(sig, prev) >= 16.0)
            };
            let is_vis_distinct_global = |sig: &[u8]| -> bool {
                sig.is_empty()
                    || used_sigs
                        .iter()
                        .flatten()
                        .all(|prev| crate::highlight::shot_signature_distance(sig, prev) >= 16.0)
            };

            let (picked_start, picked_sig) = if used.is_empty() {
                hl_cache[chosen_idx]
                    .as_ref()
                    .map(|hl| {
                        (
                            hl.best
                                .start_sec
                                .clamp(act_s, (max_d - shot_len).max(act_s)),
                            hl.best.frame_sig.clone(),
                        )
                    })
                    .unwrap_or((act_s, Vec::new()))
            } else {
                let mut sorted_cands: Vec<&crate::highlight::HighlightWindow> = hl_cache
                    [chosen_idx]
                    .as_ref()
                    .map(|hl| hl.windows.iter().collect())
                    .unwrap_or_default();
                sorted_cands.sort_by(|a, b| b.total_score.total_cmp(&a.total_score));

                let cand_hit = sorted_cands
                    .iter()
                    .map(|w| {
                        (
                            w.start_sec.clamp(act_s, (max_d - shot_len).max(act_s)),
                            &w.frame_sig,
                        )
                    })
                    .find(|(cs, sig)| is_distinct(*cs, true) && is_vis_distinct_global(sig))
                    .or_else(|| {
                        sorted_cands
                            .iter()
                            .map(|w| {
                                (
                                    w.start_sec.clamp(act_s, (max_d - shot_len).max(act_s)),
                                    &w.frame_sig,
                                )
                            })
                            .find(|(cs, sig)| is_distinct(*cs, true) && is_vis_distinct(sig))
                    })
                    .or_else(|| {
                        sorted_cands
                            .iter()
                            .map(|w| {
                                (
                                    w.start_sec.clamp(act_s, (max_d - shot_len).max(act_s)),
                                    &w.frame_sig,
                                )
                            })
                            .find(|(cs, sig)| is_distinct(*cs, false) && is_vis_distinct(sig))
                    })
                    .or_else(|| {
                        sorted_cands
                            .iter()
                            .map(|w| {
                                (
                                    w.start_sec.clamp(act_s, (max_d - shot_len).max(act_s)),
                                    &w.frame_sig,
                                )
                            })
                            .find(|(cs, _)| is_distinct(*cs, true))
                    })
                    .or_else(|| {
                        sorted_cands
                            .iter()
                            .map(|w| {
                                (
                                    w.start_sec.clamp(act_s, (max_d - shot_len).max(act_s)),
                                    &w.frame_sig,
                                )
                            })
                            .find(|(cs, _)| is_distinct(*cs, false))
                    })
                    .map(|(cs, sig)| (cs, sig.clone()));
                if let Some(hit) = cand_hit {
                    hit
                } else {
                    let mut sorted_used = used.clone();
                    sorted_used.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let mut best_gap: Option<(f64, f64)> = None;
                    let mut g_cursor = act_s;
                    for &(us, ue) in &sorted_used {
                        let gap_end = (us - 0.25).max(g_cursor);
                        if gap_end > g_cursor
                            && best_gap.is_none_or(|(ba, bb)| gap_end - g_cursor > bb - ba)
                        {
                            best_gap = Some((g_cursor, gap_end));
                        }
                        g_cursor = g_cursor.max(ue + 0.25);
                    }
                    if max_d > g_cursor
                        && best_gap.is_none_or(|(ba, bb)| max_d - g_cursor > bb - ba)
                    {
                        best_gap = Some((g_cursor, max_d));
                    }
                    if let Some((ga, gb)) = best_gap {
                        let gw = gb - ga;
                        if gw >= shot_len {
                            (ga + (gw - shot_len) * 0.35, Vec::new())
                        } else if gw >= 1.0 {
                            shot_len = gw;
                            (ga, Vec::new())
                        } else if vo_segments.is_empty() && project.video_track.len() >= 2 {
                            break;
                        } else {
                            (act_s, Vec::new())
                        }
                    } else if vo_segments.is_empty() && project.video_track.len() >= 2 {
                        break;
                    } else {
                        (act_s, Vec::new())
                    }
                }
            };
            let picked_end = (picked_start + shot_len).min(max_d);
            used_windows[chosen_idx].push((picked_start, picked_end));
            if !picked_sig.is_empty() {
                used_sigs[chosen_idx].push(picked_sig);
            }
            (picked_start, picked_end)
        };

        let motion = match opts.genre {
            DirectorGenre::HypeMontage if out_s - in_s > 3.5 => ClipMotion::SlowZoomIn,
            DirectorGenre::HypeMontage => ClipMotion::None,
            DirectorGenre::ShortDrama if idx.is_multiple_of(2) => ClipMotion::Handheld,
            _ if idx.is_multiple_of(2) => ClipMotion::SlowZoomIn,
            _ => ClipMotion::SlowZoomOut,
        };
        let keep_orig_audio = (opts.genre == DirectorGenre::ShortDrama && vo_dur_opt.is_none())
            || opts.genre == DirectorGenre::ExploreVlog;
        let clip_vol = if !keep_orig_audio {
            0.0
        } else if opts.genre == DirectorGenre::ExploreVlog && vo_dur_opt.is_some() {
            0.45
        } else {
            1.0
        };
        let fit = if preset == ProjectPreset::Landscape16x9
            && info.height.unwrap_or(0) > info.width.unwrap_or(0)
        {
            FitMode::BlurFill
        } else {
            FitMode::Cover
        };

        let cid = project
            .add_video_clip(
                p.to_string_lossy().as_ref(),
                (in_s * 100.0).round() / 100.0,
                (out_s * 100.0).round() / 100.0,
                clip_vol,
                !keep_orig_audio,
                fit,
            )
            .map_err(|e| RenderError::Timeline(e.to_string()))?;
        if let Some(clip) = project.video_track.iter_mut().find(|c| c.id == cid) {
            clip.motion = motion;
            if opts.genre == DirectorGenre::HypeMontage
                && idx >= 2
                && idx.is_multiple_of(2)
                && out_s - in_s >= 1.8
            {
                if (idx / 2).is_multiple_of(2) {
                    clip.speed = 0.68;
                    clip.speed_end = Some(1.48);
                } else {
                    clip.speed = 1.55;
                    clip.speed_end = Some(0.62);
                }
                if clip.motion == ClipMotion::None {
                    clip.motion = ClipMotion::SlowZoomIn;
                }
            }
        }
        cur_t += out_s - in_s;
        idx += 1;
        if idx >= 40 {
            break;
        }
    }

    if opts.genre == DirectorGenre::ShortDrama
        && probed.len() == 1
        && project.video_track.len() >= 3
    {
        project
            .video_track
            .sort_by(|a, b| a.in_sec.total_cmp(&b.in_sec));
    } else if matches!(opts.genre, DirectorGenre::HypeMontage | DirectorGenre::Tvc)
        && probed.len() == 1
        && vo_segments.is_empty()
        && project.video_track.len() >= 3
    {
        let mut windows: Vec<(f64, f64)> = project
            .video_track
            .iter()
            .map(|c| (c.in_sec, c.out_sec))
            .collect();
        windows.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (clip, (in_s, out_s)) in project.video_track.iter_mut().zip(windows) {
            clip.in_sec = in_s;
            clip.out_sec = out_s;
        }
    }

    // Preserve a dramatic final spoken close-up on narrative single-source HypeMontage reels
    // (dynamic speech p85-p15 >= 8.5 dB cleanly excludes continuous dance/BGM music videos).
    if opts.genre == DirectorGenre::HypeMontage
        && probed.len() == 1
        && vo_segments.is_empty()
        && let Some(last) = project.video_track.last_mut()
        && last.out_sec - last.in_sec >= 2.2
        && crate::face::default_face_model_path().exists()
    {
        let lp = Path::new(&last.source);
        let has_closeup_face =
            crate::face::detect_faces_in_clip(lp, last.in_sec, last.out_sec, 1.0, None)
                .map(|frames| {
                    frames.iter().any(|fr| {
                        fr.faces
                            .iter()
                            .any(|f| f.score >= 0.75 && (f.bbox_norm[3] - f.bbox_norm[1]) >= 0.16)
                    })
                })
                .unwrap_or(false);
        let has_dynamic_speech = crate::audit::clip_speech_stats_db(lp, last.in_sec, last.out_sec)
            .is_some_and(|(p85, p15)| p85 >= -30.0 && (p85 - p15) >= 8.5);
        if has_closeup_face && has_dynamic_speech {
            last.mute = false;
            last.volume = 0.95;
            last.speed = 1.0;
            last.speed_end = None;
        }
    }

    if chronological_montage && project.video_track.len() >= 2 {
        let mut r_start = 0_usize;
        while r_start < project.video_track.len() {
            let src = project.video_track[r_start].source.clone();
            let mut r_end = r_start + 1;
            while r_end < project.video_track.len() && project.video_track[r_end].source == src {
                r_end += 1;
            }
            if r_end - r_start >= 2 {
                let mut windows: Vec<(f64, f64)> = project.video_track[r_start..r_end]
                    .iter()
                    .map(|c| (c.in_sec, c.out_sec))
                    .collect();
                windows.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (clip, (in_s, out_s)) in
                    project.video_track[r_start..r_end].iter_mut().zip(windows)
                {
                    clip.in_sec = in_s;
                    clip.out_sec = out_s;
                }
            }
            r_start = r_end;
        }
    }

    // Cross-act ascending chronology for repeated Documentary/ExploreVlog sources (wide -> hero close-up)
    if matches!(
        opts.genre,
        DirectorGenre::Documentary | DirectorGenre::ExploreVlog
    ) && project.video_track.len() >= 3
    {
        let mut by_src: std::collections::HashMap<String, Vec<usize>> =
            std::collections::HashMap::new();
        for (idx, clip) in project.video_track.iter().enumerate() {
            by_src.entry(clip.source.clone()).or_default().push(idx);
        }
        for (src, idxs) in by_src {
            if idxs.len() < 2 {
                continue;
            }
            let src_dur = probed
                .iter()
                .find(|(p, _)| p.to_string_lossy() == src)
                .map(|(_, info)| info.duration_sec);
            let mut sorted_ins: Vec<f64> = idxs
                .iter()
                .map(|&i| project.video_track[i].in_sec)
                .collect();
            sorted_ins.sort_by(|a, b| a.total_cmp(b));
            let durs: Vec<f64> = idxs
                .iter()
                .map(|&i| project.video_track[i].out_sec - project.video_track[i].in_sec)
                .collect();
            let already_asc = idxs
                .iter()
                .zip(sorted_ins.iter())
                .all(|(&i, &s_in)| (project.video_track[i].in_sec - s_in).abs() < 0.05);
            let safe_bounds = if let Some(sd) = src_dur {
                sorted_ins
                    .iter()
                    .zip(durs.iter())
                    .all(|(&s_in, &d)| s_in + d <= sd + 0.05)
            } else {
                false
            };
            if !already_asc && safe_bounds {
                for ((&i, &new_in), &d) in idxs.iter().zip(sorted_ins.iter()).zip(durs.iter()) {
                    let sd = src_dur.unwrap_or(new_in + d);
                    let ni = (new_in * 100.0).round() / 100.0;
                    let no = (((new_in + d).min(sd)) * 100.0).round() / 100.0;
                    if no > ni + 0.25 {
                        project.video_track[i].in_sec = ni;
                        project.video_track[i].out_sec = no;
                    }
                }
            }
        }
    }

    if opts.genre == DirectorGenre::ShortDrama && vo_dur_opt.is_none() {
        let _ = crate::social::snap_dialogue_cuts_to_silence(&mut project, -34.0, 0.18, 0.90);
    }

    let total_dur = project.total_duration_sec();

    // 4. Add genre-native graphics, AudioVisualizer, subtle film effects & closing fade-out
    let accent = match opts.genre {
        DirectorGenre::PodcastClip => "#F59E0B",
        DirectorGenre::Compare | DirectorGenre::KnowledgeTalk => "#38BDF8",
        DirectorGenre::Documentary => "#E2E8F0",
        DirectorGenre::ExploreVlog => "#D6A35D",
        _ => "#F59E0B",
    };

    if !resolved_chapters.is_empty() && total_dur >= 6.0 {
        let _ = crate::social::build_chapter_cards(
            &mut project,
            Some(&resolved_chapters.join("\n")),
            false,
            Some(accent),
        );
    }

    if opts.genre == DirectorGenre::PodcastClip {
        // Sleek spectrum bar cleanly above single-line captions with generous headroom
        project.audio_visualizer = Some(AudioVisualizerConfig {
            style: AudioVisualizerStyle::SpectrumBars,
            x_ratio: 0.16,
            y_ratio: 0.655,
            width_ratio: 0.68,
            height_ratio: 0.048,
            color: accent.to_string(),
            opacity: 0.78,
        });
        let quote_txt = opts
            .quote_highlight
            .clone()
            .or_else(|| opts.title.clone())
            .unwrap_or_else(|| "真正改变效率的，是把判断力留给人类".to_string());
        let author_txt = opts
            .subtitle_author
            .clone()
            .unwrap_or_else(|| "KumoCut 精选播客".to_string());
        let q_end = (total_dur - 1.8).clamp(3.5, 6.8);
        let _ = project.add_vector_overlay(
            0.40,
            q_end,
            0.5,
            0.23,
            VectorOverlayKind::QuoteCard {
                quote: quote_txt.clone(),
                author: author_txt.clone(),
                badge: Some("金句切片".to_string()),
                accent_color: accent.to_string(),
                theme: WeChatTheme::Dark,
            },
        );
        if total_dur >= 18.0
            && let Some(alt_quote) = vo_segments
                .iter()
                .rev()
                .map(|s| s.text.trim())
                .find(|t| !t.is_empty() && *t != quote_txt.as_str() && t.chars().count() >= 6)
                .map(|t| t.chars().take(20).collect::<String>())
        {
            let p_start = (total_dur - 8.2).max(q_end + 2.0);
            let p_end = (total_dur - 1.4).max(p_start + 1.5);
            let _ = project.add_vector_overlay(
                p_start,
                p_end,
                0.5,
                0.23,
                VectorOverlayKind::QuoteCard {
                    quote: alt_quote,
                    author: author_txt,
                    badge: Some("核心观点".to_string()),
                    accent_color: accent.to_string(),
                    theme: WeChatTheme::Dark,
                },
            );
        }
    } else if opts.genre == DirectorGenre::Documentary {
        if let Some(q) = opts.quote_highlight.as_deref() {
            let clips = project.inspect().video_clips;
            let best_shot = clips
                .iter()
                .filter(|c| {
                    let dur = c.timeline_end_sec - c.timeline_start_sec;
                    dur >= 2.2
                        && c.timeline_start_sec >= 0.10 * total_dur
                        && c.timeline_end_sec <= 0.78 * total_dur
                })
                .max_by(|a, b| {
                    (a.timeline_end_sec - a.timeline_start_sec)
                        .total_cmp(&(b.timeline_end_sec - b.timeline_start_sec))
                })
                .or_else(|| {
                    clips
                        .iter()
                        .filter(|c| (c.timeline_end_sec - c.timeline_start_sec) >= 2.2)
                        .max_by(|a, b| {
                            (a.timeline_end_sec - a.timeline_start_sec)
                                .total_cmp(&(b.timeline_end_sec - b.timeline_start_sec))
                        })
                });
            let (q_start, q_end) = if let Some(shot) = best_shot {
                let qs = (shot.timeline_start_sec + 0.15).max(0.8);
                let qe = (shot.timeline_end_sec - 0.12).min(qs + 3.8);
                if qe >= qs + 1.8 {
                    (qs, qe)
                } else {
                    (
                        (total_dur * 0.15).max(0.8),
                        (total_dur * 0.15 + 3.6).min(total_dur - 2.0),
                    )
                }
            } else {
                (
                    (total_dur * 0.15).max(0.8),
                    (total_dur * 0.15 + 3.6).min(total_dur - 2.0),
                )
            };
            let _ = project.add_vector_overlay(
                q_start,
                q_end,
                0.5,
                0.48,
                VectorOverlayKind::QuoteCard {
                    quote: q.to_string(),
                    author: opts.subtitle_author.clone().unwrap_or_default(),
                    badge: Some("纪实手记".to_string()),
                    accent_color: accent.to_string(),
                    theme: WeChatTheme::Dark,
                },
            );
        }
        if total_dur > 4.0 {
            let _ = project.add_effect(
                EffectKind::FilmHalation {
                    duration_sec: (total_dur - 1.6).max(1.0),
                    intensity: 0.22,
                },
                0.2,
            );
        }
    } else if opts.genre == DirectorGenre::ExploreVlog {
        project.docu_mode = kumocut_timeline::DocuEditMode::PreserveOriginal;
        project.docu_style = kumocut_timeline::DocuNarrativeStyle::ExploreQuest;
        project.original_duck_db = Some(-11.0);
        let loc_title = opts
            .title
            .clone()
            .unwrap_or_else(|| opts.project_name.clone());
        let loc_y = if !resolved_chapters.is_empty() {
            0.22
        } else {
            0.16
        };
        let _ = project.add_vector_overlay(
            0.35,
            (4.4_f64).min(total_dur - 0.6).max(1.5),
            0.18,
            loc_y,
            VectorOverlayKind::LocationStamp {
                location: loc_title,
                detail: opts
                    .subtitle_author
                    .clone()
                    .unwrap_or_else(|| "现场纪实".to_string()),
                coords_or_time: None,
                accent_color: accent.to_string(),
            },
        );
        if resolved_chapters.is_empty() && total_dur >= 6.0 {
            let insp = project.inspect();
            let mut act_starts: Vec<f64> = Vec::new();
            let mut prev_src: Option<&str> = None;
            for clip in &insp.video_clips {
                if prev_src != Some(clip.source.as_str()) {
                    act_starts.push(clip.timeline_start_sec);
                    prev_src = Some(clip.source.as_str());
                }
            }
            let (labels, times): (Vec<&'static str>, Vec<f64>) = match act_starts.len() {
                2 => (vec!["抵达", "落点"], act_starts),
                3 => (vec!["抵达", "探寻", "落点"], act_starts),
                4 => (vec!["抵达", "初印象", "探寻", "落点"], act_starts),
                n if n >= 5 => {
                    let base = ["抵达", "初印象", "探寻", "困境", "落点"];
                    let lbs: Vec<&'static str> = (0..n)
                        .map(|i| {
                            if i == n - 1 {
                                "落点"
                            } else {
                                base[i.min(base.len() - 2)]
                            }
                        })
                        .collect();
                    (lbs, act_starts)
                }
                _ if total_dur >= 12.0 => {
                    let base = vec!["抵达", "初印象", "探寻", "困境", "落点"];
                    let act_dur = ((total_dur - 1.2).max(4.0)) / base.len() as f64;
                    let ts = (0..base.len())
                        .map(|ci| (0.2 + ci as f64 * act_dur).min(total_dur - 0.5))
                        .collect();
                    (base, ts)
                }
                _ => (Vec::new(), Vec::new()),
            };
            for (ci, (act, s)) in labels.into_iter().zip(times).enumerate() {
                let mt = s.max(0.2).min((total_dur - 0.5).max(0.2));
                let _ = project.add_marker(
                    mt,
                    format!("第{}幕 · {act}", ci + 1),
                    Some("#D6A35D".to_string()),
                    "ai",
                    Some("探索纪实推进结构".to_string()),
                );
            }
        }
    } else if let Some(title) = opts.title.as_deref().filter(|s| !s.trim().is_empty()) {
        let insp = project.inspect();
        let first_cut = insp
            .video_clips
            .first()
            .map(|c| c.timeline_end_sec)
            .unwrap_or(total_dur);
        let second_cut = insp
            .video_clips
            .get(1)
            .map(|c| c.timeline_end_sec)
            .unwrap_or(total_dur);
        let title_start = 0.15;
        let title_end = (if first_cut >= 2.0 {
            first_cut - 0.08
        } else {
            second_cut - 0.08
        })
        .clamp(1.2, 4.2)
        .min((total_dur - 0.8).max(1.2));
        let title_y = if opts.genre == DirectorGenre::ShortDrama {
            0.22
        } else if preset != ProjectPreset::ShortDrama9x16 && !vo_segments.is_empty() {
            0.72
        } else {
            0.82
        };
        let _ = project.add_vector_overlay(
            title_start,
            title_end,
            0.22,
            title_y,
            VectorOverlayKind::LowerThird {
                title: title.to_string(),
                subtitle: opts.subtitle_author.clone().unwrap_or_default(),
                accent_color: accent.to_string(),
                align: kumocut_timeline::NameplateAlign::Left,
            },
        );
    }

    if opts.genre == DirectorGenre::Explainer
        && let Some(q) = opts
            .quote_highlight
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        && total_dur >= 8.0
    {
        let card_start = (total_dur * 0.36).max(4.4);
        let card_end = (total_dur * 0.64).min(total_dur - 1.6);
        if card_end > card_start + 1.2 {
            let _ = project.add_vector_overlay(
                card_start,
                card_end,
                0.26,
                0.22,
                VectorOverlayKind::InfoCard {
                    heading: opts
                        .subtitle_author
                        .clone()
                        .unwrap_or_else(|| "核心拆解".to_string()),
                    body: q.to_string(),
                    badge: Some("KEY POINT".to_string()),
                    accent_color: accent.to_string(),
                },
            );
        }
    }

    // 5. Subtitles generated from exact VTT voiceover segments (split into crisp readable lines)
    if !vo_segments.is_empty() {
        let max_c = if preset == ProjectPreset::ShortDrama9x16 {
            13
        } else {
            21
        };
        let sub_anim = match opts.genre {
            DirectorGenre::Documentary | DirectorGenre::Vlog | DirectorGenre::ExploreVlog => {
                SubtitleAnimation::None
            }
            _ => SubtitleAnimation::KaraokePop,
        };
        let sub_style = match opts.genre {
            DirectorGenre::Documentary | DirectorGenre::Vlog | DirectorGenre::ExploreVlog => {
                SubtitleStyle::Cinema
            }
            DirectorGenre::ShortDrama => SubtitleStyle::Punch,
            _ => SubtitleStyle::Default,
        };
        let sub_source = if opts.genre == DirectorGenre::ExploreVlog {
            kumocut_timeline::SubtitleSource::AiNarration
        } else {
            kumocut_timeline::SubtitleSource::Standard
        };
        for seg in &vo_segments {
            if !seg.words.is_empty() {
                let text_units = |s: &str| -> f64 {
                    s.chars()
                        .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
                        .sum()
                };
                let max_u = max_c as f64;
                let total_u = text_units(&seg.text);
                if total_u <= max_u {
                    let st = ((vo_start + seg.start_sec) * 100.0).round() / 100.0;
                    let en =
                        ((vo_start + seg.end_sec).min(total_dur - 0.15) * 100.0).round() / 100.0;
                    if en > st + 0.25 {
                        let shifted_words = seg
                            .words
                            .iter()
                            .map(|w| kumocut_timeline::TimedWord {
                                text: w.text.clone(),
                                start_sec: (vo_start + w.start_sec).max(st),
                                end_sec: (vo_start + w.end_sec).min(en).max(st + 0.04),
                                confidence: w.confidence,
                                is_filler: w.is_filler,
                            })
                            .collect();
                        let _ = project.add_subtitle_with_words(
                            st,
                            en,
                            seg.text.clone(),
                            sub_style,
                            SubtitlePosition::Bottom,
                            sub_anim,
                            shifted_words,
                        );
                        if let Some(last) = project.subtitle_track.last_mut() {
                            last.source = sub_source;
                        }
                    }
                    continue;
                }

                // Balanced split along WordBoundary tokens so vertical 9:16 subtitles never exceed
                // `max_c` units or leave tiny 2-char orphan lines while preserving exact karaoke timings.
                let n_parts = (total_u / max_u).ceil().max(2.0) as usize;
                let target_u = total_u / n_parts as f64;
                let mut chunks: Vec<Vec<&kumocut_timeline::TimedWord>> = Vec::new();
                let mut cur: Vec<&kumocut_timeline::TimedWord> = Vec::new();
                let mut cur_u = 0.0_f64;
                for w in &seg.words {
                    let wu = text_units(&w.text);
                    if !cur.is_empty()
                        && (cur_u + wu > max_u
                            || (chunks.len() + 1 < n_parts
                                && (cur_u - target_u).abs() < (cur_u + wu - target_u).abs()
                                && cur_u >= max_u * 0.45))
                    {
                        chunks.push(std::mem::take(&mut cur));
                        cur_u = 0.0;
                    }
                    cur.push(w);
                    cur_u += wu;
                }
                if !cur.is_empty() {
                    chunks.push(cur);
                }
                // 1-pass CJK compound-noun & dangling-lead cohesion polish between adjacent chunks.
                let is_dangling_lead = |w: &str| {
                    matches!(
                        w.trim(),
                        "的" | "和"
                            | "与"
                            | "或"
                            | "把"
                            | "被"
                            | "将"
                            | "在"
                            | "是"
                            | "让"
                            | "给"
                            | "向"
                            | "从"
                            | "对"
                    )
                };
                let is_bound_suffix_lead = |w: &str| {
                    w.trim().chars().next().is_some_and(|c| {
                        matches!(
                            c,
                            '声' | '者'
                                | '感'
                                | '度'
                                | '化'
                                | '性'
                                | '率'
                                | '力'
                                | '器'
                                | '机'
                                | '线'
                                | '面'
                                | '点'
                                | '段'
                                | '层'
                                | '区'
                                | '的'
                                | '了'
                                | '着'
                                | '过'
                                | '们'
                                | '中'
                                | '里'
                                | '上'
                                | '下'
                        )
                    })
                };
                let chunk_units = |ch: &[&kumocut_timeline::TimedWord]| -> f64 {
                    ch.iter().map(|w| text_units(&w.text)).sum()
                };
                for k in 0..chunks.len().saturating_sub(1) {
                    if chunks[k].len() < 2 || chunks[k + 1].is_empty() {
                        continue;
                    }
                    let last_tok = chunks[k].last().unwrap().text.as_str();
                    let next_tok = chunks[k + 1][0].text.as_str();
                    let needs_move = is_dangling_lead(last_tok) || is_bound_suffix_lead(next_tok);
                    if !needs_move {
                        continue;
                    }
                    let last_u = text_units(last_tok);
                    let next_u = text_units(next_tok);
                    let next_chunk_u = chunk_units(&chunks[k + 1]);
                    let cur_chunk_u = chunk_units(&chunks[k]);
                    if is_bound_suffix_lead(next_tok) && next_chunk_u + last_u <= max_u {
                        let moved = chunks[k].pop().unwrap();
                        chunks[k + 1].insert(0, moved);
                        // If a dangling conjunction (e.g. "和") is now exposed at the tail of chunk k, pull it down too.
                        if chunks[k].len() >= 2 && is_dangling_lead(&chunks[k].last().unwrap().text)
                        {
                            let conj_u = text_units(&chunks[k].last().unwrap().text);
                            if chunk_units(&chunks[k + 1]) + conj_u <= max_u {
                                let conj = chunks[k].pop().unwrap();
                                chunks[k + 1].insert(0, conj);
                            }
                        }
                    } else if is_bound_suffix_lead(next_tok)
                        && chunks[k + 1].len() >= 2
                        && cur_chunk_u + next_u <= max_u
                    {
                        let pulled = chunks[k + 1].remove(0);
                        chunks[k].push(pulled);
                    } else if is_dangling_lead(last_tok) && next_chunk_u + last_u <= max_u {
                        let moved = chunks[k].pop().unwrap();
                        chunks[k + 1].insert(0, moved);
                    }
                }
                chunks.retain(|c| !c.is_empty());
                for chunk in chunks {
                    let mut text = String::new();
                    let mut prev_ascii = false;
                    for w in &chunk {
                        let first_ascii = w
                            .text
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphanumeric());
                        if !text.is_empty() && prev_ascii && first_ascii {
                            text.push(' ');
                        }
                        text.push_str(w.text.trim());
                        prev_ascii = w
                            .text
                            .chars()
                            .last()
                            .is_some_and(|c| c.is_ascii_alphanumeric());
                    }
                    let st = ((vo_start + chunk[0].start_sec) * 100.0).round() / 100.0;
                    let en = ((vo_start + chunk.last().unwrap().end_sec).min(total_dur - 0.15)
                        * 100.0)
                        .round()
                        / 100.0;
                    if !text.is_empty() && en > st + 0.25 {
                        let shifted_words = chunk
                            .iter()
                            .map(|w| kumocut_timeline::TimedWord {
                                text: w.text.clone(),
                                start_sec: (vo_start + w.start_sec).max(st),
                                end_sec: (vo_start + w.end_sec).min(en).max(st + 0.04),
                                confidence: w.confidence,
                                is_filler: w.is_filler,
                            })
                            .collect();
                        let _ = project.add_subtitle_with_words(
                            st,
                            en,
                            text,
                            sub_style,
                            SubtitlePosition::Bottom,
                            sub_anim,
                            shifted_words,
                        );
                        if let Some(last) = project.subtitle_track.last_mut() {
                            last.source = sub_source;
                        }
                    }
                }
                continue;
            }
            let parts = split_chinese_clauses(&seg.text, max_c);
            let seg_dur = (seg.end_sec - seg.start_sec).max(0.4);
            let total_chars: usize = parts.iter().map(|s| s.chars().count().max(1)).sum();
            let mut cursor = vo_start + seg.start_sec;
            for part in parts {
                let frac = part.chars().count().max(1) as f64 / total_chars.max(1) as f64;
                let piece_dur = (seg_dur * frac).max(0.55);
                let end_t = (cursor + piece_dur - 0.04).min(total_dur - 0.15);
                if end_t > cursor + 0.25 {
                    let _ = project.add_subtitle(
                        (cursor * 100.0).round() / 100.0,
                        (end_t * 100.0).round() / 100.0,
                        part,
                        sub_style,
                        SubtitlePosition::Bottom,
                    );
                    if let Some(last) = project.subtitle_track.last_mut() {
                        last.animation = sub_anim;
                        last.source = sub_source;
                    }
                }
                cursor += piece_dur;
            }
        }
        kumocut_timeline::normalize_subtitles(&mut project, 0.02, 0.0);
    } else if opts.genre == DirectorGenre::ShortDrama && vo_segments.is_empty() {
        let _ = crate::social::clean_shot_boundaries(&mut project, 0.24);
        let mut asr_cache: std::collections::HashMap<String, Option<crate::asr::AsrTranscript>> =
            std::collections::HashMap::new();
        for clip in &project.video_track {
            if clip.mute || clip.volume <= 0.05 || asr_cache.contains_key(&clip.source) {
                continue;
            }
            let src_dur = probed
                .iter()
                .find(|(p, _)| p.to_string_lossy() == clip.source)
                .map(|(_, info)| info.duration_sec)
                .unwrap_or(0.0);
            let tr = if src_dur > 0.25 && src_dur <= 300.0 {
                crate::shorts::try_auto_transcribe_for_shorts(Path::new(&clip.source), "auto", "zh")
            } else {
                None
            };
            asr_cache.insert(clip.source.clone(), tr);
        }

        let spans = project.inspect().video_clips;
        let clip_metas: Vec<(String, f64, f64, f64, bool, f32)> = project
            .video_track
            .iter()
            .map(|c| {
                (
                    c.source.clone(),
                    c.in_sec,
                    c.out_sec,
                    c.effective_speed().max(0.1),
                    c.mute,
                    c.volume,
                )
            })
            .collect();
        let mut added_any = false;
        let max_tl_end = (total_dur - 0.12).max(0.3);
        let emit_drama_seg = |proj: &mut TimelineProject,
                              text: &str,
                              tl_start: f64,
                              tl_end: f64,
                              clip_tl_end: f64|
         -> bool {
            let cleaned = crate::asr::clean_chinese_asr_text(text);
            let clean = cleaned.trim();
            let non_ws_chars = clean.chars().filter(|c| !c.is_whitespace()).count();
            let is_bracket_noise = (clean.starts_with('[') && clean.ends_with(']'))
                || (clean.starts_with('(') && clean.ends_with(')'))
                || (clean.starts_with('（') && clean.ends_with('）'));
            if non_ws_chars < 2 || is_bracket_noise {
                return false;
            }
            let max_end = clip_tl_end.min(max_tl_end);
            let adj_end = (tl_end.max(tl_start + 0.90)).min(max_end);
            if adj_end <= tl_start + 0.22 {
                return false;
            }
            let parts = split_chinese_clauses(clean, 13);
            let total_chars: usize = parts.iter().map(|s| s.chars().count().max(1)).sum();
            let mut cursor = tl_start;
            let span_d = (adj_end - tl_start).max(0.3);
            let mut wrote = false;
            for part in parts {
                let frac = part.chars().count().max(1) as f64 / total_chars.max(1) as f64;
                let piece_dur = (span_d * frac).max(0.45);
                let end_t = (cursor + piece_dur - 0.03).min(max_end);
                if end_t > cursor + 0.20 {
                    let _ = proj.add_subtitle(
                        (cursor * 100.0).round() / 100.0,
                        (end_t * 100.0).round() / 100.0,
                        part,
                        SubtitleStyle::Punch,
                        SubtitlePosition::Bottom,
                    );
                    if let Some(last) = proj.subtitle_track.last_mut() {
                        last.animation = SubtitleAnimation::KaraokePop;
                        last.source = kumocut_timeline::SubtitleSource::LiveDialogue;
                    }
                    wrote = true;
                }
                cursor += piece_dur;
            }
            wrote
        };

        for (ci, (src, clip_in, clip_out, clip_speed, mute, vol)) in
            clip_metas.into_iter().enumerate()
        {
            if mute || vol <= 0.05 {
                continue;
            }
            let Some(span) = spans.get(ci) else {
                continue;
            };
            let mut clip_had_sub = false;
            if let Some(Some(tr)) = asr_cache.get(&src) {
                for seg in &tr.segments {
                    let seg_dur = (seg.end_sec - seg.start_sec).max(0.01);
                    let ov_start = seg.start_sec.max(clip_in);
                    let ov_end = seg.end_sec.min(clip_out);
                    let ov = ov_end - ov_start;
                    if ov < 0.18 || ov < seg_dur * 0.25 {
                        continue;
                    }
                    let tl_start =
                        (span.timeline_start_sec + (ov_start - clip_in) / clip_speed).max(0.0);
                    let tl_end =
                        (span.timeline_start_sec + (ov_end - clip_in) / clip_speed).min(max_tl_end);
                    if emit_drama_seg(
                        &mut project,
                        &seg.text,
                        tl_start,
                        tl_end,
                        span.timeline_end_sec,
                    ) {
                        clip_had_sub = true;
                        added_any = true;
                    }
                }
            }
            // Per-clip trimmed Whisper fallback recovers lines dropped by full-video ASR segmentation.
            let clip_dur = (clip_out - clip_in).max(0.0);
            if !clip_had_sub && clip_dur >= 1.2 {
                let clip_wav = opts.work_dir.join(format!("sd_clip_{ci}.wav"));
                let extracted = crate::ffmpeg::run_command(
                    "ffmpeg",
                    &[
                        "-v".to_string(),
                        "error".to_string(),
                        "-ss".to_string(),
                        format!("{clip_in:.3}"),
                        "-t".to_string(),
                        format!("{clip_dur:.3}"),
                        "-i".to_string(),
                        src.clone(),
                        "-vn".to_string(),
                        "-ar".to_string(),
                        "16000".to_string(),
                        "-ac".to_string(),
                        "1".to_string(),
                        "-y".to_string(),
                        clip_wav.to_string_lossy().to_string(),
                    ],
                )
                .is_ok_and(|out| out.status.success() && clip_wav.exists());
                if extracted
                    && let Some(clip_tr) =
                        crate::shorts::try_auto_transcribe_for_shorts(&clip_wav, "auto", "zh")
                {
                    for seg in &clip_tr.segments {
                        let tl_start = (span.timeline_start_sec
                            + seg.start_sec.max(0.0) / clip_speed)
                            .max(0.0);
                        let tl_end = (span.timeline_start_sec + seg.end_sec / clip_speed)
                            .min(span.timeline_end_sec)
                            .min(max_tl_end);
                        if emit_drama_seg(
                            &mut project,
                            &seg.text,
                            tl_start,
                            tl_end,
                            span.timeline_end_sec,
                        ) {
                            added_any = true;
                        }
                    }
                }
            }
        }
        if added_any {
            kumocut_timeline::normalize_subtitles(&mut project, 0.02, 0.0);
        }
    }

    // 6. Background Music + automatic MainDialogue sidechain ducking
    if let Some(bgm_p) = &opts.bgm_path {
        let has_dialogue = vo_dur_opt.is_some()
            || project
                .video_track
                .iter()
                .any(|c| !c.mute && c.volume > 0.05);
        let bgm_db = if has_dialogue { -18.5 } else { -12.0 };
        let bgm_id = project
            .add_bgm(
                bgm_p.to_string_lossy().as_ref(),
                0.0,
                Some(total_dur),
                bgm_db,
                true,
                0.9,
                (1.8_f64).min(total_dur * 0.25),
                None,
            )
            .map_err(|e| RenderError::Timeline(e.to_string()))?;
        if opts.bgm_source_in_sec > 0.0 {
            let _ = project.set_bgm_source_in(&bgm_id, opts.bgm_source_in_sec.max(0.0));
        }
        if has_dialogue {
            let _ = project.add_ducking(DuckingParams {
                target_bgm_id: Some(bgm_id),
                sidechain_source: SidechainSource::MainDialogue,
                threshold_db: -28.0,
                ratio: 4.5,
                attack_ms: 14.0,
                release_ms: 260.0,
                duck_depth_db: -11.0,
            });
        }
    }

    // Clean fade-out right at true ending (plus gentle wild-audio tail fade in ExploreVlog/Documentary)
    if matches!(
        opts.genre,
        DirectorGenre::ExploreVlog | DirectorGenre::Documentary
    ) && let Some(last) = project.video_track.last_mut()
    {
        let ldur = last.duration_sec();
        if !last.mute && ldur >= 0.8 {
            let fade_d = (1.4_f64).min(ldur * 0.70);
            last.keyframes.push(kumocut_timeline::Keyframe {
                time_sec: (ldur - fade_d).max(0.0),
                property: kumocut_timeline::KeyframeProperty::VolumeDb,
                value: 0.0,
                easing: kumocut_timeline::EasingKind::Linear,
            });
            last.keyframes.push(kumocut_timeline::Keyframe {
                time_sec: ldur,
                property: kumocut_timeline::KeyframeProperty::VolumeDb,
                value: -14.0,
                easing: kumocut_timeline::EasingKind::EaseOut,
            });
        }
    }
    if total_dur >= 2.0 {
        let fo_d = if opts.genre == DirectorGenre::ShortDrama {
            0.65_f64.min(total_dur * 0.15)
        } else {
            (1.1_f64).min(total_dur * 0.22)
        };
        let _ = project.add_effect(
            EffectKind::FadeOut { duration_sec: fo_d },
            (total_dur - fo_d).max(0.0),
        );
    }

    // 7. Run automated Director polish pass
    let polish = director_polish(
        &mut project,
        opts.genre.is_beat_driven() && opts.bgm_path.is_some(),
        preset == ProjectPreset::ShortDrama9x16,
        true,
    )?;

    let report = DirectorAutoEditReport {
        project_name: opts.project_name.clone(),
        genre: opts.genre.as_str().to_string(),
        total_duration_sec: (project.total_duration_sec() * 100.0).round() / 100.0,
        clip_count: project.video_track.len(),
        subtitle_count: project.subtitle_track.len(),
        vo_backend,
        vo_duration_sec: vo_dur_opt,
        snapped_beats: polish.snapped_beats,
        reframed_clips: polish.reframed_clips,
        graded_clips: polish.graded_clips,
        warnings_after_polish: polish.after_warnings,
    };

    Ok((project, report))
}

/// Runs the full AI Director polish pipeline on an existing timeline:
/// before-audit -> voice_polish & ducking check -> optional beat snap -> optional smart reframe
/// -> optional auto-grade + seam softener -> after-audit diff.
pub fn director_polish(
    project: &mut TimelineProject,
    snap_beats: bool,
    auto_reframe: bool,
    auto_grade: bool,
) -> Result<DirectorPolishReport, RenderError> {
    let before = audit_cut_continuity(project, None)?;
    let before_warnings = count_audit_warnings(&before);

    // Ensure voiceover beds have voice_polish enabled and BGM ducks underneath.
    let mut voice_polish_applied = 0_usize;
    let mut has_vo = false;
    for bed in &mut project.audio_beds {
        if bed.kind == AudioBedKind::Voiceover {
            has_vo = true;
            if !bed.voice_polish {
                bed.voice_polish = true;
                voice_polish_applied += 1;
            }
        }
    }
    let mut ducking_added = false;
    if has_vo && !project.bgm_track.is_empty() && project.ducking.is_empty() {
        let target = project.bgm_track[0].id.clone();
        if project
            .add_ducking(DuckingParams {
                target_bgm_id: Some(target),
                sidechain_source: SidechainSource::MainDialogue,
                threshold_db: -28.0,
                ratio: 4.5,
                attack_ms: 14.0,
                release_ms: 260.0,
                duck_depth_db: -11.0,
            })
            .is_ok()
        {
            ducking_added = true;
        }
    }

    let mut snapped_beats = 0_usize;
    if snap_beats
        && let Some(bgm) = project.bgm_track.first().cloned()
        && let Ok(snap_rep) = snap_timeline_to_beats(
            project,
            Path::new(&bgm.source),
            bgm.source_in_sec,
            0.25,
            true,
        )
    {
        snapped_beats = snap_rep.snapped_count;
    }

    let mut reframed_clips = 0_usize;
    if auto_reframe && let Ok(rep) = auto_reframe_project(project, 3.0, true) {
        reframed_clips = rep.clips_processed;
    }

    let mut graded_clips = 0_usize;
    let mut seams_softened = 0_usize;
    if auto_grade && let Ok(rep) = auto_grade_project(project, None, true) {
        graded_clips = rep.clips_graded;
        seams_softened = rep.seams_softened;
        // Soften any remaining high-contrast cut jumps detected by audit_cut_continuity.
        if let Ok(check) = audit_cut_continuity(project, None) {
            for jump in &check.cut_jumps {
                if jump.warning {
                    let already = project
                        .transitions
                        .iter()
                        .any(|t| t.after_clip_index == jump.after_clip_index);
                    let min_dur = project
                        .video_track
                        .get(jump.after_clip_index)
                        .zip(project.video_track.get(jump.after_clip_index + 1))
                        .map(|(a, b)| a.duration_sec().min(b.duration_sec()))
                        .unwrap_or(0.0);
                    if !already && min_dur >= 1.2 {
                        let clash = project
                            .video_track
                            .get(jump.after_clip_index)
                            .zip(project.video_track.get(jump.after_clip_index + 1))
                            .is_some_and(|(a, b)| {
                                crate::social::is_chromatic_transition_clash(a, b)
                            });
                        let (kind, dur) = if clash {
                            (kumocut_timeline::TransitionKind::BurnBlack, 0.38)
                        } else {
                            (kumocut_timeline::TransitionKind::Crossfade, 0.45)
                        };
                        if project
                            .add_transition(jump.after_clip_index, kind, dur)
                            .is_ok()
                        {
                            seams_softened += 1;
                        }
                    }
                }
            }
        }
    }

    let audit_after = audit_cut_continuity(project, None)?;
    let after_warnings = count_audit_warnings(&audit_after);

    Ok(DirectorPolishReport {
        before_warnings,
        after_warnings,
        snapped_beats,
        reframed_clips,
        graded_clips,
        seams_softened,
        voice_polish_applied,
        ducking_added,
        audit_after,
    })
}

/// Renders a lightweight watch proxy (`640px` vertical / `960px` landscape, `crf 28`, `24fps`),
/// runs `audit_cut_continuity` against it, and writes `review_pack.json` in `out_dir`.
pub fn director_review_pack(
    project: &TimelineProject,
    out_dir: &Path,
) -> Result<DirectorReviewPackReport, RenderError> {
    fs::create_dir_all(out_dir)?;
    let full_mp4 = out_dir.join("review_full.mp4");
    render_project(
        project,
        &RenderOptions {
            output_path: full_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            preset: "veryfast".to_string(),
            crf: 26,
            target_lufs: Some(-16.0),
            ..Default::default()
        },
    )?;

    let max_w = if project.canvas.height > project.canvas.width {
        640
    } else {
        960
    };
    let proxy_dir = out_dir.join("proxies");
    let ing = ingest_media(
        &full_mp4,
        &proxy_dir,
        &IngestOptions {
            max_width: max_w,
            fps: Some(24.0),
            crf: 28,
            proxy_width: None,
            audio_mp3_preview: false,
        },
    )?;
    let proxy_path = ing.proxy_output.unwrap_or(ing.output);
    let audit = audit_cut_continuity(project, Some(&full_mp4))?;
    let warning_count = count_audit_warnings(&audit);

    let report = DirectorReviewPackReport {
        proxy_path,
        report_json_path: out_dir
            .join("review_pack.json")
            .to_string_lossy()
            .to_string(),
        total_duration_sec: (project.total_duration_sec() * 100.0).round() / 100.0,
        clip_count: project.video_track.len(),
        subtitle_count: project.subtitle_track.len(),
        vector_overlay_count: project.vector_overlays.len(),
        warning_count,
        audio_clipping: audit.audio.as_ref().map(|a| a.clipping_warning),
        audio_too_quiet: audit.audio.as_ref().map(|a| a.too_quiet_warning),
    };

    let json_payload = serde_json::json!({
        "summary": report,
        "audit": audit,
    });
    fs::write(
        out_dir.join("review_pack.json"),
        serde_json::to_string_pretty(&json_payload).unwrap_or_default(),
    )?;

    Ok(report)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectorMasterFinishReport {
    pub genre: String,
    pub before_gate_score: u32,
    pub after_gate_score: u32,
    pub after_pacing_score: u32,
    pub after_mix_score: u32,
    pub subtitles_emphasized: usize,
    pub vector_sfx_added: usize,
    pub climax_stings_added: usize,
    pub speed_ramps_applied: usize,
    pub pacing_clips_adjusted: usize,
    pub j_cuts_applied: usize,
    pub cliffhanger_heartbeat_added: bool,
    pub safe_zones_adjusted: usize,
    pub gate_fixes_applied: usize,
    pub target_lufs: Option<f64>,
    pub steps_applied: Vec<String>,
}

/// 1-click idempotent full-pipeline Master Finish orchestrating keyword emphasis, safe-zone
/// de-confliction, genre-native J-cuts/curves/speed-ramps/vector-foley/climax-stings,
/// cliffhanger heartbeat tension (ShortDrama), audio mix balancing, and Quality Gate self-healing.
pub fn director_master_finish(
    project: &mut TimelineProject,
    genre: DirectorGenre,
    sfx_dir: &Path,
) -> Result<DirectorMasterFinishReport, RenderError> {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let before_gate_score = crate::grade::evaluate_quality_gate(project, None, 0)?.score_0_100;
    let mut steps_applied = Vec::new();
    let mut subtitles_emphasized = 0_usize;
    let mut safe_zones_adjusted = 0_usize;
    let mut j_cuts_applied = 0_usize;
    let vector_sfx_added;
    let mut climax_stings_added = 0_usize;
    let mut speed_ramps_applied = 0_usize;
    let mut pacing_clips_adjusted = 0_usize;
    let mut cliffhanger_heartbeat_added = false;

    // 0.5. Clean ASR artifacts & nudge non-word-timed subtitle starts to speech onsets
    if !project.subtitle_track.is_empty()
        && let Ok(sp) = crate::social::polish_subtitles(project, &[], true)
        && (sp.text_cleaned > 0 || sp.timing_nudged > 0)
    {
        steps_applied.push(format!(
            "polished subtitles (cleaned={}, nudged={})",
            sp.text_cleaned, sp.timing_nudged
        ));
    }

    // 0.75. Rebalance dangling CJK phrase splits & tiny orphan subtitle cues
    if !project.subtitle_track.is_empty() {
        let ph = crate::social::rebalance_subtitle_phrasing(project);
        if ph.cues_rebalanced > 0 {
            steps_applied.push(format!(
                "rebalanced {} subtitle phrasing cue(s)",
                ph.cues_rebalanced
            ));
        }
    }

    // 1. Subtitle keyword emphasis
    if !project.subtitle_track.is_empty() {
        let er = crate::social::emphasize_subtitle_keywords(project, genre, &[]);
        subtitles_emphasized = er.emphasized_count;
        if subtitles_emphasized > 0 {
            steps_applied.push(format!(
                "emphasized {subtitles_emphasized} subtitle keyword(s)"
            ));
        }
    }

    // 2. Safe zones & overlay collision heal
    if !project.vector_overlays.is_empty() {
        let sz = crate::grade::fix_vertical_safe_zones(project);
        safe_zones_adjusted = sz.safe_zone_moved + sz.collisions_resolved;
        if safe_zones_adjusted > 0 {
            steps_applied.push(format!(
                "adjusted {safe_zones_adjusted} overlay safe zone(s)"
            ));
        }
        // 2.5. Snap editorial cards to nearby shot cuts before tactile SFX spotting
        let os = crate::social::snap_overlays_to_cuts(project, 3.2);
        if os.overlays_snapped > 0 {
            steps_applied.push(format!(
                "snapped {} overlay(s) to cut boundaries",
                os.overlays_snapped
            ));
        }
    }

    // 2.75. Soften harsh luminance seams on narrative/contemplative genres only
    if matches!(
        genre,
        DirectorGenre::Documentary
            | DirectorGenre::Vlog
            | DirectorGenre::ExploreVlog
            | DirectorGenre::Explainer
    ) && project.video_track.len() >= 2
        && let Ok(sm) = crate::social::smooth_cut_luminance_seams(project, genre, 52.0)
        && (sm.transitions_added > 0 || sm.brightness_nudged > 0)
    {
        steps_applied.push(format!(
            "smoothed cut seams (transitions={}, brightness={})",
            sm.transitions_added, sm.brightness_nudged
        ));
    }

    // 3. Genre-native craft stack (spot vector SFX BEFORE climax stings so climax frames stay unlocked)
    match genre {
        DirectorGenre::ShortDrama => {
            if project.video_track.len() >= 2
                && project
                    .video_track
                    .iter()
                    .any(|c| !c.mute && c.volume > 0.05)
            {
                let jr = crate::social::apply_dialogue_j_cuts(project, Some(0.35), genre);
                j_cuts_applied = jr.j_cuts_applied;
                if j_cuts_applied > 0 {
                    steps_applied.push(format!("applied {j_cuts_applied} dialogue J-cut(s)"));
                }
            }
            let vr = crate::social::spot_vector_sfx(project, sfx_dir, None, 0.8)?;
            vector_sfx_added = vr.sfx_added;
            if vector_sfx_added > 0 {
                steps_applied.push(format!("spotted {vector_sfx_added} tactile vector SFX"));
            }
            let sr = crate::social::inject_climax_stings(project, sfx_dir, genre, 2, true)?;
            climax_stings_added = sr.stings_added;
            if climax_stings_added > 0 {
                steps_applied.push(format!("injected {climax_stings_added} climax sting(s)"));
            }
            let total_dur = project.total_duration_sec();
            if total_dur >= 6.0
                && !project
                    .sfx_track
                    .iter()
                    .any(|s| s.source.contains("sfx_cinema_heartbeat"))
            {
                fs::create_dir_all(sfx_dir)?;
                let hb_path = sfx_dir.join("sfx_cinema_heartbeat.wav");
                if !hb_path.exists() {
                    kumocut_assets::synthesize_cinema_sfx(sfx_dir)
                        .map_err(|e| RenderError::Probe(e.to_string()))?;
                }
                let at_sec = r2((total_dur - 2.4).max(1.0));
                if project
                    .add_sfx(
                        hb_path.to_string_lossy().as_ref(),
                        at_sec,
                        0.0,
                        0.0,
                        None,
                        -18.5,
                        None,
                    )
                    .is_ok()
                {
                    cliffhanger_heartbeat_added = true;
                    steps_applied.push(format!("added cliffhanger heartbeat @{at_sec:.2}s"));
                }
            }
            for fx in &mut project.effects {
                if let EffectKind::FadeOut { duration_sec } = &mut fx.kind
                    && fx.start_sec + *duration_sec >= total_dur - 0.8
                    && *duration_sec > 0.75
                {
                    *duration_sec = 0.65;
                    fx.start_sec = r2((total_dur - 0.65).max(0.0));
                    steps_applied
                        .push("tightened ShortDrama cliffhanger blackout to 0.65s".to_string());
                }
            }
        }
        DirectorGenre::HypeMontage | DirectorGenre::Tvc => {
            let saved_curve_track = project.video_track.clone();
            let saved_curve_markers = project.markers.clone();
            let pre_curve_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(100);
            let pr = crate::social::shape_pacing_curve(project, "accelerando")?;
            if pr.clips_adjusted > 0 {
                let post_curve_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                    .map(|g| g.score_0_100)
                    .unwrap_or(pre_curve_gate);
                if post_curve_gate >= pre_curve_gate {
                    pacing_clips_adjusted = pr.clips_adjusted;
                    steps_applied.push(format!(
                        "shaped accelerando curve ({pacing_clips_adjusted} clip(s))"
                    ));
                } else {
                    project.video_track = saved_curve_track;
                    project.markers = saved_curve_markers;
                }
            }
            let vr = crate::social::spot_vector_sfx(project, sfx_dir, None, 0.8)?;
            vector_sfx_added = vr.sfx_added;
            if vector_sfx_added > 0 {
                steps_applied.push(format!("spotted {vector_sfx_added} tactile vector SFX"));
            }
            if let Ok(vp) = crate::audit::audit_visual_pacing(project)
                && vp.jump_cut_count > 0
            {
                let saved_pi_track = project.video_track.clone();
                let pre_pi_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                    .map(|g| g.score_0_100)
                    .unwrap_or(100);
                let pi = crate::reframe::auto_punch_in_project(project, 1.14, 0.0);
                if pi.punch_ins_applied > 0 {
                    let post_pi_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                        .map(|g| g.score_0_100)
                        .unwrap_or(pre_pi_gate);
                    if post_pi_gate >= pre_pi_gate {
                        steps_applied.push(format!(
                            "applied {} punch-in cut(s) for same-source pacing",
                            pi.punch_ins_applied
                        ));
                    } else {
                        project.video_track = saved_pi_track;
                    }
                }
            }
            let saved_ramp_track = project.video_track.clone();
            let saved_ramp_markers = project.markers.clone();
            let pre_ramp_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(100);
            let rr = crate::social::apply_choreographed_speed_ramps(project, genre, 3);
            if rr.ramps_applied > 0 {
                let post_ramp_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                    .map(|g| g.score_0_100)
                    .unwrap_or(pre_ramp_gate);
                if post_ramp_gate >= pre_ramp_gate {
                    speed_ramps_applied = rr.ramps_applied;
                    steps_applied.push(format!(
                        "applied {speed_ramps_applied} choreographed speed ramp(s)"
                    ));
                } else {
                    project.video_track = saved_ramp_track;
                    project.markers = saved_ramp_markers;
                }
            }
            let sr = crate::social::inject_climax_stings(project, sfx_dir, genre, 2, true)?;
            climax_stings_added = sr.stings_added;
            if climax_stings_added > 0 {
                steps_applied.push(format!("injected {climax_stings_added} climax sting(s)"));
            }
        }
        DirectorGenre::PodcastClip => {
            let vr = crate::social::spot_vector_sfx(project, sfx_dir, None, 0.8)?;
            vector_sfx_added = vr.sfx_added;
            if vector_sfx_added > 0 {
                steps_applied.push(format!("spotted {vector_sfx_added} tactile vector SFX"));
            }
            let pr = crate::social::shape_pacing_curve(project, "wave")?;
            pacing_clips_adjusted = pr.clips_adjusted;
            if pacing_clips_adjusted > 0 {
                steps_applied.push(format!(
                    "shaped wave curve ({pacing_clips_adjusted} clip(s))"
                ));
            }
            let pr_check = crate::audit::audit_retention_pacing(project, 4.5);
            if pr_check.sfx_coverage_ratio == 0.0
                && pr_check.jl_cut_ratio == 0.0
                && project.video_track.len() >= 3
            {
                let before_sfx = project.sfx_track.len();
                if let Ok(sfx_r) =
                    crate::social::auto_sfx_project(project, sfx_dir, DirectorGenre::Documentary, 1)
                    && sfx_r.added_count > 0
                {
                    for sfx in project.sfx_track.iter_mut().skip(before_sfx) {
                        sfx.volume_db = sfx.volume_db.min(-19.0);
                    }
                    steps_applied.push(format!(
                        "added {} calm podcast cut cue (-19 dB)",
                        sfx_r.added_count
                    ));
                }
            }
        }
        DirectorGenre::Explainer | DirectorGenre::KnowledgeTalk | DirectorGenre::Compare => {
            let vr = crate::social::spot_vector_sfx(project, sfx_dir, None, 0.8)?;
            vector_sfx_added = vr.sfx_added;
            if vector_sfx_added > 0 {
                steps_applied.push(format!("spotted {vector_sfx_added} tactile vector SFX"));
            }
            let pr = crate::social::shape_pacing_curve(project, "wave")?;
            pacing_clips_adjusted = pr.clips_adjusted;
            if pacing_clips_adjusted > 0 {
                steps_applied.push(format!(
                    "shaped wave curve ({pacing_clips_adjusted} clip(s))"
                ));
            }
            let sr = crate::social::inject_climax_stings(project, sfx_dir, genre, 2, true)?;
            climax_stings_added = sr.stings_added;
            if climax_stings_added > 0 {
                steps_applied.push(format!("injected {climax_stings_added} climax sting(s)"));
            }
        }
        DirectorGenre::Documentary | DirectorGenre::Vlog | DirectorGenre::ExploreVlog => {
            let vr = crate::social::spot_vector_sfx(project, sfx_dir, None, 0.8)?;
            vector_sfx_added = vr.sfx_added;
            if vector_sfx_added > 0 {
                steps_applied.push(format!("spotted {vector_sfx_added} tactile vector SFX"));
            }
            let pr = crate::social::shape_pacing_curve(project, "wave")?;
            pacing_clips_adjusted = pr.clips_adjusted;
            if pacing_clips_adjusted > 0 {
                steps_applied.push(format!(
                    "shaped wave curve ({pacing_clips_adjusted} clip(s))"
                ));
            }
            if project.video_track.len() >= 2
                && let Ok(tr) =
                    crate::social::apply_smart_transitions_with_l_cut(project, genre, 4, true, None)
                && tr.transitions_added > 0
            {
                steps_applied.push(format!(
                    "applied {} smart transition(s)",
                    tr.transitions_added
                ));
            }
            let pr_check = crate::audit::audit_retention_pacing(project, 4.5);
            if pr_check.sfx_coverage_ratio == 0.0
                && pr_check.jl_cut_ratio == 0.0
                && project.video_track.len() >= 3
            {
                let before_sfx = project.sfx_track.len();
                if let Ok(sfx_r) = crate::social::auto_sfx_project(project, sfx_dir, genre, 2)
                    && sfx_r.added_count > 0
                {
                    for sfx in project.sfx_track.iter_mut().skip(before_sfx) {
                        sfx.volume_db = sfx.volume_db.min(-17.0);
                    }
                    steps_applied.push(format!(
                        "added {} gentle narrative cut SFX (-17 dB)",
                        sfx_r.added_count
                    ));
                }
            }
        }
    }

    // 3.22. Clean dead-black/dead-white blank slates before framing/color passes (gate-monotonic)
    if !project.video_track.is_empty() {
        let saved_track = project.video_track.clone();
        let saved_tr = project.transitions.clone();
        let saved_fx = project.effects.clone();
        let pre_gate = crate::grade::evaluate_quality_gate(project, None, 0)
            .map(|g| g.score_0_100)
            .unwrap_or(100);
        if let Ok(bf) = crate::social::clean_blank_frames(project)
            && (bf.clips_trimmed + bf.clips_relocated + bf.clips_removed) > 0
        {
            let post_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(pre_gate);
            if post_gate >= pre_gate {
                steps_applied.push(format!(
                    "cleaned blank frames (trimmed={}, relocated={}, removed={}, {}->{})",
                    bf.clips_trimmed,
                    bf.clips_relocated,
                    bf.clips_removed,
                    bf.before_score_0_100,
                    bf.after_score_0_100
                ));
            } else {
                project.video_track = saved_track;
                project.transitions = saved_tr;
                project.effects = saved_fx;
            }
        }
    }

    // 3.25. Upgrade weak/intruded closing shot gently (zero drift, story-locked, idempotent)
    if matches!(
        genre,
        DirectorGenre::PodcastClip
            | DirectorGenre::ExploreVlog
            | DirectorGenre::Documentary
            | DirectorGenre::Explainer
            | DirectorGenre::KnowledgeTalk
            | DirectorGenre::HypeMontage
    ) && project.video_track.len() >= 2
        && let Ok(hero) = crate::social::upgrade_closing_hero_shot(project, 1.8)
        && hero.upgraded
    {
        steps_applied.push("upgraded closing hero shot".to_string());
    }

    // 3.26. Optimize portrait 2-shot dual-face framing & clear opening obstructions (gate-monotonic)
    if matches!(
        genre,
        DirectorGenre::Documentary
            | DirectorGenre::Vlog
            | DirectorGenre::ExploreVlog
            | DirectorGenre::Explainer
            | DirectorGenre::KnowledgeTalk
            | DirectorGenre::PodcastClip
            | DirectorGenre::ShortDrama
    ) && !project.video_track.is_empty()
    {
        let saved_track = project.video_track.clone();
        let saved_markers = project.markers.clone();
        let pre_gate = crate::grade::evaluate_quality_gate(project, None, 0)
            .map(|g| g.score_0_100)
            .unwrap_or(100);
        if let Ok(et) = crate::social::optimize_eyetrace_framing(project)
            && et.clips_optimized > 0
        {
            let post_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(pre_gate);
            if post_gate >= pre_gate {
                steps_applied.push(format!(
                    "optimized eyetrace/2-shot framing ({} clip(s), {}->{})",
                    et.clips_optimized, et.before_score_0_100, et.after_score_0_100
                ));
            } else {
                project.video_track = saved_track;
                project.markers = saved_markers;
            }
        }
    }

    // 3.27. Preserve wide horizontal title/credit cards on portrait canvases via BlurFill (gate-monotonic)
    if project.canvas.height > project.canvas.width && !project.video_track.is_empty() {
        let saved_track = project.video_track.clone();
        let pre_gate = crate::grade::evaluate_quality_gate(project, None, 0)
            .map(|g| g.score_0_100)
            .unwrap_or(100);
        if let Ok(tf) = crate::social::fix_title_framing(project)
            && tf.clips_fixed > 0
        {
            let post_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(pre_gate);
            if post_gate >= pre_gate {
                steps_applied.push(format!(
                    "preserved {} wide title card(s) via BlurFill ({}->{})",
                    tf.clips_fixed, tf.before_score_0_100, tf.after_score_0_100
                ));
            } else {
                project.video_track = saved_track;
            }
        }
    }

    // 3.28. Slip clip handles off burned-in subtitles / lower-third chyrons (zero drift, gate-monotonic)
    if matches!(
        genre,
        DirectorGenre::Documentary
            | DirectorGenre::Vlog
            | DirectorGenre::ExploreVlog
            | DirectorGenre::Explainer
            | DirectorGenre::KnowledgeTalk
            | DirectorGenre::PodcastClip
            | DirectorGenre::ShortDrama
    ) && !project.video_track.is_empty()
    {
        let saved_track = project.video_track.clone();
        let pre_gate = crate::grade::evaluate_quality_gate(project, None, 0)
            .map(|g| g.score_0_100)
            .unwrap_or(100);
        if let Ok(bt) = crate::social::clean_baked_text_windows(project, 3)
            && bt.clips_cleaned > 0
        {
            let post_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(pre_gate);
            if post_gate >= pre_gate {
                steps_applied.push(format!(
                    "cleaned {} baked-text clip window(s) ({}->{})",
                    bt.clips_cleaned, bt.before_score_0_100, bt.after_score_0_100
                ));
            } else {
                project.video_track = saved_track;
            }
        }
    }

    // 3.30. Slip clip handles past internal flash heads/tails (zero drift, portrait dynamic recenter, gate-monotonic)
    if matches!(
        genre,
        DirectorGenre::Documentary
            | DirectorGenre::Vlog
            | DirectorGenre::ExploreVlog
            | DirectorGenre::Explainer
            | DirectorGenre::KnowledgeTalk
            | DirectorGenre::PodcastClip
            | DirectorGenre::ShortDrama
    ) && !project.video_track.is_empty()
    {
        let saved_track = project.video_track.clone();
        let saved_subs = project.subtitle_track.clone();
        let pre_gate = crate::grade::evaluate_quality_gate(project, None, 0)
            .map(|g| g.score_0_100)
            .unwrap_or(100);
        if let Ok(sb) = crate::social::clean_shot_boundaries(project, 0.24)
            && sb.clips_slipped > 0
        {
            let post_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(pre_gate);
            if post_gate >= pre_gate {
                steps_applied.push(format!(
                    "cleaned {} shot-boundary flash head/tail(s) (portrait_recentered={})",
                    sb.clips_slipped, sb.portrait_recentered
                ));
            } else {
                project.video_track = saved_track;
                project.subtitle_track = saved_subs;
            }
        }
    }

    // 3.305. Snap mid-word dialogue heads, tails, and abrupt outros to clean silence valleys (gate-monotonic)
    if !project.video_track.is_empty() {
        let saved_track = project.video_track.clone();
        let saved_subs = project.subtitle_track.clone();
        let saved_bgm = project.bgm_track.clone();
        let saved_fx = project.effects.clone();
        let saved_tr = project.transitions.clone();
        let saved_markers = project.markers.clone();
        let pre_gate = crate::grade::evaluate_quality_gate(project, None, 0)
            .map(|g| g.score_0_100)
            .unwrap_or(100);
        if let Ok(sc) = crate::social::clean_speech_cuts(project)
            && (sc.heads_cleaned + sc.tails_cleaned + sc.outro_cleaned) > 0
        {
            let post_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(pre_gate);
            if post_gate >= pre_gate {
                steps_applied.push(format!(
                    "cleaned speech cuts (heads={}, tails={}, outro={}, {}->{})",
                    sc.heads_cleaned,
                    sc.tails_cleaned,
                    sc.outro_cleaned,
                    sc.before_score_0_100,
                    sc.after_score_0_100
                ));
            } else {
                project.video_track = saved_track;
                project.subtitle_track = saved_subs;
                project.bgm_track = saved_bgm;
                project.effects = saved_fx;
                project.transitions = saved_tr;
                project.markers = saved_markers;
            }
        }
    }

    // 3.307. Trim colliding J-cut / L-cut simultaneous speech overlaps (gate-monotonic)
    if project.video_track.len() >= 2 {
        let saved_track = project.video_track.clone();
        let pre_gate = crate::grade::evaluate_quality_gate(project, None, 0)
            .map(|g| g.score_0_100)
            .unwrap_or(100);
        if let Ok(ov) = crate::social::clean_dialogue_overlaps(project)
            && (ov.j_cuts_trimmed + ov.l_cuts_trimmed) > 0
        {
            let post_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(pre_gate);
            if post_gate >= pre_gate {
                steps_applied.push(format!(
                    "trimmed dialogue overlaps (j={}, l={}, {}->{})",
                    ov.j_cuts_trimmed,
                    ov.l_cuts_trimmed,
                    ov.before_score_0_100,
                    ov.after_score_0_100
                ));
            } else {
                project.video_track = saved_track;
            }
        }
    }

    // 3.31. Heal subtitle hygiene (ASR bracket noise, double subtitles, glare-aware lower-third scrim)
    if !project.subtitle_track.is_empty() {
        let saved_subs = project.subtitle_track.clone();
        let saved_scrim = project.subtitle_scrim;
        let pre_gate = crate::grade::evaluate_quality_gate(project, None, 0)
            .map(|g| g.score_0_100)
            .unwrap_or(100);
        if let Ok(hyg) = crate::social::heal_subtitle_hygiene(project)
            && (hyg.texts_cleaned > 0
                || hyg.duplicate_subs_suppressed > 0
                || hyg.narration_subs_lifted > 0
                || hyg.scrim_enabled)
        {
            let post_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(pre_gate);
            if post_gate >= pre_gate {
                steps_applied.push(format!(
                    "healed subtitle hygiene (cleaned={}, suppressed={}, lifted={}, scrim={}, {}->{})",
                    hyg.texts_cleaned,
                    hyg.duplicate_subs_suppressed,
                    hyg.narration_subs_lifted,
                    hyg.scrim_enabled,
                    hyg.before_score_0_100,
                    hyg.after_score_0_100
                ));
            } else {
                project.subtitle_track = saved_subs;
                project.subtitle_scrim = saved_scrim;
            }
        }
    }

    // 3.32. Harmonize multi-camera exposure & saturation (low-key-safe, gate-monotonic)
    if project.video_track.len() >= 2 {
        let saved_track = project.video_track.clone();
        let pre_gate = crate::grade::evaluate_quality_gate(project, None, 0)
            .map(|g| g.score_0_100)
            .unwrap_or(100);
        if let Ok(cm) = crate::social::match_shot_color_consistency(project, 0.65)
            && cm.clips_adjusted > 0
        {
            let post_gate = crate::grade::evaluate_quality_gate(project, None, 0)
                .map(|g| g.score_0_100)
                .unwrap_or(pre_gate);
            if post_gate >= pre_gate {
                steps_applied.push(format!(
                    "matched color consistency ({} clip(s), {}->{})",
                    cm.clips_adjusted, cm.before_score_0_100, cm.after_score_0_100
                ));
            } else {
                project.video_track = saved_track;
            }
        }
    }

    // 3.35. Rebalance genre transitions (upgrade chromatic crossfade clashes to BurnBlack, enforce restraint)
    if !project.transitions.is_empty()
        && let Ok(tr_rep) = crate::social::rebalance_genre_transitions(project, genre)
        && (tr_rep.upgraded_to_burn_black + tr_rep.durations_clamped + tr_rep.removed_excess) > 0
    {
        steps_applied.push(format!(
            "rebalanced transitions (burn_black={}, clamped={}, removed={})",
            tr_rep.upgraded_to_burn_black, tr_rep.durations_clamped, tr_rep.removed_excess
        ));
    }

    // 3.4. Add gentle velvet-black outro breathing hold on ExploreVlog (idempotent via marker)
    if genre == DirectorGenre::ExploreVlog
        && project.video_track.len() >= 2
        && let Ok(hold) = crate::social::apply_outro_breathing_hold(project, 0.55, 1.1)
        && hold.applied
    {
        steps_applied.push(format!(
            "applied outro breathing hold (+{:.2}s)",
            hold.hold_added_sec
        ));
    }

    // 3.5. Re-lock ChapterBars & editorial overlays to post-transition/post-curve shot cuts
    if !project.vector_overlays.is_empty() {
        let ch_info = project.vector_overlays.iter().find_map(|v| match &v.kind {
            VectorOverlayKind::ChapterBar {
                chapters,
                accent_color,
                ..
            } if !chapters.is_empty() => Some((chapters.clone(), accent_color.clone())),
            _ => None,
        });
        let has_progress = project
            .vector_overlays
            .iter()
            .any(|v| matches!(v.kind, VectorOverlayKind::ProgressTracker { .. }));
        if let Some((ch_list, ch_accent)) = ch_info
            && crate::social::build_chapter_cards(
                project,
                Some(&ch_list.join("\n")),
                has_progress,
                Some(&ch_accent),
            )
            .is_ok()
        {
            steps_applied.push("re-aligned ChapterBar steps to semantic act cuts".to_string());
        }
        let post_snap = crate::social::snap_overlays_to_cuts(project, 3.2);
        if post_snap.overlays_snapped > 0 {
            steps_applied.push(format!(
                "re-snapped {} overlay(s) after transitions/pacing curves",
                post_snap.overlays_snapped
            ));
        }
        if let Ok(dg) = crate::social::reposition_overlays_for_subject(project)
            && dg.overlays_moved > 0
        {
            steps_applied.push(format!(
                "repositioned {} overlay(s) off busy subjects",
                dg.overlays_moved
            ));
        }
    }

    // 4. Master audio balance (also persists target_lufs) + Quality Gate self-heal
    let mix_fix = crate::grade::auto_balance_audio_mix(project, genre)?;
    steps_applied.extend(mix_fix.fixes_applied);
    let gate_fix = crate::grade::auto_fix_quality_gate(project, false)?;
    let gate_fixes_applied = gate_fix.fixes_applied.len();
    if gate_fixes_applied > 0 {
        steps_applied.push(format!(
            "quality gate auto-fix applied {gate_fixes_applied} fix(es)"
        ));
    }

    let after_gate_score = crate::grade::evaluate_quality_gate(project, None, 0)?.score_0_100;
    let after_pacing_score =
        crate::audit::audit_retention_pacing(project, 4.5).retention_score_0_100;
    let after_mix_score =
        crate::audit::audit_audio_mix_balance(project, None, Some(genre))?.mix_score_0_100;

    Ok(DirectorMasterFinishReport {
        genre: genre.as_str().to_string(),
        before_gate_score,
        after_gate_score,
        after_pacing_score,
        after_mix_score,
        subtitles_emphasized,
        vector_sfx_added,
        climax_stings_added,
        speed_ramps_applied,
        pacing_clips_adjusted,
        j_cuts_applied,
        cliffhanger_heartbeat_added,
        safe_zones_adjusted,
        gate_fixes_applied,
        target_lufs: project.target_lufs,
        steps_applied,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SocialDeliveryPackReport {
    pub out_dir: String,
    pub genre: String,
    pub publish_grade: String,
    pub publish_ready: bool,
    pub overall_score_0_100: u32,
    pub manifest_json: String,
    pub metadata_md: String,
    pub thumbnail_png: String,
    pub srt_path: Option<String>,
    pub vtt_path: Option<String>,
    pub chapters_path: String,
    pub suggested_titles: Vec<String>,
    pub hashtags: Vec<String>,
    pub files_written: usize,
}

/// Builds a local zero-network social delivery pack: publish-readiness scorecard,
/// SRT/VTT/chapters, genre-matched poster thumbnail, bilingual title suggestions & hashtags.
pub fn build_social_delivery_pack(
    project: &TimelineProject,
    out_dir: &Path,
    rendered_video: Option<&Path>,
    genre: DirectorGenre,
) -> Result<SocialDeliveryPackReport, RenderError> {
    fs::create_dir_all(out_dir)?;
    let ready = crate::grade::audit_publish_readiness(project, rendered_video, Some(genre))?;

    let mut files_written = 0_usize;
    let srt_path = if !project.subtitle_track.is_empty() {
        let p = out_dir.join("subtitles.srt");
        fs::write(&p, kumocut_timeline::export_srt(project))?;
        files_written += 1;
        Some(p.to_string_lossy().to_string())
    } else {
        None
    };
    let vtt_path = if !project.subtitle_track.is_empty() {
        let p = out_dir.join("subtitles.vtt");
        fs::write(&p, kumocut_timeline::export_vtt(project))?;
        files_written += 1;
        Some(p.to_string_lossy().to_string())
    } else {
        None
    };
    let chapters_text = kumocut_timeline::export_chapters_text(project);
    let chapters_file = out_dir.join("chapters.txt");
    fs::write(&chapters_file, &chapters_text)?;
    files_written += 1;

    // Derive headline from opening HookTitleCard / LowerThird / project name
    let headline = project
        .vector_overlays
        .iter()
        .find_map(|ov| match &ov.kind {
            VectorOverlayKind::HookTitleCard { headline, .. } if !headline.trim().is_empty() => {
                Some(headline.trim().to_string())
            }
            VectorOverlayKind::LowerThird { title, .. } if !title.trim().is_empty() => {
                Some(title.trim().to_string())
            }
            _ => None,
        })
        .unwrap_or_else(|| project.name.clone());

    let is_vert = project.canvas.height > project.canvas.width;
    let (tw, th) = if is_vert { (720, 1280) } else { (1280, 720) };
    let layout = match genre {
        DirectorGenre::ShortDrama | DirectorGenre::HypeMontage => {
            crate::thumbnail::ThumbnailLayout::Center
        }
        DirectorGenre::Documentary | DirectorGenre::ExploreVlog => {
            crate::thumbnail::ThumbnailLayout::BottomLeft
        }
        _ => crate::thumbnail::ThumbnailLayout::BottomCenter,
    };
    let thumb_file = out_dir.join("thumbnail_poster.png");
    crate::thumbnail::render_project_thumbnail_poster_with_layout(
        project,
        &thumb_file,
        &headline,
        &format!("{} · GRADE {}", genre.label_zh(), ready.grade),
        "KUMOCUT",
        "#F59E0B",
        tw,
        th,
        3,
        layout,
    )?;
    files_written += 1;

    let (genre_en, genre_tags) = match genre {
        DirectorGenre::ShortDrama => ("Short Drama", vec!["#短剧", "#竖屏剧", "#ShortDrama"]),
        DirectorGenre::HypeMontage => ("Highlight Reel", vec!["#混剪", "#高燃卡点", "#Reel"]),
        DirectorGenre::Explainer => ("Explainer", vec!["#科技解析", "#知识分享", "#Explainer"]),
        DirectorGenre::Documentary => ("Documentary", vec!["#纪录片", "#人文影像", "#Documentary"]),
        DirectorGenre::ExploreVlog => (
            "Explore Vlog",
            vec!["#探索纪实", "#旅行Vlog", "#ExploreVlog"],
        ),
        DirectorGenre::PodcastClip => ("Podcast Clip", vec!["#播客切片", "#金句", "#Podcast"]),
        DirectorGenre::KnowledgeTalk => ("Knowledge Talk", vec!["#科普", "#干货", "#Creator"]),
        DirectorGenre::Tvc => ("Commercial Spot", vec!["#广告片", "#TVC", "#Film"]),
        DirectorGenre::Compare => ("Comparison", vec!["#测评对比", "#横评", "#Review"]),
        DirectorGenre::Vlog => ("Vlog", vec!["#日常Vlog", "#摄影", "#Vlog"]),
    };
    let suggested_titles = vec![
        format!("{headline} | {}", genre.label_zh()),
        format!("{headline} — {genre_en} (KumoCut Master)"),
        format!(
            "这才是真正的{headline} · {:.0}秒精华版",
            project.total_duration_sec().max(1.0)
        ),
    ];
    let mut hashtags: Vec<String> = vec![
        "#KumoCut".to_string(),
        "#AI剪辑".to_string(),
        "#VideoEditing".to_string(),
    ];
    for t in genre_tags {
        hashtags.push(t.to_string());
    }

    let md_file = out_dir.join("metadata_cn_en.md");
    let mut md = String::new();
    md.push_str(&format!("# Delivery Pack — {headline}\n\n"));
    md.push_str(&format!(
        "- **Genre**: `{}` ({})\n- **Publish Grade**: **{}** ({}/100, ready={})\n",
        genre.as_str(),
        genre.label_zh(),
        ready.grade,
        ready.overall_score_0_100,
        ready.publish_ready
    ));
    md.push_str(&format!(
        "- **4-Pillar Scorecard**: Gate `{}` · Pacing `{}` · Mix `{}` · Readability `{}`\n",
        ready.gate_score_0_100,
        ready.pacing_score_0_100,
        ready.mix_score_0_100,
        ready.readability_score_0_100
    ));
    md.push_str(&format!(
        "- **Audio EBU R128**: LUFS `{:?}` · True Peak `{:?}` dBTP (target `{:.1}`)\n\n",
        ready.integrated_lufs, ready.true_peak_dbtp, ready.target_lufs
    ));
    md.push_str("## Suggested Titles (CN / EN)\n");
    for (i, t) in suggested_titles.iter().enumerate() {
        md.push_str(&format!("{}. {t}\n", i + 1));
    }
    md.push_str("\n## Hashtags\n");
    md.push_str(&hashtags.join(" "));
    md.push_str("\n\n## Chapters\n");
    if chapters_text.trim().is_empty() {
        md.push_str("00:00 Intro\n");
    } else {
        md.push_str(&chapters_text);
        if !chapters_text.ends_with('\n') {
            md.push('\n');
        }
    }
    fs::write(&md_file, md)?;
    files_written += 1;

    let manifest_file = out_dir.join("delivery_manifest.json");
    let report = SocialDeliveryPackReport {
        out_dir: out_dir.to_string_lossy().to_string(),
        genre: genre.as_str().to_string(),
        publish_grade: ready.grade,
        publish_ready: ready.publish_ready,
        overall_score_0_100: ready.overall_score_0_100,
        manifest_json: manifest_file.to_string_lossy().to_string(),
        metadata_md: md_file.to_string_lossy().to_string(),
        thumbnail_png: thumb_file.to_string_lossy().to_string(),
        srt_path,
        vtt_path,
        chapters_path: chapters_file.to_string_lossy().to_string(),
        suggested_titles,
        hashtags,
        files_written: files_written + 1,
    };
    fs::write(&manifest_file, serde_json::to_string_pretty(&report)?)?;
    Ok(report)
}
