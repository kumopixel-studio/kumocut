use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use kumocut_timeline::{
    SubtitleAnimation, SubtitlePosition, SubtitleStyle, TimedWord, TimelineProject, VideoClip,
    effective_transition_overlap_sec,
};

use crate::asr::AsrTranscript;
use crate::ffmpeg::RenderError;

const DEFAULT_ZH_FILLERS: &[&str] = &[
    "嗯",
    "啊",
    "呃",
    "额",
    "那个",
    "就是",
    "就是说",
    "然后",
    "然后呢",
    "对吧",
    "其实吧",
    "怎么说呢",
    "这个",
    "嗯嗯",
    "啊啊",
];

const DEFAULT_EN_FILLERS: &[&str] = &[
    "um",
    "uh",
    "er",
    "ah",
    "uhh",
    "umm",
    "hmm",
    "like",
    "you know",
    "i mean",
    "sort of",
    "kind of",
    "basically",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    Word,
    Pause,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptToken {
    pub id: usize,
    pub kind: TokenKind,
    pub text: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub clip_index: usize,
    pub source_start_sec: f64,
    pub source_end_sec: f64,
    #[serde(default)]
    pub is_filler: bool,
    #[serde(default = "default_true")]
    pub keep: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditableTranscript {
    pub tokens: Vec<TranscriptToken>,
    pub filler_count: usize,
    pub long_pause_count: usize,
    pub total_duration_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextEditOptions {
    #[serde(default = "default_true")]
    pub remove_fillers: bool,
    /// Compress pauses longer than this threshold down to `breath_pad_sec` (None = leave pauses alone).
    #[serde(default = "default_max_pause")]
    pub max_pause_sec: Option<f64>,
    /// Natural breathing room retained when compressing long pauses ("紧而不喘", default `0.14s`).
    #[serde(default = "default_breath_pad")]
    pub breath_pad_sec: f64,
    #[serde(default)]
    pub delete_ids: Vec<usize>,
    #[serde(default)]
    pub keep_ids: Vec<usize>,
    /// Optional explicit Paper Edit ordering by token ID.
    #[serde(default)]
    pub reorder_ids: Vec<usize>,
    /// Tiny audio lag overlap (`0.025s`) at internal vocal splice points to avoid waveform clicks.
    #[serde(default = "default_micro_overlap")]
    pub micro_overlap_sec: f64,
    #[serde(default)]
    pub extra_fillers: Vec<String>,
}

fn default_max_pause() -> Option<f64> {
    Some(0.40)
}
fn default_breath_pad() -> f64 {
    0.14
}
fn default_micro_overlap() -> f64 {
    0.025
}

impl Default for TextEditOptions {
    fn default() -> Self {
        Self {
            remove_fillers: true,
            max_pause_sec: default_max_pause(),
            breath_pad_sec: default_breath_pad(),
            delete_ids: Vec::new(),
            keep_ids: Vec::new(),
            reorder_ids: Vec::new(),
            micro_overlap_sec: default_micro_overlap(),
            extra_fillers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextEditReport {
    pub original_duration_sec: f64,
    pub edited_duration_sec: f64,
    pub saved_sec: f64,
    pub fillers_removed: usize,
    pub pauses_trimmed: usize,
    pub clips_created: usize,
    pub subtitles_rebuilt: usize,
}

/// Returns true if a spoken token matches common Chinese or English filler words/phrases.
pub fn is_filler_word(raw: &str, extra: &[String]) -> bool {
    let cleaned = raw
        .trim()
        .trim_matches(|c: char| {
            c.is_ascii_punctuation()
                || matches!(
                    c,
                    '，' | '。' | '！' | '？' | '、' | '；' | '：' | '（' | '）' | '(' | ')' | '…'
                )
        })
        .to_lowercase();
    if cleaned.is_empty() {
        return false;
    }
    if DEFAULT_ZH_FILLERS.contains(&cleaned.as_str()) {
        return true;
    }
    if DEFAULT_EN_FILLERS.contains(&cleaned.as_str()) {
        return true;
    }
    extra.iter().any(|f| f.trim().to_lowercase() == cleaned)
}

struct ClipTimelineMap {
    clip_index: usize,
    tl_start: f64,
    tl_end: f64,
    src_in: f64,
    src_out: f64,
    speed: f64,
}

fn build_clip_maps(project: &TimelineProject) -> Vec<ClipTimelineMap> {
    let mut maps = Vec::with_capacity(project.video_track.len());
    let mut cursor = 0.0_f64;
    for (i, clip) in project.video_track.iter().enumerate() {
        let dur = clip.duration_sec();
        if i > 0
            && let Some(tr) = project
                .transitions
                .iter()
                .find(|t| t.after_clip_index == i - 1)
        {
            let left_dur = project.video_track[i - 1].duration_sec();
            cursor -= effective_transition_overlap_sec(left_dur, dur, tr.duration_sec);
            cursor = cursor.max(0.0);
        }
        maps.push(ClipTimelineMap {
            clip_index: i,
            tl_start: cursor,
            tl_end: cursor + dur,
            src_in: clip.in_sec,
            src_out: clip.out_sec,
            speed: clip.effective_speed(),
        });
        cursor += dur;
    }
    maps
}

fn map_timeline_time(maps: &[ClipTimelineMap], tl_t: f64) -> (usize, f64) {
    if maps.is_empty() {
        return (0, tl_t.max(0.0));
    }
    for m in maps {
        if tl_t >= m.tl_start - 1e-4 && tl_t <= m.tl_end + 1e-4 {
            let local = (tl_t - m.tl_start).max(0.0);
            let src = (m.src_in + local * m.speed).clamp(m.src_in, m.src_out);
            return (m.clip_index, round3(src));
        }
    }
    let last = maps.last().unwrap();
    let local = (tl_t - last.tl_start).clamp(0.0, (last.tl_end - last.tl_start).max(0.0));
    (
        last.clip_index,
        round3((last.src_in + local * last.speed).clamp(last.src_in, last.src_out)),
    )
}

/// Builds an editable word + pause transcript mapped precisely to `project.video_track` source timestamps.
pub fn build_editable_transcript(
    project: &TimelineProject,
    asr: &AsrTranscript,
    min_pause_sec: f64,
) -> EditableTranscript {
    let mut raw_words: Vec<(f64, f64, String)> = Vec::new();
    for seg in &asr.segments {
        if !seg.words.is_empty() {
            for w in &seg.words {
                let txt = w.word.trim();
                if !txt.is_empty() && w.end_sec > w.start_sec {
                    raw_words.push((w.start_sec, w.end_sec, txt.to_string()));
                }
            }
        } else if !seg.text.trim().is_empty() && seg.end_sec > seg.start_sec {
            raw_words.push((seg.start_sec, seg.end_sec, seg.text.trim().to_string()));
        }
    }
    build_tokens_from_spans(project, raw_words, min_pause_sec.max(0.08))
}

/// Convenience helper building an editable transcript directly from `project.subtitle_track`
/// (uses exact `TimedWord`s when available; falls back to whole cues otherwise).
pub fn build_editable_transcript_from_subtitles(
    project: &TimelineProject,
    min_pause_sec: f64,
) -> EditableTranscript {
    let mut raw_words: Vec<(f64, f64, String)> = Vec::new();
    for sub in &project.subtitle_track {
        if !sub.words.is_empty() {
            for w in &sub.words {
                let txt = w.text.trim();
                if !txt.is_empty() && w.end_sec > w.start_sec {
                    raw_words.push((w.start_sec, w.end_sec, txt.to_string()));
                }
            }
        } else if !sub.text.trim().is_empty() && sub.end_sec > sub.start_sec {
            raw_words.push((sub.start_sec, sub.end_sec, sub.text.trim().to_string()));
        }
    }
    build_tokens_from_spans(project, raw_words, min_pause_sec.max(0.08))
}

fn build_tokens_from_spans(
    project: &TimelineProject,
    mut raw_words: Vec<(f64, f64, String)>,
    min_pause_sec: f64,
) -> EditableTranscript {
    raw_words.sort_by(|a, b| a.0.total_cmp(&b.0));
    let maps = build_clip_maps(project);
    let total_dur = project.total_duration_sec();
    let mut tokens: Vec<TranscriptToken> = Vec::new();
    let mut filler_count = 0_usize;
    let mut long_pause_count = 0_usize;
    let mut prev_end = 0.0_f64;

    for (st, en, text) in raw_words {
        let gap = st - prev_end;
        if gap >= min_pause_sec && st > prev_end + 0.01 {
            let (c_idx, s_st) = map_timeline_time(&maps, prev_end);
            let (_, s_en) = map_timeline_time(&maps, st);
            long_pause_count += 1;
            tokens.push(TranscriptToken {
                id: tokens.len(),
                kind: TokenKind::Pause,
                text: format!("[停顿 {:.2}s]", gap),
                start_sec: round3(prev_end),
                end_sec: round3(st),
                clip_index: c_idx,
                source_start_sec: s_st,
                source_end_sec: s_en.max(s_st + 0.02),
                is_filler: false,
                keep: true,
            });
        }
        let filler = is_filler_word(&text, &[]);
        if filler {
            filler_count += 1;
        }
        let (c_idx, s_st) = map_timeline_time(&maps, st);
        let (_, s_en) = map_timeline_time(&maps, en);
        tokens.push(TranscriptToken {
            id: tokens.len(),
            kind: TokenKind::Word,
            text,
            start_sec: round3(st),
            end_sec: round3(en),
            clip_index: c_idx,
            source_start_sec: s_st,
            source_end_sec: s_en.max(s_st + 0.04),
            is_filler: filler,
            keep: true,
        });
        prev_end = prev_end.max(en);
    }

    if total_dur > prev_end + min_pause_sec {
        let gap = total_dur - prev_end;
        let (c_idx, s_st) = map_timeline_time(&maps, prev_end);
        let (_, s_en) = map_timeline_time(&maps, total_dur);
        long_pause_count += 1;
        tokens.push(TranscriptToken {
            id: tokens.len(),
            kind: TokenKind::Pause,
            text: format!("[停顿 {:.2}s]", gap),
            start_sec: round3(prev_end),
            end_sec: round3(total_dur),
            clip_index: c_idx,
            source_start_sec: s_st,
            source_end_sec: s_en.max(s_st + 0.02),
            is_filler: false,
            keep: true,
        });
    }

    EditableTranscript {
        tokens,
        filler_count,
        long_pause_count,
        total_duration_sec: round3(total_dur),
    }
}

#[derive(Debug, Clone)]
struct KeptSpan {
    clip_index: usize,
    src_start: f64,
    src_end: f64,
    word_text: Option<String>,
}

/// Applies Descript/Premiere-style text edits directly onto `project.video_track` and rebuilds
/// `project.subtitle_track` with millisecond-accurate remapped `TimedWord`s.
pub fn apply_text_edits(
    project: &mut TimelineProject,
    transcript: &EditableTranscript,
    opts: &TextEditOptions,
) -> Result<TextEditReport, RenderError> {
    if project.video_track.is_empty() {
        return Err(RenderError::Timeline(
            "cannot apply text edits to an empty video_track".to_string(),
        ));
    }
    let original_dur = project.total_duration_sec();
    let delete_set: HashSet<usize> = opts.delete_ids.iter().copied().collect();
    let keep_only_set: Option<HashSet<usize>> = if opts.keep_ids.is_empty() {
        None
    } else {
        Some(opts.keep_ids.iter().copied().collect())
    };
    let by_id: BTreeMap<usize, &TranscriptToken> =
        transcript.tokens.iter().map(|t| (t.id, t)).collect();

    let ordered_tokens: Vec<&TranscriptToken> = if !opts.reorder_ids.is_empty() {
        opts.reorder_ids
            .iter()
            .filter_map(|id| by_id.get(id).copied())
            .collect()
    } else {
        transcript.tokens.iter().collect()
    };

    let mut fillers_removed = 0_usize;
    let mut pauses_trimmed = 0_usize;
    let mut raw_spans: Vec<KeptSpan> = Vec::new();
    let breath_pad = opts.breath_pad_sec.clamp(0.0, 1.0);

    for (ord_idx, tok) in ordered_tokens.iter().enumerate() {
        let tok = *tok;
        if delete_set.contains(&tok.id) {
            if tok.kind == TokenKind::Word && tok.is_filler {
                fillers_removed += 1;
            }
            continue;
        }
        if let Some(ref only) = keep_only_set
            && !only.contains(&tok.id)
        {
            continue;
        }
        if !tok.keep {
            continue;
        }

        let Some(orig_clip) = project.video_track.get(tok.clip_index) else {
            continue;
        };
        let speed = orig_clip.effective_speed();
        let src_dur = (tok.source_end_sec - tok.source_start_sec).max(0.0);

        match tok.kind {
            TokenKind::Word => {
                let extra_match = is_filler_word(&tok.text, &opts.extra_fillers);
                if opts.remove_fillers && (tok.is_filler || extra_match) {
                    fillers_removed += 1;
                    continue;
                }
                if src_dur > 0.01 {
                    raw_spans.push(KeptSpan {
                        clip_index: tok.clip_index,
                        src_start: tok.source_start_sec,
                        src_end: tok.source_end_sec,
                        word_text: Some(tok.text.clone()),
                    });
                }
            }
            TokenKind::Pause => {
                let tl_dur = src_dur / speed;
                if let Some(max_p) = opts.max_pause_sec
                    && tl_dur > max_p
                {
                    pauses_trimmed += 1;
                    let keep_src = (breath_pad * speed).min(src_dur);
                    if keep_src > 0.02 {
                        let is_leading = raw_spans.is_empty();
                        let has_later_word = ordered_tokens[ord_idx + 1..].iter().any(|nt| {
                            nt.kind == TokenKind::Word
                                && nt.keep
                                && !delete_set.contains(&nt.id)
                                && keep_only_set.as_ref().is_none_or(|o| o.contains(&nt.id))
                                && !(opts.remove_fillers
                                    && (nt.is_filler
                                        || is_filler_word(&nt.text, &opts.extra_fillers)))
                        });
                        if is_leading {
                            // Keep only tail right before speech starts (avoid stray tiny head clip).
                            raw_spans.push(KeptSpan {
                                clip_index: tok.clip_index,
                                src_start: (tok.source_end_sec - keep_src)
                                    .max(tok.source_start_sec),
                                src_end: tok.source_end_sec,
                                word_text: None,
                            });
                        } else if !has_later_word {
                            // Keep only head right after speech ends.
                            raw_spans.push(KeptSpan {
                                clip_index: tok.clip_index,
                                src_start: tok.source_start_sec,
                                src_end: (tok.source_start_sec + keep_src).min(tok.source_end_sec),
                                word_text: None,
                            });
                        } else {
                            // Interior pause: split gently across tail/head of adjacent spoken words.
                            let half = keep_src * 0.5;
                            raw_spans.push(KeptSpan {
                                clip_index: tok.clip_index,
                                src_start: tok.source_start_sec,
                                src_end: (tok.source_start_sec + half).min(tok.source_end_sec),
                                word_text: None,
                            });
                            if keep_src > half + 0.01 {
                                raw_spans.push(KeptSpan {
                                    clip_index: tok.clip_index,
                                    src_start: (tok.source_end_sec - (keep_src - half))
                                        .max(tok.source_start_sec + half),
                                    src_end: tok.source_end_sec,
                                    word_text: None,
                                });
                            }
                        }
                    }
                } else if src_dur > 0.01 {
                    raw_spans.push(KeptSpan {
                        clip_index: tok.clip_index,
                        src_start: tok.source_start_sec,
                        src_end: tok.source_end_sec,
                        word_text: None,
                    });
                }
            }
        }
    }

    if raw_spans.is_empty() {
        return Err(RenderError::Timeline(
            "text edits would remove every clip from the timeline".to_string(),
        ));
    }

    // Merge adjacent contiguous spans belonging to the same source clip (within 0.04s)
    // and track exact remapped word timings in the new output timeline.
    struct MergedClip {
        clip_index: usize,
        src_start: f64,
        src_end: f64,
    }
    let mut merged: Vec<MergedClip> = Vec::new();
    let mut remapped_words: Vec<TimedWord> = Vec::new();
    let mut out_cursor = 0.0_f64;

    for sp in raw_spans {
        let orig_clip = &project.video_track[sp.clip_index];
        let speed = orig_clip.effective_speed();
        let dur_tl = ((sp.src_end - sp.src_start) / speed).max(0.0);
        let word_start = out_cursor;
        let word_end = out_cursor + dur_tl;

        if let Some(last) = merged.last_mut()
            && last.clip_index == sp.clip_index
            && sp.src_start >= last.src_end - 0.02
            && (sp.src_start - last.src_end).abs() <= 0.04
        {
            last.src_end = last.src_end.max(sp.src_end);
        } else {
            merged.push(MergedClip {
                clip_index: sp.clip_index,
                src_start: sp.src_start,
                src_end: sp.src_end,
            });
        }

        if let Some(text) = sp.word_text {
            remapped_words.push(TimedWord {
                text,
                start_sec: round3(word_start),
                end_sec: round3(word_end.max(word_start + 0.04)),
                confidence: Some(1.0),
                is_filler: false,
            });
        }
        out_cursor = word_end;
    }

    // Rebuild video_track preserving per-clip grading, framing, motion, and volume.
    let old_clips = project.video_track.clone();
    let mut new_clips: Vec<VideoClip> = Vec::with_capacity(merged.len());
    for (i, mc) in merged.iter().enumerate() {
        let mut c = old_clips[mc.clip_index].clone();
        c.id = format!("v{}", i + 1);
        c.in_sec = round3(mc.src_start);
        c.out_sec = round3(mc.src_end.max(mc.src_start + 0.05));
        c.audio_lead_sec = 0.0;
        // Subtle L-cut vocal overlap at internal splices softens abrupt waveform clicks.
        c.audio_lag_sec = if i + 1 < merged.len() {
            opts.micro_overlap_sec.clamp(0.0, 0.08)
        } else {
            0.0
        };
        new_clips.push(c);
    }

    let prev_anim = project
        .subtitle_track
        .first()
        .map(|s| s.animation)
        .unwrap_or(SubtitleAnimation::KaraokePop);
    let prev_style = project
        .subtitle_track
        .first()
        .map(|s| s.style)
        .unwrap_or(SubtitleStyle::Default);
    let prev_pos = project
        .subtitle_track
        .first()
        .map(|s| s.position)
        .unwrap_or(SubtitlePosition::Bottom);

    project.video_track = new_clips;
    project
        .next_id_counters
        .insert("v".to_string(), project.video_track.len() as u32);
    project.transitions.clear();
    project.subtitle_track.clear();

    // Rebuild crisp subtitles from remapped `TimedWord`s.
    let prefer_cjk = remapped_words.iter().any(|w| {
        w.text
            .chars()
            .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
    });
    let max_units = if project.canvas.height > project.canvas.width {
        13.0
    } else if prefer_cjk {
        16.0
    } else {
        24.0
    };
    let mut chunk: Vec<TimedWord> = Vec::new();
    let mut chunk_units = 0.0_f64;
    let unit_len = |t: &str| -> f64 {
        t.chars()
            .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
            .sum()
    };

    let flush_sub = |proj: &mut TimelineProject, chunk: &mut Vec<TimedWord>| {
        if chunk.is_empty() {
            return;
        }
        let st = chunk.first().unwrap().start_sec;
        let en = chunk.last().unwrap().end_sec.max(st + 0.25);
        let mut text = String::new();
        for (k, w) in chunk.iter().enumerate() {
            if k > 0
                && w.text.is_ascii()
                && chunk[k - 1].text.is_ascii()
                && !w.text.starts_with(['.', ',', '!', '?', ';', ':'])
            {
                text.push(' ');
            }
            text.push_str(&w.text);
        }
        let _ = proj.add_subtitle_with_words(
            st,
            en,
            text.trim().to_string(),
            prev_style,
            prev_pos,
            prev_anim,
            std::mem::take(chunk),
        );
    };

    for w in remapped_words {
        let wt = unit_len(&w.text);
        if let Some(prev) = chunk.last() {
            let gap = w.start_sec - prev.end_sec;
            let ends_punct = prev
                .text
                .ends_with(['。', '！', '？', '；', '，', '.', '!', '?', ';', ',']);
            if gap > 0.30 || (ends_punct && chunk_units >= 4.0) || chunk_units + wt > max_units {
                flush_sub(project, &mut chunk);
                chunk_units = 0.0;
            }
        }
        chunk.push(w);
        chunk_units += wt;
    }
    flush_sub(project, &mut chunk);

    let edited_dur = project.total_duration_sec();
    Ok(TextEditReport {
        original_duration_sec: round3(original_dur),
        edited_duration_sec: round3(edited_dur),
        saved_sec: round3((original_dur - edited_dur).max(0.0)),
        fillers_removed,
        pauses_trimmed,
        clips_created: project.video_track.len(),
        subtitles_rebuilt: project.subtitle_track.len(),
    })
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
