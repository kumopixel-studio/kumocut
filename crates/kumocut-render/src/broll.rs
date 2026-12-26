use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use kumocut_timeline::{ProjectPreset, TimelineProject};

use crate::ffmpeg::RenderError;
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
            "地铁", "山手", "电车", "车厢",
        ],
    ),
    (
        "concept_ocean",
        &[
            "ocean", "wave", "waves", "sea", "coast", "surf", "beach", "kalaloch", "tide", "海浪",
            "大海", "海洋", "海岸", "浪花", "海风", "潮汐", "巨浪",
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
            "城市",
            "东京",
            "街头",
            "都市",
            "路口",
            "高楼",
            "清晨",
            "街景",
        ],
    ),
    (
        "concept_crowd",
        &[
            "crowd",
            "carnival",
            "festival",
            "people",
            "parade",
            "celebration",
            "audience",
            "人群",
            "狂欢",
            "庆典",
            "欢呼",
            "观众",
            "出发",
            "热潮",
        ],
    ),
    (
        "concept_night",
        &[
            "night",
            "fireworks",
            "aurora",
            "eclipse",
            "solar",
            "sky",
            "烟花",
            "极光",
            "日食",
            "夜空",
            "晴空",
            "星空",
        ],
    ),
    (
        "concept_nature",
        &[
            "forest", "mountain", "river", "tree", "park", "nature", "森林", "山峰", "自然", "河流",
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

/// Matches script beats to B-roll candidates using bilingual term overlap + diversity penalty.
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

    let mut assignments = Vec::with_capacity(beats.len());
    let mut prev_id: Option<String> = None;
    let mut use_counts: HashMap<String, usize> = HashMap::new();

    for beat in beats {
        let beat_terms = extract_bilingual_terms(&beat.text);
        let norm = (beat_terms.len().max(1) as f64).sqrt();

        let mut best_idx = 0_usize;
        let mut best_score = f64::NEG_INFINITY;
        let mut best_terms = Vec::new();

        for (ci, cand) in candidates.iter().enumerate() {
            let (tag_set, desc_set) = &cand_terms[ci];
            let mut matched = BTreeSet::new();
            let mut raw = 0.0_f64;

            for term in &beat_terms {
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

            let mut score = raw / norm;
            if prev_id.as_deref() == Some(cand.id.as_str()) {
                score -= 0.35;
            }
            if let Some(&cnt) = use_counts.get(&cand.id) {
                score -= 0.15 * cnt as f64;
            }

            if score > best_score + 1e-9 {
                best_score = score;
                best_idx = ci;
                best_terms = matched.into_iter().collect();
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
