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
    let title_size = ((base_size as f32) * 1.18).min((w as f32) * 0.080).round() as u32;
    let margin_h = ((w as f32) * 0.06).round().max(48.0) as u32;
    let margin_v = ((h as f32) * 0.14).round().max(24.0) as u32;
    let title_margin_v = ((h as f32) * 0.075).round().max(48.0) as u32;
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
        "Style: TitleCard,{font},{title_size},&H00FFFFFF,&H0000FFFF,&H00101010,&H90000000,-1,0,0,0,100,100,1,0,1,{},3,5,{margin_h},{margin_h},{title_margin_v},1",
        outline + 1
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
        let style = match item.style {
            SubtitleStyle::Default => "Default",
            SubtitleStyle::Punch => "Punch",
            SubtitleStyle::TitleCard => "TitleCard",
        };
        let align = match item.position {
            SubtitlePosition::Bottom => 2,
            SubtitlePosition::Center => 5,
            SubtitlePosition::Top => 8,
        };
        let formatted_text = convert_highlights(&item.text, style);
        let _ = writeln!(
            out,
            "Dialogue: 0,{start},{end},{style},,0,0,0,,{{\\an{align}}}{formatted_text}"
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

/// Converts `**keyword**` markers to yellow scaled ASS accent tags.
pub fn convert_highlights(input: &str, reset_style: &str) -> String {
    let sanitized = input.replace('\r', "").replace('\n', "\\N");
    let mut out = String::with_capacity(sanitized.len() + 16);
    let mut rest = sanitized.as_str();
    let highlight_prefix = "{\\c&H00FFFF&\\fscx115\\fscy115}";
    let reset_tag = format!("{{\\r{reset_style}}}");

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
