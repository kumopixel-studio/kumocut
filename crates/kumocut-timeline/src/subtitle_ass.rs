use std::fmt::Write;

use crate::model::{SubtitlePosition, SubtitleStyle, TimelineProject};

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

    let margin_h = ((w as f32) * 0.06).round().max(48.0) as u32;
    let margin_v = ((h as f32) * 0.14).round().max(24.0) as u32;
    let title_margin_v = ((h as f32) * 0.165).round().max(48.0) as u32;
    let cinema_margin_v = ((h as f32) * 0.040).round().max(24.0) as u32;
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
        "Style: Cinema,{font},{cinema_size},&H00F4F2EC,&H0068D4FF,&H00141414,&H88000000,0,0,0,0,100,100,4,0,1,1,2,2,{margin_h},{margin_h},{cinema_margin_v},1"
    );
    let _ = writeln!(
        out,
        "Style: Quote,{font},{quote_size},&H00F7F5EF,&H0068D4FF,&H00101010,&H88000000,0,0,0,0,100,100,6,0,1,1,3,5,{margin_h},{margin_h},{margin_v},1"
    );
    let _ = writeln!(
        out,
        "Style: CornerMeta,{font},{meta_size},&H24ECEAE4,&H0068D4FF,&H40000000,&H60000000,0,0,0,0,100,100,3,0,1,1,1,7,{meta_margin_h},{meta_margin_h},{meta_margin_v},1"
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
        let (style, def_fade_in, def_fade_out) = match item.style {
            SubtitleStyle::Default => ("Default", 0_u32, 0_u32),
            SubtitleStyle::Punch => ("Punch", 0_u32, 0_u32),
            SubtitleStyle::TitleCard => ("TitleCard", 500_u32, 500_u32),
            SubtitleStyle::Cinema => ("Cinema", 320_u32, 280_u32),
            SubtitleStyle::Quote => ("Quote", 480_u32, 450_u32),
            SubtitleStyle::CornerMeta => ("CornerMeta", 260_u32, 260_u32),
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
        let fade_in = item.fade_in_ms.unwrap_or(def_fade_in);
        let fade_out = item.fade_out_ms.unwrap_or(def_fade_out);
        let fad_tag = if fade_in > 0 || fade_out > 0 {
            format!("\\fad({fade_in},{fade_out})")
        } else {
            String::new()
        };
        let formatted_text = convert_highlights(&item.text, style);
        let _ = writeln!(
            out,
            "Dialogue: 0,{start},{end},{style},,0,0,0,,{{\\an{align}{fad_tag}}}{formatted_text}"
        );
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
    let reset_color = match style_name {
        "TitleCard" => "&HF8F6F0&",
        "Cinema" => "&HF4F2EC&",
        "Quote" => "&HF7F5EF&",
        "CornerMeta" => "&HECEAE4&",
        _ => "&HFFFFFF&",
    };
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
