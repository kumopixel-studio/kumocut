use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use kumocut_timeline::{ProjectPreset, TimelineProject};

use crate::ffmpeg::RenderError;
use crate::probe::probe_media;
use crate::reframe::auto_reframe_project;
use crate::render::{RenderOptions, render_project};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrollCandidate {
    pub id: String,
    pub path: String,
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub duration_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrollBeatQuery {
    pub beat_id: String,
    pub text: String,
    #[serde(default)]
    pub start_sec: f64,
    #[serde(default)]
    pub end_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrollMatchAssignment {
    pub beat_id: String,
    pub candidate_id: String,
    pub path: String,
    pub score: f64,
    pub matched_terms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AspectExportItem {
    pub preset: String,
    pub width: u32,
    pub height: u32,
    pub output_path: String,
    pub duration_sec: f64,
    pub reframed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiAspectExportReport {
    pub base_name: String,
    pub exports: Vec<AspectExportItem>,
}

const BILINGUAL_CONCEPTS: &[(&str, &[&str])] = &[
    (
        "concept_train",
        &[
            "train", "rail", "yamanote", "subway", "metro", "station", "列车", "火车", "铁道",
            "地铁", "山手", "电车", "车厢", "高架", "铁轨", "站台",
        ],
    ),
    (
        "concept_ocean",
        &[
            "ocean",
            "wave",
            "waves",
            "sea",
            "coast",
            "surf",
            "beach",
            "kalaloch",
            "tide",
            "海浪",
            "大海",
            "海洋",
            "海岸",
            "浪花",
            "海风",
            "潮汐",
            "巨浪",
            "礁石",
            "涨潮",
            "退潮",
            "太平洋",
            "海边",
        ],
    ),
    (
        "concept_space",
        &[
            "rocket", "artemis", "art2", "space", "launch", "rollout", "orbit", "sls", "nasa",
            "star", "moon", "火箭", "星海", "太空", "航天", "发射", "宇宙", "星辰", "登月",
        ],
    ),
    (
        "concept_city",
        &[
            "city",
            "tokyo",
            "street",
            "meiji",
            "crosswalk",
            "urban",
            "traffic",
            "downtown",
            "shrine",
            "城市",
            "东京",
            "街头",
            "都市",
            "路口",
            "高楼",
            "清晨",
            "街景",
            "神社",
            "银座",
            "涩谷",
        ],
    ),
    (
        "concept_crowd",
        &[
            "crowd",
            "carnival",
            "festival",
            "parade",
            "celebration",
            "人群",
            "狂欢",
            "庆典",
            "欢呼",
            "热潮",
            "鼓点",
            "夜市",
            "游行",
            "派对",
            "演唱会",
            "集市",
            "人海",
            "音乐节",
        ],
    ),
    (
        "concept_eclipse",
        &[
            "eclipse",
            "totality",
            "solar",
            "corona",
            "日食",
            "日全食",
            "日环食",
            "日冕",
        ],
    ),
    (
        "concept_fireworks",
        &[
            "fireworks",
            "firework",
            "pyro",
            "烟花",
            "烟火",
            "花火",
            "焰火",
        ],
    ),
    (
        "concept_night",
        &[
            "night", "aurora", "sky", "极光", "夜空", "夜色", "晴空", "星空",
        ],
    ),
    (
        "concept_nature",
        &[
            "forest", "mountain", "river", "tree", "park", "nature", "森林", "山峰", "自然",
            "河流", "树影",
        ],
    ),
    (
        "concept_tech",
        &[
            "tech", "robot", "code", "studio", "screen", "ai", "科技", "算法", "代码", "屏幕",
            "未来", "智能",
        ],
    ),
    (
        "concept_talk",
        &[
            "podcast",
            "interview",
            "speaker",
            "mic",
            "talk",
            "播客",
            "访谈",
            "口播",
            "对话",
            "演讲",
        ],
    ),
    (
        "concept_data",
        &[
            "data", "chart", "graph", "percent", "growth", "metric", "report", "stat", "数据",
            "增长", "比例", "趋势", "统计", "分析", "对比",
        ],
    ),
    (
        "concept_drama",
        &[
            "drama", "wechat", "chat", "phone", "argue", "cry", "conflict", "短剧", "对话", "吵架",
            "反转", "质问", "电话", "微信",
        ],
    ),
];

fn expand_bilingual_concepts(text: &str, terms: &mut BTreeSet<String>) {
    let lower = text.to_lowercase();
    for (tag, triggers) in BILINGUAL_CONCEPTS {
        if triggers.iter().any(|t| lower.contains(t)) {
            terms.insert((*tag).to_string());
        }
    }
}

fn is_cjk(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

/// Extracts bilingual semantic terms: lowercased ASCII words (len >= 2) and CJK 2-char bigrams.
pub fn extract_bilingual_terms(text: &str) -> BTreeSet<String> {
    let mut terms = BTreeSet::new();
    let mut ascii_buf = String::new();
    let mut cjk_buf: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut BTreeSet<String>| {
        if buf.len() >= 2 {
            out.insert(buf.to_ascii_lowercase());
        }
        buf.clear();
    };
    let flush_cjk = |buf: &mut Vec<char>, out: &mut BTreeSet<String>| {
        if buf.len() == 1 {
            out.insert(buf[0].to_string());
        } else if buf.len() >= 2 {
            for win in buf.windows(2) {
                let mut bg = String::with_capacity(8);
                bg.push(win[0]);
                bg.push(win[1]);
                out.insert(bg);
            }
        }
        buf.clear();
    };

    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            flush_cjk(&mut cjk_buf, &mut terms);
            ascii_buf.push(ch);
        } else if is_cjk(ch) {
            flush_ascii(&mut ascii_buf, &mut terms);
            cjk_buf.push(ch);
        } else {
            flush_ascii(&mut ascii_buf, &mut terms);
            flush_cjk(&mut cjk_buf, &mut terms);
        }
    }
    flush_ascii(&mut ascii_buf, &mut terms);
    flush_cjk(&mut cjk_buf, &mut terms);
    expand_bilingual_concepts(text, &mut terms);
    terms
}

type RawBeatMatch = (f64, Vec<String>);

fn beat_raw_scores(
    beat_terms: &BTreeSet<String>,
    cand_terms: &[(BTreeSet<String>, BTreeSet<String>)],
) -> Vec<RawBeatMatch> {
    cand_terms
        .iter()
        .map(|(tag_set, desc_set)| {
            let mut matched = BTreeSet::new();
            let mut raw = 0.0_f64;
            for term in beat_terms {
                let in_tag = tag_set.contains(term);
                let in_desc = desc_set.contains(term);
                if in_tag {
                    raw += 1.5;
                    matched.insert(term.clone());
                } else if in_desc {
                    raw += 1.0;
                    matched.insert(term.clone());
                }
            }
            (raw, matched.into_iter().collect())
        })
        .collect()
}

/// Matches script beats to B-roll candidates using bilingual term overlap + diversity penalty
/// and a neutral-beat lookahead reservation to avoid stealing clips needed by the next cue.
pub fn match_broll_to_script(
    beats: &[BrollBeatQuery],
    candidates: &[BrollCandidate],
) -> Vec<BrollMatchAssignment> {
    if beats.is_empty() || candidates.is_empty() {
        return Vec::new();
    }

    let cand_terms: Vec<(BTreeSet<String>, BTreeSet<String>)> = candidates
        .iter()
        .map(|c| {
            let mut tag_set = BTreeSet::new();
            for t in &c.tags {
                tag_set.extend(extract_bilingual_terms(t));
            }
            let stem = Path::new(&c.path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let mut desc_set = extract_bilingual_terms(&c.description);
            desc_set.extend(extract_bilingual_terms(stem));
            (tag_set, desc_set)
        })
        .collect();

    let beat_norms_and_raws: Vec<(f64, Vec<RawBeatMatch>)> = beats
        .iter()
        .map(|beat| {
            let beat_terms = extract_bilingual_terms(&beat.text);
            let norm = (beat_terms.len().max(1) as f64).sqrt();
            (norm, beat_raw_scores(&beat_terms, &cand_terms))
        })
        .collect();

    let mut assignments = Vec::with_capacity(beats.len());
    let mut prev_id: Option<String> = None;
    let mut use_counts: HashMap<String, usize> = HashMap::new();

    for (bi, beat) in beats.iter().enumerate() {
        let (norm, ref raw_scores) = beat_norms_and_raws[bi];
        let max_raw = raw_scores.iter().map(|x| x.0).fold(0.0_f64, f64::max);
        let lookahead_reserved: Vec<bool> = if max_raw == 0.0
            && let Some((_, next_raws)) = beat_norms_and_raws.get(bi + 1)
        {
            let next_max = next_raws.iter().map(|x| x.0).fold(0.0_f64, f64::max);
            if next_max > 0.0 {
                next_raws.iter().map(|x| x.0 >= next_max - 1e-9).collect()
            } else {
                vec![false; candidates.len()]
            }
        } else {
            vec![false; candidates.len()]
        };

        let mut best_idx = 0_usize;
        let mut best_score = f64::NEG_INFINITY;
        let mut best_terms = Vec::new();

        for (ci, cand) in candidates.iter().enumerate() {
            let (raw, ref matched) = raw_scores[ci];
            let mut score = raw / norm;
            if prev_id.as_deref() == Some(cand.id.as_str()) {
                score -= 0.35;
            }
            if let Some(&cnt) = use_counts.get(&cand.id) {
                score -= 0.15 * cnt as f64;
            }
            if lookahead_reserved.get(ci).copied().unwrap_or(false) {
                score -= 0.25;
            }

            if score > best_score + 1e-9 {
                best_score = score;
                best_idx = ci;
                best_terms = matched.clone();
            }
        }

        let chosen = &candidates[best_idx];
        prev_id = Some(chosen.id.clone());
        *use_counts.entry(chosen.id.clone()).or_insert(0) += 1;

        assignments.push(BrollMatchAssignment {
            beat_id: beat.beat_id.clone(),
            candidate_id: chosen.id.clone(),
            path: chosen.path.clone(),
            score: (best_score * 1000.0).round() / 1000.0,
            matched_terms: best_terms,
        });
    }

    assignments
}

fn preset_suffix(preset: ProjectPreset) -> &'static str {
    match preset {
        ProjectPreset::Landscape16x9 => "16x9",
        ProjectPreset::ShortDrama9x16 => "9x16",
        ProjectPreset::Square1x1 => "1x1",
    }
}

fn sanitize_stem(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "export".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Renders cloned copies of `project` across multiple aspect-ratio presets without mutating the input project.
pub fn export_multi_aspect(
    project: &TimelineProject,
    out_dir: &Path,
    presets: &[ProjectPreset],
    base_opts: &RenderOptions,
) -> Result<MultiAspectExportReport, RenderError> {
    fs::create_dir_all(out_dir)?;
    let base_name = sanitize_stem(&project.name);
    let orig_ar = project.canvas.width as f64 / project.canvas.height.max(1) as f64;
    let mut exports = Vec::with_capacity(presets.len());

    for &preset in presets {
        let mut cloned = project.clone();
        let cfg = preset.canvas_config();
        cloned.canvas.width = cfg.width;
        cloned.canvas.height = cfg.height;
        if project.canvas.fps > 0.0 {
            cloned.canvas.fps = project.canvas.fps;
        }
        let new_ar = cfg.width as f64 / cfg.height.max(1) as f64;
        let reframed = if (orig_ar - new_ar).abs() > 0.05 {
            auto_reframe_project(&mut cloned, 2.0, false).is_ok()
        } else {
            false
        };

        let suffix = preset_suffix(preset);
        let out_path = out_dir.join(format!("{base_name}_{suffix}.mp4"));
        let opts = RenderOptions {
            output_path: out_path.clone(),
            crf: base_opts.crf,
            preset: base_opts.preset.clone(),
            font_name: base_opts.font_name.clone(),
            backend: base_opts.backend,
            target_lufs: base_opts.target_lufs,
            hw_accel: base_opts.hw_accel,
        };
        let res = render_project(&cloned, &opts)?;
        exports.push(AspectExportItem {
            preset: suffix.to_string(),
            width: cfg.width,
            height: cfg.height,
            output_path: res.output_path,
            duration_sec: res.duration_sec,
            reframed,
        });
    }

    Ok(MultiAspectExportReport { base_name, exports })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncBrollToVoReport {
    pub clauses_analyzed: usize,
    pub clips_realigned: usize,
    pub distinct_sources_used: usize,
    pub matched_sources: Vec<String>,
}

/// Splits a spoken sentence or multi-scene CJK/English caption into meaningful semantic clauses
/// and allocates proportional `[start_sec, end_sec]` timestamps across `[start_sec, end_sec]`.
pub fn split_text_into_semantic_clauses(
    text: &str,
    start_sec: f64,
    end_sec: f64,
) -> Vec<(f64, f64, String)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let span = (end_sec - start_sec).max(0.2);
    let raw_parts: Vec<String> = trimmed
        .split(['，', '、', '；', ',', ';', '。', '！', '？', '!', '?', '.'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();
    if raw_parts.len() <= 1 {
        return vec![(start_sec, start_sec + span, trimmed.to_string())];
    }

    // Merge tiny < 4-char fragments into a neighbor so clauses keep strong semantic context.
    let mut merged: Vec<String> = Vec::with_capacity(raw_parts.len());
    let mut pending_short: Option<String> = None;
    for part in raw_parts {
        if let Some(prev) = pending_short.take() {
            let combined = format!("{prev} {part}");
            if combined.chars().count() < 4 {
                pending_short = Some(combined);
            } else {
                merged.push(combined);
            }
        } else if part.chars().count() < 4 {
            if let Some(last) = merged.last_mut() {
                last.push(' ');
                last.push_str(&part);
            } else {
                pending_short = Some(part);
            }
        } else {
            merged.push(part);
        }
    }
    if let Some(rem) = pending_short {
        if let Some(last) = merged.last_mut() {
            last.push(' ');
            last.push_str(&rem);
        } else {
            merged.push(rem);
        }
    }

    let weights: Vec<f64> = merged
        .iter()
        .map(|s| s.chars().count().max(1) as f64)
        .collect();
    let total_w: f64 = weights.iter().sum::<f64>().max(1.0);
    let count = merged.len();
    let mut cur = start_sec;
    let mut out = Vec::with_capacity(count);
    for (i, (clause, w)) in merged.into_iter().zip(weights).enumerate() {
        let next = if i + 1 == count {
            start_sec + span
        } else {
            (cur + span * (w / total_w)).min(start_sec + span)
        };
        out.push((cur, next.max(cur + 0.05), clause));
        cur = next;
    }
    out
}

/// Re-aligns video clip sources to spoken VO/subtitle semantic clauses (idempotent).
///
/// Builds the candidate pool from existing unique project sources plus any extra
/// `candidate_paths`, scores overlapping clauses per clip, and swaps mismatched clips to the
/// best matching source using a safe non-overlapping time window clamped to source duration.
pub fn sync_broll_to_vo(
    project: &mut TimelineProject,
    candidate_paths: &[PathBuf],
    descriptions: &[String],
) -> Result<SyncBrollToVoReport, RenderError> {
    if project.video_track.is_empty() {
        return Ok(SyncBrollToVoReport {
            clauses_analyzed: 0,
            clips_realigned: 0,
            distinct_sources_used: 0,
            matched_sources: Vec::new(),
        });
    }

    // 1. Gather unique candidate sources + durations
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut cand_paths_vec: Vec<(String, String)> = Vec::new();
    for clip in &project.video_track {
        if seen.insert(clip.source.clone()) {
            cand_paths_vec.push((clip.source.clone(), String::new()));
        }
    }
    for (i, p) in candidate_paths.iter().enumerate() {
        let s = p.to_string_lossy().to_string();
        let desc = descriptions.get(i).cloned().unwrap_or_default();
        if let Some(pos) = cand_paths_vec
            .iter()
            .position(|(existing, _)| *existing == s)
        {
            if !desc.is_empty() {
                cand_paths_vec[pos].1 = desc;
            }
        } else if seen.insert(s.clone()) {
            cand_paths_vec.push((s, desc));
        }
    }

    let mut candidates = Vec::with_capacity(cand_paths_vec.len());
    let mut cand_durations: HashMap<String, f64> = HashMap::new();
    for (idx, (src, desc)) in cand_paths_vec.into_iter().enumerate() {
        let dur = probe_media(Path::new(&src))
            .map(|info| info.duration_sec)
            .unwrap_or_else(|_| {
                project
                    .video_track
                    .iter()
                    .filter(|c| c.source == src)
                    .map(|c| c.out_sec)
                    .fold(0.0_f64, f64::max)
            });
        cand_durations.insert(src.clone(), dur.max(0.1));
        candidates.push(BrollCandidate {
            id: idx.to_string(),
            path: src,
            description: desc,
            tags: Vec::new(),
            duration_sec: dur.max(0.1),
        });
    }

    if candidates.len() < 2 {
        let matched: Vec<String> = project
            .video_track
            .iter()
            .map(|c| c.source.clone())
            .collect();
        return Ok(SyncBrollToVoReport {
            clauses_analyzed: 0,
            clips_realigned: 0,
            distinct_sources_used: 1,
            matched_sources: matched,
        });
    }

    // 2. Build semantic clauses from subtitles (fallback to markers if empty)
    let mut clauses: Vec<(f64, f64, String)> = Vec::new();
    if !project.subtitle_track.is_empty() {
        for sub in &project.subtitle_track {
            clauses.extend(split_text_into_semantic_clauses(
                &sub.text,
                sub.start_sec,
                sub.end_sec,
            ));
        }
    } else if !project.markers.is_empty() {
        let total = project.total_duration_sec().max(0.5);
        for (i, mk) in project.markers.iter().enumerate() {
            let st = mk.time_sec;
            let en = project
                .markers
                .get(i + 1)
                .map(|m| m.time_sec)
                .unwrap_or(total)
                .max(st + 0.25);
            clauses.extend(split_text_into_semantic_clauses(&mk.label, st, en));
        }
    }
    let clauses_analyzed = clauses.len();
    if clauses_analyzed == 0 {
        let uniq: BTreeSet<&str> = project
            .video_track
            .iter()
            .map(|c| c.source.as_str())
            .collect();
        let matched: Vec<String> = project
            .video_track
            .iter()
            .map(|c| c.source.clone())
            .collect();
        return Ok(SyncBrollToVoReport {
            clauses_analyzed: 0,
            clips_realigned: 0,
            distinct_sources_used: uniq.len(),
            matched_sources: matched,
        });
    }

    let cand_terms: Vec<BTreeSet<String>> = candidates
        .iter()
        .map(|c| {
            let stem = Path::new(&c.path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let mut ts = extract_bilingual_terms(&c.description);
            ts.extend(extract_bilingual_terms(stem));
            for t in &c.tags {
                ts.extend(extract_bilingual_terms(t));
            }
            ts
        })
        .collect();

    let clip_spans: Vec<(f64, f64)> = project
        .inspect()
        .video_clips
        .iter()
        .map(|c| (c.timeline_start_sec, c.timeline_end_sec))
        .collect();

    let mut used_windows: HashMap<String, Vec<(f64, f64)>> = HashMap::new();
    let mut prev_src: Option<String> = None;
    let mut clips_realigned = 0_usize;

    for (i, clip) in project.video_track.iter_mut().enumerate() {
        let (cs, ce) = clip_spans
            .get(i)
            .copied()
            .unwrap_or((0.0, clip.duration_sec()));
        let joined: String = clauses
            .iter()
            .filter(|(s, e, _)| *e > cs + 0.05 && *s < ce - 0.05)
            .map(|(_, _, t)| t.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let clip_text = if !joined.is_empty() {
            joined
        } else {
            let mid = (cs + ce) * 0.5;
            clauses
                .iter()
                .min_by(|a, b| {
                    let da = ((a.0 + a.1) * 0.5 - mid).abs();
                    let db = ((b.0 + b.1) * 0.5 - mid).abs();
                    da.total_cmp(&db)
                })
                .map(|(_, _, t)| t.clone())
                .unwrap_or_default()
        };

        let beat_terms = extract_bilingual_terms(&clip_text);
        let norm = (beat_terms.len().max(1) as f64).sqrt();
        let mut ranked: Vec<(usize, f64)> = candidates
            .iter()
            .enumerate()
            .map(|(ci, _)| {
                let raw = beat_terms
                    .iter()
                    .filter(|term| cand_terms[ci].contains(*term))
                    .count() as f64;
                (ci, raw / norm)
            })
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));

        let pos_matches: Vec<(usize, f64)> =
            ranked.into_iter().filter(|(_, sc)| *sc > 0.0).collect();
        if let Some((best_ci, best_sc)) = pos_matches.first().copied() {
            // Avoid consecutive duplicate source only when another candidate has a comparable positive match
            let chosen_ci = if prev_src.as_deref() == Some(candidates[best_ci].path.as_str())
                && let Some((alt_ci, _)) = pos_matches.iter().copied().find(|(ci, sc)| {
                    candidates[*ci].path != candidates[best_ci].path && *sc >= best_sc * 0.55
                }) {
                alt_ci
            } else {
                best_ci
            };
            let target_src = &candidates[chosen_ci].path;
            if clip.source != *target_src {
                let target_len = (clip.out_sec - clip.in_sec).max(0.5);
                let src_dur = cand_durations
                    .get(target_src)
                    .copied()
                    .unwrap_or(target_len);
                let eff_len = target_len.min((src_dur - 0.1).max(0.3));
                let windows = used_windows.entry(target_src.clone()).or_default();
                let mut chosen_in = (src_dur * 0.15).min((src_dur - eff_len).max(0.0));
                // Try non-overlapping start positions if this source was already used
                let step = (eff_len * 0.5).max(0.5);
                let mut cand_in = chosen_in;
                let mut attempts = 0_usize;
                while attempts < 24 && cand_in + eff_len <= src_dur + 0.01 {
                    let overlaps = windows
                        .iter()
                        .any(|&(ws, we)| cand_in < we - 0.1 && ws < cand_in + eff_len - 0.1);
                    if !overlaps {
                        chosen_in = cand_in;
                        break;
                    }
                    cand_in = (cand_in + step) % (src_dur - eff_len + 0.01).max(0.1);
                    attempts += 1;
                }
                let chosen_out = ((chosen_in + eff_len).min(src_dur) * 100.0).round() / 100.0;
                let chosen_in =
                    (chosen_in.max(0.0).min((chosen_out - 0.25).max(0.0)) * 100.0).round() / 100.0;
                clip.source = target_src.clone();
                clip.in_sec = chosen_in;
                clip.out_sec = chosen_out;
                clips_realigned += 1;
            }
        }

        used_windows
            .entry(clip.source.clone())
            .or_default()
            .push((clip.in_sec, clip.out_sec));
        prev_src = Some(clip.source.clone());
    }

    let uniq: BTreeSet<&str> = project
        .video_track
        .iter()
        .map(|c| c.source.as_str())
        .collect();
    let matched_sources: Vec<String> = project
        .video_track
        .iter()
        .map(|c| {
            Path::new(&c.source)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&c.source)
                .to_string()
        })
        .collect();
    Ok(SyncBrollToVoReport {
        clauses_analyzed,
        clips_realigned,
        distinct_sources_used: uniq.len(),
        matched_sources,
    })
}
