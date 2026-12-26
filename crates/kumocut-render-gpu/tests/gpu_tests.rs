use std::collections::HashMap;

use kumocut_render_gpu::shaders::ALL_TRANSITION_KINDS;
use kumocut_render_gpu::{GpuRenderError, GpuRenderer};
use kumocut_timeline::{
    BlendMode, CanvasConfig, ChromaKeyConfig, EffectKind, FitMode, Keyframe, KeyframeProperty,
    OverlayKind, OverlayParams, TimelineProject, TransitionKind, VectorOverlayItem,
    VectorOverlayKind, WeChatTheme,
};

fn make_gradient_red_frame(width: u32, height: u32) -> Vec<u8> {
    let mut buf = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let r = 180 + ((x * 75) / width.max(1)) as u8;
            let g = 25 + ((y * 80) / height.max(1)) as u8;
            let b = 20;
            buf.extend_from_slice(&[r, g, b, 255]);
        }
    }
    buf
}

fn make_checkerboard_blue_frame(width: u32, height: u32) -> Vec<u8> {
    let mut buf = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let cell = ((x / 16) + (y / 16)) % 2 == 0;
            if cell {
                buf.extend_from_slice(&[20, 90, 235, 255]);
            } else {
                buf.extend_from_slice(&[40, 190, 245, 255]);
            }
        }
    }
    buf
}

fn make_solid_frame(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    for px in buf.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&rgba);
    }
    buf
}

#[test]
fn test_all_18_transitions_headless_progress_differs() {
    let mut renderer = GpuRenderer::new_headless().expect("headless wgpu renderer should init");
    let width = 128;
    let height = 128;
    let expected_len = (width * height * 4) as usize;

    let from = make_gradient_red_frame(width, height);
    let to = make_checkerboard_blue_frame(width, height);

    assert_eq!(ALL_TRANSITION_KINDS.len(), 18);

    for &kind in &ALL_TRANSITION_KINDS {
        let buf_25 = renderer
            .render_transition_rgba(kind, &from, &to, width, height, 0.25)
            .unwrap_or_else(|e| panic!("transition {kind:?} at 0.25 failed: {e}"));
        let buf_75 = renderer
            .render_transition_rgba(kind, &from, &to, width, height, 0.75)
            .unwrap_or_else(|e| panic!("transition {kind:?} at 0.75 failed: {e}"));

        assert_eq!(buf_25.len(), expected_len, "{kind:?} len at 0.25");
        assert_eq!(buf_75.len(), expected_len, "{kind:?} len at 0.75");
        assert!(
            buf_25.iter().any(|&v| v > 0),
            "{kind:?} at 0.25 produced all-zero frame"
        );
        assert!(
            buf_75.iter().any(|&v| v > 0),
            "{kind:?} at 0.75 produced all-zero frame"
        );
        assert_ne!(
            buf_25, buf_75,
            "transition {kind:?} output did not vary between progress=0.25 and progress=0.75"
        );
    }

    // Crossfade midpoint check
    let mid = renderer
        .render_transition_rgba(
            TransitionKind::Crossfade,
            &make_solid_frame(width, height, [200, 0, 0, 255]),
            &make_solid_frame(width, height, [0, 0, 200, 255]),
            width,
            height,
            0.5,
        )
        .unwrap();
    let px = &mid[0..4];
    assert!(
        (90..=110).contains(&px[0]),
        "expected ~100 R, got {}",
        px[0]
    );
    assert!(
        (90..=110).contains(&px[2]),
        "expected ~100 B, got {}",
        px[2]
    );
}

#[test]
fn test_all_10_post_fx_shaders() {
    let mut renderer = GpuRenderer::new_headless().expect("headless wgpu renderer should init");
    let width = 128;
    let height = 128;
    let expected_len = (width * height * 4) as usize;
    let checker = make_checkerboard_blue_frame(width, height);
    let red_grad = make_gradient_red_frame(width, height);
    let gray_mid = make_solid_frame(width, height, [120, 140, 160, 255]);

    // 1. Grayscale
    let gs = renderer
        .apply_effect_rgba(
            &EffectKind::Grayscale { duration_sec: 1.0 },
            &red_grad,
            width,
            height,
            0.5,
        )
        .unwrap();
    assert_eq!(gs.len(), expected_len);
    for px in gs.as_chunks::<4>().0 {
        assert!((px[0] as i16 - px[1] as i16).abs() <= 1);
        assert!((px[1] as i16 - px[2] as i16).abs() <= 1);
    }

    // 2. FlashWhite
    let fw = renderer
        .apply_effect_rgba(
            &EffectKind::FlashWhite {
                duration_sec: 0.2,
                opacity: 0.85,
            },
            &gray_mid,
            width,
            height,
            0.1,
        )
        .unwrap();
    assert!(fw[0] > gray_mid[0] && fw[1] > gray_mid[1] && fw[2] > gray_mid[2]);

    // 3. FlashRed
    let fr = renderer
        .apply_effect_rgba(
            &EffectKind::FlashRed {
                duration_sec: 0.2,
                opacity: 0.85,
            },
            &gray_mid,
            width,
            height,
            0.1,
        )
        .unwrap();
    assert!(fr[0] > gray_mid[0] && fr[0] > fr[1] && fr[0] > fr[2]);

    // 4. FadeIn
    let fi_25 = renderer
        .apply_effect_rgba(
            &EffectKind::FadeIn { duration_sec: 1.0 },
            &gray_mid,
            width,
            height,
            0.25,
        )
        .unwrap();
    let fi_75 = renderer
        .apply_effect_rgba(
            &EffectKind::FadeIn { duration_sec: 1.0 },
            &gray_mid,
            width,
            height,
            0.75,
        )
        .unwrap();
    assert!(fi_75[0] > fi_25[0]);

    // 5. FadeOut
    let fo_25 = renderer
        .apply_effect_rgba(
            &EffectKind::FadeOut { duration_sec: 1.0 },
            &gray_mid,
            width,
            height,
            0.25,
        )
        .unwrap();
    let fo_75 = renderer
        .apply_effect_rgba(
            &EffectKind::FadeOut { duration_sec: 1.0 },
            &gray_mid,
            width,
            height,
            0.75,
        )
        .unwrap();
    assert!(fo_25[0] > fo_75[0]);

    // 6. Vignette (center brighter than corner)
    let vig = renderer
        .apply_effect_rgba(
            &EffectKind::Vignette {
                duration_sec: 1.0,
                intensity: 0.8,
            },
            &make_solid_frame(width, height, [200, 200, 200, 255]),
            width,
            height,
            0.5,
        )
        .unwrap();
    let center_idx = ((64 * width + 64) * 4) as usize;
    assert!(vig[center_idx] > vig[0]);

    // 7. ZoomPunch
    let zp = renderer
        .apply_effect_rgba(
            &EffectKind::ZoomPunch {
                duration_sec: 0.3,
                scale: 1.25,
            },
            &checker,
            width,
            height,
            0.5,
        )
        .unwrap();
    assert_eq!(zp.len(), expected_len);
    assert_ne!(zp, checker);

    // 8. ChromaticAberration
    let ca = renderer
        .apply_effect_rgba(
            &EffectKind::ChromaticAberration {
                duration_sec: 0.5,
                intensity: 8.0,
            },
            &checker,
            width,
            height,
            0.5,
        )
        .unwrap();
    assert_eq!(ca.len(), expected_len);
    assert_ne!(ca, checker);

    // 9. Shake
    let sh = renderer
        .apply_effect_rgba(
            &EffectKind::Shake {
                duration_sec: 0.3,
                intensity: 14.0,
            },
            &checker,
            width,
            height,
            0.1,
        )
        .unwrap();
    assert_eq!(sh.len(), expected_len);
    assert_ne!(sh, checker);

    // 10. Blur
    let bl = renderer
        .apply_effect_rgba(
            &EffectKind::Blur {
                duration_sec: 1.0,
                radius: 6.0,
            },
            &checker,
            width,
            height,
            0.5,
        )
        .unwrap();
    assert_eq!(bl.len(), expected_len);
    assert_ne!(bl, checker);
}

#[test]
fn test_composite_rgba_and_bounds_clipping() {
    let mut renderer = GpuRenderer::new_headless().expect("headless wgpu renderer should init");
    let mut base = make_solid_frame(64, 64, [10, 20, 30, 255]);
    let overlay = make_solid_frame(16, 16, [250, 100, 50, 128]);

    // Partial out-of-bounds top-left should clip cleanly without panic.
    renderer
        .composite_rgba(&mut base, 64, 64, &overlay, 16, 16, -4, -4, 1.0)
        .unwrap();

    // (0,0) was covered by overlay; (20,20) was not.
    assert!(base[0] > 100);
    let untouched = ((20 * 64 + 20) * 4) as usize;
    assert_eq!(&base[untouched..untouched + 4], &[10, 20, 30, 255]);

    // Buffer mismatch error check
    let err = renderer
        .composite_rgba(&mut base, 64, 64, &[0u8; 4], 16, 16, 0, 0, 1.0)
        .unwrap_err();
    assert!(matches!(err, GpuRenderError::BufferSizeMismatch { .. }));
}

#[test]
fn test_render_project_frame_rgba_with_transitions_overlays_fx_and_vectors() {
    let mut renderer = GpuRenderer::new_headless().expect("headless wgpu renderer should init");

    let mut project = TimelineProject {
        schema_version: 1,
        name: "gpu-frame-test".to_string(),
        canvas: CanvasConfig {
            width: 128,
            height: 128,
            fps: 30.0,
            background_color: "#101010".to_string(),
        },
        next_id_counters: Default::default(),
        video_track: Vec::new(),
        sfx_track: Vec::new(),
        bgm_track: Vec::new(),
        audio_beds: Vec::new(),
        subtitle_track: Vec::new(),
        effects: Vec::new(),
        lut: None,
        cinema: None,
        overlay_track: Vec::new(),
        transitions: Vec::new(),
        ducking: Vec::new(),
        vector_overlays: Vec::new(),
        audio_visualizer: None,
        room_tone_db: None,
        markers: Vec::new(),
        docu_mode: Default::default(),
        docu_style: Default::default(),
        protected_zones: Vec::new(),
        narration_segments: Vec::new(),
        original_duck_db: None,
        target_lufs: None,
        subtitle_scrim: false,
    };

    project
        .add_video_clip("clip_a.mp4", 0.0, 2.0, 1.0, false, FitMode::Cover)
        .unwrap();
    project
        .add_video_clip("clip_b.mp4", 0.0, 2.0, 1.0, false, FitMode::Contain)
        .unwrap();
    project
        .add_transition(0, TransitionKind::WipeLeft, 0.8)
        .unwrap();

    // Chroma-keyed overlay + keyframe
    let ov_id = project
        .add_overlay(OverlayParams {
            source: "green_badge.mp4".to_string(),
            kind: OverlayKind::ChromaKey,
            in_sec: 0.0,
            out_sec: 3.0,
            timeline_start_sec: 0.5,
            x: 0.1,
            y: 0.1,
            width: 0.35,
            height: 0.35,
            fit_mode: None,
            opacity: 0.9,
            blend_mode: BlendMode::Normal,
            chroma_key: Some(ChromaKeyConfig {
                color: "#00FF00".to_string(),
                similarity: 0.25,
                blend: 0.10,
            }),
            volume: 1.0,
            mute: true,
            ..OverlayParams::default()
        })
        .unwrap();
    project
        .add_keyframe(
            &ov_id,
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::Opacity,
                value: 0.8,
                easing: Default::default(),
            },
        )
        .unwrap();

    project
        .add_effect(
            EffectKind::Vignette {
                duration_sec: 1.5,
                intensity: 0.6,
            },
            1.5,
        )
        .unwrap();

    let vec_item = VectorOverlayItem {
        id: "vec1".to_string(),
        start_sec: 1.0,
        end_sec: 3.0,
        x: 0.5,
        y: 0.75,
        kind: VectorOverlayKind::WeChatPopup {
            sender: "CEO".to_string(),
            message: "Come back now".to_string(),
            time_label: Some("14:00".to_string()),
            avatar_initials: Some("C".to_string()),
            theme: WeChatTheme::Light,
            unread_count: Some(1),
        },
        keyframes: Vec::new(),
    };

    let mut decoded = HashMap::new();
    decoded.insert(
        "clip_a.mp4".to_string(),
        (make_gradient_red_frame(128, 128), 128, 128),
    );
    decoded.insert(
        "clip_b.mp4".to_string(),
        (make_checkerboard_blue_frame(128, 128), 128, 128),
    );

    // Green background with yellow center square for chroma key test
    let mut ck_rgba = make_solid_frame(64, 64, [0, 255, 0, 255]);
    for y in 16..48 {
        for x in 16..48 {
            let idx = ((y * 64 + x) * 4) as usize;
            ck_rgba[idx..idx + 4].copy_from_slice(&[255, 220, 40, 255]);
        }
    }
    decoded.insert("green_badge.mp4".to_string(), (ck_rgba, 64, 64));

    let vec_rgba = make_solid_frame(48, 24, [245, 245, 245, 230]);
    let vec_slice = [(&vec_item, vec_rgba.as_slice(), 48u32, 24u32)];

    let f_early = renderer
        .render_project_frame_rgba(&project, 0.2, &decoded, &vec_slice)
        .unwrap();
    let f_trans = renderer
        .render_project_frame_rgba(&project, 1.5, &decoded, &vec_slice)
        .unwrap();
    let f_late = renderer
        .render_project_frame_rgba(&project, 2.2, &decoded, &vec_slice)
        .unwrap();

    let expected_len = 128 * 128 * 4;
    assert_eq!(f_early.len(), expected_len);
    assert_eq!(f_trans.len(), expected_len);
    assert_eq!(f_late.len(), expected_len);
    assert_ne!(f_early, f_trans);
    assert_ne!(f_trans, f_late);
}
