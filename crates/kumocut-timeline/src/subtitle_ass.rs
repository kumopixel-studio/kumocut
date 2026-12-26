use std::fmt::Write;

use crate::model::{
    SubtitleAnimation, SubtitlePosition, SubtitleSource, SubtitleStyle, TimedWord, TimelineProject,
};

pub fn generate_ass(project: &TimelineProject, font_name: Option<&str>) -> String {
    let w = project.canvas.width;
    let h = project.canvas.height;
    let has_cjk = project.subtitle_track.iter().any(|s| {
        s.text
            .chars()
            .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
    });
    let font = font_name.unwrap_or(if has_cjk { "Microsoft YaHei" } else { "Arial" });
    let base_size = ((h as f32) * 0.040)
        .min((w as f32) * 0.066)
        .round()
        .clamp(24.0, 96.0) as u32;
    let punch_size = ((base_size as f32) * 1.14).min((w as f32) * 0.076).round() as u32;
    let title_size = ((base_size as f32) * 1.34).min((w as f32) * 0.088).round() as u32;
    let cinema_size = ((h as f32) * 0.036)
        .min((w as f32) * 0.060)
        .round()
        .clamp(22.0, 76.0) as u32;
    let quote_size = ((h as f32) * 0.046)
        .min((w as f32) * 0.072)
        .round()
        .clamp(28.0, 88.0) as u32;
    let meta_size = ((h as f32) * 0.025)
        .min((w as f32) * 0.042)
        .round()
        .clamp(18.0, 46.0) as u32;
    let chapter_size = ((h as f32) * 0.056)
        .min((w as f32) * 0.090)
        .round()
        .clamp(32.0, 114.0) as u32;
    let kinetic_size = ((h as f32) * 0.118)
        .min((w as f32) * 0.20)
        .round()
        .clamp(56.0, 210.0) as u32;

    let is_portrait = h > w;
    let margin_h = ((w as f32) * if is_portrait { 0.08 } else { 0.06 })
        .round()
        .max(48.0) as u32;
    let margin_v = ((h as f32) * if is_portrait { 0.19 } else { 0.14 })
        .round()
        .max(24.0) as u32;
    let title_margin_v = ((h as f32) * 0.165).round().max(48.0) as u32;
    let cinema_margin_v = ((h as f32) * if is_portrait { 0.16 } else { 0.040 })
        .round()
        .max(24.0) as u32;
    let meta_margin_h = ((w as f32) * 0.045).round().max(32.0) as u32;
    let meta_margin_v = ((h as f32) * 0.145).round().max(32.0) as u32;
    let outline = ((base_size as f32) * 0.08).round().clamp(2.0, 8.0) as u32;

    let mut out = String::new();
    let _ = writeln!(out, "[Script Info]");
    let _ = writeln!(out, "Title: {}", project.name.replace(['\r', '\n'], " "));
    let _ = writeln!(out, "ScriptType: v4.00+");
    let _ = writeln!(out, "WrapStyle: 0");
    let _ = writeln!(out, "ScaledBorderAndShadow: yes");
    let _ = writeln!(out, "PlayResX: {w}");
    let _ = writeln!(out, "PlayResY: {h}");
    let _ = writeln!(out);
    let _ = writeln!(out, "[V4+ Styles]");
    let _ = writeln!(
        out,
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding"
    );
    let _ = writeln!(
        out,
        "Style: Default,{font},{base_size},&H00FFFFFF,&H0000FFFF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,{outline},2,2,{margin_h},{margin_h},{margin_v},1"
    );
    let _ = writeln!(
        out,
        "Style: Punch,{font},{punch_size},&H00FFFFFF,&H0000FFFF,&H00000000,&H90000000,-1,0,0,0,100,100,1,0,1,{},3,2,{margin_h},{margin_h},{margin_v},1",
        outline + 2
    );
    let _ = writeln!(
        out,
        "Style: TitleCard,{font},{title_size},&H00F8F6F0,&H0068D4FF,&H00121212,&H90000000,0,0,0,0,100,100,8,0,1,2,3,5,{margin_h},{margin_h},{title_margin_v},1"
    );
    let _ = writeln!(
        out,
        "Style: Cinema,{font},{cinema_size},&H00F4F2EC,&H0068D4FF,&H08080A0C,&H48000000,0,0,0,0,100,100,4,0,1,3,3,2,{margin_h},{margin_h},{cinema_margin_v},1"
    );
    let _ = writeln!(
        out,
        "Style: Quote,{font},{quote_size},&H00F7F5EF,&H0068D4FF,&H00101010,&H88000000,0,0,0,0,100,100,6,0,1,1,3,5,{margin_h},{margin_h},{margin_v},1"
    );
    let _ = writeln!(
        out,
        "Style: CornerMeta,{font},{meta_size},&H20ECEAE4,&H0068D4FF,&H40000000,&H70000000,0,0,0,0,100,100,3,0,1,1,1,7,{meta_margin_h},{meta_margin_h},{meta_margin_v},1"
    );
    let _ = writeln!(
        out,
        "Style: ChapterTitle,{font},{chapter_size},&H00FAF8F2,&H0068D4FF,&H00121212,&H90000000,0,0,0,0,100,100,10,0,1,1,3,5,{margin_h},{margin_h},{title_margin_v},1"
    );
    let _ = writeln!(
        out,
        "Style: KineticBig,{font},{kinetic_size},&H00FFFFFF,&H0068D4FF,&H00121212,&H98000000,-1,0,0,0,100,100,10,0,1,2,5,5,{margin_h},{margin_h},{title_margin_v},1"
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "[Events]");
    let _ = writeln!(
        out,
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text"
    );

    let mut items: Vec<_> = project.subtitle_track.iter().collect();
    items.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

    for item in items {
        let start = format_ass_time(item.start_sec);
        let end = format_ass_time(item.end_sec);
        let dur_ms = ((item.end_sec - item.start_sec).max(0.05) * 1000.0).round() as u32;
        let (style, def_fade_in, def_fade_out, base_fsp, mv_eff) = match item.style {
            SubtitleStyle::Default => ("Default", 0_u32, 0_u32, 4_u32, margin_v),
            SubtitleStyle::Punch => ("Punch", 0_u32, 0_u32, 4_u32, margin_v),
            SubtitleStyle::TitleCard => ("TitleCard", 500_u32, 500_u32, 10_u32, title_margin_v),
            SubtitleStyle::Cinema => ("Cinema", 320_u32, 280_u32, 7_u32, cinema_margin_v),
            SubtitleStyle::Quote => ("Quote", 480_u32, 450_u32, 10_u32, margin_v),
            SubtitleStyle::CornerMeta => ("CornerMeta", 180_u32, 180_u32, 4_u32, meta_margin_v),
            SubtitleStyle::ChapterTitle => {
                ("ChapterTitle", 480_u32, 460_u32, 12_u32, title_margin_v)
            }
            SubtitleStyle::KineticBig => ("KineticBig", 120_u32, 220_u32, 10_u32, title_margin_v),
        };
        let align = match item.position {
            SubtitlePosition::Bottom => 2,
            SubtitlePosition::Center => 5,
            SubtitlePosition::Top => 8,
            SubtitlePosition::BottomLeft => 1,
            SubtitlePosition::BottomRight => 3,
            SubtitlePosition::TopLeft => 7,
            SubtitlePosition::TopRight => 9,
        };
        let (anim_def_in, anim_def_out) = match item.animation {
            SubtitleAnimation::KineticPop | SubtitleAnimation::KaraokePop => (60_u32, 160_u32),
            SubtitleAnimation::Typewriter => (40_u32, 240_u32),
            _ => (def_fade_in, def_fade_out),
        };
        let fade_in = item.fade_in_ms.unwrap_or(anim_def_in);
        let fade_out = item.fade_out_ms.unwrap_or(anim_def_out);
        let fad_tag = if fade_in > 0 || fade_out > 0 {
            format!("\\fad({fade_in},{fade_out})")
        } else {
            String::new()
        };
        let t_in = 650_u32.min((dur_ms / 2).max(40));
        let out_dur = fade_out.max(300).min((dur_ms / 2).max(40));
        let out_start = dur_ms.saturating_sub(out_dur);
        let max_line_units = if h > w { 13.0 } else { 21.0 };
        let wrapped_text = if matches!(
            item.style,
            SubtitleStyle::TitleCard | SubtitleStyle::ChapterTitle | SubtitleStyle::KineticBig
        ) {
            item.text.clone()
        } else {
            wrap_subtitle_text(&item.text, max_line_units)
        };
        let formatted_text = convert_highlights(&wrapped_text, style);
        // Dual-track documentary color differentiation:
        // LiveDialogue -> clean restrained ivory (&H00F4F2EC&)
        // AiNarration  -> warm champagne-amber (&H0080D8F5& = #F5D880 in ASS BGR)
        let source_override = match item.source {
            SubtitleSource::Standard => "",
            SubtitleSource::LiveDialogue => "\\1c&H00F4F2EC&",
            SubtitleSource::AiNarration => "\\1c&H0080D8F5&",
        };
        let style_font_size = match item.style {
            SubtitleStyle::Default => base_size,
            SubtitleStyle::Punch => punch_size,
            SubtitleStyle::TitleCard => title_size,
            SubtitleStyle::Cinema => cinema_size,
            SubtitleStyle::Quote => quote_size,
            SubtitleStyle::CornerMeta => meta_size,
            SubtitleStyle::ChapterTitle => chapter_size,
            SubtitleStyle::KineticBig => kinetic_size,
        };
        let (sec_suffix, bilingual_override) = match item
            .secondary_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(sec) => {
                let sec_size = ((style_font_size as f32) * 0.72).round().max(16.0) as u32;
                let escaped = sec.replace(['\r', '\n'], " ").replace("**", "");
                (
                    format!(
                        "\\N{{\\fs{sec_size}\\4c&H000000&\\4a&H38&\\blur0.5\\c&H00F2F5F8&\\3c&H080A0C&\\3a&H00&\\bord2.5\\shad2.4\\b0}}{escaped}"
                    ),
                    r"\bord3.0\shad2.8\3c&H080A0C&\3a&H00&\4c&H000000&\4a&H38&\blur0.6",
                )
            }
            None => (String::new(), ""),
        };

        match item.animation {
            SubtitleAnimation::None => {
                let _ = writeln!(
                    out,
                    "Dialogue: 0,{start},{end},{style},,0,0,0,,{{\\an{align}{fad_tag}{source_override}{bilingual_override}}}{formatted_text}{sec_suffix}"
                );
            }
            SubtitleAnimation::CinemaTracking => {
                let start_fsp = if base_fsp >= 10 { 2 } else { 1 };
                let end_fsp = base_fsp + 2;
                let _ = writeln!(
                    out,
                    "Dialogue: 0,{start},{end},{style},,0,0,0,,{{\\an{align}{fad_tag}{source_override}{bilingual_override}\\blur6\\fsp{start_fsp}\\t(0,{t_in},0.4,\\blur0.4\\fsp{base_fsp})\\t({out_start},{dur_ms},1.5,\\blur4\\fsp{end_fsp})}}{formatted_text}{sec_suffix}"
                );
            }
            SubtitleAnimation::GlowReveal => {
                let halo_fsp_start = if base_fsp >= 10 { 3 } else { 2 };
                // Layer 0: soft warm champagne outer halo (AE Deep Glow approximation)
                let _ = writeln!(
                    out,
                    "Dialogue: 0,{start},{end},{style},,0,0,0,,{{\\an{align}{fad_tag}\\bord8\\shad0\\blur16\\1a&HFF&\\3a&H86&\\3c&H78D8FF&\\fsp{halo_fsp_start}\\t(0,{t_in},0.4,\\fsp{base_fsp})\\t({out_start},{dur_ms},1.4,\\blur22\\3a&HE4&)}}{formatted_text}{sec_suffix}"
                );
                // Layer 1: crisp foreground reveal
                let _ = writeln!(
                    out,
                    "Dialogue: 1,{start},{end},{style},,0,0,0,,{{\\an{align}{fad_tag}{source_override}{bilingual_override}\\blur5\\fsp{halo_fsp_start}\\t(0,{t_in},0.4,\\blur0.3\\fsp{base_fsp})\\t({out_start},{dur_ms},1.4,\\blur3)}}{formatted_text}{sec_suffix}"
                );
            }
            SubtitleAnimation::SlideUp => {
                let (cx, cy) =
                    position_anchor(item.position, w, h, mv_eff, meta_margin_h, meta_margin_v);
                let shift = ((h as f32) * 0.026).round().max(16.0) as i32;
                let slide_ms = 420_u32.min((dur_ms / 2).max(40));
                let _ = writeln!(
                    out,
                    "Dialogue: 0,{start},{end},{style},,0,0,0,,{{\\an{align}{fad_tag}{source_override}{bilingual_override}\\move({cx},{},{cx},{cy},0,{slide_ms})\\blur3\\t(0,{slide_ms},0.4,\\blur0.3)}}{formatted_text}{sec_suffix}",
                    cy + shift
                );
            }
            SubtitleAnimation::KineticPop => {
                let pop_ms = 190_u32.min((dur_ms / 2).max(40));
                let _ = writeln!(
                    out,
                    "Dialogue: 0,{start},{end},{style},,0,0,0,,{{\\an{align}{fad_tag}{source_override}{bilingual_override}\\fscx128\\fscy128\\blur3\\t(0,{pop_ms},0.35,\\fscx100\\fscy100\\blur0)}}{formatted_text}{sec_suffix}"
                );
            }
            SubtitleAnimation::Typewriter => {
                let tw_text = build_typewriter_text(&wrapped_text, style, dur_ms);
                let _ = writeln!(
                    out,
                    "Dialogue: 0,{start},{end},{style},,0,0,0,,{{\\an{align}{fad_tag}{source_override}{bilingual_override}}}{tw_text}{sec_suffix}"
                );
            }
            SubtitleAnimation::KaraokePop => {
                let kp_text = build_karaoke_pop_text(
                    &wrapped_text,
                    &item.words,
                    item.start_sec,
                    max_line_units,
                    style,
                    dur_ms,
                );
                let _ = writeln!(
                    out,
                    "Dialogue: 0,{start},{end},{style},,0,0,0,,{{\\an{align}{fad_tag}{source_override}{bilingual_override}}}{kp_text}{sec_suffix}"
                );
            }
        }
    }

    out
}

fn position_anchor(
    position: SubtitlePosition,
    w: u32,
    h: u32,
    margin_v: u32,
    meta_margin_h: u32,
    meta_margin_v: u32,
) -> (i32, i32) {
    let wi = w as i32;
    let hi = h as i32;
    let mv = margin_v as i32;
    let mh = meta_margin_h as i32;
    let mmv = meta_margin_v as i32;
    match position {
        SubtitlePosition::Bottom => (wi / 2, hi - mv),
        SubtitlePosition::Center => (wi / 2, hi / 2),
        SubtitlePosition::Top => (wi / 2, mv),
        SubtitlePosition::BottomLeft => (mh, hi - mmv),
        SubtitlePosition::BottomRight => (wi - mh, hi - mmv),
        SubtitlePosition::TopLeft => (mh, mmv),
        SubtitlePosition::TopRight => (wi - mh, mmv),
    }
}

fn style_base_color(style_name: &str) -> &'static str {
    match style_name {
        "TitleCard" => "&HF8F6F0&",
        "Cinema" => "&HF4F2EC&",
        "Quote" => "&HF7F5EF&",
        "CornerMeta" => "&HECEAE4&",
        "ChapterTitle" => "&HFAF8F2&",
        _ => "&HFFFFFF&",
    }
}

fn build_typewriter_text(input: &str, style_name: &str, dur_ms: u32) -> String {
    let sanitized = input.replace('\r', "");
    // Parse chars alongside whether each char is inside `**highlight**`.
    let mut tokens: Vec<(char, bool)> = Vec::new();
    let mut in_hl = false;
    let mut rest = sanitized.as_str();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("**") {
            in_hl = !in_hl;
            rest = after;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        tokens.push((ch, in_hl));
        rest = &rest[ch.len_utf8()..];
    }
    let visible_count = tokens.iter().filter(|(c, _)| *c != '\n').count().max(1);
    let reveal_total = ((dur_ms as f64) * 0.70).round().clamp(220.0, 2600.0) as u32;
    let step = (reveal_total as f64 / visible_count as f64).max(16.0);
    let fade_char_ms = (step * 0.9).round().clamp(20.0, 90.0) as u32;
    let base_col = style_base_color(style_name);

    let mut out = String::with_capacity(sanitized.len() * 24);
    let mut idx = 0_usize;
    for (ch, hl) in tokens {
        if ch == '\n' {
            out.push_str("\\N");
            continue;
        }
        let t0 = (idx as f64 * step).round() as u32;
        let t1 = (t0 + fade_char_ms).min(dur_ms);
        let color = if hl { "&H68D4FF&" } else { base_col };
        let scale = if hl { "\\fscx108\\fscy108" } else { "" };
        let _ = write!(
            out,
            "{{\\c{color}{scale}\\alpha&HFF&\\t({t0},{t1},\\alpha&H00&)}}{ch}"
        );
        idx += 1;
    }
    out
}

/// Builds CapCut / OpusClip-style chunk-by-chunk karaoke gold highlight + subtle pop animation.
/// When real word-level timings (`words`) are provided (e.g. from `edge-tts` `WordBoundary` or
/// FFmpeg `whisper` JSONL), emits millisecond-locked ASS `\t(...)` envelopes per spoken word.
/// Falls back cleanly to uniform chunk timing when `words` is empty.
fn build_karaoke_pop_text(
    input: &str,
    words: &[TimedWord],
    cue_start_sec: f64,
    max_line_units: f64,
    style_name: &str,
    dur_ms: u32,
) -> String {
    let base_col = style_base_color(style_name);
    let active_col = "&H38D8FF&";
    let hl_col = "&H68D4FF&";
    if !words.is_empty() {
        let mut hl_spans: Vec<String> = Vec::new();
        let mut rest_hl = input;
        while let Some(open_idx) = rest_hl.find("**") {
            let after_open = &rest_hl[open_idx + 2..];
            if let Some(close_idx) = after_open.find("**") {
                let span = after_open[..close_idx].trim();
                if !span.is_empty() {
                    hl_spans.push(span.to_string());
                }
                rest_hl = &after_open[close_idx + 2..];
            } else {
                break;
            }
        }
        let mut out = String::with_capacity(words.len() * 64);
        let mut line_units = 0.0_f64;
        for (idx, w) in words.iter().enumerate() {
            let clean = w.text.replace(['\r', '\n'], "");
            if clean.is_empty() {
                continue;
            }
            let w_trim = clean.trim();
            let is_hl = !w_trim.is_empty()
                && hl_spans
                    .iter()
                    .any(|s| s.contains(w_trim) || w_trim.contains(s.as_str()));
            let word_base = if is_hl { hl_col } else { base_col };
            let word_scale = if is_hl { 108 } else { 100 };
            let w_units: f64 = clean.chars().map(char_unit_weight).sum();
            let needs_space = idx > 0
                && !clean.starts_with(' ')
                && clean.is_ascii()
                && !out.ends_with("\\N")
                && !out.is_empty()
                && words[idx - 1].text.is_ascii();
            let sep_units = if needs_space { 0.55 } else { 0.0 };
            if idx > 0 && line_units > 0.5 && line_units + sep_units + w_units > max_line_units {
                out.push_str("\\N");
                line_units = 0.0;
            } else if needs_space {
                out.push(' ');
                line_units += sep_units;
            }
            let raw_t0 = ((w.start_sec - cue_start_sec) * 1000.0).round() as i64;
            let raw_t1 = ((w.end_sec - cue_start_sec) * 1000.0).round() as i64;
            let t0 = raw_t0.clamp(0, dur_ms as i64) as u32;
            let t1 = raw_t1.clamp(t0 as i64 + 40, dur_ms.max(t0 + 1) as i64) as u32;
            let t_peak = (t0 + 45).min(t1);
            let _ = write!(
                out,
                "{{\\c{word_base}\\fscx{word_scale}\\fscy{word_scale}\\t({t0},{t_peak},\\c{active_col}\\fscx114\\fscy114)\\t({t_peak},{t1},\\c{word_base}\\fscx{word_scale}\\fscy{word_scale})}}{clean}"
            );
            line_units += w_units;
        }
        if !out.is_empty() {
            return out;
        }
    }
    let sanitized = input.replace('\r', "");

    // Split into (chunk_text, is_newline, is_highlighted) tokens.
    let mut chunks: Vec<(String, bool, bool)> = Vec::new();
    let mut in_hl = false;
    for (line_idx, line) in sanitized.split('\n').enumerate() {
        if line_idx > 0 {
            chunks.push((String::new(), true, false));
        }
        let mut rest = line;
        let mut segs: Vec<(String, bool)> = Vec::new();
        while !rest.is_empty() {
            if let Some(pos) = rest.find("**") {
                if pos > 0 {
                    segs.push((rest[..pos].to_string(), in_hl));
                }
                in_hl = !in_hl;
                rest = &rest[pos + 2..];
            } else {
                segs.push((rest.to_string(), in_hl));
                break;
            }
        }
        for (seg, hl) in segs {
            if seg.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) {
                let chars: Vec<char> = seg.chars().collect();
                let mut i = 0_usize;
                while i < chars.len() {
                    let rem = chars.len() - i;
                    let take = if rem == 4 {
                        2
                    } else if rem >= 3 {
                        if matches!(
                            chars[i + 1],
                            '，' | '。' | '！' | '？' | '、' | '；' | '：' | ' '
                        ) {
                            2
                        } else if chars[i].is_ascii() {
                            // Keep short ASCII word intact inside CJK string
                            let mut j = i;
                            while j < chars.len() && chars[j].is_ascii() && chars[j] != ' ' {
                                j += 1;
                            }
                            (j - i).max(1)
                        } else {
                            2
                        }
                    } else {
                        rem
                    };
                    let s: String = chars[i..i + take].iter().collect();
                    chunks.push((s, false, hl));
                    i += take;
                }
            } else {
                for word in seg.split_inclusive(' ') {
                    if !word.is_empty() {
                        chunks.push((word.to_string(), false, hl));
                    }
                }
            }
        }
    }

    let spoken_count = chunks.iter().filter(|(_, nl, _)| !*nl).count().max(1);
    let step_ms = (dur_ms as f64 / spoken_count as f64).max(40.0);
    let mut out = String::with_capacity(sanitized.len() * 32);
    let mut idx = 0_usize;
    for (text, is_nl, is_hl) in chunks {
        if is_nl {
            out.push_str("\\N");
            continue;
        }
        let t0 = (idx as f64 * step_ms).round() as u32;
        let t_peak = (t0 + 45).min(dur_ms);
        let t1 = ((idx + 1) as f64 * step_ms).round().min(dur_ms as f64) as u32;
        let rest_col = if is_hl { "&H68D4FF&" } else { base_col };
        let rest_scale = if is_hl { 108 } else { 100 };
        let pop_scale = if is_hl { 116 } else { 112 };
        let _ = write!(
            out,
            "{{\\c{rest_col}\\fscx{rest_scale}\\fscy{rest_scale}\\t({t0},{t_peak},\\c{active_col}\\fscx{pop_scale}\\fscy{pop_scale})\\t({t_peak},{t1},\\c{rest_col}\\fscx{rest_scale}\\fscy{rest_scale})}}{text}"
        );
        idx += 1;
    }
    out
}

pub fn format_ass_time(sec: f64) -> String {
    let clamped = sec.max(0.0);
    let total_cs = (clamped * 100.0).round() as u64;
    let cs = total_cs % 100;
    let total_s = total_cs / 100;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

/// Converts `**keyword**` markers to warm champagne-gold scaled ASS accent tags
/// WITHOUT resetting `\an` alignment or `\fad(...)` fade envelopes.
pub fn convert_highlights(input: &str, style_name: &str) -> String {
    let sanitized = input.replace('\r', "").replace('\n', "\\N");
    let mut out = String::with_capacity(sanitized.len() + 24);
    let mut rest = sanitized.as_str();
    let highlight_prefix = "{\\c&H68D4FF&\\fscx108\\fscy108}";
    let reset_color = style_base_color(style_name);
    let reset_tag = format!("{{\\c{reset_color}\\fscx100\\fscy100}}");

    while let Some(open_idx) = rest.find("**") {
        out.push_str(&rest[..open_idx]);
        let after_open = &rest[open_idx + 2..];
        if let Some(close_idx) = after_open.find("**") {
            let inner = &after_open[..close_idx];
            if inner.is_empty() {
                out.push_str("****");
            } else {
                out.push_str(highlight_prefix);
                out.push_str(inner);
                out.push_str(&reset_tag);
            }
            rest = &after_open[close_idx + 2..];
        } else {
            out.push_str("**");
            out.push_str(after_open);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

/// CJK-aware balanced line wrapping for subtitles without explicit `\n` breaks.
/// Preserves `**highlight**` markers intact across wrap boundaries.
pub fn wrap_subtitle_text(input: &str, max_units: f64) -> String {
    let cleaned = input.replace('\r', "");
    if cleaned.contains('\n') || max_units <= 2.0 {
        return cleaned;
    }

    // Tokenize into visible units while remembering `**` highlight state.
    let mut chars: Vec<(char, bool)> = Vec::new();
    let mut in_hl = false;
    let mut rest = cleaned.as_str();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("**") {
            in_hl = !in_hl;
            rest = after;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        chars.push((ch, in_hl));
        rest = &rest[ch.len_utf8()..];
    }

    let total_units: f64 = chars.iter().map(|(c, _)| char_unit_weight(*c)).sum();
    if total_units <= max_units || chars.len() <= 3 {
        return cleaned;
    }

    // Target balanced line count (avoid leaving a 1-2 char orphan on the last line).
    let lines = (total_units / max_units).ceil().max(2.0) as usize;
    let target_per_line = (total_units / lines as f64).min(max_units);
    let break_chars = ['，', '。', '！', '？', '、', '；', '：', ' ', ',', ';', ':'];

    let mut result = String::with_capacity(cleaned.len() + 16);
    let mut start = 0_usize;
    let mut hl_open = false;

    for line_idx in 0..lines {
        if start >= chars.len() {
            break;
        }
        let is_last = line_idx + 1 == lines;
        let end = if is_last {
            chars.len()
        } else {
            let mut acc = 0.0_f64;
            let mut hard_end = chars.len();
            let mut ideal_end = chars.len();
            for (i, (c, _)) in chars.iter().enumerate().skip(start) {
                let w = char_unit_weight(*c);
                if acc + w > target_per_line && ideal_end == chars.len() {
                    ideal_end = i;
                }
                if acc + w > max_units {
                    hard_end = i;
                    break;
                }
                acc += w;
            }
            let raw_end = ideal_end.min(hard_end).max(start + 1);
            // Search nearby window for a natural punctuation/space break.
            let win_lo = raw_end.saturating_sub(4).max(start + 2);
            let win_hi = (raw_end + 3)
                .min(hard_end)
                .min(chars.len().saturating_sub(2));
            let mut chosen = raw_end;
            let mut best_dist = usize::MAX;
            for k in win_lo..=win_hi {
                if k > 0 && k <= chars.len() && break_chars.contains(&chars[k - 1].0) {
                    let dist = k.abs_diff(raw_end);
                    if dist < best_dist {
                        best_dist = dist;
                        chosen = k;
                    }
                }
            }
            // Avoid leaving a 1-2 char orphan on the next line.
            if chars.len().saturating_sub(chosen) <= 2 && chars.len() > start + 4 {
                chosen = chars.len().saturating_sub(3);
            }
            chosen.clamp(start + 1, chars.len())
        };

        if line_idx > 0 {
            if hl_open {
                result.push_str("**");
                hl_open = false;
            }
            result.push('\n');
        }
        let slice = &chars[start..end];
        let trimmed_end = slice
            .iter()
            .rposition(|(c, _)| *c != ' ')
            .map(|p| p + 1)
            .unwrap_or(0);
        let trimmed_start = if line_idx > 0 {
            slice
                .iter()
                .position(|(c, _)| *c != ' ')
                .unwrap_or(trimmed_end)
        } else {
            0
        };
        for &(ch, hl) in &slice[trimmed_start..trimmed_end.max(trimmed_start)] {
            if hl != hl_open {
                result.push_str("**");
                hl_open = hl;
            }
            result.push(ch);
        }
        start = end;
    }
    if hl_open {
        result.push_str("**");
    }
    result
}

fn char_unit_weight(c: char) -> f64 {
    if c.is_ascii() { 0.55 } else { 1.0 }
}
