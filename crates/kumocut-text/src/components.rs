use cosmic_text::{
    Align, Attrs, Buffer, Color as CosmicColor, Family, FontSystem, Metrics, PhysicalGlyph,
    Shaping, SwashCache, SwashContent, Weight, Wrap,
};
use kumocut_timeline::{
    FancyCaptionPreset, KeyframeProperty, NameplateAlign, SubtitlePosition, VectorOverlayItem,
    VectorOverlayKind, WeChatTheme, evaluate_keyframes,
};
use tiny_skia::{Color as SkiaColor, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

use crate::{RasterizedOverlay, TextRenderError};

pub(crate) fn rasterize_item(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    item: &VectorOverlayItem,
    canvas_w: u32,
    canvas_h: u32,
    time_sec: f64,
) -> Result<RasterizedOverlay, TextRenderError> {
    if canvas_w == 0 || canvas_h == 0 {
        return Err(TextRenderError::InvalidCanvasSize {
            width: canvas_w,
            height: canvas_h,
        });
    }
    if !item.start_sec.is_finite()
        || !item.end_sec.is_finite()
        || !time_sec.is_finite()
        || item.start_sec < 0.0
        || item.end_sec <= item.start_sec
    {
        return Err(TextRenderError::InvalidTimeRange {
            start_sec: item.start_sec,
            end_sec: item.end_sec,
        });
    }

    if time_sec < item.start_sec || time_sec > item.end_sec {
        return Ok(RasterizedOverlay {
            width: 1,
            height: 1,
            x_px: 0,
            y_px: 0,
            rgba: vec![0, 0, 0, 0],
        });
    }

    let local_t = (time_sec - item.start_sec).max(0.0);
    let total_dur = (item.end_sec - item.start_sec).max(1e-6);

    let norm_x = evaluate_keyframes(&item.keyframes, KeyframeProperty::X, local_t, item.x);
    let base_y = match &item.kind {
        VectorOverlayKind::FancyCaption { position, .. } if (item.y - 0.5).abs() < 1e-6 => {
            match position {
                SubtitlePosition::Top | SubtitlePosition::TopLeft | SubtitlePosition::TopRight => {
                    0.16
                }
                SubtitlePosition::Center => 0.50,
                SubtitlePosition::Bottom
                | SubtitlePosition::BottomLeft
                | SubtitlePosition::BottomRight => 0.80,
            }
        }
        _ => item.y,
    };
    let norm_y = evaluate_keyframes(&item.keyframes, KeyframeProperty::Y, local_t, base_y);
    let kf_scale =
        evaluate_keyframes(&item.keyframes, KeyframeProperty::Scale, local_t, 1.0).clamp(0.05, 4.0);
    let kf_opacity = evaluate_keyframes(&item.keyframes, KeyframeProperty::Opacity, local_t, 1.0)
        .clamp(0.0, 1.0);

    match &item.kind {
        VectorOverlayKind::WeChatPopup {
            sender,
            message,
            time_label,
            avatar_initials,
            theme,
            unread_count,
        } => render_wechat_popup(
            font_system,
            swash_cache,
            WeChatPopupParams {
                sender,
                message,
                time_label: time_label.as_deref(),
                avatar_initials: avatar_initials.as_deref(),
                theme: *theme,
                unread_count: *unread_count,
                canvas_w,
                canvas_h,
                norm_x,
                norm_y,
                kf_scale: kf_scale as f32,
                kf_opacity: kf_opacity as f32,
                local_t,
                total_dur,
            },
        ),
        VectorOverlayKind::CharacterNameplate {
            character_name,
            role_title,
            accent_color,
            align,
        } => render_character_nameplate(
            font_system,
            swash_cache,
            NameplateParams {
                character_name,
                role_title,
                accent_color,
                align: *align,
                canvas_w,
                canvas_h,
                norm_x,
                norm_y,
                kf_scale: kf_scale as f32,
                kf_opacity: kf_opacity as f32,
                local_t,
                total_dur,
            },
        ),
        VectorOverlayKind::FancyCaption {
            text,
            preset,
            font_size,
            position: _,
        } => render_fancy_caption(
            font_system,
            swash_cache,
            FancyCaptionParams {
                text,
                preset: *preset,
                font_size: *font_size,
                canvas_w,
                canvas_h,
                norm_x,
                norm_y,
                kf_scale: kf_scale as f32,
                kf_opacity: kf_opacity as f32,
                local_t,
                total_dur,
            },
        ),
        VectorOverlayKind::LowerThird {
            title,
            subtitle,
            accent_color,
            align,
        } => render_lower_third(
            font_system,
            swash_cache,
            NameplateParams {
                character_name: title,
                role_title: subtitle,
                accent_color,
                align: *align,
                canvas_w,
                canvas_h,
                norm_x,
                norm_y,
                kf_scale: kf_scale as f32,
                kf_opacity: kf_opacity as f32,
                local_t,
                total_dur,
            },
        ),
        VectorOverlayKind::InfoCard {
            heading,
            body,
            badge,
            accent_color,
        } => render_info_card(
            font_system,
            swash_cache,
            heading,
            body,
            badge.as_deref(),
            accent_color,
            canvas_w,
            canvas_h,
            norm_x,
            norm_y,
            kf_scale as f32,
            kf_opacity as f32,
        ),
        VectorOverlayKind::StatCallout {
            value,
            label,
            accent_color,
        } => render_stat_callout(
            font_system,
            swash_cache,
            value,
            label,
            accent_color,
            canvas_w,
            canvas_h,
            norm_x,
            norm_y,
            kf_scale as f32,
            kf_opacity as f32,
        ),
        VectorOverlayKind::ChapterBar {
            chapters,
            active_index,
            accent_color,
            theme,
        } => render_chapter_bar(
            font_system,
            swash_cache,
            chapters,
            *active_index,
            accent_color,
            *theme,
            canvas_w,
            canvas_h,
            norm_x,
            norm_y,
            kf_scale as f32,
            kf_opacity as f32,
        ),
        VectorOverlayKind::CompareLabel {
            left_label,
            right_label,
            accent_color,
            theme,
        } => render_compare_label(
            font_system,
            swash_cache,
            left_label,
            right_label,
            accent_color,
            *theme,
            canvas_w,
            canvas_h,
            norm_x,
            norm_y,
            kf_scale as f32,
            kf_opacity as f32,
        ),
        VectorOverlayKind::QuoteCard {
            quote,
            author,
            badge,
            accent_color,
            theme,
        } => render_quote_card(
            font_system,
            swash_cache,
            quote,
            author,
            badge.as_deref(),
            accent_color,
            *theme,
            canvas_w,
            canvas_h,
            norm_x,
            norm_y,
            kf_scale as f32,
            kf_opacity as f32,
        ),
        VectorOverlayKind::BarChart {
            title,
            items,
            accent_color,
            theme,
        } => render_bar_chart(
            font_system,
            swash_cache,
            title,
            items,
            accent_color,
            *theme,
            canvas_w,
            canvas_h,
            norm_x,
            norm_y,
            kf_scale as f32,
            kf_opacity as f32,
            local_t,
            total_dur,
        ),
        VectorOverlayKind::CalloutPointer {
            target_x,
            target_y,
            label,
            sublabel,
            accent_color,
            theme,
        } => render_callout_pointer(
            font_system,
            swash_cache,
            *target_x,
            *target_y,
            label,
            sublabel,
            accent_color,
            *theme,
            canvas_w,
            canvas_h,
            norm_x,
            norm_y,
            (local_t / total_dur.max(0.1)).clamp(0.0, 1.0) as f32,
            kf_opacity as f32,
        ),
        VectorOverlayKind::HighlightBox {
            box_x,
            box_y,
            box_w,
            box_h,
            label,
            accent_color,
        } => render_highlight_box(
            font_system,
            swash_cache,
            *box_x,
            *box_y,
            *box_w,
            *box_h,
            label.as_deref(),
            accent_color,
            canvas_w,
            canvas_h,
            (local_t / total_dur.max(0.1)).clamp(0.0, 1.0) as f32,
            kf_opacity as f32,
        ),
        VectorOverlayKind::ProgressTracker {
            total_duration_sec,
            label,
            accent_color,
            position_top,
        } => render_progress_tracker(
            font_system,
            swash_cache,
            *total_duration_sec,
            label.as_deref(),
            accent_color,
            *position_top,
            canvas_w,
            canvas_h,
            time_sec,
            kf_opacity as f32,
        ),
        VectorOverlayKind::HookTitleCard {
            headline,
            subheadline,
            badge,
            accent_color,
        } => render_hook_title_card(
            font_system,
            swash_cache,
            headline,
            subheadline,
            badge,
            accent_color,
            canvas_w,
            canvas_h,
            norm_x,
            norm_y,
            (local_t / total_dur.max(0.1)).clamp(0.0, 1.0) as f32,
            kf_opacity as f32,
        ),
        VectorOverlayKind::LocationStamp {
            location,
            detail,
            coords_or_time,
            accent_color,
        } => render_location_stamp(
            font_system,
            swash_cache,
            location,
            detail,
            coords_or_time.as_deref(),
            accent_color,
            canvas_w,
            canvas_h,
            norm_x,
            norm_y,
            (local_t / total_dur.max(0.1)).clamp(0.0, 1.0) as f32,
            kf_opacity as f32,
        ),
    }
}

struct WeChatPopupParams<'a> {
    sender: &'a str,
    message: &'a str,
    time_label: Option<&'a str>,
    avatar_initials: Option<&'a str>,
    theme: WeChatTheme,
    unread_count: Option<u32>,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    kf_scale: f32,
    kf_opacity: f32,
    local_t: f64,
    total_dur: f64,
}

fn render_wechat_popup(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    p: WeChatPopupParams<'_>,
) -> Result<RasterizedOverlay, TextRenderError> {
    let base_scale = (p.canvas_w.min(p.canvas_h) as f32 / 1080.0).clamp(0.45, 2.0);
    let pop_dur = 0.22_f64.min(p.total_dur * 0.45);
    let (pop_scale, pop_alpha) = if pop_dur > 1e-6 && p.local_t < pop_dur {
        let u = (p.local_t / pop_dur) as f32;
        let inv = 1.0 - u;
        let back = 1.0 + 1.8 * inv * inv * inv + 0.8 * inv * inv;
        let scale = (0.82 + 0.18 * back).clamp(0.80, 1.04);
        let alpha = (u / 0.55).clamp(0.0, 1.0);
        (scale, alpha)
    } else {
        (1.0, 1.0)
    };

    let s = (base_scale * p.kf_scale * pop_scale).clamp(0.25, 4.0);
    let final_alpha = (p.kf_opacity * pop_alpha).clamp(0.0, 1.0);

    let card_w = (920.0 * s).clamp(
        220.0,
        (p.canvas_w as f32 * 0.94).max(240.0) * p.kf_scale.max(1.0),
    );
    let pad = 28.0 * s;
    let avatar_r = 40.0 * s;
    let gap = 22.0 * s;
    let text_x_in_card = pad + avatar_r * 2.0 + gap;
    let text_max_w = (card_w - text_x_in_card - pad).max(96.0);

    let (
        card_bg,
        border_col,
        sender_col,
        msg_col,
        time_col,
        avatar_bg,
        avatar_fg,
        unread_bg,
        unread_fg,
    ) = match p.theme {
        WeChatTheme::Light => (
            [255, 255, 255, 248],
            [226, 232, 240, 255],
            [17, 24, 39, 255],
            [55, 65, 81, 255],
            [148, 163, 184, 255],
            [7, 193, 96, 255],
            [255, 255, 255, 255],
            [239, 68, 68, 255],
            [255, 255, 255, 255],
        ),
        WeChatTheme::Dark => (
            [30, 41, 59, 248],
            [51, 65, 85, 255],
            [248, 250, 252, 255],
            [203, 213, 225, 255],
            [148, 163, 184, 255],
            [7, 193, 96, 255],
            [255, 255, 255, 255],
            [239, 68, 68, 255],
            [255, 255, 255, 255],
        ),
    };

    // Measure sender
    let sender_font = (34.0 * s).max(12.0);
    let sender_lh = (44.0 * s).max(15.0);
    let mut sender_buf = Buffer::new(font_system, Metrics::new(sender_font, sender_lh));
    let sender_attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(Weight::BOLD)
        .color(to_cosmic_color(sender_col));
    {
        let mut b = sender_buf.borrow_with(font_system);
        b.set_wrap(Wrap::None);
        b.set_size(Some(text_max_w * 0.72), None);
        b.set_text(p.sender, &sender_attrs, Shaping::Advanced, None);
    }
    let (_, sender_h) = measure_buffer(font_system, &mut sender_buf, sender_lh);

    // Optional time label
    let meta_font = (22.0 * s).max(10.0);
    let meta_lh = (28.0 * s).max(12.0);
    let mut time_buf = p.time_label.filter(|t| !t.trim().is_empty()).map(|lbl| {
        let mut buf = Buffer::new(font_system, Metrics::new(meta_font, meta_lh));
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .color(to_cosmic_color(time_col));
        let mut b = buf.borrow_with(font_system);
        b.set_wrap(Wrap::None);
        b.set_size(Some(text_max_w * 0.35), None);
        b.set_text(lbl, &attrs, Shaping::Advanced, None);
        buf
    });
    let time_w = time_buf
        .as_mut()
        .map(|b| measure_buffer(font_system, b, meta_lh).0)
        .unwrap_or(0.0);

    // Optional unread pill
    let unread_text = p.unread_count.filter(|&c| c > 0).map(|c| {
        if c > 99 {
            "99+".to_string()
        } else {
            c.to_string()
        }
    });
    let mut unread_buf = unread_text.as_deref().map(|txt| {
        let mut buf = Buffer::new(font_system, Metrics::new(17.0 * s, 21.0 * s));
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(Weight::BOLD)
            .color(to_cosmic_color(unread_fg));
        let mut b = buf.borrow_with(font_system);
        b.set_wrap(Wrap::None);
        b.set_size(Some(100.0 * s), None);
        b.set_text(txt, &attrs, Shaping::Advanced, None);
        buf
    });
    let unread_text_w = unread_buf
        .as_mut()
        .map(|b| measure_buffer(font_system, b, 21.0 * s).0)
        .unwrap_or(0.0);

    // Message body
    let msg_font = (30.0 * s).max(11.0);
    let msg_lh = (42.0 * s).max(15.0);
    let mut msg_buf = Buffer::new(font_system, Metrics::new(msg_font, msg_lh));
    let msg_attrs = Attrs::new()
        .family(Family::SansSerif)
        .color(to_cosmic_color(msg_col));
    {
        let mut b = msg_buf.borrow_with(font_system);
        b.set_wrap(Wrap::WordOrGlyph);
        b.set_size(Some(text_max_w), None);
        b.set_text(p.message, &msg_attrs, Shaping::Advanced, None);
    }
    let (_, msg_h) = measure_buffer(font_system, &mut msg_buf, msg_lh);

    let header_h = sender_h.max(meta_lh);
    let text_block_h = header_h + 10.0 * s + msg_h;
    let card_h = (pad * 2.0 + text_block_h).max(pad * 2.0 + avatar_r * 2.0);

    let shadow_margin = (22.0 * s).ceil().max(8.0);
    let shadow_offset_y = 8.0 * s;
    let pix_w = (card_w + shadow_margin * 2.0).ceil().max(1.0) as u32;
    let pix_h = (card_h + shadow_margin * 2.0 + shadow_offset_y)
        .ceil()
        .max(1.0) as u32;

    let mut pixmap = new_pixmap(pix_w, pix_h)?;
    let card_x = shadow_margin;
    let card_y = shadow_margin;
    let corner_r = 24.0 * s;

    // Drop shadow
    draw_soft_shadow(
        &mut pixmap,
        card_x,
        card_y,
        card_w,
        card_h,
        corner_r,
        18.0 * s,
        shadow_offset_y,
        105,
    );

    // Card background + subtle 1px border
    fill_rounded_rect(
        &mut pixmap,
        card_x,
        card_y,
        card_w,
        card_h,
        corner_r,
        card_bg,
    );
    stroke_rounded_rect(
        &mut pixmap,
        card_x,
        card_y,
        card_w,
        card_h,
        corner_r,
        (1.5 * s).max(1.0),
        border_col,
    );

    // Avatar circle
    let av_cx = card_x + pad + avatar_r;
    let av_cy = card_y + pad + avatar_r;
    draw_circle(&mut pixmap, av_cx, av_cy, avatar_r, avatar_bg);

    // Avatar initials
    let initials = extract_initials(p.avatar_initials, p.sender);
    let init_font = (24.0 * s).max(10.0);
    let init_lh = (28.0 * s).max(12.0);
    let mut init_buf = Buffer::new(font_system, Metrics::new(init_font, init_lh));
    let init_attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(Weight::BOLD)
        .color(to_cosmic_color(avatar_fg));
    {
        let mut b = init_buf.borrow_with(font_system);
        b.set_wrap(Wrap::None);
        b.set_size(Some(avatar_r * 1.9), None);
        b.set_text(
            &initials,
            &init_attrs,
            Shaping::Advanced,
            Some(Align::Center),
        );
    }
    let (_, init_h) = measure_buffer(font_system, &mut init_buf, init_lh);
    draw_buffer(
        font_system,
        swash_cache,
        &mut init_buf,
        &mut pixmap,
        av_cx - avatar_r * 0.95,
        av_cy - init_h * 0.5,
        avatar_fg,
    );

    // Sender name
    let text_origin_x = card_x + text_x_in_card;
    let text_origin_y = card_y + pad;
    draw_buffer(
        font_system,
        swash_cache,
        &mut sender_buf,
        &mut pixmap,
        text_origin_x,
        text_origin_y,
        sender_col,
    );

    // Right-aligned unread badge & time label
    let mut right_cursor = card_x + card_w - pad;
    if let Some(ubuf) = unread_buf.as_mut() {
        let pill_h = (26.0 * s).max(14.0);
        let pill_w = (unread_text_w + 16.0 * s).max(pill_h);
        let pill_x = right_cursor - pill_w;
        let pill_y = text_origin_y + (header_h - pill_h) * 0.5;
        fill_rounded_rect(
            &mut pixmap,
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            pill_h * 0.5,
            unread_bg,
        );
        draw_buffer(
            font_system,
            swash_cache,
            ubuf,
            &mut pixmap,
            pill_x + (pill_w - unread_text_w) * 0.5,
            pill_y + (pill_h - 21.0 * s) * 0.5,
            unread_fg,
        );
        right_cursor = pill_x - 10.0 * s;
    }

    if let Some(tbuf) = time_buf.as_mut() {
        let tx = right_cursor - time_w;
        let ty = text_origin_y + (header_h - meta_lh) * 0.5;
        draw_buffer(
            font_system,
            swash_cache,
            tbuf,
            &mut pixmap,
            tx,
            ty,
            time_col,
        );
    }

    // Message body
    draw_buffer(
        font_system,
        swash_cache,
        &mut msg_buf,
        &mut pixmap,
        text_origin_x,
        text_origin_y + header_h + 8.0 * s,
        msg_col,
    );

    let x_px = (p.norm_x * p.canvas_w as f64 - pix_w as f64 * 0.5).round() as i32;
    let y_px = (p.norm_y * p.canvas_h as f64 - pix_h as f64 * 0.5).round() as i32;

    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, final_alpha),
    })
}

struct NameplateParams<'a> {
    character_name: &'a str,
    role_title: &'a str,
    accent_color: &'a str,
    align: NameplateAlign,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    kf_scale: f32,
    kf_opacity: f32,
    local_t: f64,
    total_dur: f64,
}

fn render_character_nameplate(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    p: NameplateParams<'_>,
) -> Result<RasterizedOverlay, TextRenderError> {
    let base_scale = (p.canvas_w.min(p.canvas_h) as f32 / 1080.0).clamp(0.45, 2.0);
    let s = (base_scale * p.kf_scale).clamp(0.25, 4.0);

    let slide_dur = 0.25_f64.min(p.total_dur * 0.45);
    let (slide_offset_px, slide_alpha) = if slide_dur > 1e-6 && p.local_t < slide_dur {
        let u = (p.local_t / slide_dur) as f32;
        let ease = 1.0 - (1.0 - u).powi(3);
        let dist = (1.0 - ease) * 72.0 * s;
        let signed = match p.align {
            NameplateAlign::Left => -dist.round() as i32,
            NameplateAlign::Right => dist.round() as i32,
        };
        (signed, (u / 0.6).clamp(0.0, 1.0))
    } else {
        (0, 1.0)
    };
    let final_alpha = (p.kf_opacity * slide_alpha).clamp(0.0, 1.0);

    let accent_rgba = parse_hex_color(p.accent_color, [245, 158, 11, 255]);
    let card_bg = [15, 23, 42, 232];
    let border_col = [accent_rgba[0], accent_rgba[1], accent_rgba[2], 120];
    let name_col = [255, 255, 255, 255];
    let role_col = [203, 213, 225, 255];

    let max_text_w = (p.canvas_w as f32 * 0.72).max(180.0);
    let name_font = (52.0 * s).max(14.0);
    let name_lh = (62.0 * s).max(18.0);
    let mut name_buf = Buffer::new(font_system, Metrics::new(name_font, name_lh));
    let name_attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(Weight::BOLD)
        .color(to_cosmic_color(name_col));
    let text_align = match p.align {
        NameplateAlign::Left => Some(Align::Left),
        NameplateAlign::Right => Some(Align::Right),
    };
    {
        let mut b = name_buf.borrow_with(font_system);
        b.set_wrap(Wrap::WordOrGlyph);
        b.set_size(Some(max_text_w), None);
        b.set_text(p.character_name, &name_attrs, Shaping::Advanced, text_align);
    }
    let (name_w, name_h) = measure_buffer(font_system, &mut name_buf, name_lh);

    let has_role = !p.role_title.trim().is_empty();
    let role_font = (28.0 * s).max(11.0);
    let role_lh = (36.0 * s).max(14.0);
    let mut role_buf = if has_role {
        let mut buf = Buffer::new(font_system, Metrics::new(role_font, role_lh));
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .color(to_cosmic_color(role_col));
        let mut b = buf.borrow_with(font_system);
        b.set_wrap(Wrap::WordOrGlyph);
        b.set_size(Some(max_text_w), None);
        b.set_text(p.role_title, &attrs, Shaping::Advanced, text_align);
        Some(buf)
    } else {
        None
    };
    let (role_w, role_h) = role_buf
        .as_mut()
        .map(|b| measure_buffer(font_system, b, role_lh))
        .unwrap_or((0.0, 0.0));

    let content_w = name_w.max(role_w).max(240.0 * s);
    let pad_x = 28.0 * s;
    let pad_y = 20.0 * s;
    let bar_w = 10.0 * s;
    let bar_gap = 20.0 * s;
    let card_w = (pad_x * 2.0 + bar_w + bar_gap + content_w).min(p.canvas_w as f32 * 0.90);
    let effective_text_w = (card_w - pad_x * 2.0 - bar_w - bar_gap).max(80.0);

    // Re-set buffer width to effective_text_w so right alignment aligns flush to the bar
    name_buf.set_size(Some(effective_text_w), None);
    if let Some(rb) = role_buf.as_mut() {
        rb.set_size(Some(effective_text_w), None);
    }

    let card_h = pad_y * 2.0 + name_h + if has_role { 6.0 * s + role_h } else { 0.0 };

    let shadow_margin = (14.0 * s).ceil().max(5.0);
    let shadow_offset_y = 5.0 * s;
    let pix_w = (card_w + shadow_margin * 2.0).ceil().max(1.0) as u32;
    let pix_h = (card_h + shadow_margin * 2.0 + shadow_offset_y)
        .ceil()
        .max(1.0) as u32;

    let mut pixmap = new_pixmap(pix_w, pix_h)?;
    let card_x = shadow_margin;
    let card_y = shadow_margin;
    let corner_r = 12.0 * s;

    draw_soft_shadow(
        &mut pixmap,
        card_x,
        card_y,
        card_w,
        card_h,
        corner_r,
        12.0 * s,
        shadow_offset_y,
        85,
    );
    fill_rounded_rect(
        &mut pixmap,
        card_x,
        card_y,
        card_w,
        card_h,
        corner_r,
        card_bg,
    );
    stroke_rounded_rect(
        &mut pixmap,
        card_x,
        card_y,
        card_w,
        card_h,
        corner_r,
        (1.5 * s).max(1.0),
        border_col,
    );

    let bar_h = card_h - pad_y * 1.4;
    let bar_y = card_y + (card_h - bar_h) * 0.5;
    let (bar_x, text_x) = match p.align {
        NameplateAlign::Left => (
            card_x + pad_x * 0.75,
            card_x + pad_x * 0.75 + bar_w + bar_gap,
        ),
        NameplateAlign::Right => (card_x + card_w - pad_x * 0.75 - bar_w, card_x + pad_x),
    };
    fill_rounded_rect(
        &mut pixmap,
        bar_x,
        bar_y,
        bar_w,
        bar_h,
        bar_w * 0.5,
        accent_rgba,
    );

    draw_buffer(
        font_system,
        swash_cache,
        &mut name_buf,
        &mut pixmap,
        text_x,
        card_y + pad_y,
        name_col,
    );
    if let Some(rb) = role_buf.as_mut() {
        draw_buffer(
            font_system,
            swash_cache,
            rb,
            &mut pixmap,
            text_x,
            card_y + pad_y + name_h + 6.0 * s,
            role_col,
        );
    }

    let anchor_x = (p.norm_x * p.canvas_w as f64).round() as i32;
    let x_px = match p.align {
        NameplateAlign::Left => anchor_x - shadow_margin.round() as i32 + slide_offset_px,
        NameplateAlign::Right => {
            anchor_x - (pix_w as i32 - shadow_margin.round() as i32) + slide_offset_px
        }
    };
    let y_px = (p.norm_y * p.canvas_h as f64 - pix_h as f64 * 0.5).round() as i32;

    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, final_alpha),
    })
}

struct FancyCaptionParams<'a> {
    text: &'a str,
    preset: FancyCaptionPreset,
    font_size: f32,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    kf_scale: f32,
    kf_opacity: f32,
    local_t: f64,
    total_dur: f64,
}

fn render_fancy_caption(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    p: FancyCaptionParams<'_>,
) -> Result<RasterizedOverlay, TextRenderError> {
    let base_scale = (p.canvas_w.min(p.canvas_h) as f32 / 1080.0).clamp(0.45, 2.0);
    let pop_dur = 0.20_f64.min(p.total_dur * 0.45);
    let (pop_scale, pop_alpha) = if pop_dur > 1e-6 && p.local_t < pop_dur {
        let u = (p.local_t / pop_dur) as f32;
        let scale = if u < 0.6 {
            let t = u / 0.6;
            0.78 + (1.08 - 0.78) * (1.0 - (1.0 - t).powi(3))
        } else {
            let t = (u - 0.6) / 0.4;
            1.08 - 0.08 * (t * t * (3.0 - 2.0 * t))
        };
        let alpha = (u / 0.5).clamp(0.0, 1.0);
        (scale, alpha)
    } else {
        (1.0, 1.0)
    };
    let final_alpha = (p.kf_opacity * pop_alpha).clamp(0.0, 1.0);

    let eff_font = (p.font_size.max(12.0) * base_scale * p.kf_scale * pop_scale).clamp(12.0, 240.0);
    let line_height = (eff_font * 1.25).ceil();

    let (primary_col, accent_col, stroke_col, shadow_col) = match p.preset {
        FancyCaptionPreset::GoldImpact => (
            [255, 255, 255, 255],
            [250, 204, 21, 255],
            [28, 18, 4, 255],
            [0, 0, 0, 210],
        ),
        FancyCaptionPreset::NeonShock => (
            [224, 242, 254, 255],
            [34, 211, 238, 255],
            [15, 23, 42, 255],
            [8, 47, 73, 220],
        ),
        FancyCaptionPreset::SweetPink => (
            [255, 255, 255, 255],
            [255, 107, 157, 255],
            [74, 14, 46, 255],
            [30, 6, 20, 210],
        ),
        FancyCaptionPreset::DangerRed => (
            [254, 242, 242, 255],
            [239, 68, 68, 255],
            [42, 5, 5, 255],
            [0, 0, 0, 220],
        ),
    };

    let spans = parse_fancy_spans(p.text);
    let wrap_w = (p.canvas_w as f32 * 0.88).max(160.0);

    let base_attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(Weight::BOLD)
        .color(to_cosmic_color(primary_col));
    let accent_attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(Weight::EXTRA_BOLD)
        .color(to_cosmic_color(accent_col));

    let mut buffer = Buffer::new(font_system, Metrics::new(eff_font, line_height));
    {
        let mut b = buffer.borrow_with(font_system);
        b.set_wrap(Wrap::WordOrGlyph);
        b.set_size(Some(wrap_w), None);
        if spans.is_empty() {
            b.set_text(" ", &base_attrs, Shaping::Advanced, Some(Align::Center));
        } else {
            let rich_iter = spans.iter().map(|(txt, is_accent)| {
                let attrs = if *is_accent {
                    accent_attrs.clone()
                } else {
                    base_attrs.clone()
                };
                (*txt, attrs)
            });
            b.set_rich_text(
                rich_iter,
                &base_attrs,
                Shaping::Advanced,
                Some(Align::Center),
            );
        }
    }

    buffer.shape_until_scroll(font_system, false);

    // Collect glyph runs and tight horizontal bounds
    let mut glyphs_to_draw: Vec<(PhysicalGlyph, [u8; 4])> = Vec::new();
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = 0.0_f32;

    for run in buffer.layout_runs() {
        max_y = max_y.max(run.line_top + run.line_height);
        for glyph in run.glyphs {
            min_x = min_x.min(glyph.x);
            max_x = max_x.max(glyph.x + glyph.w);
            let phys = glyph.physical((0.0, run.line_y), 1.0);
            let col = glyph
                .color_opt
                .map(|c| [c.r(), c.g(), c.b(), c.a()])
                .unwrap_or(primary_col);
            glyphs_to_draw.push((phys, col));
        }
    }

    if !min_x.is_finite() || !max_x.is_finite() || max_x <= min_x {
        min_x = 0.0;
        max_x = eff_font;
        max_y = max_y.max(line_height);
    }

    let stroke_r = (eff_font * 0.085).clamp(2.0, 8.0).round() as i32;
    let shadow_dx = (eff_font * 0.05).round() as i32;
    let shadow_dy = (eff_font * 0.08).round() as i32;
    let pad = stroke_r + shadow_dx.abs().max(shadow_dy.abs()) + 8;

    let content_w = (max_x - min_x).ceil().max(1.0) as u32;
    let content_h = max_y.ceil().max(line_height).max(1.0) as u32;
    let pix_w = content_w + (pad as u32) * 2;
    let pix_h = content_h + (pad as u32) * 2;

    let mut pixmap = new_pixmap(pix_w, pix_h)?;
    let shift_x = pad - min_x.floor() as i32;
    let shift_y = pad;

    // Pass 1: Drop shadow
    for (phys, _) in &glyphs_to_draw {
        draw_physical_glyph(
            font_system,
            swash_cache,
            &mut pixmap,
            phys,
            shift_x + shadow_dx,
            shift_y + shadow_dy,
            shadow_col,
        );
    }

    // Pass 2: Multi-pass radial outline / stroke
    let mut offsets: Vec<(i32, i32)> = Vec::new();
    for dy in -stroke_r..=stroke_r {
        for dx in -stroke_r..=stroke_r {
            let d2 = dx * dx + dy * dy;
            if d2 > 0 && d2 <= stroke_r * stroke_r {
                offsets.push((dx, dy));
            }
        }
    }
    for (phys, _) in &glyphs_to_draw {
        for &(ox, oy) in &offsets {
            draw_physical_glyph(
                font_system,
                swash_cache,
                &mut pixmap,
                phys,
                shift_x + ox,
                shift_y + oy,
                stroke_col,
            );
        }
    }

    // Pass 3: Foreground fill
    for &(ref phys, col) in &glyphs_to_draw {
        draw_physical_glyph(
            font_system,
            swash_cache,
            &mut pixmap,
            phys,
            shift_x,
            shift_y,
            col,
        );
    }

    let x_px = (p.norm_x * p.canvas_w as f64 - pix_w as f64 * 0.5).round() as i32;
    let y_px = (p.norm_y * p.canvas_h as f64 - pix_h as f64 * 0.5).round() as i32;

    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, final_alpha),
    })
}

/// Parses `**keyword**` inline highlight markers into `(slice, is_highlighted)` spans.
pub(crate) fn parse_fancy_spans(input: &str) -> Vec<(&str, bool)> {
    let mut spans = Vec::new();
    let mut rest = input;
    while !rest.is_empty() {
        if let Some(open_idx) = rest.find("**") {
            if open_idx > 0 {
                spans.push((&rest[..open_idx], false));
            }
            let after_open = &rest[open_idx + 2..];
            if let Some(close_idx) = after_open.find("**") {
                if close_idx > 0 {
                    spans.push((&after_open[..close_idx], true));
                }
                rest = &after_open[close_idx + 2..];
            } else {
                // Unclosed `**`: treat the remainder literally
                spans.push((&rest[open_idx..], false));
                break;
            }
        } else {
            spans.push((rest, false));
            break;
        }
    }
    spans
}

fn extract_initials(explicit: Option<&str>, sender: &str) -> String {
    if let Some(s) = explicit {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return trimmed.chars().take(2).collect();
        }
    }
    let trimmed = sender.trim();
    if trimmed.is_empty() {
        return "?".to_string();
    }
    let mut out = String::new();
    for ch in trimmed.chars().take(2) {
        if ch.is_ascii_alphabetic() {
            out.push(ch.to_ascii_uppercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn to_cosmic_color(rgba: [u8; 4]) -> CosmicColor {
    CosmicColor::rgba(rgba[0], rgba[1], rgba[2], rgba[3])
}

fn parse_hex_color(hex: &str, fallback: [u8; 4]) -> [u8; 4] {
    let trimmed = hex.trim();
    let raw = trimmed
        .strip_prefix('#')
        .or_else(|| trimmed.strip_prefix("0x"))
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);

    match raw.len() {
        3 => {
            let mut b = [0u8; 3];
            for (i, ch) in raw.chars().enumerate() {
                let Some(d) = ch.to_digit(16) else {
                    return fallback;
                };
                b[i] = (d as u8) * 17;
            }
            [b[0], b[1], b[2], 255]
        }
        6 => {
            let Ok(v) = u32::from_str_radix(raw, 16) else {
                return fallback;
            };
            [
                ((v >> 16) & 0xFF) as u8,
                ((v >> 8) & 0xFF) as u8,
                (v & 0xFF) as u8,
                255,
            ]
        }
        8 => {
            let Ok(v) = u32::from_str_radix(raw, 16) else {
                return fallback;
            };
            [
                ((v >> 24) & 0xFF) as u8,
                ((v >> 16) & 0xFF) as u8,
                ((v >> 8) & 0xFF) as u8,
                (v & 0xFF) as u8,
            ]
        }
        _ => fallback,
    }
}

fn new_pixmap(width: u32, height: u32) -> Result<Pixmap, TextRenderError> {
    Pixmap::new(width, height).ok_or(TextRenderError::PixmapAllocation { width, height })
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut pb = PathBuilder::new();
    if r <= 0.5 {
        pb.move_to(x, y);
        pb.line_to(x + w, y);
        pb.line_to(x + w, y + h);
        pb.line_to(x, y + h);
        pb.close();
        return pb.finish();
    }
    // Bezier approximation of a quarter-circle arc
    const K: f32 = 0.552_284_8;
    let c = r * K;
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + c, y, x + w, y + r - c, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + c, x + w - r + c, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - c, y + h, x, y + h - r + c, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - c, x + r - c, y, x + r, y);
    pb.close();
    pb.finish()
}

fn fill_rounded_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, rgba: [u8; 4]) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(SkiaColor::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        tiny_skia::FillRule::Winding,
        Transform::identity(),
        None,
    );
}

#[allow(clippy::too_many_arguments)]
fn stroke_rounded_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    stroke_w: f32,
    rgba: [u8; 4],
) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(SkiaColor::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: stroke_w,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

#[allow(clippy::too_many_arguments)]
fn draw_soft_shadow(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    spread: f32,
    offset_y: f32,
    max_alpha: u8,
) {
    let steps = 5;
    for i in (1..=steps).rev() {
        let t = i as f32 / steps as f32;
        let expand = spread * t;
        let layer_alpha = ((1.0 - t * 0.78).powi(2) * (max_alpha as f32 / steps as f32) * 1.6)
            .round()
            .clamp(1.0, 255.0) as u8;
        fill_rounded_rect(
            pixmap,
            x - expand * 0.5,
            y + offset_y - expand * 0.35,
            w + expand,
            h + expand,
            r + expand * 0.4,
            [0, 0, 0, layer_alpha],
        );
    }
}

fn draw_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, rgba: [u8; 4]) {
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        let mut paint = Paint::default();
        paint.set_color(SkiaColor::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn measure_buffer(
    font_system: &mut FontSystem,
    buffer: &mut Buffer,
    line_height: f32,
) -> (f32, f32) {
    buffer.shape_until_scroll(font_system, false);
    let mut max_w = 0.0_f32;
    let mut max_h = 0.0_f32;
    for run in buffer.layout_runs() {
        max_w = max_w.max(run.line_w);
        max_h = max_h.max(run.line_top + run.line_height);
    }
    (max_w.max(1.0), max_h.max(line_height))
}

fn draw_buffer(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    buffer: &mut Buffer,
    pixmap: &mut Pixmap,
    offset_x: f32,
    offset_y: f32,
    default_rgba: [u8; 4],
) {
    buffer.shape_until_scroll(font_system, false);
    let ox = offset_x.round() as i32;
    let oy = offset_y.round() as i32;
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            let phys = glyph.physical((0.0, run.line_y), 1.0);
            let rgba = glyph
                .color_opt
                .map(|c| [c.r(), c.g(), c.b(), c.a()])
                .unwrap_or(default_rgba);
            draw_physical_glyph(font_system, swash_cache, pixmap, &phys, ox, oy, rgba);
        }
    }
}

fn draw_physical_glyph(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
    phys: &PhysicalGlyph,
    offset_x: i32,
    offset_y: i32,
    rgba: [u8; 4],
) {
    let Some(image) = swash_cache.get_image(font_system, phys.cache_key) else {
        return;
    };
    let gx = phys.x + offset_x + image.placement.left;
    let gy = phys.y + offset_y - image.placement.top;
    let gw = image.placement.width as i32;
    let gh = image.placement.height as i32;
    if gw <= 0 || gh <= 0 {
        return;
    }

    let pix_w = pixmap.width() as i32;
    let pix_h = pixmap.height() as i32;
    let data = pixmap.data_mut();

    match image.content {
        SwashContent::Mask => {
            let mut idx = 0usize;
            for row in 0..gh {
                let py = gy + row;
                for col in 0..gw {
                    let mask_a = image.data[idx];
                    idx += 1;
                    if mask_a == 0 {
                        continue;
                    }
                    let px = gx + col;
                    if px >= 0 && px < pix_w && py >= 0 && py < pix_h {
                        let eff_a = ((mask_a as u16 * rgba[3] as u16 + 127) / 255) as u8;
                        if eff_a > 0 {
                            blend_pixel_premul(
                                data,
                                (py * pix_w + px) as usize * 4,
                                rgba[0],
                                rgba[1],
                                rgba[2],
                                eff_a,
                            );
                        }
                    }
                }
            }
        }
        SwashContent::Color => {
            let mut idx = 0usize;
            for row in 0..gh {
                let py = gy + row;
                for col in 0..gw {
                    let sr = image.data[idx];
                    let sg = image.data[idx + 1];
                    let sb = image.data[idx + 2];
                    let sa = image.data[idx + 3];
                    idx += 4;
                    if sa == 0 {
                        continue;
                    }
                    let px = gx + col;
                    if px >= 0 && px < pix_w && py >= 0 && py < pix_h {
                        let eff_a = ((sa as u16 * rgba[3] as u16 + 127) / 255) as u8;
                        if eff_a > 0 {
                            blend_pixel_premul(
                                data,
                                (py * pix_w + px) as usize * 4,
                                sr,
                                sg,
                                sb,
                                eff_a,
                            );
                        }
                    }
                }
            }
        }
        SwashContent::SubpixelMask => {
            let mut idx = 0usize;
            for row in 0..gh {
                let py = gy + row;
                for col in 0..gw {
                    let r_a = image.data[idx] as u16;
                    let g_a = image.data[idx + 1] as u16;
                    let b_a = image.data[idx + 2] as u16;
                    idx += 3;
                    let mask_a = ((r_a + g_a + b_a) / 3) as u8;
                    if mask_a == 0 {
                        continue;
                    }
                    let px = gx + col;
                    if px >= 0 && px < pix_w && py >= 0 && py < pix_h {
                        let eff_a = ((mask_a as u16 * rgba[3] as u16 + 127) / 255) as u8;
                        if eff_a > 0 {
                            blend_pixel_premul(
                                data,
                                (py * pix_w + px) as usize * 4,
                                rgba[0],
                                rgba[1],
                                rgba[2],
                                eff_a,
                            );
                        }
                    }
                }
            }
        }
    }
}

#[inline]
fn blend_pixel_premul(dst: &mut [u8], offset: usize, r: u8, g: u8, b: u8, a: u8) {
    let sa = a as u16;
    let sr = (r as u16 * sa + 127) / 255;
    let sg = (g as u16 * sa + 127) / 255;
    let sb = (b as u16 * sa + 127) / 255;
    let inv_sa = 255 - sa;

    dst[offset] = (sr + (dst[offset] as u16 * inv_sa + 127) / 255).min(255) as u8;
    dst[offset + 1] = (sg + (dst[offset + 1] as u16 * inv_sa + 127) / 255).min(255) as u8;
    dst[offset + 2] = (sb + (dst[offset + 2] as u16 * inv_sa + 127) / 255).min(255) as u8;
    dst[offset + 3] = (sa + (dst[offset + 3] as u16 * inv_sa + 127) / 255).min(255) as u8;
}

/// Modern translucent obsidian-glass Lower Third for explainer/documentary titles.
fn render_lower_third(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    p: NameplateParams<'_>,
) -> Result<RasterizedOverlay, TextRenderError> {
    let base_scale = (p.canvas_w.min(p.canvas_h) as f32 / 1080.0).clamp(0.45, 2.0);
    let s = (base_scale * p.kf_scale).clamp(0.25, 4.0);
    let accent = parse_hex_color(p.accent_color, [56, 189, 248, 255]);
    let card_bg = [10, 15, 28, 218];
    let border_col = [255, 255, 255, 40];
    let title_col = [248, 250, 252, 255];
    let sub_col = [186, 200, 220, 255];

    let max_text_w = (p.canvas_w as f32 * 0.62).max(160.0);
    let t_font = (38.0 * s).max(13.0);
    let t_lh = (48.0 * s).max(17.0);
    let mut t_buf = Buffer::new(font_system, Metrics::new(t_font, t_lh));
    let t_attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(Weight::BOLD)
        .color(to_cosmic_color(title_col));
    let align_opt = match p.align {
        NameplateAlign::Left => Some(Align::Left),
        NameplateAlign::Right => Some(Align::Right),
    };
    {
        let mut b = t_buf.borrow_with(font_system);
        b.set_wrap(Wrap::WordOrGlyph);
        b.set_size(Some(max_text_w), None);
        b.set_text(p.character_name, &t_attrs, Shaping::Advanced, align_opt);
    }
    let (t_w, t_h) = measure_buffer(font_system, &mut t_buf, t_lh);

    let has_sub = !p.role_title.trim().is_empty();
    let s_font = (24.0 * s).max(10.0);
    let s_lh = (32.0 * s).max(13.0);
    let mut s_buf = if has_sub {
        let mut buf = Buffer::new(font_system, Metrics::new(s_font, s_lh));
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .color(to_cosmic_color(sub_col));
        let mut b = buf.borrow_with(font_system);
        b.set_wrap(Wrap::WordOrGlyph);
        b.set_size(Some(max_text_w), None);
        b.set_text(p.role_title, &attrs, Shaping::Advanced, align_opt);
        Some(buf)
    } else {
        None
    };
    let (s_w, s_h) = s_buf
        .as_mut()
        .map(|b| measure_buffer(font_system, b, s_lh))
        .unwrap_or((0.0, 0.0));

    let pad_x = 24.0 * s;
    let pad_y = 16.0 * s;
    let bar_w = 6.0 * s;
    let bar_gap = 18.0 * s;
    let content_w = t_w.max(s_w).max(160.0 * s);
    let card_w = (pad_x * 2.0 + bar_w + bar_gap + content_w).min(p.canvas_w as f32 * 0.88);
    let eff_w = (card_w - pad_x * 2.0 - bar_w - bar_gap).max(80.0);
    t_buf.set_size(Some(eff_w), None);
    if let Some(sb) = s_buf.as_mut() {
        sb.set_size(Some(eff_w), None);
    }
    let card_h = pad_y * 2.0 + t_h + if has_sub { 4.0 * s + s_h } else { 0.0 };
    let margin = (12.0 * s).ceil().max(4.0);
    let pix_w = (card_w + margin * 2.0).ceil().max(1.0) as u32;
    let pix_h = (card_h + margin * 2.0 + 4.0 * s).ceil().max(1.0) as u32;

    let mut pixmap = new_pixmap(pix_w, pix_h)?;
    let r = 10.0 * s;
    draw_soft_shadow(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        r,
        10.0 * s,
        4.0 * s,
        90,
    );
    fill_rounded_rect(&mut pixmap, margin, margin, card_w, card_h, r, card_bg);
    stroke_rounded_rect(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        r,
        (1.0 * s).max(1.0),
        border_col,
    );

    let bar_h = card_h - pad_y * 1.4;
    let bar_y = margin + (card_h - bar_h) * 0.5;
    let (bar_x, text_x) = match p.align {
        NameplateAlign::Left => (margin + pad_x * 0.7, margin + pad_x * 0.7 + bar_w + bar_gap),
        NameplateAlign::Right => (margin + card_w - pad_x * 0.7 - bar_w, margin + pad_x * 0.9),
    };
    fill_rounded_rect(&mut pixmap, bar_x, bar_y, bar_w, bar_h, 3.0 * s, accent);
    draw_buffer(
        font_system,
        swash_cache,
        &mut t_buf,
        &mut pixmap,
        text_x,
        margin + pad_y,
        title_col,
    );
    if let Some(sb) = s_buf.as_mut() {
        draw_buffer(
            font_system,
            swash_cache,
            sb,
            &mut pixmap,
            text_x,
            margin + pad_y + t_h + 4.0 * s,
            sub_col,
        );
    }

    let x_px = (p.norm_x * p.canvas_w as f64 - pix_w as f64 * 0.5).round() as i32;
    let y_px = (p.norm_y * p.canvas_h as f64 - pix_h as f64 * 0.5).round() as i32;
    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, p.kf_opacity),
    })
}

/// Frosted dark-slate broadcast Info Card with optional pill badge, heading, and wrapped body.
#[allow(clippy::too_many_arguments)]
fn render_info_card(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    heading: &str,
    body: &str,
    badge: Option<&str>,
    accent_color: &str,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    kf_scale: f32,
    kf_opacity: f32,
) -> Result<RasterizedOverlay, TextRenderError> {
    let base_scale = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.45, 2.0);
    let s = (base_scale * kf_scale).clamp(0.25, 4.0);
    let accent = parse_hex_color(accent_color, [56, 189, 248, 255]);
    let card_bg = [12, 18, 34, 236];
    let border_col = [accent[0], accent[1], accent[2], 110];
    let head_col = [248, 250, 252, 255];
    let body_col = [203, 213, 225, 255];

    let max_w = (canvas_w as f32 * 0.44).clamp(200.0, 560.0 * s);
    let pad_x = 30.0 * s;
    let pad_y = 26.0 * s;
    let inner_w = (max_w - pad_x * 2.0).max(120.0);

    let mut badge_buf = badge.filter(|b| !b.trim().is_empty()).map(|txt| {
        let mut buf = Buffer::new(
            font_system,
            Metrics::new((20.0 * s).max(10.0), (26.0 * s).max(12.0)),
        );
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(Weight::BOLD)
            .color(to_cosmic_color([10, 15, 28, 255]));
        {
            let mut b = buf.borrow_with(font_system);
            b.set_wrap(Wrap::None);
            b.set_size(Some(inner_w), None);
            b.set_text(txt.trim(), &attrs, Shaping::Advanced, None);
        }
        buf
    });
    let (badge_w, badge_h) = badge_buf
        .as_mut()
        .map(|b| measure_buffer(font_system, b, (26.0 * s).max(12.0)))
        .unwrap_or((0.0, 0.0));

    let h_font = (36.0 * s).max(13.0);
    let h_lh = (46.0 * s).max(17.0);
    let mut h_buf = Buffer::new(font_system, Metrics::new(h_font, h_lh));
    {
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(Weight::BOLD)
            .color(to_cosmic_color(head_col));
        let mut b = h_buf.borrow_with(font_system);
        b.set_wrap(Wrap::WordOrGlyph);
        b.set_size(Some(inner_w), None);
        b.set_text(heading, &attrs, Shaping::Advanced, None);
    }
    let (h_w, h_h) = measure_buffer(font_system, &mut h_buf, h_lh);

    let b_font = (28.0 * s).max(11.0);
    let b_lh = (39.0 * s).max(16.0);
    let has_body = !body.trim().is_empty();
    let mut b_buf = if has_body {
        let mut buf = Buffer::new(font_system, Metrics::new(b_font, b_lh));
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .color(to_cosmic_color(body_col));
        let mut b = buf.borrow_with(font_system);
        b.set_wrap(Wrap::WordOrGlyph);
        b.set_size(Some(inner_w), None);
        b.set_text(body, &attrs, Shaping::Advanced, None);
        Some(buf)
    } else {
        None
    };
    let (b_w, b_h) = b_buf
        .as_mut()
        .map(|b| measure_buffer(font_system, b, b_lh))
        .unwrap_or((0.0, 0.0));

    let content_w = h_w.max(b_w).max(badge_w + 20.0 * s).max(160.0 * s);
    let card_w = (content_w + pad_x * 2.0).min(canvas_w as f32 * 0.88);
    let eff_badge_block = if badge_buf.is_some() {
        badge_h + 18.0 * s
    } else {
        0.0
    };
    let card_h = pad_y * 2.0 + eff_badge_block + h_h + if has_body { 10.0 * s + b_h } else { 0.0 };

    let margin = (14.0 * s).ceil().max(5.0);
    let pix_w = (card_w + margin * 2.0).ceil().max(1.0) as u32;
    let pix_h = (card_h + margin * 2.0 + 5.0 * s).ceil().max(1.0) as u32;
    let mut pixmap = new_pixmap(pix_w, pix_h)?;

    let r = 14.0 * s;
    draw_soft_shadow(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        r,
        12.0 * s,
        5.0 * s,
        100,
    );
    fill_rounded_rect(&mut pixmap, margin, margin, card_w, card_h, r, card_bg);
    stroke_rounded_rect(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        r,
        (1.5 * s).max(1.0),
        border_col,
    );

    // Top accent strip
    fill_rounded_rect(
        &mut pixmap,
        margin + pad_x,
        margin,
        (card_w - pad_x * 2.0).max(20.0),
        4.0 * s,
        2.0 * s,
        accent,
    );

    let mut cy = margin + pad_y;
    if let Some(bb) = badge_buf.as_mut() {
        let pw = badge_w + 20.0 * s;
        let ph = badge_h + 6.0 * s;
        fill_rounded_rect(&mut pixmap, margin + pad_x, cy, pw, ph, ph * 0.5, accent);
        draw_buffer(
            font_system,
            swash_cache,
            bb,
            &mut pixmap,
            margin + pad_x + 10.0 * s,
            cy + 3.0 * s,
            [10, 15, 28, 255],
        );
        cy += ph + 12.0 * s;
    }
    draw_buffer(
        font_system,
        swash_cache,
        &mut h_buf,
        &mut pixmap,
        margin + pad_x,
        cy,
        head_col,
    );
    cy += h_h + 10.0 * s;
    if let Some(bb) = b_buf.as_mut() {
        draw_buffer(
            font_system,
            swash_cache,
            bb,
            &mut pixmap,
            margin + pad_x,
            cy,
            body_col,
        );
    }

    let max_x = (canvas_w as i32 - pix_w as i32 - 12).max(0);
    let max_y = (canvas_h as i32 - pix_h as i32 - 12).max(0);
    let x_px = ((norm_x * canvas_w as f64 - pix_w as f64 * 0.5).round() as i32)
        .clamp(12.min(max_x), max_x);
    let y_px = ((norm_y * canvas_h as f64 - pix_h as f64 * 0.5).round() as i32)
        .clamp(12.min(max_y), max_y);
    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, kf_opacity),
    })
}

/// High-impact hero metric callout (`40 万 km`, `54 年`, `99.4%`) for explainer & TVC visuals.
#[allow(clippy::too_many_arguments)]
fn render_stat_callout(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    value: &str,
    label: &str,
    accent_color: &str,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    kf_scale: f32,
    kf_opacity: f32,
) -> Result<RasterizedOverlay, TextRenderError> {
    let base_scale = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.45, 2.0);
    let s = (base_scale * kf_scale).clamp(0.25, 4.0);
    let accent = parse_hex_color(accent_color, [255, 212, 104, 255]);
    let card_bg = [8, 12, 22, 198];
    let border_col = [accent[0], accent[1], accent[2], 125];
    let label_col = [226, 232, 240, 255];

    let max_w = (canvas_w as f32 * 0.65).max(180.0);
    let v_font = (76.0 * s).max(20.0);
    let v_lh = (86.0 * s).max(24.0);
    let mut v_buf = Buffer::new(font_system, Metrics::new(v_font, v_lh));
    {
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(Weight::BOLD)
            .color(to_cosmic_color(accent));
        let mut b = v_buf.borrow_with(font_system);
        b.set_wrap(Wrap::None);
        b.set_size(Some(max_w), None);
        b.set_text(value, &attrs, Shaping::Advanced, Some(Align::Center));
    }
    let (v_w, v_h) = measure_buffer(font_system, &mut v_buf, v_lh);

    let has_lbl = !label.trim().is_empty();
    let l_font = (26.0 * s).max(10.0);
    let l_lh = (34.0 * s).max(14.0);
    let mut l_buf = if has_lbl {
        let mut buf = Buffer::new(font_system, Metrics::new(l_font, l_lh));
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .color(to_cosmic_color(label_col));
        let mut b = buf.borrow_with(font_system);
        b.set_wrap(Wrap::WordOrGlyph);
        b.set_size(Some(max_w), None);
        b.set_text(label, &attrs, Shaping::Advanced, Some(Align::Center));
        Some(buf)
    } else {
        None
    };
    let (l_w, l_h) = l_buf
        .as_mut()
        .map(|b| measure_buffer(font_system, b, l_lh))
        .unwrap_or((0.0, 0.0));

    let pad_x = 34.0 * s;
    let pad_y = 22.0 * s;
    let content_w = v_w.max(l_w).max(140.0 * s);
    let card_w = (content_w + pad_x * 2.0).min(canvas_w as f32 * 0.88);
    let eff_w = (card_w - pad_x * 2.0).max(80.0);
    v_buf.set_size(Some(eff_w), None);
    if let Some(lb) = l_buf.as_mut() {
        lb.set_size(Some(eff_w), None);
    }
    let bar_h = 4.0 * s;
    let card_h = pad_y * 2.0 + v_h + bar_h + 10.0 * s + if has_lbl { 10.0 * s + l_h } else { 0.0 };
    let margin = (14.0 * s).ceil().max(5.0);
    let pix_w = (card_w + margin * 2.0).ceil().max(1.0) as u32;
    let pix_h = (card_h + margin * 2.0 + 4.0 * s).ceil().max(1.0) as u32;
    let mut pixmap = new_pixmap(pix_w, pix_h)?;

    let r = 14.0 * s;
    draw_soft_shadow(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        r,
        12.0 * s,
        4.0 * s,
        100,
    );
    fill_rounded_rect(&mut pixmap, margin, margin, card_w, card_h, r, card_bg);
    stroke_rounded_rect(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        r,
        (1.5 * s).max(1.0),
        border_col,
    );

    draw_buffer(
        font_system,
        swash_cache,
        &mut v_buf,
        &mut pixmap,
        margin + pad_x,
        margin + pad_y,
        accent,
    );
    let rule_w = (card_w * 0.45).max(48.0 * s);
    let rule_y = margin + pad_y + v_h + 5.0 * s;
    fill_rounded_rect(
        &mut pixmap,
        margin + (card_w - rule_w) * 0.5,
        rule_y,
        rule_w,
        bar_h,
        2.0 * s,
        accent,
    );
    if let Some(lb) = l_buf.as_mut() {
        draw_buffer(
            font_system,
            swash_cache,
            lb,
            &mut pixmap,
            margin + pad_x,
            rule_y + bar_h + 10.0 * s,
            label_col,
        );
    }

    let max_x = (canvas_w as i32 - pix_w as i32 - 12).max(0);
    let max_y = (canvas_h as i32 - pix_h as i32 - 12).max(0);
    let x_px = ((norm_x * canvas_w as f64 - pix_w as f64 * 0.5).round() as i32)
        .clamp(12.min(max_x), max_x);
    let y_px = ((norm_y * canvas_h as f64 - pix_h as f64 * 0.5).round() as i32)
        .clamp(12.min(max_y), max_y);
    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, kf_opacity),
    })
}

/// Sleek horizontal chapter progress pill bar (like Bilibili / YouTube explainer chapters).
#[allow(clippy::too_many_arguments)]
fn render_chapter_bar(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    chapters: &[String],
    active_index: usize,
    accent_color: &str,
    theme: WeChatTheme,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    kf_scale: f32,
    kf_opacity: f32,
) -> Result<RasterizedOverlay, TextRenderError> {
    let base_scale = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.45, 2.0);
    let s = (base_scale * kf_scale).clamp(0.25, 4.0);
    let accent = parse_hex_color(accent_color, [56, 189, 248, 255]);
    let (bar_bg, text_idle, text_active, border_col) = match theme {
        WeChatTheme::Dark => (
            [10, 14, 24, 206],
            [176, 188, 204, 220],
            [10, 14, 24, 255],
            [255, 255, 255, 42],
        ),
        WeChatTheme::Light => (
            [248, 250, 252, 225],
            [71, 85, 105, 235],
            [255, 255, 255, 255],
            [15, 23, 42, 35],
        ),
    };

    let n = chapters.len().max(1);
    let width_frac = match n {
        1 => 0.34,
        2 => 0.56,
        _ => 0.84,
    };
    let bar_w = (canvas_w as f32 * width_frac).max(220.0);
    let bar_h = (52.0 * s).max(24.0);
    let pad = 6.0 * s;
    let margin = (10.0 * s).ceil().max(4.0);
    let pix_w = (bar_w + margin * 2.0).ceil().max(1.0) as u32;
    let pix_h = (bar_h + margin * 2.0).ceil().max(1.0) as u32;
    let mut pixmap = new_pixmap(pix_w, pix_h)?;

    let r = bar_h * 0.5;
    draw_soft_shadow(
        &mut pixmap,
        margin,
        margin,
        bar_w,
        bar_h,
        r,
        10.0 * s,
        3.0 * s,
        90,
    );
    fill_rounded_rect(&mut pixmap, margin, margin, bar_w, bar_h, r, bar_bg);
    stroke_rounded_rect(
        &mut pixmap,
        margin,
        margin,
        bar_w,
        bar_h,
        r,
        (1.2 * s).max(1.0),
        border_col,
    );

    let seg_w = (bar_w - pad * 2.0) / n as f32;
    let active = active_index.min(n - 1);
    let font_sz = (22.0 * s).clamp(11.0, 34.0);
    let lh = (bar_h - pad * 2.0).max(font_sz + 2.0);
    for (i, ch) in chapters.iter().enumerate() {
        let sx = margin + pad + i as f32 * seg_w;
        let is_active = i == active;
        if is_active {
            fill_rounded_rect(
                &mut pixmap,
                sx + 2.0 * s,
                margin + pad,
                (seg_w - 4.0 * s).max(8.0),
                bar_h - pad * 2.0,
                (bar_h - pad * 2.0) * 0.5,
                accent,
            );
        }
        let col = if is_active { text_active } else { text_idle };
        let mut buf = Buffer::new(font_system, Metrics::new(font_sz, lh));
        {
            let attrs = Attrs::new()
                .family(Family::SansSerif)
                .weight(if is_active {
                    Weight::BOLD
                } else {
                    Weight::NORMAL
                })
                .color(to_cosmic_color(col));
            let mut b = buf.borrow_with(font_system);
            b.set_wrap(Wrap::None);
            b.set_size(Some((seg_w - 12.0 * s).max(20.0)), None);
            b.set_text(ch, &attrs, Shaping::Advanced, Some(Align::Center));
        }
        draw_buffer(
            font_system,
            swash_cache,
            &mut buf,
            &mut pixmap,
            sx + 6.0 * s,
            margin + pad + (bar_h - pad * 2.0 - lh) * 0.5,
            col,
        );
    }

    let max_x = (canvas_w as i32 - pix_w as i32 - 12).max(0);
    let max_y = (canvas_h as i32 - pix_h as i32 - 12).max(0);
    let x_px = ((norm_x * canvas_w as f64 - pix_w as f64 * 0.5).round() as i32)
        .clamp(12.min(max_x), max_x);
    let y_px = ((norm_y * canvas_h as f64 - pix_h as f64 * 0.5).round() as i32)
        .clamp(12.min(max_y), max_y);
    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, kf_opacity),
    })
}

/// Crisp dual split-screen comparison header (`LEFT` | `RIGHT` pills with center divider accent).
#[allow(clippy::too_many_arguments)]
fn render_compare_label(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    left_label: &str,
    right_label: &str,
    accent_color: &str,
    theme: WeChatTheme,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    kf_scale: f32,
    kf_opacity: f32,
) -> Result<RasterizedOverlay, TextRenderError> {
    let base_scale = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.45, 2.0);
    let s = (base_scale * kf_scale).clamp(0.25, 4.0);
    let accent = parse_hex_color(accent_color, [245, 158, 11, 255]);
    let (pill_bg, txt_col) = match theme {
        WeChatTheme::Dark => ([10, 14, 24, 212], [248, 250, 252, 255]),
        WeChatTheme::Light => ([255, 255, 255, 232], [15, 23, 42, 255]),
    };

    let full_w = (canvas_w as f32 * 0.86).max(240.0);
    let pill_h = (54.0 * s).max(26.0);
    let margin = (10.0 * s).ceil().max(4.0);
    let pix_w = (full_w + margin * 2.0).ceil().max(1.0) as u32;
    let pix_h = (pill_h + margin * 2.0).ceil().max(1.0) as u32;
    let mut pixmap = new_pixmap(pix_w, pix_h)?;

    let font_sz = (24.0 * s).clamp(11.0, 38.0);
    let lh = pill_h * 0.72;
    let pill_w = (full_w * 0.28).max(120.0 * s);
    let left_x = margin + (full_w * 0.25 - pill_w * 0.5).max(0.0);
    let right_x = margin + (full_w * 0.75 - pill_w * 0.5).min(full_w - pill_w);

    for (px, label, is_right) in [(left_x, left_label, false), (right_x, right_label, true)] {
        if label.trim().is_empty() {
            continue;
        }
        draw_soft_shadow(
            &mut pixmap,
            px,
            margin,
            pill_w,
            pill_h,
            pill_h * 0.25,
            8.0 * s,
            2.0 * s,
            95,
        );
        fill_rounded_rect(&mut pixmap, px, margin, pill_w, pill_h, 12.0 * s, pill_bg);
        stroke_rounded_rect(
            &mut pixmap,
            px,
            margin,
            pill_w,
            pill_h,
            12.0 * s,
            (2.0 * s).max(1.0),
            if is_right {
                accent
            } else {
                [255, 255, 255, 70]
            },
        );
        let mut buf = Buffer::new(font_system, Metrics::new(font_sz, lh));
        {
            let attrs = Attrs::new()
                .family(Family::SansSerif)
                .weight(Weight::BOLD)
                .color(to_cosmic_color(if is_right { accent } else { txt_col }));
            let mut b = buf.borrow_with(font_system);
            b.set_wrap(Wrap::None);
            b.set_size(Some((pill_w - 16.0 * s).max(40.0)), None);
            b.set_text(label, &attrs, Shaping::Advanced, Some(Align::Center));
        }
        draw_buffer(
            font_system,
            swash_cache,
            &mut buf,
            &mut pixmap,
            px + 8.0 * s,
            margin + (pill_h - lh) * 0.5,
            if is_right { accent } else { txt_col },
        );
    }

    let max_x = (canvas_w as i32 - pix_w as i32 - 12).max(0);
    let max_y = (canvas_h as i32 - pix_h as i32 - 12).max(0);
    let x_px = ((norm_x * canvas_w as f64 - pix_w as f64 * 0.5).round() as i32)
        .clamp(12.min(max_x), max_x);
    let y_px = ((norm_y * canvas_h as f64 - pix_h as f64 * 0.5).round() as i32)
        .clamp(12.min(max_y), max_y);
    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, kf_opacity),
    })
}

/// Editorial glass pull-quote card for podcasts, talking-heads, and documentaries.
#[allow(clippy::too_many_arguments)]
fn render_quote_card(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    quote: &str,
    author: &str,
    badge: Option<&str>,
    accent_color: &str,
    theme: WeChatTheme,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    kf_scale: f32,
    kf_opacity: f32,
) -> Result<RasterizedOverlay, TextRenderError> {
    let base_scale = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.45, 2.0);
    let s = (base_scale * kf_scale).clamp(0.25, 4.0);
    let accent = parse_hex_color(accent_color, [56, 189, 248, 255]);
    let (card_bg, quote_col, author_col, border_col) = match theme {
        WeChatTheme::Dark => (
            [10, 14, 24, 212],
            [248, 250, 252, 255],
            [186, 198, 214, 235],
            [accent[0], accent[1], accent[2], 110],
        ),
        WeChatTheme::Light => (
            [252, 252, 250, 236],
            [15, 23, 42, 255],
            [71, 85, 105, 240],
            [15, 23, 42, 42],
        ),
    };

    let card_w =
        (canvas_w as f32 * if canvas_h > canvas_w { 0.84 } else { 0.56 }).clamp(220.0, 1080.0);
    let pad_x = 34.0 * s;
    let pad_y = 26.0 * s;
    let inner_w = (card_w - pad_x * 2.0 - 12.0 * s).max(120.0);

    let q_font = (34.0 * s).clamp(14.0, 54.0);
    let q_lh = (48.0 * s).clamp(18.0, 72.0);
    let mut q_buf = Buffer::new(font_system, Metrics::new(q_font, q_lh));
    {
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(Weight::BOLD)
            .color(to_cosmic_color(quote_col));
        let mut b = q_buf.borrow_with(font_system);
        b.set_wrap(Wrap::WordOrGlyph);
        b.set_size(Some(inner_w), None);
        b.set_text(
            &format!("“{}”", quote.trim()),
            &attrs,
            Shaping::Advanced,
            Some(Align::Left),
        );
    }
    let (_, q_h) = measure_buffer(font_system, &mut q_buf, q_lh);

    let has_badge = badge.is_some_and(|b| !b.trim().is_empty());
    let badge_h = if has_badge { 30.0 * s } else { 0.0 };
    let has_author = !author.trim().is_empty();
    let a_font = (22.0 * s).clamp(11.0, 32.0);
    let a_lh = (30.0 * s).clamp(14.0, 42.0);
    let mut a_buf = if has_author {
        let mut buf = Buffer::new(font_system, Metrics::new(a_font, a_lh));
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .color(to_cosmic_color(author_col));
        let mut b = buf.borrow_with(font_system);
        b.set_wrap(Wrap::None);
        b.set_size(Some(inner_w), None);
        b.set_text(
            &format!("— {}", author.trim()),
            &attrs,
            Shaping::Advanced,
            Some(Align::Left),
        );
        Some(buf)
    } else {
        None
    };
    let (_, a_h) = a_buf
        .as_mut()
        .map(|b| measure_buffer(font_system, b, a_lh))
        .unwrap_or((0.0, 0.0));

    let card_h = pad_y * 2.0
        + if has_badge { badge_h + 12.0 * s } else { 0.0 }
        + q_h
        + if has_author { 14.0 * s + a_h } else { 0.0 };
    let margin = (14.0 * s).ceil().max(5.0);
    let pix_w = (card_w + margin * 2.0).ceil().max(1.0) as u32;
    let pix_h = (card_h + margin * 2.0).ceil().max(1.0) as u32;
    let mut pixmap = new_pixmap(pix_w, pix_h)?;

    let r = 16.0 * s;
    draw_soft_shadow(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        r,
        14.0 * s,
        4.0 * s,
        105,
    );
    fill_rounded_rect(&mut pixmap, margin, margin, card_w, card_h, r, card_bg);
    stroke_rounded_rect(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        r,
        (1.5 * s).max(1.0),
        border_col,
    );
    // Left accent spine
    fill_rounded_rect(
        &mut pixmap,
        margin + 14.0 * s,
        margin + pad_y,
        (5.0 * s).max(3.0),
        (card_h - pad_y * 2.0).max(20.0),
        2.5 * s,
        accent,
    );

    let text_x = margin + pad_x + 8.0 * s;
    let mut cur_y = margin + pad_y;
    if let Some(b_text) = badge.filter(|b| !b.trim().is_empty()) {
        let mut b_buf = Buffer::new(font_system, Metrics::new((18.0 * s).max(10.0), badge_h));
        {
            let attrs = Attrs::new()
                .family(Family::SansSerif)
                .weight(Weight::BOLD)
                .color(to_cosmic_color(accent));
            let mut b = b_buf.borrow_with(font_system);
            b.set_wrap(Wrap::None);
            b.set_size(Some(inner_w), None);
            b.set_text(b_text, &attrs, Shaping::Advanced, Some(Align::Left));
        }
        draw_buffer(
            font_system,
            swash_cache,
            &mut b_buf,
            &mut pixmap,
            text_x,
            cur_y,
            accent,
        );
        cur_y += badge_h + 12.0 * s;
    }

    draw_buffer(
        font_system,
        swash_cache,
        &mut q_buf,
        &mut pixmap,
        text_x,
        cur_y,
        quote_col,
    );
    if let Some(ab) = a_buf.as_mut() {
        draw_buffer(
            font_system,
            swash_cache,
            ab,
            &mut pixmap,
            text_x,
            cur_y + q_h + 14.0 * s,
            author_col,
        );
    }

    let max_x = (canvas_w as i32 - pix_w as i32 - 12).max(0);
    let max_y = (canvas_h as i32 - pix_h as i32 - 12).max(0);
    let x_px = ((norm_x * canvas_w as f64 - pix_w as f64 * 0.5).round() as i32)
        .clamp(12.min(max_x), max_x);
    let y_px = ((norm_y * canvas_h as f64 - pix_h as f64 * 0.5).round() as i32)
        .clamp(12.min(max_y), max_y);
    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, kf_opacity),
    })
}

#[allow(clippy::too_many_arguments)]
fn render_bar_chart(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    title: &str,
    items: &[kumocut_timeline::BarChartItem],
    accent_color: &str,
    theme: WeChatTheme,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    kf_scale: f32,
    kf_opacity: f32,
    local_t: f64,
    total_dur: f64,
) -> Result<RasterizedOverlay, TextRenderError> {
    let base_scale = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.45, 2.0);
    let s = (base_scale * kf_scale).clamp(0.25, 4.0);
    let accent = parse_hex_color(accent_color, [56, 189, 248, 255]);
    let (card_bg, title_col, label_col, track_bg, border_col) = match theme {
        WeChatTheme::Dark => (
            [11, 16, 28, 224],
            [248, 250, 252, 255],
            [203, 213, 225, 255],
            [30, 41, 59, 210],
            [accent[0], accent[1], accent[2], 110],
        ),
        WeChatTheme::Light => (
            [252, 252, 250, 238],
            [15, 23, 42, 255],
            [51, 65, 85, 255],
            [226, 232, 240, 220],
            [15, 23, 42, 48],
        ),
    };

    let card_w =
        (canvas_w as f32 * if canvas_h > canvas_w { 0.88 } else { 0.62 }).clamp(260.0, 1180.0);
    let pad_x = 32.0 * s;
    let pad_y = 26.0 * s;
    let row_gap = 20.0 * s;
    let row_h = 54.0 * s;
    let title_h = if title.trim().is_empty() {
        0.0
    } else {
        46.0 * s
    };
    let n_rows = items.len().max(1);
    let card_h =
        pad_y * 2.0 + title_h + n_rows as f32 * row_h + (n_rows.saturating_sub(1)) as f32 * row_gap;
    let margin = (14.0 * s).ceil().max(5.0);
    let pix_w = (card_w + margin * 2.0).ceil().max(1.0) as u32;
    let pix_h = (card_h + margin * 2.0).ceil().max(1.0) as u32;
    let mut pixmap = new_pixmap(pix_w, pix_h)?;

    let r = 18.0 * s;
    draw_soft_shadow(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        r,
        14.0 * s,
        4.0 * s,
        110,
    );
    fill_rounded_rect(&mut pixmap, margin, margin, card_w, card_h, r, card_bg);
    stroke_rounded_rect(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        r,
        (1.5 * s).max(1.0),
        border_col,
    );

    let mut cur_y = margin + pad_y;
    let inner_w = (card_w - pad_x * 2.0).max(100.0);
    if !title.trim().is_empty() {
        let mut t_buf = Buffer::new(font_system, Metrics::new((28.0 * s).max(12.0), 36.0 * s));
        {
            let attrs = Attrs::new()
                .family(Family::SansSerif)
                .weight(Weight::BOLD)
                .color(to_cosmic_color(title_col));
            let mut b = t_buf.borrow_with(font_system);
            b.set_wrap(Wrap::None);
            b.set_size(Some(inner_w), None);
            b.set_text(title.trim(), &attrs, Shaping::Advanced, Some(Align::Left));
        }
        draw_buffer(
            font_system,
            swash_cache,
            &mut t_buf,
            &mut pixmap,
            margin + pad_x,
            cur_y,
            title_col,
        );
        cur_y += title_h;
    }

    let max_val = items
        .iter()
        .map(|it| it.value.max(0.0))
        .fold(1.0_f64, f64::max);
    let anim_dur = (0.75_f64).min((total_dur * 0.45).max(0.15));
    let u = (local_t / anim_dur).clamp(0.0, 1.0) as f32;
    let ease = 1.0 - (1.0 - u).powi(3);

    for (idx, item) in items.iter().enumerate() {
        let label_y = cur_y;
        let mut l_buf = Buffer::new(font_system, Metrics::new((21.0 * s).max(10.0), 26.0 * s));
        {
            let attrs = Attrs::new()
                .family(Family::SansSerif)
                .weight(Weight::MEDIUM)
                .color(to_cosmic_color(label_col));
            let mut b = l_buf.borrow_with(font_system);
            b.set_wrap(Wrap::None);
            b.set_size(Some(inner_w * 0.65), None);
            b.set_text(&item.label, &attrs, Shaping::Advanced, Some(Align::Left));
        }
        draw_buffer(
            font_system,
            swash_cache,
            &mut l_buf,
            &mut pixmap,
            margin + pad_x,
            label_y,
            label_col,
        );

        let val_str = if item.value_text.trim().is_empty() {
            format!("{:.0}", item.value)
        } else {
            item.value_text.clone()
        };
        let bar_col = item
            .color
            .as_deref()
            .map(|c| parse_hex_color(c, accent))
            .unwrap_or_else(|| {
                if idx == 0 {
                    accent
                } else {
                    [
                        (accent[0] as f32 * 0.78 + 45.0).min(255.0) as u8,
                        (accent[1] as f32 * 0.78 + 45.0).min(255.0) as u8,
                        (accent[2] as f32 * 0.78 + 55.0).min(255.0) as u8,
                        255,
                    ]
                }
            });
        let mut v_buf = Buffer::new(font_system, Metrics::new((21.0 * s).max(10.0), 26.0 * s));
        {
            let attrs = Attrs::new()
                .family(Family::SansSerif)
                .weight(Weight::BOLD)
                .color(to_cosmic_color(bar_col));
            let mut b = v_buf.borrow_with(font_system);
            b.set_wrap(Wrap::None);
            b.set_size(Some(inner_w * 0.45), None);
            b.set_text(&val_str, &attrs, Shaping::Advanced, Some(Align::Right));
        }
        draw_buffer(
            font_system,
            swash_cache,
            &mut v_buf,
            &mut pixmap,
            margin + pad_x + inner_w * 0.55,
            label_y,
            bar_col,
        );

        let bar_y = label_y + 29.0 * s;
        let bar_h = (16.0 * s).max(8.0);
        let bar_r = bar_h * 0.5;
        fill_rounded_rect(
            &mut pixmap,
            margin + pad_x,
            bar_y,
            inner_w,
            bar_h,
            bar_r,
            track_bg,
        );
        let frac = ((item.value / max_val) as f32).clamp(0.02, 1.0) * ease;
        let fill_w = (inner_w * frac).max(bar_h);
        fill_rounded_rect(
            &mut pixmap,
            margin + pad_x,
            bar_y,
            fill_w,
            bar_h,
            bar_r,
            bar_col,
        );

        cur_y += row_h + row_gap;
    }

    let max_x = (canvas_w as i32 - pix_w as i32 - 12).max(0);
    let max_y = (canvas_h as i32 - pix_h as i32 - 12).max(0);
    let x_px = ((norm_x * canvas_w as f64 - pix_w as f64 * 0.5).round() as i32)
        .clamp(12.min(max_x), max_x);
    let y_px = ((norm_y * canvas_h as f64 - pix_h as f64 * 0.5).round() as i32)
        .clamp(12.min(max_y), max_y);
    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, kf_opacity),
    })
}

fn draw_line(pixmap: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, rgba: [u8; 4]) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
        paint.anti_alias = true;
        let stroke = Stroke {
            width: width.max(1.0),
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn ease_out_back(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    let c1 = 1.70158_f32;
    let c3 = c1 + 1.0;
    1.0 + c3 * (x - 1.0).powi(3) + c1 * (x - 1.0).powi(2)
}

#[allow(clippy::too_many_arguments)]
fn render_callout_pointer(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    target_x: f32,
    target_y: f32,
    label: &str,
    sublabel: &str,
    accent_hex: &str,
    theme: WeChatTheme,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    progress: f32,
    kf_opacity: f32,
) -> Result<RasterizedOverlay, TextRenderError> {
    let mut pixmap = new_pixmap(canvas_w, canvas_h)?;
    let s = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.32, 2.0);
    let accent = parse_hex_color(accent_hex, [45, 212, 191, 255]);
    let ease = 1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3);

    let tx = (target_x.clamp(0.03, 0.97)) * canvas_w as f32;
    let ty = (target_y.clamp(0.03, 0.97)) * canvas_h as f32;
    let lx = (norm_x.clamp(0.12, 0.88) as f32) * canvas_w as f32;
    let ly = (norm_y.clamp(0.10, 0.90) as f32) * canvas_h as f32;

    let pulse_r = (11.0 + 7.0 * ((progress * 10.0).sin().abs())) * s;
    draw_circle(
        &mut pixmap,
        tx,
        ty,
        pulse_r,
        [accent[0], accent[1], accent[2], 78],
    );
    draw_circle(&mut pixmap, tx, ty, 6.0 * s, accent);
    draw_circle(&mut pixmap, tx, ty, 2.5 * s, [255, 255, 255, 255]);

    let ex = tx + (lx - tx) * ease;
    let ey = ty + (ly - ty) * ease;
    draw_line(&mut pixmap, tx, ty, ex, ey, 3.0 * s, accent);

    let (bg, fg, sub_fg) = match theme {
        WeChatTheme::Dark => (
            [19, 23, 25, 224],
            [244, 246, 248, 255],
            [168, 180, 190, 255],
        ),
        WeChatTheme::Light => ([248, 250, 252, 235], [18, 24, 30, 255], [75, 85, 99, 255]),
    };
    let title_fs = (26.0 * s).max(12.0);
    let sub_fs = (17.0 * s).max(9.0);
    let mut t_buf = Buffer::new(font_system, Metrics::new(title_fs, title_fs * 1.25));
    t_buf.set_text(
        label,
        &Attrs::new().family(Family::SansSerif).weight(Weight::BOLD),
        Shaping::Advanced,
        None,
    );
    let (tw, th) = measure_buffer(font_system, &mut t_buf, title_fs * 1.25);

    let has_sub = !sublabel.trim().is_empty();
    let mut s_buf = Buffer::new(font_system, Metrics::new(sub_fs, sub_fs * 1.25));
    let (sw, sh) = if has_sub {
        s_buf.set_text(
            sublabel,
            &Attrs::new().family(Family::SansSerif),
            Shaping::Advanced,
            None,
        );
        measure_buffer(font_system, &mut s_buf, sub_fs * 1.25)
    } else {
        (0.0, 0.0)
    };

    let pad_x = 18.0 * s;
    let pad_y = 12.0 * s;
    let card_w = (tw.max(sw) + pad_x * 2.0 + 10.0 * s).min(canvas_w as f32 * 0.44);
    let card_h = th + (if has_sub { sh + 4.0 * s } else { 0.0 }) + pad_y * 2.0;
    let card_x = (lx - card_w * 0.5).clamp(8.0 * s, canvas_w as f32 - card_w - 8.0 * s);
    let card_y = (ly - card_h * 0.5).clamp(8.0 * s, canvas_h as f32 - card_h - 8.0 * s);

    draw_soft_shadow(
        &mut pixmap,
        card_x,
        card_y,
        card_w,
        card_h,
        10.0 * s,
        8.0 * s,
        4.0 * s,
        120,
    );
    fill_rounded_rect(&mut pixmap, card_x, card_y, card_w, card_h, 10.0 * s, bg);
    stroke_rounded_rect(
        &mut pixmap,
        card_x,
        card_y,
        card_w,
        card_h,
        10.0 * s,
        2.0 * s,
        [accent[0], accent[1], accent[2], 170],
    );
    fill_rounded_rect(
        &mut pixmap,
        card_x,
        card_y + 8.0 * s,
        4.5 * s,
        card_h - 16.0 * s,
        2.0 * s,
        accent,
    );

    draw_buffer(
        font_system,
        swash_cache,
        &mut t_buf,
        &mut pixmap,
        card_x + pad_x + 4.0 * s,
        card_y + pad_y,
        fg,
    );
    if has_sub {
        draw_buffer(
            font_system,
            swash_cache,
            &mut s_buf,
            &mut pixmap,
            card_x + pad_x + 4.0 * s,
            card_y + pad_y + th + 4.0 * s,
            sub_fg,
        );
    }

    Ok(RasterizedOverlay {
        width: canvas_w,
        height: canvas_h,
        x_px: 0,
        y_px: 0,
        rgba: pixmap_to_straight_rgba(&pixmap, kf_opacity),
    })
}

#[allow(clippy::too_many_arguments)]
fn render_highlight_box(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    box_x: f32,
    box_y: f32,
    box_w: f32,
    box_h: f32,
    label: Option<&str>,
    accent_hex: &str,
    canvas_w: u32,
    canvas_h: u32,
    progress: f32,
    kf_opacity: f32,
) -> Result<RasterizedOverlay, TextRenderError> {
    let mut pixmap = new_pixmap(canvas_w, canvas_h)?;
    let s = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.32, 2.0);
    let accent = parse_hex_color(accent_hex, [45, 212, 191, 255]);
    let ease = ease_out_back((progress * 2.2).clamp(0.0, 1.0)).clamp(0.6, 1.05);

    let full_w = (box_w.clamp(0.03, 0.96)) * canvas_w as f32;
    let full_h = (box_h.clamp(0.03, 0.96)) * canvas_h as f32;
    let cx = (box_x.clamp(0.0, 1.0) + box_w * 0.5) * canvas_w as f32;
    let cy = (box_y.clamp(0.0, 1.0) + box_h * 0.5) * canvas_h as f32;
    let rw = full_w * ease;
    let rh = full_h * ease;
    let rx = (cx - rw * 0.5).clamp(4.0, canvas_w as f32 - rw - 4.0);
    let ry = (cy - rh * 0.5).clamp(4.0, canvas_h as f32 - rh - 4.0);
    let radius = (12.0 * s).min(rw * 0.25).min(rh * 0.25);

    fill_rounded_rect(
        &mut pixmap,
        rx,
        ry,
        rw,
        rh,
        radius,
        [accent[0], accent[1], accent[2], 32],
    );
    stroke_rounded_rect(
        &mut pixmap,
        rx - 3.0 * s,
        ry - 3.0 * s,
        rw + 6.0 * s,
        rh + 6.0 * s,
        radius + 2.0 * s,
        8.0 * s,
        [accent[0], accent[1], accent[2], 70],
    );
    stroke_rounded_rect(&mut pixmap, rx, ry, rw, rh, radius, 3.5 * s, accent);

    if let Some(txt) = label.filter(|t| !t.trim().is_empty()) {
        let fs = (20.0 * s).max(10.0);
        let mut buf = Buffer::new(font_system, Metrics::new(fs, fs * 1.2));
        buf.set_text(
            txt,
            &Attrs::new().family(Family::SansSerif).weight(Weight::BOLD),
            Shaping::Advanced,
            None,
        );
        let (tw, th) = measure_buffer(font_system, &mut buf, fs * 1.2);
        let pill_w = tw + 22.0 * s;
        let pill_h = th + 10.0 * s;
        let px = rx;
        let py = (ry - pill_h - 6.0 * s).max(6.0 * s);
        fill_rounded_rect(&mut pixmap, px, py, pill_w, pill_h, 6.0 * s, accent);
        draw_buffer(
            font_system,
            swash_cache,
            &mut buf,
            &mut pixmap,
            px + 11.0 * s,
            py + 5.0 * s,
            [16, 20, 24, 255],
        );
    }

    Ok(RasterizedOverlay {
        width: canvas_w,
        height: canvas_h,
        x_px: 0,
        y_px: 0,
        rgba: pixmap_to_straight_rgba(&pixmap, kf_opacity),
    })
}

#[allow(clippy::too_many_arguments)]
fn render_progress_tracker(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    total_duration_sec: f64,
    label: Option<&str>,
    accent_hex: &str,
    position_top: bool,
    canvas_w: u32,
    canvas_h: u32,
    time_sec: f64,
    kf_opacity: f32,
) -> Result<RasterizedOverlay, TextRenderError> {
    let s = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.32, 2.0);
    let bar_h = (6.0 * s).max(4.0);
    let pill_h = if label.is_some() {
        (34.0 * s).max(20.0)
    } else {
        bar_h + 4.0
    };
    let pix_h = pill_h.ceil() as u32;
    let mut pixmap = new_pixmap(canvas_w, pix_h)?;
    let accent = parse_hex_color(accent_hex, [45, 212, 191, 255]);
    let frac = (time_sec / total_duration_sec.max(0.1)).clamp(0.0, 1.0) as f32;

    let by = if position_top {
        0.0
    } else {
        pix_h as f32 - bar_h
    };
    fill_rounded_rect(
        &mut pixmap,
        0.0,
        by,
        canvas_w as f32,
        bar_h,
        0.0,
        [255, 255, 255, 42],
    );
    let fill_w = (canvas_w as f32 * frac).max(bar_h);
    fill_rounded_rect(&mut pixmap, 0.0, by, fill_w, bar_h, 0.0, accent);
    draw_circle(
        &mut pixmap,
        fill_w.min(canvas_w as f32 - bar_h),
        by + bar_h * 0.5,
        bar_h * 0.9,
        [255, 255, 255, 240],
    );

    if let Some(lbl) = label.filter(|t| !t.trim().is_empty()) {
        let fs = (16.0 * s).max(10.0);
        let mut buf = Buffer::new(font_system, Metrics::new(fs, fs * 1.15));
        buf.set_text(
            lbl,
            &Attrs::new()
                .family(Family::SansSerif)
                .weight(Weight::MEDIUM),
            Shaping::Advanced,
            None,
        );
        buf.shape_until_scroll(font_system, false);
        let ly = if position_top {
            bar_h + 6.0 * s
        } else {
            2.0 * s
        };
        draw_buffer(
            font_system,
            swash_cache,
            &mut buf,
            &mut pixmap,
            20.0 * s,
            ly,
            [235, 240, 245, 220],
        );
    }

    let y_px = if position_top {
        0
    } else {
        (canvas_h - pix_h) as i32
    };
    Ok(RasterizedOverlay {
        width: canvas_w,
        height: pix_h,
        x_px: 0,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, kf_opacity),
    })
}

#[allow(clippy::too_many_arguments)]
fn render_hook_title_card(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    headline: &str,
    subheadline: &str,
    badge: &str,
    accent_hex: &str,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    progress: f32,
    kf_opacity: f32,
) -> Result<RasterizedOverlay, TextRenderError> {
    let s = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.32, 2.0);
    let accent = parse_hex_color(accent_hex, [214, 163, 93, 255]);
    let pop = ease_out_back((progress * 3.0).clamp(0.0, 1.0)).clamp(0.75, 1.08);
    let fade_out = if progress > 0.82 {
        ((1.0 - progress) / 0.18).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let h_fs = (56.0 * s * pop).max(20.0);
    let sub_fs = (24.0 * s).max(11.0);
    let badge_fs = (18.0 * s).max(9.0);

    let mut h_buf = Buffer::new(font_system, Metrics::new(h_fs, h_fs * 1.18));
    let base_h_attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(Weight::BOLD)
        .color(to_cosmic_color([250, 250, 250, 255]));
    let accent_h_attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(Weight::EXTRA_BOLD)
        .color(to_cosmic_color(accent));
    let h_spans = parse_fancy_spans(headline);
    if h_spans.is_empty() {
        h_buf.set_text(headline, &base_h_attrs, Shaping::Advanced, None);
    } else {
        let rich_iter = h_spans.iter().map(|(txt, is_accent)| {
            let attrs = if *is_accent {
                accent_h_attrs.clone()
            } else {
                base_h_attrs.clone()
            };
            (*txt, attrs)
        });
        h_buf.set_rich_text(rich_iter, &base_h_attrs, Shaping::Advanced, None);
    }
    let (hw, hh) = measure_buffer(font_system, &mut h_buf, h_fs * 1.18);

    let has_sub = !subheadline.trim().is_empty();
    let mut s_buf = Buffer::new(font_system, Metrics::new(sub_fs, sub_fs * 1.25));
    let (sw, sh) = if has_sub {
        s_buf.set_text(
            subheadline,
            &Attrs::new().family(Family::SansSerif),
            Shaping::Advanced,
            None,
        );
        measure_buffer(font_system, &mut s_buf, sub_fs * 1.25)
    } else {
        (0.0, 0.0)
    };

    let has_badge = !badge.trim().is_empty();
    let mut b_buf = Buffer::new(font_system, Metrics::new(badge_fs, badge_fs * 1.2));
    let (bw, bh) = if has_badge {
        b_buf.set_text(
            badge,
            &Attrs::new().family(Family::SansSerif).weight(Weight::BOLD),
            Shaping::Advanced,
            None,
        );
        measure_buffer(font_system, &mut b_buf, badge_fs * 1.2)
    } else {
        (0.0, 0.0)
    };

    let pad_x = 42.0 * s;
    let pad_y = 28.0 * s;
    let margin = 20.0 * s;
    let card_w = (hw.max(sw).max(bw + 24.0 * s) + pad_x * 2.0).min(canvas_w as f32 * 0.88);
    let card_h = (if has_badge { bh + 20.0 * s } else { 0.0 })
        + hh
        + (if has_sub { sh + 12.0 * s } else { 0.0 })
        + pad_y * 2.0;

    let pix_w = (card_w + margin * 2.0).ceil() as u32;
    let pix_h = (card_h + margin * 2.0).ceil() as u32;
    let mut pixmap = new_pixmap(pix_w, pix_h)?;

    draw_soft_shadow(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        16.0 * s,
        12.0 * s,
        6.0 * s,
        155,
    );
    fill_rounded_rect(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        16.0 * s,
        [19, 23, 25, 228],
    );
    stroke_rounded_rect(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        16.0 * s,
        2.5 * s,
        [accent[0], accent[1], accent[2], 185],
    );
    fill_rounded_rect(
        &mut pixmap,
        margin + 28.0 * s,
        margin,
        (card_w - 56.0 * s).max(20.0),
        4.5 * s,
        2.0 * s,
        accent,
    );

    let mut cy = margin + pad_y;
    if has_badge {
        let bp_w = bw + 24.0 * s;
        let bp_h = bh + 10.0 * s;
        let bx = margin + (card_w - bp_w) * 0.5;
        fill_rounded_rect(&mut pixmap, bx, cy, bp_w, bp_h, bp_h * 0.5, accent);
        draw_buffer(
            font_system,
            swash_cache,
            &mut b_buf,
            &mut pixmap,
            bx + 12.0 * s,
            cy + 5.0 * s,
            [19, 23, 25, 255],
        );
        cy += bp_h + 12.0 * s;
    }
    let hx = margin + (card_w - hw) * 0.5;
    draw_buffer(
        font_system,
        swash_cache,
        &mut h_buf,
        &mut pixmap,
        hx,
        cy,
        [250, 250, 250, 255],
    );
    cy += hh + 12.0 * s;
    if has_sub {
        let sx = margin + (card_w - sw) * 0.5;
        draw_buffer(
            font_system,
            swash_cache,
            &mut s_buf,
            &mut pixmap,
            sx,
            cy,
            [202, 212, 220, 255],
        );
    }

    let max_x = (canvas_w as i32 - pix_w as i32 - 12).max(0);
    let max_y = (canvas_h as i32 - pix_h as i32 - 12).max(0);
    let x_px = ((norm_x * canvas_w as f64 - pix_w as f64 * 0.5).round() as i32)
        .clamp(12.min(max_x), max_x);
    let y_px = ((norm_y * canvas_h as f64 - pix_h as f64 * 0.5).round() as i32)
        .clamp(12.min(max_y), max_y);
    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, kf_opacity * fade_out),
    })
}

#[allow(clippy::too_many_arguments)]
fn render_location_stamp(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    location: &str,
    detail: &str,
    coords_or_time: Option<&str>,
    accent_hex: &str,
    canvas_w: u32,
    canvas_h: u32,
    norm_x: f64,
    norm_y: f64,
    progress: f32,
    kf_opacity: f32,
) -> Result<RasterizedOverlay, TextRenderError> {
    let s = (canvas_w.min(canvas_h) as f32 / 1080.0).clamp(0.32, 2.0);
    let accent = parse_hex_color(accent_hex, [45, 212, 191, 255]);
    let slide = 1.0 - (1.0 - (progress * 3.2).clamp(0.0, 1.0)).powi(3);
    let alpha = (progress * 6.0).clamp(0.0, 1.0)
        * (if progress > 0.85 {
            ((1.0 - progress) / 0.15).clamp(0.0, 1.0)
        } else {
            1.0
        })
        * kf_opacity;

    let loc_fs = (30.0 * s).max(14.0);
    let det_fs = (19.0 * s).max(10.0);
    let meta_fs = (15.0 * s).max(9.0);

    let mut l_buf = Buffer::new(font_system, Metrics::new(loc_fs, loc_fs * 1.2));
    l_buf.set_text(
        location,
        &Attrs::new().family(Family::SansSerif).weight(Weight::BOLD),
        Shaping::Advanced,
        None,
    );
    let (lw, lh) = measure_buffer(font_system, &mut l_buf, loc_fs * 1.2);

    let has_det = !detail.trim().is_empty();
    let mut d_buf = Buffer::new(font_system, Metrics::new(det_fs, det_fs * 1.22));
    let (dw, dh) = if has_det {
        d_buf.set_text(
            detail,
            &Attrs::new().family(Family::SansSerif),
            Shaping::Advanced,
            None,
        );
        measure_buffer(font_system, &mut d_buf, det_fs * 1.22)
    } else {
        (0.0, 0.0)
    };

    let has_meta = coords_or_time.is_some_and(|m| !m.trim().is_empty());
    let mut m_buf = Buffer::new(font_system, Metrics::new(meta_fs, meta_fs * 1.2));
    let (mw, mh) = if let Some(m) = coords_or_time.filter(|t| !t.trim().is_empty()) {
        m_buf.set_text(
            m,
            &Attrs::new().family(Family::Monospace),
            Shaping::Advanced,
            None,
        );
        measure_buffer(font_system, &mut m_buf, meta_fs * 1.2)
    } else {
        (0.0, 0.0)
    };

    let margin = 14.0 * s;
    let pad_x = 20.0 * s;
    let pad_y = 14.0 * s;
    let pin_w = 24.0 * s;
    let card_w = (lw.max(dw).max(mw) + pad_x * 2.0 + pin_w).min(canvas_w as f32 * 0.56);
    let card_h = (if has_meta { mh + 4.0 * s } else { 0.0 })
        + lh
        + (if has_det { dh + 4.0 * s } else { 0.0 })
        + pad_y * 2.0;

    let pix_w = (card_w + margin * 2.0).ceil() as u32;
    let pix_h = (card_h + margin * 2.0).ceil() as u32;
    let mut pixmap = new_pixmap(pix_w, pix_h)?;

    draw_soft_shadow(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        10.0 * s,
        8.0 * s,
        4.0 * s,
        140,
    );
    fill_rounded_rect(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        10.0 * s,
        [15, 19, 22, 245],
    );
    stroke_rounded_rect(
        &mut pixmap,
        margin,
        margin,
        card_w,
        card_h,
        10.0 * s,
        1.2 * s,
        [255, 255, 255, 88],
    );
    fill_rounded_rect(
        &mut pixmap,
        margin,
        margin + 8.0 * s,
        4.0 * s,
        card_h - 16.0 * s,
        2.0 * s,
        accent,
    );

    let px = margin + pad_x * 0.8 + 6.0 * s;
    let py = margin + card_h * 0.44;
    draw_circle(&mut pixmap, px, py, 7.5 * s, accent);
    draw_circle(&mut pixmap, px, py, 3.0 * s, [19, 23, 25, 255]);

    let tx = margin + pad_x + pin_w * 0.85;
    let mut ty = margin + pad_y;
    if has_meta {
        draw_buffer(
            font_system,
            swash_cache,
            &mut m_buf,
            &mut pixmap,
            tx,
            ty,
            accent,
        );
        ty += mh + 4.0 * s;
    }
    draw_buffer(
        font_system,
        swash_cache,
        &mut l_buf,
        &mut pixmap,
        tx,
        ty,
        [246, 248, 250, 255],
    );
    ty += lh + 4.0 * s;
    if has_det {
        draw_buffer(
            font_system,
            swash_cache,
            &mut d_buf,
            &mut pixmap,
            tx,
            ty,
            [186, 196, 204, 255],
        );
    }

    let slide_offset = ((1.0 - slide) * -28.0 * s).round() as i32;
    let x_px = (norm_x * canvas_w as f64 - pix_w as f64 * 0.5).round() as i32 + slide_offset;
    let y_px = (norm_y * canvas_h as f64 - pix_h as f64 * 0.5).round() as i32;
    Ok(RasterizedOverlay {
        width: pix_w,
        height: pix_h,
        x_px,
        y_px,
        rgba: pixmap_to_straight_rgba(&pixmap, alpha),
    })
}

/// Converts a `tiny_skia::Pixmap` (premultiplied RGBA8) into straight RGBA8 with optional opacity modulation.
fn pixmap_to_straight_rgba(pixmap: &Pixmap, opacity: f32) -> Vec<u8> {
    let src = pixmap.data();
    let mut out = vec![0u8; src.len()];
    let alpha_scale = opacity.clamp(0.0, 1.0);

    for (dst_px, src_px) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<4>().0.iter())
    {
        let a = src_px[3];
        if a == 0 || alpha_scale <= 0.0 {
            continue;
        }
        let (r, g, b) = if a == 255 {
            (src_px[0], src_px[1], src_px[2])
        } else {
            let a16 = a as u16;
            let half = a16 / 2;
            (
                ((src_px[0] as u16 * 255 + half) / a16).min(255) as u8,
                ((src_px[1] as u16 * 255 + half) / a16).min(255) as u8,
                ((src_px[2] as u16 * 255 + half) / a16).min(255) as u8,
            )
        };
        let out_a = ((a as f32) * alpha_scale).round().clamp(0.0, 255.0) as u8;
        if out_a == 0 {
            continue;
        }
        dst_px[0] = r;
        dst_px[1] = g;
        dst_px[2] = b;
        dst_px[3] = out_a;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fancy_spans_handles_keywords_and_unclosed_markers() {
        assert_eq!(
            parse_fancy_spans("霸总归来：**你敢背叛我**？"),
            vec![("霸总归来：", false), ("你敢背叛我", true), ("？", false)]
        );
        assert_eq!(
            parse_fancy_spans("**A****B**"),
            vec![("A", true), ("B", true)]
        );
        assert_eq!(
            parse_fancy_spans("hello **unclosed"),
            vec![("hello ", false), ("**unclosed", false)]
        );
    }

    #[test]
    fn parse_hex_color_supports_rgb_rrggbb_and_rrggbbaa() {
        assert_eq!(parse_hex_color("#F59E0B", [0; 4]), [245, 158, 11, 255]);
        assert_eq!(parse_hex_color("0x00FF00", [0; 4]), [0, 255, 0, 255]);
        assert_eq!(parse_hex_color("#F0A", [0; 4]), [255, 0, 170, 255]);
        assert_eq!(
            parse_hex_color("#11223344", [0; 4]),
            [0x11, 0x22, 0x33, 0x44]
        );
        assert_eq!(parse_hex_color("invalid", [1, 2, 3, 4]), [1, 2, 3, 4]);
    }
}
