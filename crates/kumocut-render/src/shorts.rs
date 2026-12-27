use std::path::Path;

use serde::{Deserialize, Serialize};

use kumocut_timeline::{
    ClipMotion, FitMode, ProjectPreset, SubtitleAnimation, SubtitlePosition, SubtitleStyle,
    TimelineProject, VectorOverlayKind,
};

use crate::asr::{AsrOptions, AsrTranscript, FfmpegWhisperBackend, transcribe_media};
use crate::audit::analyze_audio_energy_with_spacing;
use crate::autocut::detect_scene_cuts_in_range;
use crate::ffmpeg::RenderError;
use crate::probe::probe_media;
use crate::reframe::auto_reframe_project;

const HOOK_KEYWORDS: &[&str] = &[
    "?",
    "？",
    "为什么",
    "其实",
    "但是",
    "然而",
    "真相",
    "秘密",
    "原来",
    "关键",
    "千万",
    "how",
    "why",
    "secret",
    "never",
    "truth",
    "actually",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShortCandidate {
    pub rank: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub hook_score: f64,
    pub speech_density: f64,
    pub energy_score: f64,
    pub suggested_title: String,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShortsExtractReport {
    pub source: String,
    pub media_duration_sec: f64,
    pub candidates: Vec<ShortCandidate>,
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn iou_1d(a: (f64, f64), b: (f64, f64)) -> f64 {
    let inter = (a.1.min(b.1) - a.0.max(b.0)).max(0.0);
    let uni = (a.1.max(b.1) - a.0.min(b.0)).max(1e-6);
    inter / uni
}

fn score_hook_text(text: &str) -> f64 {
    let low = text.to_ascii_lowercase();
    let hits = HOOK_KEYWORDS
        .iter()
        .filter(|kw| low.contains(**kw) || text.contains(**kw))
        .count();
    (hits as f64 * 0.35).min(1.0)
}

fn make_short_title(excerpt: &str, rank: usize) -> String {
    let cleaned = crate::asr::clean_chinese_asr_text(excerpt);
    let trimmed = cleaned.trim().replace(['\r', '\n'], " ");
    // Prefer a crisp dramatic hook clause ending in `?`/`？`/`!`/`！` (2..=14 non-ws chars).
    let mut start_byte = 0_usize;
    for (idx, ch) in trimmed.char_indices() {
        if matches!(ch, '?' | '？' | '!' | '！') {
            let end_byte = idx + ch.len_utf8();
            let raw_seg = &trimmed[start_byte..idx];
            let phrase_core = raw_seg
                .split(['。', '，', ',', '.', '…', ' ', '\t'])
                .next_back()
                .unwrap_or(raw_seg)
                .trim();
            let candidate = format!("{phrase_core}{ch}");
            let n_chars = candidate.chars().filter(|c| !c.is_whitespace()).count();
            if (2..=14).contains(&n_chars) {
                return candidate;
            }
            start_byte = end_byte;
        }
    }

    let first_clause = trimmed
        .split(['。', '！', '？', '!', '?', '.', '，', ',', '…', ' ', '\t'])
        .map(str::trim)
        .find(|s| s.chars().filter(|c| !c.is_whitespace()).count() >= 2)
        .or(if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.as_str())
        })
        .unwrap_or("");
    let chars: Vec<char> = first_clause.chars().collect();
    if chars.is_empty() {
        format!("高光切片 #{rank}")
    } else if chars.len() <= 14 {
        first_clause.to_string()
    } else {
        let mut s: String = chars.into_iter().take(13).collect();
        s.push('…');
        s
    }
}

/// Attempts local FFmpeg Whisper transcription for Shorts hook scoring.
/// Returns `None` gracefully when the model is missing or transcription fails.
pub fn try_auto_transcribe_for_shorts(
    media: &Path,
    model_name: &str,
    language: &str,
) -> Option<AsrTranscript> {
    let trimmed_model = model_name.trim();
    let (resolved_name, mp) =
        if trimmed_model.is_empty() || trimmed_model.eq_ignore_ascii_case("auto") {
            let p = crate::asr::resolve_whisper_model_path("auto");
            if !p.is_file() {
                return None;
            }
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("base")
                .trim_start_matches("ggml-")
                .to_string();
            (stem, p)
        } else {
            let p = crate::asr::resolve_whisper_model_path(trimmed_model);
            if !p.is_file() {
                return None;
            }
            (trimmed_model.to_string(), p)
        };
    let backend = FfmpegWhisperBackend::new(mp, true);
    let opts = AsrOptions {
        language: if language.trim().is_empty() {
            None
        } else {
            Some(language.trim().to_string())
        },
        model: Some(resolved_name),
        word_timestamps: false,
        ..Default::default()
    };
    transcribe_media(media, &backend, &opts).ok()
}

/// Extracts top non-overlapping short-form clip candidates using optional transcript hook scoring + calibrated RMS energy.
pub fn extract_viral_shorts(
    media: &Path,
    transcript: Option<&AsrTranscript>,
    min_dur: f64,
    max_dur: f64,
    max_clips: usize,
) -> Result<ShortsExtractReport, RenderError> {
    if !media.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            media.display()
        )));
    }
    let info = probe_media(media)?;
    let dur = info.duration_sec.max(0.5);
    let lo = min_dur.max(2.0).min(dur);
    let hi = max_dur.max(lo).min(dur);
    let limit = max_clips.clamp(1, 10);

    let energy_rep = if info.has_audio {
        analyze_audio_energy_with_spacing(media, 0.5, 12, 2.0).ok()
    } else {
        None
    };

    // Percentile-relative calibration (p10..p95) avoids saturating loud videos at 1.0.
    let (lo_db, span_db) = energy_rep
        .as_ref()
        .map(|r| {
            let mut vals: Vec<f64> = r
                .curve
                .iter()
                .map(|pt| pt.rms_db)
                .filter(|v| v.is_finite())
                .collect();
            if vals.len() >= 4 {
                vals.sort_by(f64::total_cmp);
                let p10 = vals[((vals.len() - 1) as f64 * 0.10).round() as usize];
                let p95 = vals[((vals.len() - 1) as f64 * 0.95).round() as usize];
                let span = (p95 - p10).max(6.0);
                (p95 - span, span)
            } else {
                (-45.0, 35.0)
            }
        })
        .unwrap_or((-45.0, 35.0));

    let peak_energy_in = |start: f64, end: f64| -> f64 {
        energy_rep
            .as_ref()
            .and_then(|r| {
                let vals: Vec<f64> = r
                    .curve
                    .iter()
                    .filter(|pt| {
                        pt.time_sec >= start && pt.time_sec <= end && pt.rms_db.is_finite()
                    })
                    .map(|pt| pt.rms_db)
                    .collect();
                if vals.is_empty() {
                    return None;
                }
                // Window mean RMS rewards sustained energy and avoids boundary-spike saturation.
                Some(vals.iter().sum::<f64>() / vals.len() as f64)
            })
            .map(|db| ((db - lo_db) / span_db).clamp(0.05, 1.0))
            .unwrap_or(0.5)
    };

    let mut raw: Vec<(f64, ShortCandidate)> = Vec::new();
    if let Some(tr) = transcript
        && !tr.segments.is_empty()
    {
        for i in 0..tr.segments.len() {
            let st = tr.segments[i].start_sec.max(0.0);
            let mut text_buf = String::new();
            for j in i..tr.segments.len() {
                let en = tr.segments[j].end_sec.min(dur);
                if !text_buf.is_empty() {
                    text_buf.push(' ');
                }
                text_buf.push_str(tr.segments[j].text.trim());
                let span = en - st;
                if span > hi {
                    break;
                }
                if span >= lo {
                    let chars = text_buf.chars().count() as f64;
                    let speech_density = (chars / span.max(0.5) / 6.0).clamp(0.0, 1.0);
                    let hook_score = score_hook_text(&text_buf);
                    let energy_score = peak_energy_in(st, en);
                    let total = hook_score * 0.45 + speech_density * 0.25 + energy_score * 0.30;
                    raw.push((
                        total,
                        ShortCandidate {
                            rank: 0,
                            start_sec: round2(st),
                            end_sec: round2(en),
                            duration_sec: round2(span),
                            hook_score: round3(hook_score),
                            speech_density: round3(speech_density),
                            energy_score: round3(energy_score),
                            suggested_title: String::new(),
                            excerpt: text_buf.clone(),
                        },
                    ));
                }
            }
        }
    }

    if raw.is_empty() {
        let win_len = ((lo + hi) * 0.5).clamp(lo, hi).min(dur);
        let peaks: Vec<f64> = energy_rep
            .as_ref()
            .map(|r| r.peaks_sec.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| {
                let step = (dur - win_len).max(0.0) / limit.max(1) as f64;
                (0..limit)
                    .map(|k| (k as f64 * step + win_len * 0.5).min(dur))
                    .collect()
            });
        for peak_t in peaks {
            let mut st = (peak_t - lo * 0.35).max(0.0);
            let mut en = (st + win_len).min(dur);
            if en - st < win_len {
                st = (en - win_len).max(0.0);
            }
            if en <= st + 0.5 {
                en = dur;
            }
            let energy_score = peak_energy_in(st, en);
            raw.push((
                energy_score,
                ShortCandidate {
                    rank: 0,
                    start_sec: round2(st),
                    end_sec: round2(en),
                    duration_sec: round2(en - st),
                    hook_score: 0.0,
                    speech_density: 0.0,
                    energy_score: round3(energy_score),
                    suggested_title: String::new(),
                    excerpt: String::new(),
                },
            ));
        }
    }

    raw.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut picked: Vec<ShortCandidate> = Vec::new();
    for (_score, mut cand) in raw {
        let overlaps = picked
            .iter()
            .any(|p| iou_1d((p.start_sec, p.end_sec), (cand.start_sec, cand.end_sec)) > 0.35);
        if overlaps {
            continue;
        }
        cand.rank = picked.len() + 1;
        cand.suggested_title = make_short_title(&cand.excerpt, cand.rank);
        picked.push(cand);
        if picked.len() >= limit {
            break;
        }
    }

    Ok(ShortsExtractReport {
        source: media.to_string_lossy().to_string(),
        media_duration_sec: round2(dur),
        candidates: picked,
    })
}

fn split_turn_subtitles(start: f64, end: f64, text: &str) -> Vec<(f64, f64, String)> {
    let trimmed = text.trim();
    let total_dur = end - start;
    if trimmed.is_empty() || total_dur < 0.70 {
        return vec![(start, end, trimmed.to_string())];
    }
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = trimmed.chars().peekable();
    while let Some(ch) = chars.next() {
        cur.push(ch);
        if matches!(ch, '?' | '？' | '!' | '！' | '。') {
            let rest_nonempty = chars.clone().any(|c| !c.is_whitespace());
            if rest_nonempty {
                let piece = cur.trim().to_string();
                if !piece.is_empty() {
                    parts.push(piece);
                }
                cur.clear();
            }
        }
    }
    let tail = cur.trim().to_string();
    if !tail.is_empty() {
        parts.push(tail);
    }
    if parts.len() <= 1 {
        return vec![(start, end, trimmed.to_string())];
    }
    let total_chars: usize = parts.iter().map(|p| p.chars().count().max(1)).sum();
    let mut out = Vec::with_capacity(parts.len());
    let mut t = start;
    for piece in parts {
        let frac = piece.chars().count().max(1) as f64 / total_chars.max(1) as f64;
        let seg_end = (t + total_dur * frac).min(end);
        out.push((round2(t), round2(seg_end), piece));
        t = seg_end;
    }
    if let Some(last) = out.last_mut() {
        last.1 = round2(end);
    }
    out
}

/// Builds a 9:16 vertical short-form `TimelineProject` from a `ShortCandidate`.
/// Splits multi-shot excerpts at scene cuts so YuNet reframing centers each shot independently.
pub fn build_short_project_from_candidate(
    name: &str,
    media: &Path,
    candidate: &ShortCandidate,
    transcript: Option<&AsrTranscript>,
) -> Result<TimelineProject, RenderError> {
    let mut proj = TimelineProject::new_with_preset(name, ProjectPreset::ShortDrama9x16);
    let mut cuts = detect_scene_cuts_in_range(media, candidate.start_sec, candidate.end_sec, 0.28)
        .unwrap_or_default();
    // Low-key / dark-scene fallback: candlelit & night footage has lower normalized SAD (0.14..0.24).
    if cuts.is_empty() && candidate.duration_sec >= 5.0 {
        cuts = detect_scene_cuts_in_range(media, candidate.start_sec, candidate.end_sec, 0.14)
            .unwrap_or_default();
    }
    let mut raw_shots: Vec<(f64, f64)> = Vec::new();
    let mut cursor = candidate.start_sec;
    for cut_t in cuts {
        if cut_t > cursor + 0.05 && cut_t < candidate.end_sec - 0.05 {
            raw_shots.push((round2(cursor), round2(cut_t)));
            cursor = cut_t;
        }
    }
    if candidate.end_sec > cursor + 0.05 || raw_shots.is_empty() {
        raw_shots.push((round2(cursor), round2(candidate.end_sec)));
    }
    // Merge any tiny sub-shot (< 0.55s) into its neighbor so reframing stays steady.
    let mut shots: Vec<(f64, f64)> = Vec::new();
    for (s, e) in raw_shots {
        if e - s < 0.55
            && let Some(prev) = shots.last_mut()
        {
            prev.1 = e;
        } else {
            shots.push((s, e));
        }
    }
    if shots.len() >= 2 && shots[0].1 - shots[0].0 < 0.55 {
        let first_s = shots.remove(0).0;
        shots[0].0 = first_s;
    }

    for (s, e) in shots {
        let cid = proj
            .add_video_clip(
                media.to_string_lossy().to_string(),
                s,
                e,
                1.0,
                false,
                FitMode::Cover,
            )
            .map_err(|err| RenderError::Timeline(err.to_string()))?;
        if e - s > 8.5
            && let Some(clip) = proj.video_track.iter_mut().find(|c| c.id == cid)
        {
            clip.motion = ClipMotion::SlowZoomIn;
        }
    }

    let hook_end = 2.20_f64.min(candidate.duration_sec * 0.6).max(0.8);
    let _ = proj.add_vector_overlay(
        0.15,
        hook_end,
        0.5,
        0.14,
        VectorOverlayKind::HookTitleCard {
            headline: candidate.suggested_title.clone(),
            subheadline: String::new(),
            badge: "HIGHLIGHT".to_string(),
            accent_color: "#F59E0B".to_string(),
        },
    );

    if let Some(tr) = transcript {
        for seg in &tr.segments {
            if seg.end_sec <= candidate.start_sec || seg.start_sec >= candidate.end_sec {
                continue;
            }
            let st = (seg.start_sec - candidate.start_sec).max(0.0);
            let en = (seg.end_sec - candidate.start_sec).min(candidate.duration_sec);
            if en > st + 0.25 {
                let cleaned_seg = crate::asr::clean_chinese_asr_text(&seg.text);
                for (ps, mut pe, ptxt) in split_turn_subtitles(st, en, cleaned_seg.trim()) {
                    // Trim excessive Whisper silence holdover on short dramatic clauses.
                    let n_chars = ptxt.chars().filter(|c| !c.is_whitespace()).count();
                    if n_chars <= 8 && (pe - ps) > 2.6 {
                        pe = ps + (n_chars as f64 * 0.38).clamp(1.35, 2.45);
                    }
                    if pe > ps + 0.15 && !ptxt.is_empty() {
                        let _ = proj.add_subtitle(
                            round2(ps),
                            round2(pe),
                            ptxt,
                            SubtitleStyle::Punch,
                            SubtitlePosition::Bottom,
                        );
                        if let Some(last) = proj.subtitle_track.last_mut() {
                            last.animation = SubtitleAnimation::KaraokePop;
                        }
                    }
                }
            }
        }
    }

    kumocut_timeline::normalize_subtitles(&mut proj, 0.02, 0.0);
    let _ = auto_reframe_project(&mut proj, 3.0, true);
    Ok(proj)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v2033_make_short_title_prefers_hook_question_clause() {
        assert_eq!(
            make_short_title("别怕 你別擔心我了 這是你?不 那才是", 1),
            "这是你?"
        );
        assert_eq!(make_short_title("那... 官李是誰? 别怕", 2), "官李是谁?");
        assert_eq!(make_short_title("真相揭开了！", 3), "真相揭开了！");
        assert_eq!(make_short_title("", 4), "高光切片 #4");
    }
}
