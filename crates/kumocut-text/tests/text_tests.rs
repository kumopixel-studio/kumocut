use std::path::Path;

use kumocut_text::{
    RasterizedOverlay, TextRenderError, TextRenderer, rasterize_vector_overlay, save_overlay_png,
};
use kumocut_timeline::{
    EasingKind, FancyCaptionPreset, Keyframe, KeyframeProperty, NameplateAlign, SubtitlePosition,
    VectorOverlayItem, VectorOverlayKind, WeChatTheme,
};

fn count_opaque_or_visible(overlay: &RasterizedOverlay) -> usize {
    overlay
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] > 16)
        .count()
}

fn composite_onto_frame(
    frame: &mut [u8],
    frame_w: u32,
    frame_h: u32,
    ov: &RasterizedOverlay,
) -> usize {
    let mut touched = 0usize;
    for row in 0..ov.height as i32 {
        let fy = ov.y_px + row;
        if fy < 0 || fy >= frame_h as i32 {
            continue;
        }
        for col in 0..ov.width as i32 {
            let fx = ov.x_px + col;
            if fx < 0 || fx >= frame_w as i32 {
                continue;
            }
            let src_idx = ((row as u32 * ov.width + col as u32) * 4) as usize;
            let sa = ov.rgba[src_idx + 3];
            if sa == 0 {
                continue;
            }
            let dst_idx = ((fy as u32 * frame_w + fx as u32) * 4) as usize;
            let a = sa as f32 / 255.0;
            let inv = 1.0 - a;
            for c in 0..3 {
                let blended = ov.rgba[src_idx + c] as f32 * a + frame[dst_idx + c] as f32 * inv;
                frame[dst_idx + c] = blended.round().clamp(0.0, 255.0) as u8;
            }
            frame[dst_idx + 3] = 255;
            touched += 1;
        }
    }
    touched
}

#[test]
fn wechat_popup_light_and_dark_render_text_and_avatar() {
    let mut renderer = TextRenderer::new();

    let light_item = VectorOverlayItem {
        id: "vec1".to_string(),
        start_sec: 1.0,
        end_sec: 4.0,
        x: 0.5,
        y: 0.25,
        kind: VectorOverlayKind::WeChatPopup {
            sender: "顾总 / CEO Gu".to_string(),
            message: "今晚八点老地方见，别忘了带合同！Please bring the contract tonight."
                .to_string(),
            time_label: Some("20:00".to_string()),
            avatar_initials: Some("顾".to_string()),
            theme: WeChatTheme::Light,
            unread_count: Some(3),
        },
        keyframes: vec![],
    };

    let light_ov = renderer
        .rasterize_vector_overlay(&light_item, 1080, 1920, 2.0)
        .expect("render light wechat popup");

    assert!(light_ov.width > 300 && light_ov.height > 100);
    assert_eq!(
        light_ov.rgba.len(),
        (light_ov.width * light_ov.height * 4) as usize
    );
    let visible = count_opaque_or_visible(&light_ov);
    assert!(
        visible > (light_ov.width * light_ov.height / 3) as usize,
        "expected substantial visible pixels, got {visible}"
    );

    // Check interior pixels contain avatar green (#07C160), unread red (#EF4444), and dark text glyphs
    let has_wechat_green = light_ov
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] > 200 && p[1] > 170 && p[0] < 40 && p[2] < 130);
    assert!(has_wechat_green, "expected WeChat green avatar circle");

    let has_unread_red = light_ov
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] > 200 && p[0] > 210 && p[1] < 90 && p[2] < 90);
    assert!(has_unread_red, "expected red unread pill");

    // Check dark glyph pixels inside card interior (away from shadow border)
    let inner_dark_glyph_pixels = (light_ov.height / 4..light_ov.height * 3 / 4)
        .flat_map(|y| {
            let row = y;
            let w = light_ov.width;
            (w / 5..w * 4 / 5).map(move |x| (x, row))
        })
        .filter(|&(x, y)| {
            let idx = ((y * light_ov.width + x) * 4) as usize;
            let p = &light_ov.rgba[idx..idx + 4];
            p[3] > 200 && p[0] < 110 && p[1] < 110 && p[2] < 120
        })
        .count();
    assert!(
        inner_dark_glyph_pixels > 150,
        "expected dark text glyphs rendered inside card interior, got {inner_dark_glyph_pixels}"
    );

    // Dark theme variant
    let mut dark_item = light_item.clone();
    if let VectorOverlayKind::WeChatPopup { theme, .. } = &mut dark_item.kind {
        *theme = WeChatTheme::Dark;
    }
    let dark_ov = renderer
        .rasterize_vector_overlay(&dark_item, 1080, 1920, 2.0)
        .expect("render dark wechat popup");
    assert_ne!(light_ov.rgba, dark_ov.rgba);

    let inner_light_glyph_pixels = (dark_ov.height / 4..dark_ov.height * 3 / 4)
        .flat_map(|y| {
            let w = dark_ov.width;
            (w / 5..w * 4 / 5).map(move |x| (x, y))
        })
        .filter(|&(x, y)| {
            let idx = ((y * dark_ov.width + x) * 4) as usize;
            let p = &dark_ov.rgba[idx..idx + 4];
            p[3] > 200 && p[0] > 180 && p[1] > 180 && p[2] > 190
        })
        .count();
    assert!(
        inner_light_glyph_pixels > 150,
        "expected bright text glyphs on dark card, got {inner_light_glyph_pixels}"
    );

    // Pop-in animation near start_sec has lower opacity / smaller scale than steady state
    let pop_ov = renderer
        .rasterize_vector_overlay(&light_item, 1080, 1920, 1.04)
        .expect("render pop-in frame");
    let max_pop_alpha = pop_ov
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3])
        .max()
        .unwrap_or(0);
    let max_steady_alpha = light_ov
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3])
        .max()
        .unwrap_or(0);
    assert!(max_pop_alpha < max_steady_alpha);
}

#[test]
fn character_nameplate_left_and_right_with_slide_animation() {
    let mut renderer = TextRenderer::new();

    let left_item = VectorOverlayItem {
        id: "vec2".to_string(),
        start_sec: 0.5,
        end_sec: 3.5,
        x: 0.08,
        y: 0.72,
        kind: VectorOverlayKind::CharacterNameplate {
            character_name: "林晚星 / Lin Wanxing".to_string(),
            role_title: "集团继承人 · Heiress".to_string(),
            accent_color: "#F59E0B".to_string(),
            align: NameplateAlign::Left,
        },
        keyframes: vec![],
    };

    let steady_left = renderer
        .rasterize_vector_overlay(&left_item, 1080, 1920, 1.5)
        .expect("render left nameplate");
    assert!(steady_left.width > 200 && steady_left.height > 70);
    assert_eq!(
        steady_left.rgba.len(),
        (steady_left.width * steady_left.height * 4) as usize
    );

    // Slide-in near start_sec should shift x_px further left than steady state
    let sliding_left = renderer
        .rasterize_vector_overlay(&left_item, 1080, 1920, 0.55)
        .expect("render sliding left nameplate");
    assert!(sliding_left.x_px < steady_left.x_px);

    // Accent bar amber (#F59E0B -> 245, 158, 11) and bright text pixels inside interior
    let has_accent = steady_left
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] > 200 && p[0] > 220 && p[1] > 130 && p[1] < 190 && p[2] < 40);
    assert!(has_accent, "expected amber accent bar pixels");

    let bright_text = steady_left
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] > 220 && p[0] > 210 && p[1] > 210 && p[2] > 210)
        .count();
    assert!(
        bright_text > 120,
        "expected bright nameplate text pixels, got {bright_text}"
    );

    // Right-aligned nameplate
    let right_item = VectorOverlayItem {
        id: "vec3".to_string(),
        start_sec: 0.5,
        end_sec: 3.5,
        x: 0.92,
        y: 0.72,
        kind: VectorOverlayKind::CharacterNameplate {
            character_name: "陆沉舟".to_string(),
            role_title: "神秘投资人".to_string(),
            accent_color: "#38BDF8".to_string(),
            align: NameplateAlign::Right,
        },
        keyframes: vec![],
    };
    let steady_right = renderer
        .rasterize_vector_overlay(&right_item, 1080, 1920, 1.5)
        .expect("render right nameplate");
    let sliding_right = renderer
        .rasterize_vector_overlay(&right_item, 1080, 1920, 0.55)
        .expect("render sliding right nameplate");
    assert!(sliding_right.x_px > steady_right.x_px);
    assert!(steady_right.x_px + steady_right.width as i32 <= 1080);
}

#[test]
fn fancy_caption_cjk_english_keywords_presets_and_positions() {
    let mut renderer = TextRenderer::new();

    let item = VectorOverlayItem {
        id: "vec4".to_string(),
        start_sec: 0.0,
        end_sec: 3.0,
        x: 0.5,
        y: 0.5,
        kind: VectorOverlayKind::FancyCaption {
            text: "霸总归来：**你敢背叛我**？\nNo **Mercy**!".to_string(),
            preset: FancyCaptionPreset::GoldImpact,
            font_size: 64.0,
            position: SubtitlePosition::Bottom,
        },
        keyframes: vec![],
    };

    let ov = renderer
        .rasterize_vector_overlay(&item, 1080, 1920, 1.0)
        .expect("render fancy caption");
    assert!(ov.width > 200 && ov.height > 80);
    assert_eq!(ov.rgba.len(), (ov.width * ov.height * 4) as usize);

    let visible = count_opaque_or_visible(&ov);
    assert!(
        visible > 1500,
        "expected rich stroke+glyph pixels, got {visible}"
    );

    // Primary white fill + gold highlight (#FACC15) + dark outline
    let has_white_glyph = ov
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] > 220 && p[0] > 235 && p[1] > 235 && p[2] > 235);
    let has_gold_keyword = ov
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] > 220 && p[0] > 220 && p[1] > 180 && p[2] < 60);
    let has_dark_outline = ov
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] > 220 && p[0] < 50 && p[1] < 40 && p[2] < 30);
    assert!(has_white_glyph, "expected primary white text pixels");
    assert!(
        has_gold_keyword,
        "expected gold **keyword** highlight pixels"
    );
    assert!(has_dark_outline, "expected dark stroke outline pixels");

    // Top vs Bottom position produces distinct y_px
    let mut top_item = item.clone();
    if let VectorOverlayKind::FancyCaption {
        position, preset, ..
    } = &mut top_item.kind
    {
        *position = SubtitlePosition::Top;
        *preset = FancyCaptionPreset::NeonShock;
    }
    let top_ov = renderer
        .rasterize_vector_overlay(&top_item, 1080, 1920, 1.0)
        .expect("render top neon fancy caption");
    assert!(top_ov.y_px < ov.y_px);

    // SweetPink and DangerRed presets compile & render cleanly
    for preset in [FancyCaptionPreset::SweetPink, FancyCaptionPreset::DangerRed] {
        let mut p_item = item.clone();
        if let VectorOverlayKind::FancyCaption { preset: p, .. } = &mut p_item.kind {
            *p = preset;
        }
        let p_ov = renderer
            .rasterize_vector_overlay(&p_item, 1080, 1920, 1.0)
            .expect("render preset");
        assert!(count_opaque_or_visible(&p_ov) > 1000);
    }
}

#[test]
fn keyframes_png_export_and_frame_compositing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let png_path = dir.path().join("wechat_overlay.png");

    let item = VectorOverlayItem {
        id: "vec_kf".to_string(),
        start_sec: 1.0,
        end_sec: 5.0,
        x: 0.2,
        y: 0.3,
        kind: VectorOverlayKind::FancyCaption {
            text: "**关键帧** Keyframe Test".to_string(),
            preset: FancyCaptionPreset::DangerRed,
            font_size: 56.0,
            position: SubtitlePosition::Center,
        },
        keyframes: vec![
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::X,
                value: 0.25,
                easing: EasingKind::Linear,
            },
            Keyframe {
                time_sec: 2.0,
                property: KeyframeProperty::X,
                value: 0.75,
                easing: EasingKind::EaseInOut,
            },
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::Scale,
                value: 0.8,
                easing: EasingKind::Linear,
            },
            Keyframe {
                time_sec: 2.0,
                property: KeyframeProperty::Scale,
                value: 1.3,
                easing: EasingKind::Linear,
            },
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::Opacity,
                value: 0.4,
                easing: EasingKind::Linear,
            },
            Keyframe {
                time_sec: 2.0,
                property: KeyframeProperty::Opacity,
                value: 1.0,
                easing: EasingKind::Linear,
            },
        ],
    };

    let ov_early = rasterize_vector_overlay(&item, 1080, 1920, 1.5, None).expect("early kf");
    let ov_late = rasterize_vector_overlay(&item, 1080, 1920, 3.0, None).expect("late kf");

    assert!(ov_late.x_px > ov_early.x_px);
    assert!(ov_late.width > ov_early.width);

    // Save PNG and read back to verify serialization
    save_overlay_png(&ov_late, &png_path).expect("save png");
    let decoded = image::open(&png_path).expect("decode saved png").to_rgba8();
    assert_eq!(decoded.width(), ov_late.width);
    assert_eq!(decoded.height(), ov_late.height);
    assert_eq!(decoded.into_raw(), ov_late.rgba);

    // Composite onto synthetic 1080x1920 video frame
    let frame_w = 1080u32;
    let frame_h = 1920u32;
    let mut frame = vec![24u8; (frame_w * frame_h * 4) as usize];
    for px in frame.as_chunks_mut::<4>().0.iter_mut() {
        px[3] = 255;
    }
    let touched = composite_onto_frame(&mut frame, frame_w, frame_h, &ov_late);
    assert!(
        touched > 500,
        "expected compositing to modify >500 frame pixels, modified {touched}"
    );
}

#[test]
fn error_and_out_of_window_handling() {
    let mut renderer = TextRenderer::new();
    let item = VectorOverlayItem {
        id: "vec_err".to_string(),
        start_sec: 2.0,
        end_sec: 4.0,
        x: 0.5,
        y: 0.5,
        kind: VectorOverlayKind::FancyCaption {
            text: "Hello".to_string(),
            preset: FancyCaptionPreset::GoldImpact,
            font_size: 48.0,
            position: SubtitlePosition::Center,
        },
        keyframes: vec![],
    };

    assert!(matches!(
        renderer.rasterize_vector_overlay(&item, 0, 1080, 2.5),
        Err(TextRenderError::InvalidCanvasSize { .. })
    ));

    let outside = renderer
        .rasterize_vector_overlay(&item, 1080, 1920, 0.5)
        .expect("outside window returns transparent 1x1");
    assert_eq!(outside.width, 1);
    assert_eq!(outside.height, 1);
    assert_eq!(outside.rgba, vec![0, 0, 0, 0]);

    let missing_font = Path::new("non_existent_font_file_12345.ttf");
    assert!(matches!(
        renderer.load_font_file(missing_font),
        Err(TextRenderError::FontLoad { .. })
    ));
}

#[test]
fn v11_creator_cards_chapter_bar_compare_label_and_quote_card() {
    let mut renderer = TextRenderer::new();

    let chapter_item = VectorOverlayItem {
        id: "vec_ch".to_string(),
        start_sec: 0.0,
        end_sec: 4.0,
        x: 0.5,
        y: 0.08,
        kind: VectorOverlayKind::ChapterBar {
            chapters: vec![
                "开场".to_string(),
                "核心原理".to_string(),
                "实测对比".to_string(),
            ],
            active_index: 1,
            accent_color: "#38BDF8".to_string(),
            theme: WeChatTheme::Dark,
        },
        keyframes: vec![],
    };
    let ch = renderer
        .rasterize_vector_overlay(&chapter_item, 1920, 1080, 1.0)
        .unwrap();
    assert!(ch.width > 1200 && ch.height > 40);
    assert!(count_opaque_or_visible(&ch) > 10_000);

    let cmp_item = VectorOverlayItem {
        id: "vec_cmp".to_string(),
        start_sec: 0.0,
        end_sec: 4.0,
        x: 0.5,
        y: 0.12,
        kind: VectorOverlayKind::CompareLabel {
            left_label: "BEFORE".to_string(),
            right_label: "AFTER".to_string(),
            accent_color: "#F59E0B".to_string(),
            theme: WeChatTheme::Dark,
        },
        keyframes: vec![],
    };
    let cmp = renderer
        .rasterize_vector_overlay(&cmp_item, 1920, 1080, 1.0)
        .unwrap();
    assert!(cmp.width > 1200 && cmp.height > 40);
    assert!(count_opaque_or_visible(&cmp) > 5_000);

    let quote_item = VectorOverlayItem {
        id: "vec_q".to_string(),
        start_sec: 0.0,
        end_sec: 4.0,
        x: 0.5,
        y: 0.5,
        kind: VectorOverlayKind::QuoteCard {
            quote: "好剪辑从来不是炫技，而是让观众忘记剪辑的存在。".to_string(),
            author: "Walter Murch".to_string(),
            badge: Some("EDITOR QUOTE".to_string()),
            accent_color: "#38BDF8".to_string(),
            theme: WeChatTheme::Dark,
        },
        keyframes: vec![],
    };
    let qt = renderer
        .rasterize_vector_overlay(&quote_item, 1080, 1920, 1.0)
        .unwrap();
    assert!(qt.width > 500 && qt.height > 150);
    assert!(count_opaque_or_visible(&qt) > 20_000);
}

#[test]
fn v205_motion_graphics_callout_highlight_progress_hook_and_location() {
    let mut renderer = TextRenderer::new();
    let w = 1280;
    let h = 720;

    let cases = [
        VectorOverlayItem {
            id: "v_callout".to_string(),
            start_sec: 0.0,
            end_sec: 4.0,
            x: 0.25,
            y: 0.30,
            kind: VectorOverlayKind::CalloutPointer {
                target_x: 0.65,
                target_y: 0.55,
                label: "关键线索".to_string(),
                sublabel: "地下排水口入口".to_string(),
                accent_color: "#2DD4BF".to_string(),
                theme: WeChatTheme::Dark,
            },
            keyframes: vec![],
        },
        VectorOverlayItem {
            id: "v_box".to_string(),
            start_sec: 0.0,
            end_sec: 4.0,
            x: 0.35,
            y: 0.30,
            kind: VectorOverlayKind::HighlightBox {
                box_x: 0.35,
                box_y: 0.30,
                box_w: 0.28,
                box_h: 0.32,
                label: Some("TARGET".to_string()),
                accent_color: "#D6A35D".to_string(),
            },
            keyframes: vec![],
        },
        VectorOverlayItem {
            id: "v_prog".to_string(),
            start_sec: 0.0,
            end_sec: 10.0,
            x: 0.5,
            y: 0.02,
            kind: VectorOverlayKind::ProgressTracker {
                total_duration_sec: 10.0,
                label: Some("CHAPTER 01".to_string()),
                accent_color: "#2DD4BF".to_string(),
                position_top: true,
            },
            keyframes: vec![],
        },
        VectorOverlayItem {
            id: "v_hook".to_string(),
            start_sec: 0.0,
            end_sec: 3.5,
            x: 0.5,
            y: 0.38,
            kind: VectorOverlayKind::HookTitleCard {
                headline: "全美国最**孤独**的城市".to_string(),
                subheadline: "一场零下二十度的边境纪实".to_string(),
                badge: "2026 EXPLORE".to_string(),
                accent_color: "#D6A35D".to_string(),
            },
            keyframes: vec![],
        },
        VectorOverlayItem {
            id: "v_loc".to_string(),
            start_sec: 0.0,
            end_sec: 4.0,
            x: 0.06,
            y: 0.12,
            kind: VectorOverlayKind::LocationStamp {
                location: "拉斯维加斯 · 地下隧道".to_string(),
                detail: "内华达州 · Flood Channels".to_string(),
                coords_or_time: Some("36.11°N 115.17°W · 23:40".to_string()),
                accent_color: "#D6A35D".to_string(),
            },
            keyframes: vec![],
        },
    ];

    for item in &cases {
        let ov = renderer
            .rasterize_vector_overlay(item, w, h, 1.5)
            .unwrap_or_else(|e| panic!("failed to render {}: {e}", item.id));
        assert!(ov.width > 40 && ov.height > 8, "bad size for {}", item.id);
        let vis = count_opaque_or_visible(&ov);
        assert!(
            vis > 400,
            "expected visible pixels for {}, got {vis}",
            item.id
        );
    }
}
