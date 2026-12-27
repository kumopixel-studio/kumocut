use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tempfile::TempDir;
use ureq::unversioned::multipart::Form;

use kumocut_timeline::{SubtitlePosition, SubtitleStyle, TimedWord, TimelineProject};

use crate::ffmpeg::{RenderError, ensure_ffmpeg, run_command};
use crate::probe::probe_media;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AsrOptions {
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub endpoint_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub cli_bin: Option<String>,
    #[serde(default)]
    pub transcript_path: Option<PathBuf>,
    #[serde(default)]
    pub word_timestamps: bool,
    #[serde(default)]
    pub max_len: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsrWord {
    pub word: String,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default)]
    pub probability: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsrSegment {
    pub id: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<AsrWord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsrTranscript {
    pub backend: String,
    #[serde(default)]
    pub language: Option<String>,
    pub duration_sec: f64,
    pub segments: Vec<AsrSegment>,
}

pub trait AsrBackend: Send + Sync {
    fn name(&self) -> &str;
    fn transcribe(&self, audio_wav: &Path, opts: &AsrOptions)
    -> Result<AsrTranscript, RenderError>;
}

/// Probes `media_path`, extracts/normalizes a 16kHz mono PCM WAV via `ffmpeg` when needed
/// (e.g. `.mp4`, `.mkv`, `.mp3`, stereo or non-16kHz `.wav`), and invokes `backend.transcribe`.
pub fn transcribe_media(
    media_path: &Path,
    backend: &dyn AsrBackend,
    opts: &AsrOptions,
) -> Result<AsrTranscript, RenderError> {
    if !media_path.exists() {
        return Err(RenderError::Probe(format!(
            "media file does not exist: {}",
            media_path.display()
        )));
    }

    let info = probe_media(media_path)?;
    if !info.has_audio {
        return Err(RenderError::Asr(format!(
            "media file has no audio stream: {}",
            media_path.display()
        )));
    }

    let is_wav_ext = media_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
    let already_16k_mono_wav = is_wav_ext
        && info.video_codec.is_none()
        && info.audio_sample_rate == Some(16_000)
        && info.audio_channels == Some(1);

    let mut _temp_dir: Option<TempDir> = None;
    let wav_path = if already_16k_mono_wav {
        media_path.to_path_buf()
    } else {
        ensure_ffmpeg()?;
        let td = TempDir::new()?;
        let out_wav = td.path().join("asr_input_16k_mono.wav");
        let args = vec![
            "-i".to_string(),
            media_path.to_string_lossy().to_string(),
            "-vn".to_string(),
            "-ac".to_string(),
            "1".to_string(),
            "-ar".to_string(),
            "16000".to_string(),
            "-c:a".to_string(),
            "pcm_s16le".to_string(),
            "-y".to_string(),
            out_wav.to_string_lossy().to_string(),
        ];
        run_command("ffmpeg", &args)?;
        _temp_dir = Some(td);
        out_wav
    };

    let mut transcript = backend.transcribe(&wav_path, opts)?;
    if transcript.duration_sec <= 0.0 && info.duration_sec > 0.0 {
        transcript.duration_sec = info.duration_sec;
    }
    Ok(transcript)
}

fn traditional_to_simplified_char(ch: char) -> char {
    match ch {
        '為' => '为',
        '來' => '来',
        '說' => '说',
        '這' => '这',
        '開' => '开',
        '誰' => '谁',
        '沒' => '没',
        '點' => '点',
        '覺' => '觉',
        '問' => '问',
        '愛' => '爱',
        '親' => '亲',
        '裏' | '裡' => '里',
        '嗎' => '吗',
        '麼' => '么',
        '還' => '还',
        '過' => '过',
        '個' => '个',
        '時' => '时',
        '會' => '会',
        '對' => '对',
        '經' => '经',
        '與' => '与',
        '讓' => '让',
        '從' => '从',
        '現' => '现',
        '聽' => '听',
        '見' => '见',
        '頭' => '头',
        '氣' => '气',
        '發' => '发',
        '後' => '后',
        '實' => '实',
        '難' => '难',
        '應' => '应',
        '該' => '该',
        '離' => '离',
        '別' => '别',
        '錯' => '错',
        '總' => '总',
        '將' => '将',
        '給' => '给',
        '邊' => '边',
        '進' => '进',
        '樣' => '样',
        '話' => '话',
        '語' => '语',
        '認' => '认',
        '識' => '识',
        '請' => '请',
        '謝' => '谢',
        '變' => '变',
        '動' => '动',
        '機' => '机',
        '關' => '关',
        '門' => '门',
        '間' => '间',
        '長' => '长',
        '書' => '书',
        '學' => '学',
        '國' => '国',
        '體' => '体',
        '畫' => '画',
        '當' => '当',
        '無' => '无',
        '萬' => '万',
        '兩' => '两',
        '們' => '们',
        '買' => '买',
        '賣' => '卖',
        '車' => '车',
        '電' => '电',
        '視' => '视',
        '聲' => '声',
        '響' => '响',
        '夢' => '梦',
        '歡' => '欢',
        '樂' => '乐',
        '傷' => '伤',
        '淚' => '泪',
        '殺' => '杀',
        '戰' => '战',
        '師' => '师',
        '爺' => '爷',
        '媽' => '妈',
        '兒' => '儿',
        '孫' => '孙',
        '錢' => '钱',
        '銀' => '银',
        '寶' => '宝',
        '貴' => '贵',
        '館' => '馆',
        '廳' => '厅',
        '號' => '号',
        '裝' => '装',
        '備' => '备',
        '報' => '报',
        '導' => '导',
        '劇' => '剧',
        '場' => '场',
        '壓' => '压',
        '飛' => '飞',
        '風' => '风',
        '雲' => '云',
        '龍' => '龙',
        '鳳' => '凤',
        '馬' => '马',
        '鳥' => '鸟',
        '魚' => '鱼',
        '紅' => '红',
        '綠' => '绿',
        '藍' => '蓝',
        '黃' => '黄',
        '紙' => '纸',
        '線' => '线',
        '網' => '网',
        '結' => '结',
        '終' => '终',
        '續' => '续',
        '絕' => '绝',
        '繼' => '继',
        '紀' => '纪',
        '錄' => '录',
        '義' => '义',
        '證' => '证',
        '設' => '设',
        '計' => '计',
        '論' => '论',
        '試' => '试',
        '誠' => '诚',
        '課' => '课',
        '調' => '调',
        '談' => '谈',
        '議' => '议',
        '護' => '护',
        '讀' => '读',
        '運' => '运',
        '遠' => '远',
        '選' => '选',
        '達' => '达',
        '違' => '违',
        '連' => '连',
        '週' => '周',
        '適' => '适',
        '遺' => '遗',
        '醫' => '医',
        '鐵' => '铁',
        '鏡' => '镜',
        '鐘' => '钟',
        '鎮' => '镇',
        '鎖' => '锁',
        '陰' => '阴',
        '陽' => '阳',
        '隊' => '队',
        '階' => '阶',
        '際' => '际',
        '隨' => '随',
        '隱' => '隐',
        '雖' => '虽',
        '雙' => '双',
        '雜' => '杂',
        '靈' => '灵',
        '靜' => '静',
        '頁' => '页',
        '頂' => '顶',
        '順' => '顺',
        '須' => '须',
        '預' => '预',
        '領' => '领',
        '顏' => '颜',
        '題' => '题',
        '額' => '额',
        '願' => '愿',
        '類' => '类',
        '顧' => '顾',
        '顯' => '显',
        '飯' => '饭',
        '飲' => '饮',
        '養' => '养',
        '駕' => '驾',
        '驗' => '验',
        '驚' => '惊',
        '鮮' => '鲜',
        '黨' => '党',
        '齊' => '齐',
        '癢' => '痒',
        '幾' => '几',
        '條' => '条',
        '極' => '极',
        '熱' => '热',
        '燈' => '灯',
        '獨' => '独',
        '環' => '环',
        '確' => '确',
        '種' => '种',
        '稱' => '称',
        '穩' => '稳',
        '簡' => '简',
        '約' => '约',
        '級' => '级',
        '細' => '细',
        '緊' => '紧',
        '練' => '练',
        '織' => '织',
        '繞' => '绕',
        '聯' => '联',
        '聰' => '聪',
        '職' => '职',
        '脫' => '脱',
        '臉' => '脸',
        '臨' => '临',
        '舉' => '举',
        '節' => '节',
        '葉' => '叶',
        '藥' => '药',
        '蘇' => '苏',
        '藝' => '艺',
        '補' => '补',
        '製' => '制',
        '複' => '复',
        '觀' => '观',
        '規' => '规',
        '討' => '讨',
        '講' => '讲',
        '許' => '许',
        '訪' => '访',
        '評' => '评',
        '詞' => '词',
        '譯' => '译',
        '詩' => '诗',
        '詳' => '详',
        '誤' => '误',
        '諸' => '诸',
        '諾' => '诺',
        '責' => '责',
        '費' => '费',
        '貼' => '贴',
        '賀' => '贺',
        '資' => '资',
        '質' => '质',
        '賞' => '赏',
        '賢' => '贤',
        '賠' => '赔',
        '賴' => '赖',
        '賺' => '赚',
        '賽' => '赛',
        '贊' => '赞',
        '贈' => '赠',
        '贏' => '赢',
        '趕' => '赶',
        '趙' => '赵',
        '趨' => '趋',
        '躍' => '跃',
        '轉' => '转',
        '輪' => '轮',
        '軟' => '软',
        '較' => '较',
        '載' => '载',
        '輕' => '轻',
        '輛' => '辆',
        '輩' => '辈',
        '輝' => '辉',
        '輸' => '输',
        '辦' => '办',
        '辭' => '辞',
        '遲' => '迟',
        '鄰' => '邻',
        '釋' => '释',
        '針' => '针',
        '銅' => '铜',
        '銘' => '铭',
        '銷' => '销',
        '鋒' => '锋',
        '錦' => '锦',
        '鍵' => '键',
        '閉' => '闭',
        '閒' => '闲',
        '閣' => '阁',
        '閱' => '阅',
        '陳' => '陈',
        '陸' => '陆',
        '險' => '险',
        '隻' => '只',
        '霧' => '雾',
        '項' => '项',
        '頑' => '顽',
        '頓' => '顿',
        '頻' => '频',
        '飾' => '饰',
        '駁' => '驳',
        '駐' => '驻',
        '駛' => '驶',
        '騎' => '骑',
        '騙' => '骗',
        '騷' => '骚',
        '驅' => '驱',
        '髮' => '发',
        '鬧' => '闹',
        '鬱' => '郁',
        '魯' => '鲁',
        '鳴' => '鸣',
        '鴨' => '鸭',
        '鴻' => '鸿',
        '鵝' => '鹅',
        '鷹' => '鹰',
        '麥' => '麦',
        '齒' => '齿',
        '齡' => '龄',
        '龜' => '龟',
        _ => ch,
    }
}

fn is_cjk_ideograph(ch: char) -> bool {
    matches!(ch as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

fn is_clause_particle(ch: char) -> bool {
    matches!(ch, '了' | '的' | '吗' | '吧' | '啊' | '呢')
}

fn is_phrase_sep(ch: char) -> bool {
    matches!(ch, ' ' | '，' | ',' | '、' | '。')
}

const ASR_CC_BOILERPLATE: &[&str] = &[
    "请不吝点赞订阅",
    "请不吝点赞",
    "点赞订阅",
    "订阅转发",
    "打赏支持",
    "感谢观看",
    "字幕组",
    "字幕提供",
    "由Amara",
    "优优独播剧场",
    "Thanks for watching",
    "MBC 뉴스",
];

fn strip_asr_bracket_noise(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0_usize;
    while i < chars.len() {
        let ch = chars[i];
        let close = match ch {
            '(' => Some(')'),
            '（' => Some('）'),
            '[' => Some(']'),
            '【' => Some('】'),
            '<' => Some('>'),
            '♪' => {
                if let Some(rel) = chars[i + 1..]
                    .iter()
                    .take(17)
                    .position(|&c| c == '♪' || c == '♫')
                    && rel <= 16
                {
                    i += rel + 2;
                    continue;
                }
                i += 1;
                continue;
            }
            '♫' => {
                i += 1;
                continue;
            }
            _ => None,
        };
        if let Some(end_ch) = close {
            let max_end = (i + 1 + 17).min(chars.len());
            let mut matched_end: Option<usize> = None;
            for (j, &cand) in chars[i + 1..max_end].iter().enumerate() {
                if cand == ch {
                    // Non-nested only
                    break;
                }
                if cand == end_ch {
                    if j <= 16 {
                        matched_end = Some(i + 1 + j);
                    }
                    break;
                }
            }
            if let Some(end_idx) = matched_end {
                i = end_idx + 1;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }

    let mut trimmed = out.trim().to_string();
    let mut changed = true;
    while changed && !trimmed.is_empty() {
        changed = false;
        let t_low = trimmed.to_lowercase();
        for &bp in ASR_CC_BOILERPLATE {
            let bp_low = bp.to_lowercase();
            if t_low == bp_low {
                trimmed.clear();
                changed = true;
                break;
            }
            if t_low.ends_with(&bp_low) {
                let keep_bytes = trimmed.len().saturating_sub(bp.len());
                if trimmed.is_char_boundary(keep_bytes) {
                    trimmed = trimmed[..keep_bytes]
                        .trim_end_matches(|c: char| {
                            c.is_whitespace()
                                || matches!(
                                    c,
                                    '，' | ',' | '。' | '.' | '、' | '!' | '！' | '|' | '-'
                                )
                        })
                        .to_string();
                    changed = true;
                    break;
                }
            }
            if t_low.starts_with(&bp_low) && t_low.len() <= bp_low.len() + 24 {
                let rest = trimmed[bp.len()..].trim_start();
                if rest.is_empty()
                    || ASR_CC_BOILERPLATE
                        .iter()
                        .any(|&other| rest.to_lowercase().contains(&other.to_lowercase()))
                {
                    trimmed = rest.to_string();
                    changed = true;
                    break;
                }
            }
        }
    }
    trimmed
}

/// Returns `true` when raw ASR subtitle text contains Whisper stage-direction brackets,
/// music symbols, CC hallucination boilerplate, or no alphanumeric/CJK characters.
pub(crate) fn has_asr_hygiene_noise(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    if strip_asr_bracket_noise(trimmed).trim() != trimmed {
        return true;
    }
    let cleaned = clean_chinese_asr_text(trimmed);
    !cleaned
        .chars()
        .any(|c| c.is_alphanumeric() || is_cjk_ideograph(c))
}

/// Pure-Rust Chinese ASR post-processor: strips Whisper stage-direction brackets/CC boilerplate,
/// normalizes whitespace and common Traditional Whisper characters to Simplified Chinese, collapses
/// 3+ repeated CJK chars and exact repeated phrases (`len >= 3`), and strips hallucinated trailing
/// stutters before ellipsis.
pub fn clean_chinese_asr_text(raw: &str) -> String {
    let stripped = strip_asr_bracket_noise(raw);
    let mut norm = String::with_capacity(stripped.len());
    let mut prev_space = false;
    for ch in stripped.trim().chars() {
        let c = if ch == '\u{3000}' {
            ' '
        } else {
            traditional_to_simplified_char(ch)
        };
        if c == ' ' {
            if !prev_space && !norm.is_empty() {
                norm.push(' ');
            }
            prev_space = true;
        } else {
            norm.push(c);
            prev_space = false;
        }
    }
    let norm = norm.trim_end();
    if norm.is_empty() {
        return String::new();
    }

    // Collapse 3+ consecutive identical CJK characters (e.g. "啊啊啊" -> "啊啊").
    let mut chars: Vec<char> = Vec::with_capacity(norm.chars().count());
    let mut run_len = 0_usize;
    for ch in norm.chars() {
        if is_cjk_ideograph(ch) && chars.last() == Some(&ch) {
            run_len += 1;
            if run_len >= 3 {
                continue;
            }
        } else {
            run_len = 1;
        }
        chars.push(ch);
    }

    // Strip trailing Whisper stutter before ellipsis (e.g. "因为今夜你来了你..." -> "因为今夜你来了").
    let had_ellipsis = chars.ends_with(&['.', '.']) || chars.last() == Some(&'…');
    if had_ellipsis {
        while matches!(chars.last(), Some('.' | '…' | ' ' | '，' | ',')) {
            chars.pop();
        }
        for k in (1..=2).rev() {
            if chars.len() <= k + 2 {
                continue;
            }
            let tail_start = chars.len() - k;
            let tail = &chars[tail_start..];
            if !tail.iter().all(|&c| !c.is_ascii_punctuation() && c != ' ') {
                continue;
            }
            let particle_idx = tail_start - 1;
            if !is_clause_particle(chars[particle_idx]) {
                continue;
            }
            let win_start = particle_idx.saturating_sub(5);
            let win_end = particle_idx.saturating_sub(1);
            let matched = if win_end >= win_start + k {
                (win_start..=(win_end - k)).any(|p| &chars[p..p + k] == tail)
            } else {
                false
            };
            let single_matched = k == 1
                && (win_start..particle_idx).any(|p| particle_idx - p >= 2 && chars[p] == tail[0]);
            if matched || single_matched {
                chars.truncate(tail_start);
                break;
            }
        }
    }

    // Collapse consecutive exact repeated phrases of length >= 3 (optional single separator).
    let mut changed = true;
    while changed {
        changed = false;
        let len = chars.len();
        'outer: for i in 0..len {
            let max_p = (len - i) / 2;
            for p_len in (3..=max_p).rev() {
                if i + 2 * p_len <= len && chars[i..i + p_len] == chars[i + p_len..i + 2 * p_len] {
                    chars.drain(i + p_len..i + 2 * p_len);
                    changed = true;
                    break 'outer;
                }
                if i + 2 * p_len < len
                    && is_phrase_sep(chars[i + p_len])
                    && chars[i..i + p_len] == chars[i + p_len + 1..i + 2 * p_len + 1]
                {
                    chars.drain(i + p_len..i + 2 * p_len + 1);
                    changed = true;
                    break 'outer;
                }
            }
        }
    }

    chars.into_iter().collect::<String>().trim().to_string()
}

/// Inserts transcribed `AsrSegment` entries into `project.subtitle_track`.
pub fn apply_transcript_to_project(
    project: &mut TimelineProject,
    transcript: &AsrTranscript,
    style: SubtitleStyle,
    position: SubtitlePosition,
) -> Result<Vec<String>, RenderError> {
    let mut created_ids = Vec::new();
    for seg in &transcript.segments {
        let text = seg.text.trim();
        if text.is_empty() {
            continue;
        }
        let start = seg.start_sec.max(0.0);
        let end = if seg.end_sec > start {
            seg.end_sec
        } else {
            start + 0.25
        };
        let words: Vec<TimedWord> = seg
            .words
            .iter()
            .map(|w| TimedWord {
                text: w.word.clone(),
                start_sec: w.start_sec.max(start),
                end_sec: w.end_sec.min(end).max(w.start_sec.max(start) + 0.04),
                confidence: w.probability,
                is_filler: false,
            })
            .collect();
        let id = if words.is_empty() {
            project
                .add_subtitle(start, end, text.to_string(), style, position)
                .map_err(|e| RenderError::Timeline(e.to_string()))?
        } else {
            project
                .add_subtitle_with_words(
                    start,
                    end,
                    text.to_string(),
                    style,
                    position,
                    kumocut_timeline::SubtitleAnimation::KaraokePop,
                    words,
                )
                .map_err(|e| RenderError::Timeline(e.to_string()))?
        };
        created_ids.push(id);
    }
    Ok(created_ids)
}

// ---------------------------------------------------------------------------
// 1. OpenAI Whisper HTTP Backend
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct OpenAiWhisperHttpBackend;

impl OpenAiWhisperHttpBackend {
    pub fn new() -> Self {
        Self
    }
}

impl AsrBackend for OpenAiWhisperHttpBackend {
    fn name(&self) -> &str {
        "openai-http"
    }

    fn transcribe(
        &self,
        audio_wav: &Path,
        opts: &AsrOptions,
    ) -> Result<AsrTranscript, RenderError> {
        let endpoint = opts
            .endpoint_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("https://api.openai.com/v1/audio/transcriptions");
        let model = opts
            .model
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("whisper-1");

        let mut form = Form::new()
            .file("file", audio_wav)
            .map_err(|e| RenderError::Asr(format!("attach audio file: {e}")))?
            .text("model", model)
            .text("response_format", "verbose_json");

        if let Some(lang) = opts.language.as_deref().filter(|s| !s.trim().is_empty()) {
            form = form.text("language", lang);
        }
        if let Some(prompt) = opts.prompt.as_deref().filter(|s| !s.trim().is_empty()) {
            form = form.text("prompt", prompt);
        }

        ensure_rustls_provider();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into();

        let mut req = agent.post(endpoint);
        let env_key = std::env::var("OPENAI_API_KEY").ok();
        let api_key = opts
            .api_key
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| env_key.as_deref().filter(|s| !s.trim().is_empty()));
        if let Some(key) = api_key {
            req = req.header("Authorization", &format!("Bearer {key}"));
        }

        let mut resp = req
            .send(form)
            .map_err(|e| RenderError::Http(format!("POST {endpoint}: {e}")))?;
        let body = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| RenderError::Http(format!("read response from {endpoint}: {e}")))?;

        let duration_hint = wav_duration_sec(audio_wav).unwrap_or(0.0);
        parse_whisper_json_str(self.name(), &body, duration_hint)
    }
}

// ---------------------------------------------------------------------------
// 2. External Whisper CLI Backend
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct WhisperCliBackend;

impl WhisperCliBackend {
    pub fn new() -> Self {
        Self
    }
}

impl AsrBackend for WhisperCliBackend {
    fn name(&self) -> &str {
        "whisper-cli"
    }

    fn transcribe(
        &self,
        audio_wav: &Path,
        opts: &AsrOptions,
    ) -> Result<AsrTranscript, RenderError> {
        let cli_bin = resolve_whisper_cli_bin(opts.cli_bin.as_deref())?;
        let out_dir = TempDir::new()?;

        let mut args = vec![
            audio_wav.to_string_lossy().to_string(),
            "--output_format".to_string(),
            "json".to_string(),
            "--output_dir".to_string(),
            out_dir.path().to_string_lossy().to_string(),
        ];
        if let Some(model) = opts.model.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--model".to_string());
            args.push(model.to_string());
        }
        if let Some(lang) = opts.language.as_deref().filter(|s| !s.trim().is_empty()) {
            args.push("--language".to_string());
            args.push(lang.to_string());
        }

        run_command(&cli_bin, &args)?;

        let stem = audio_wav
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio");
        let duration_hint = wav_duration_sec(audio_wav).unwrap_or(0.0);

        let preferred_json = out_dir.path().join(format!("{stem}.json"));
        if preferred_json.exists() {
            let raw = fs::read_to_string(&preferred_json)?;
            return parse_whisper_json_str(self.name(), &raw, duration_hint);
        }

        let preferred_srt = out_dir.path().join(format!("{stem}.srt"));
        if preferred_srt.exists() {
            let raw = fs::read_to_string(&preferred_srt)?;
            return parse_srt_str(self.name(), &raw, opts.language.clone(), duration_hint);
        }

        // Fall back to any .json or .srt file written into out_dir.
        let mut first_json = None;
        let mut first_srt = None;
        for entry in fs::read_dir(out_dir.path())? {
            let entry = entry?;
            let path = entry.path();
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if ext.eq_ignore_ascii_case("json") && first_json.is_none() {
                    first_json = Some(path);
                } else if ext.eq_ignore_ascii_case("srt") && first_srt.is_none() {
                    first_srt = Some(path);
                }
            }
        }

        if let Some(path) = first_json {
            let raw = fs::read_to_string(path)?;
            return parse_whisper_json_str(self.name(), &raw, duration_hint);
        }
        if let Some(path) = first_srt {
            let raw = fs::read_to_string(path)?;
            return parse_srt_str(self.name(), &raw, opts.language.clone(), duration_hint);
        }

        Err(RenderError::Asr(format!(
            "whisper CLI '{cli_bin}' succeeded but produced no .json or .srt output in {}",
            out_dir.path().display()
        )))
    }
}

fn resolve_whisper_cli_bin(explicit: Option<&str>) -> Result<String, RenderError> {
    if let Some(bin) = explicit.filter(|s| !s.trim().is_empty()) {
        return Ok(bin.to_string());
    }
    for candidate in ["whisper", "whisper-cli"] {
        if std::process::Command::new(candidate)
            .arg("--help")
            .output()
            .is_ok()
        {
            return Ok(candidate.to_string());
        }
    }
    Err(RenderError::BinaryNotFound(
        "whisper (or specify --cli-bin)".to_string(),
    ))
}

// ---------------------------------------------------------------------------
// 3. Transcript Import Backend (SRT / VTT / JSON / TXT)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct TranscriptImportBackend {
    pub path: Option<PathBuf>,
}

impl TranscriptImportBackend {
    pub fn new() -> Self {
        Self { path: None }
    }

    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Some(path.into()),
        }
    }
}

impl AsrBackend for TranscriptImportBackend {
    fn name(&self) -> &str {
        "import"
    }

    fn transcribe(
        &self,
        audio_wav: &Path,
        opts: &AsrOptions,
    ) -> Result<AsrTranscript, RenderError> {
        let transcript_path = opts
            .transcript_path
            .as_deref()
            .or(self.path.as_deref())
            .ok_or_else(|| {
                RenderError::Asr(
                    "TranscriptImportBackend requires opts.transcript_path".to_string(),
                )
            })?;

        if !transcript_path.exists() {
            return Err(RenderError::Asr(format!(
                "transcript file does not exist: {}",
                transcript_path.display()
            )));
        }

        let raw = fs::read_to_string(transcript_path)?;
        let duration_hint = wav_duration_sec(audio_wav).unwrap_or(0.0);
        let ext = transcript_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        match ext.as_str() {
            "srt" => parse_srt_str(self.name(), &raw, opts.language.clone(), duration_hint),
            "vtt" => parse_vtt_str(self.name(), &raw, opts.language.clone(), duration_hint),
            "json" => parse_whisper_json_str(self.name(), &raw, duration_hint),
            "txt" => parse_txt_str(self.name(), &raw, opts.language.clone(), duration_hint),
            _ => {
                // Auto-detect from content when extension is omitted/unusual.
                let clean = strip_bom_and_crlf(&raw);
                let trimmed = clean.trim_start();
                if trimmed.starts_with('{') || trimmed.starts_with('[') {
                    parse_whisper_json_str(self.name(), &raw, duration_hint)
                } else if trimmed.starts_with("WEBVTT") {
                    parse_vtt_str(self.name(), &raw, opts.language.clone(), duration_hint)
                } else if clean.contains("-->") {
                    parse_srt_str(self.name(), &raw, opts.language.clone(), duration_hint)
                } else {
                    parse_txt_str(self.name(), &raw, opts.language.clone(), duration_hint)
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 4. Deterministic Mock Backend
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct MockAsrBackend {
    pub custom_segments: Option<Vec<AsrSegment>>,
    pub language: Option<String>,
}

impl MockAsrBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_segments(segments: Vec<AsrSegment>) -> Self {
        Self {
            custom_segments: Some(segments),
            language: Some("en".to_string()),
        }
    }
}

impl AsrBackend for MockAsrBackend {
    fn name(&self) -> &str {
        "mock"
    }

    fn transcribe(
        &self,
        audio_wav: &Path,
        opts: &AsrOptions,
    ) -> Result<AsrTranscript, RenderError> {
        let duration = wav_duration_sec(audio_wav).unwrap_or(2.0).max(0.2);
        let language = opts
            .language
            .clone()
            .or_else(|| self.language.clone())
            .or_else(|| Some("en".to_string()));

        if let Some(custom) = &self.custom_segments {
            let max_end = custom.iter().map(|s| s.end_sec).fold(duration, f64::max);
            return Ok(AsrTranscript {
                backend: self.name().to_string(),
                language,
                duration_sec: round3(max_end),
                segments: custom.clone(),
            });
        }

        let seg_count = if duration >= 2.4 { 2 } else { 1 };
        let mut segments = Vec::with_capacity(seg_count);
        if seg_count == 1 {
            let s = 0.1_f64.min(duration * 0.1);
            let e = (duration - 0.1).max(s + 0.2);
            segments.push(AsrSegment {
                id: 0,
                start_sec: round3(s),
                end_sec: round3(e),
                text: "You really thought I wouldn't find out?".to_string(),
                words: vec![
                    AsrWord {
                        word: "You".to_string(),
                        start_sec: round3(s),
                        end_sec: round3(s + (e - s) * 0.25),
                        probability: Some(0.98),
                    },
                    AsrWord {
                        word: "really".to_string(),
                        start_sec: round3(s + (e - s) * 0.25),
                        end_sec: round3(s + (e - s) * 0.55),
                        probability: Some(0.97),
                    },
                    AsrWord {
                        word: "did?".to_string(),
                        start_sec: round3(s + (e - s) * 0.55),
                        end_sec: round3(e),
                        probability: Some(0.99),
                    },
                ],
            });
        } else {
            let mid = duration * 0.5;
            segments.push(AsrSegment {
                id: 0,
                start_sec: 0.1,
                end_sec: round3((mid - 0.08).max(0.35)),
                text: "Hold on, let me explain everything!".to_string(),
                words: vec![],
            });
            segments.push(AsrSegment {
                id: 1,
                start_sec: round3(mid + 0.05),
                end_sec: round3((duration - 0.1).max(mid + 0.3)),
                text: "It's too late for excuses now.".to_string(),
                words: vec![],
            });
        }

        Ok(AsrTranscript {
            backend: self.name().to_string(),
            language,
            duration_sec: round3(duration),
            segments,
        })
    }
}

// ---------------------------------------------------------------------------
// 5. Offline FFmpeg Built-in Whisper Backend (GPU + automatic CPU fallback)
// ---------------------------------------------------------------------------

pub const WHISPER_HF_BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

/// Default local directory for cached whisper.cpp GGML model files.
pub fn default_whisper_model_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("kumocut").join("models");
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("kumocut").join("models");
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("kumocut")
            .join("models");
    }
    PathBuf::from("models")
}

/// Returns the expected local path for a named GGML Whisper model (`tiny`, `base`, `small`, `medium`).
pub fn whisper_model_path(model_name: &str) -> PathBuf {
    let clean = model_name
        .trim()
        .trim_start_matches("ggml-")
        .trim_end_matches(".bin");
    default_whisper_model_dir().join(format!("ggml-{clean}.bin"))
}

/// Resolves an explicit model name/path or `"auto"` to the highest-quality cached GGML model
/// (`large-v3-turbo` → `medium` → `small` → `base` → `tiny`), defaulting to `base`.
pub fn resolve_whisper_model_path(model_name: &str) -> PathBuf {
    let trimmed = model_name.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        for candidate in ["large-v3-turbo", "medium", "small", "base", "tiny"] {
            let p = whisper_model_path(candidate);
            if p.is_file() {
                return p;
            }
        }
        return whisper_model_path("base");
    }
    let explicit = PathBuf::from(trimmed);
    if explicit.is_file() {
        explicit
    } else {
        whisper_model_path(trimmed)
    }
}

/// Downloads a whisper.cpp GGML model (`tiny`, `base`, `small`, `medium`) using pure-Rust TLS.
pub fn download_whisper_model(
    model_name: &str,
    dest_dir: Option<&Path>,
) -> Result<PathBuf, RenderError> {
    let clean = model_name
        .trim()
        .trim_start_matches("ggml-")
        .trim_end_matches(".bin");
    match clean {
        "tiny" | "base" | "small" | "medium" | "tiny.en" | "base.en" | "small.en" => {}
        other => {
            return Err(RenderError::Asr(format!(
                "unsupported whisper model '{other}'; expected tiny, base, small, or medium"
            )));
        }
    }
    let dir = dest_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(default_whisper_model_dir);
    let dest = dir.join(format!("ggml-{clean}.bin"));
    let url = format!("{WHISPER_HF_BASE_URL}/ggml-{clean}.bin");
    download_whisper_model_from_url(&url, &dest)
}

/// Downloads a Whisper model binary from an explicit URL to `dest` via atomic `.part` rename.
pub fn download_whisper_model_from_url(url: &str, dest: &Path) -> Result<PathBuf, RenderError> {
    if dest.exists() && dest.metadata().map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(dest.to_path_buf());
    }
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    ensure_rustls_provider();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();

    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| RenderError::Http(format!("GET {url}: {e}")))?;

    let part_path = dest.with_extension("bin.part");
    let mut reader = resp.body_mut().as_reader();
    let mut file = fs::File::create(&part_path)?;
    let copied = std::io::copy(&mut reader, &mut file)
        .map_err(|e| RenderError::Http(format!("download stream {url}: {e}")))?;
    if copied == 0 {
        let _ = fs::remove_file(&part_path);
        return Err(RenderError::Http(format!("empty download from {url}")));
    }
    drop(file);
    fs::rename(&part_path, dest)?;
    Ok(dest.to_path_buf())
}

/// Escapes a filesystem path specifically for FFmpeg 9.1 `whisper` filter options,
/// where `avfilter_graph_parse2` strips one layer of escaping before option parsing (`C\\:/...`).
pub fn escape_whisper_filter_path(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    let mut out = String::with_capacity(normalized.len() + 8);
    for ch in normalized.chars() {
        match ch {
            ':' => out.push_str("\\\\:"),
            '\'' | '[' | ']' | ',' | ';' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Builds the FFmpeg `whisper` audio filter expression using JSONL output and FFmpeg 9.1-safe escaping.
pub fn build_ffmpeg_whisper_filter(
    model_path: &Path,
    dest_path: &Path,
    language: Option<&str>,
    use_gpu: bool,
) -> String {
    build_ffmpeg_whisper_filter_with_opts(model_path, dest_path, language, use_gpu, "json", None)
}

/// Builds an FFmpeg `whisper` filter expression with explicit output format (`json`/`srt`) and optional `max_len`.
pub fn build_ffmpeg_whisper_filter_with_opts(
    model_path: &Path,
    dest_path: &Path,
    language: Option<&str>,
    use_gpu: bool,
    format: &str,
    max_len: Option<u32>,
) -> String {
    let escaped_model = escape_whisper_filter_path(model_path);
    let escaped_dest = escape_whisper_filter_path(dest_path);
    let lang = language
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("auto");
    let gpu_flag = if use_gpu { 1 } else { 0 };
    let mut expr = format!(
        "whisper=model={escaped_model}:language={lang}:use_gpu={gpu_flag}:format={format}:queue=3:destination={escaped_dest}"
    );
    if let Some(ml) = max_len
        && ml > 0
    {
        expr.push_str(&format!(":max_len={ml}"));
    }
    expr
}

/// Parses FFmpeg 9.1 `whisper` JSONL output (`{"start":ms,"end":ms,"text":"...","language":"..."}`)
/// into `AsrTranscript`, populating per-token `AsrWord` timings and grouping short tokens into clauses.
pub fn parse_ffmpeg_whisper_jsonl_str(
    backend_name: &str,
    raw: &str,
    language_hint: Option<String>,
    duration_hint: f64,
) -> Result<AsrTranscript, RenderError> {
    let clean = strip_bom_and_crlf(raw);
    let mut tokens: Vec<(f64, f64, String)> = Vec::new();
    let mut detected_lang = language_hint;

    for line in clean.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let val: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if detected_lang.is_none()
            && let Some(l) = val.get("language").and_then(Value::as_str)
            && !l.trim().is_empty()
        {
            detected_lang = Some(l.trim().to_string());
        }
        let Some(text) = val.get("text").and_then(Value::as_str) else {
            continue;
        };
        let t_clean = text.trim();
        if t_clean.is_empty() {
            continue;
        }
        // FFmpeg whisper JSONL timestamps are integers in milliseconds.
        let start_ms = val.get("start").and_then(Value::as_f64).unwrap_or(0.0);
        let end_ms = val
            .get("end")
            .and_then(Value::as_f64)
            .unwrap_or(start_ms + 200.0);
        let st = (start_ms / 1000.0).max(0.0);
        let en = (end_ms / 1000.0).max(st + 0.04);
        tokens.push((round3(st), round3(en), t_clean.to_string()));
    }

    let mut segments: Vec<AsrSegment> = Vec::new();
    let mut cur_words: Vec<AsrWord> = Vec::new();
    let mut cur_units = 0.0_f64;
    let is_zh = detected_lang
        .as_deref()
        .is_some_and(|l| l.to_ascii_lowercase().starts_with("zh"));
    let max_units = if is_zh { 16.0 } else { 28.0 };

    let flush = |cur: &mut Vec<AsrWord>, segs: &mut Vec<AsrSegment>| {
        if cur.is_empty() {
            return;
        }
        let st = cur.first().unwrap().start_sec;
        let en = cur.last().unwrap().end_sec.max(st + 0.1);
        let mut text = String::new();
        for (i, w) in cur.iter().enumerate() {
            if i > 0
                && w.word.is_ascii()
                && cur[i - 1].word.is_ascii()
                && !w.word.starts_with(['.', ',', '!', '?', ';', ':'])
            {
                text.push(' ');
            }
            text.push_str(&w.word);
        }
        let id = segs.len();
        segs.push(AsrSegment {
            id,
            start_sec: st,
            end_sec: en,
            text: text.trim().to_string(),
            words: std::mem::take(cur),
        });
    };

    for (st, en, tok) in tokens {
        let wt: f64 = tok
            .chars()
            .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
            .sum();
        if let Some(prev) = cur_words.last() {
            let gap = st - prev.end_sec;
            let ends_punct = prev
                .word
                .ends_with(['。', '！', '？', '；', '，', '.', '!', '?', ';', ',']);
            if gap > 0.45 || (ends_punct && cur_units >= 4.0) || cur_units + wt > max_units {
                flush(&mut cur_words, &mut segments);
                cur_units = 0.0;
            }
        }
        cur_words.push(AsrWord {
            word: tok,
            start_sec: st,
            end_sec: en,
            probability: None,
        });
        cur_units += wt;
    }
    flush(&mut cur_words, &mut segments);

    let dur = segments
        .iter()
        .map(|s| s.end_sec)
        .fold(duration_hint, f64::max);
    Ok(AsrTranscript {
        backend: backend_name.to_string(),
        language: detected_lang,
        duration_sec: round3(dur),
        segments,
    })
}

#[derive(Debug, Clone)]
pub struct FfmpegWhisperBackend {
    pub model_path: PathBuf,
    pub use_gpu: bool,
}

impl FfmpegWhisperBackend {
    pub fn new(model_path: impl Into<PathBuf>, use_gpu: bool) -> Self {
        Self {
            model_path: model_path.into(),
            use_gpu,
        }
    }

    pub fn from_model_name(model_name: &str, use_gpu: bool) -> Self {
        Self {
            model_path: whisper_model_path(model_name),
            use_gpu,
        }
    }
}

impl AsrBackend for FfmpegWhisperBackend {
    fn name(&self) -> &str {
        "ffmpeg-whisper"
    }

    fn transcribe(
        &self,
        audio_wav: &Path,
        opts: &AsrOptions,
    ) -> Result<AsrTranscript, RenderError> {
        ensure_ffmpeg()?;
        if !self.model_path.exists() {
            return Err(RenderError::Asr(format!(
                "whisper model file not found: {} (run `kumocut asr download-model --model base`)",
                self.model_path.display()
            )));
        }

        let td = TempDir::new()?;
        let json_path = td.path().join("transcript.json");
        let lang = opts.language.as_deref();
        let max_len = opts
            .max_len
            .or(if opts.word_timestamps { Some(1) } else { None });

        let try_run = |use_gpu: bool| -> Result<(), RenderError> {
            let _ = fs::remove_file(&json_path);
            let filter = build_ffmpeg_whisper_filter_with_opts(
                &self.model_path,
                &json_path,
                lang,
                use_gpu,
                "json",
                max_len,
            );
            let args = vec![
                "-i".to_string(),
                audio_wav.to_string_lossy().to_string(),
                "-vn".to_string(),
                "-af".to_string(),
                filter,
                "-f".to_string(),
                "null".to_string(),
                "-".to_string(),
            ];
            run_command("ffmpeg", &args)?;
            Ok(())
        };

        if let Err(gpu_err) = try_run(self.use_gpu) {
            if self.use_gpu {
                eprintln!("kumocut: ffmpeg whisper GPU run failed ({gpu_err}), retrying on CPU...");
                try_run(false)?;
            } else {
                return Err(gpu_err);
            }
        }

        let raw = if json_path.exists() {
            fs::read_to_string(&json_path)?
        } else {
            String::new()
        };
        let duration_hint = wav_duration_sec(audio_wav).unwrap_or(0.0);
        parse_ffmpeg_whisper_jsonl_str(self.name(), &raw, opts.language.clone(), duration_hint)
    }
}

// ---------------------------------------------------------------------------
// Parsers & Helpers
// ---------------------------------------------------------------------------

fn strip_bom_and_crlf(raw: &str) -> String {
    raw.trim_start_matches('\u{feff}').replace("\r\n", "\n")
}

fn wav_duration_sec(path: &Path) -> Option<f64> {
    let reader = hound::WavReader::open(path).ok()?;
    let spec = reader.spec();
    if spec.sample_rate == 0 || spec.channels == 0 {
        return None;
    }
    let frames = reader.duration();
    Some(frames as f64 / spec.sample_rate as f64)
}

pub(crate) fn parse_whisper_json_str(
    backend_name: &str,
    raw: &str,
    duration_hint: f64,
) -> Result<AsrTranscript, RenderError> {
    let clean = strip_bom_and_crlf(raw);
    let val: Value = serde_json::from_str(&clean)?;

    // Direct AsrTranscript payload support
    if val.get("segments").is_some()
        && val.get("backend").is_some()
        && val.get("duration_sec").is_some()
        && let Ok(mut parsed) = serde_json::from_value::<AsrTranscript>(val.clone())
    {
        if parsed.backend.trim().is_empty() {
            parsed.backend = backend_name.to_string();
        }
        return Ok(parsed);
    }

    // Bare array of segments support
    if let Some(arr) = val.as_array() {
        let segments = parse_json_segments(arr, &[]);
        let dur = segments
            .iter()
            .map(|s| s.end_sec)
            .fold(duration_hint, f64::max);
        return Ok(AsrTranscript {
            backend: backend_name.to_string(),
            language: None,
            duration_sec: round3(dur),
            segments,
        });
    }

    let language = val
        .get("language")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let top_words = val
        .get("words")
        .and_then(Value::as_array)
        .map(|a| parse_json_words(a))
        .unwrap_or_default();

    let mut segments = val
        .get("segments")
        .and_then(Value::as_array)
        .map(|arr| parse_json_segments(arr, &top_words))
        .unwrap_or_default();

    if segments.is_empty()
        && let Some(text) = val.get("text").and_then(Value::as_str)
        && !text.trim().is_empty()
    {
        let end = duration_hint.max(1.0);
        segments.push(AsrSegment {
            id: 0,
            start_sec: 0.0,
            end_sec: round3(end),
            text: text.trim().to_string(),
            words: top_words,
        });
    }

    let duration_sec = val
        .get("duration")
        .or_else(|| val.get("duration_sec"))
        .and_then(Value::as_f64)
        .unwrap_or_else(|| {
            segments
                .iter()
                .map(|s| s.end_sec)
                .fold(duration_hint, f64::max)
        });

    Ok(AsrTranscript {
        backend: backend_name.to_string(),
        language,
        duration_sec: round3(duration_sec),
        segments,
    })
}

fn parse_json_words(arr: &[Value]) -> Vec<AsrWord> {
    arr.iter()
        .filter_map(|w| {
            let word = w
                .get("word")
                .or_else(|| w.get("text"))
                .and_then(Value::as_str)?
                .trim()
                .to_string();
            let start_sec = w
                .get("start")
                .or_else(|| w.get("start_sec"))
                .and_then(Value::as_f64)?;
            let end_sec = w
                .get("end")
                .or_else(|| w.get("end_sec"))
                .and_then(Value::as_f64)?;
            let probability = w
                .get("probability")
                .and_then(Value::as_f64)
                .map(|p| p as f32);
            Some(AsrWord {
                word,
                start_sec: round3(start_sec),
                end_sec: round3(end_sec),
                probability,
            })
        })
        .collect()
}

fn parse_json_segments(arr: &[Value], top_words: &[AsrWord]) -> Vec<AsrSegment> {
    let mut segments = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let id = item
            .get("id")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(idx);
        let start_sec = item
            .get("start")
            .or_else(|| item.get("start_sec"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let end_sec = item
            .get("end")
            .or_else(|| item.get("end_sec"))
            .and_then(Value::as_f64)
            .unwrap_or(start_sec + 0.5);
        let text = item
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if text.is_empty() {
            continue;
        }
        let mut words = item
            .get("words")
            .and_then(Value::as_array)
            .map(|a| parse_json_words(a))
            .unwrap_or_default();
        if words.is_empty() && !top_words.is_empty() {
            words = top_words
                .iter()
                .filter(|w| w.start_sec >= start_sec - 0.02 && w.end_sec <= end_sec + 0.02)
                .cloned()
                .collect();
        }
        segments.push(AsrSegment {
            id,
            start_sec: round3(start_sec),
            end_sec: round3(end_sec),
            text,
            words,
        });
    }
    segments
}

fn split_non_empty_blocks(clean: &str) -> Vec<Vec<&str>> {
    let mut blocks = Vec::new();
    let mut cur = Vec::new();
    for line in clean.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !cur.is_empty() {
                blocks.push(cur);
                cur = Vec::new();
            }
        } else {
            cur.push(trimmed);
        }
    }
    if !cur.is_empty() {
        blocks.push(cur);
    }
    blocks
}

fn parse_srt_str(
    backend_name: &str,
    raw: &str,
    language: Option<String>,
    duration_hint: f64,
) -> Result<AsrTranscript, RenderError> {
    let clean = strip_bom_and_crlf(raw);
    let mut segments = Vec::new();
    for lines in split_non_empty_blocks(&clean) {
        let Some(arrow_pos) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let Some((start_sec, end_sec)) = parse_timestamp_range(lines[arrow_pos]) else {
            continue;
        };
        let text = lines[arrow_pos + 1..].join(" ").trim().to_string();
        if text.is_empty() {
            continue;
        }
        segments.push(AsrSegment {
            id: segments.len(),
            start_sec: round3(start_sec),
            end_sec: round3(end_sec),
            text,
            words: vec![],
        });
    }
    let duration_sec = segments
        .iter()
        .map(|s| s.end_sec)
        .fold(duration_hint, f64::max);
    Ok(AsrTranscript {
        backend: backend_name.to_string(),
        language,
        duration_sec: round3(duration_sec),
        segments,
    })
}

fn parse_vtt_str(
    backend_name: &str,
    raw: &str,
    language: Option<String>,
    duration_hint: f64,
) -> Result<AsrTranscript, RenderError> {
    let clean = strip_bom_and_crlf(raw);
    let mut segments = Vec::new();
    for lines in split_non_empty_blocks(&clean) {
        let first = lines[0];
        if first.starts_with("NOTE") || first.starts_with("STYLE") || first.starts_with("REGION") {
            continue;
        }
        let Some(arrow_pos) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        if first.starts_with("WEBVTT") && arrow_pos == 0 {
            continue;
        }
        let Some((start_sec, end_sec)) = parse_timestamp_range(lines[arrow_pos]) else {
            continue;
        };
        let text = lines[arrow_pos + 1..].join(" ").trim().to_string();
        if text.is_empty() {
            continue;
        }
        segments.push(AsrSegment {
            id: segments.len(),
            start_sec: round3(start_sec),
            end_sec: round3(end_sec),
            text,
            words: vec![],
        });
    }
    let duration_sec = segments
        .iter()
        .map(|s| s.end_sec)
        .fold(duration_hint, f64::max);
    Ok(AsrTranscript {
        backend: backend_name.to_string(),
        language,
        duration_sec: round3(duration_sec),
        segments,
    })
}

static INIT_CRYPTO_PROVIDER: Once = Once::new();

fn ensure_rustls_provider() {
    INIT_CRYPTO_PROVIDER.call_once(|| {
        let _ = rustls_rustcrypto::provider().install_default();
    });
}

fn parse_txt_str(
    backend_name: &str,
    raw: &str,
    language: Option<String>,
    duration_hint: f64,
) -> Result<AsrTranscript, RenderError> {
    let clean = strip_bom_and_crlf(raw);
    let lines: Vec<&str> = clean
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return Ok(AsrTranscript {
            backend: backend_name.to_string(),
            language,
            duration_sec: round3(duration_hint),
            segments: vec![],
        });
    }

    let mut timestamped = Vec::new();
    let mut plain = Vec::new();
    for line in &lines {
        if let Some((s, e, txt)) = parse_bracketed_txt_line(line) {
            timestamped.push((s, e, txt));
        } else {
            plain.push(*line);
        }
    }

    let segments: Vec<AsrSegment> = if !timestamped.is_empty() {
        timestamped
            .into_iter()
            .enumerate()
            .map(|(id, (start_sec, end_sec, text))| AsrSegment {
                id,
                start_sec: round3(start_sec),
                end_sec: round3(end_sec),
                text,
                words: vec![],
            })
            .collect()
    } else {
        let total = if duration_hint > 0.2 {
            duration_hint
        } else {
            plain.len() as f64 * 2.0
        };
        let step = total / plain.len() as f64;
        plain
            .into_iter()
            .enumerate()
            .map(|(id, text)| {
                let start_sec = id as f64 * step;
                let end_sec = (id + 1) as f64 * step;
                AsrSegment {
                    id,
                    start_sec: round3(start_sec),
                    end_sec: round3(end_sec),
                    text: text.to_string(),
                    words: vec![],
                }
            })
            .collect()
    };

    let duration_sec = segments
        .iter()
        .map(|s| s.end_sec)
        .fold(duration_hint, f64::max);
    Ok(AsrTranscript {
        backend: backend_name.to_string(),
        language,
        duration_sec: round3(duration_sec),
        segments,
    })
}

fn parse_bracketed_txt_line(line: &str) -> Option<(f64, f64, String)> {
    let rest = line.strip_prefix('[')?;
    let (range_part, text_part) = rest.split_once(']')?;
    let (start_str, end_str) = range_part
        .split_once("->")
        .or_else(|| range_part.split_once('-'))?;
    let start = parse_timecode(start_str.trim())?;
    let end = parse_timecode(end_str.trim())?;
    let text = text_part.trim().to_string();
    if text.is_empty() || end <= start {
        return None;
    }
    Some((start, end, text))
}

fn parse_timestamp_range(line: &str) -> Option<(f64, f64)> {
    let (left, right) = line.split_once("-->")?;
    let start_tok = left.split_whitespace().next()?;
    // Ignore trailing VTT cue settings (e.g., `00:01.500 align:start position:0%`)
    let end_tok = right.split_whitespace().next()?;
    let start = parse_timecode(start_tok)?;
    let end = parse_timecode(end_tok)?;
    if end <= start {
        return None;
    }
    Some((start, end))
}

fn parse_timecode(raw: &str) -> Option<f64> {
    let norm = raw.trim().replace(',', ".");
    let parts: Vec<&str> = norm.split(':').collect();
    match parts.len() {
        2 => {
            let m: f64 = parts[0].parse().ok()?;
            let s: f64 = parts[1].parse().ok()?;
            Some(m * 60.0 + s)
        }
        3 => {
            let h: f64 = parts[0].parse().ok()?;
            let m: f64 = parts[1].parse().ok()?;
            let s: f64 = parts[2].parse().ok()?;
            Some(h * 3600.0 + m * 60.0 + s)
        }
        _ => norm.parse::<f64>().ok(),
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
