use std::collections::HashSet;
use std::sync::Arc;
use std::thread;

use tempfile::TempDir;

use kumocut_timeline::subtitle_ass::{convert_highlights, format_ass_time};
use kumocut_timeline::{
    BlendMode, ChromaKeyConfig, DuckingParams, EasingKind, EffectKind, FancyCaptionPreset, FitMode,
    IssueSeverity, Keyframe, KeyframeProperty, LutConfig, MacroParams, NameplateAlign, OverlayKind,
    OverlayParams, PreviewState, ProjectPreset, SidechainSource, SubtitlePosition, SubtitleStyle,
    TIMELINE_SCHEMA_VERSION, TimelineProject, TransitionKind, VectorOverlayKind, WeChatTheme,
    apply_macro, effective_transition_overlap_sec, evaluate_keyframes, generate_ass,
    load_or_init_preview_state, load_preview_state, load_project, mutate_preview_state_locked,
    preview_state_path, push_undo_snapshot, redo, save_preview_state, save_project,
    touch_preview_state, undo, update_project_locked, validate_project, with_project_lock,
};

#[test]
fn alloc_ids_and_split_preserve_ranges() {
    let mut p = TimelineProject::new_with_preset("ep01", ProjectPreset::ShortDrama9x16);
    assert_eq!(p.canvas.width, 1080);
    assert_eq!(p.canvas.height, 1920);

    let v1 = p
        .add_video_clip("raw.mp4", 1.0, 7.0, 1.0, false, FitMode::Cover)
        .unwrap();
    assert_eq!(v1, "v1");

    let (left, right) = p.split_video_clip("v1", 2.5).unwrap();
    assert_eq!(left, "v1");
    assert_eq!(right, "v2");
    assert_eq!(p.video_track.len(), 2);
    assert!((p.video_track[0].in_sec - 1.0).abs() < 1e-6);
    assert!((p.video_track[0].out_sec - 3.5).abs() < 1e-6);
    assert!((p.video_track[1].in_sec - 3.5).abs() < 1e-6);
    assert!((p.video_track[1].out_sec - 7.0).abs() < 1e-6);
    assert!((p.total_duration_sec() - 6.0).abs() < 1e-6);
}

#[test]
fn sfx_hit_point_alignment_handles_leading_clamp() {
    let mut p = TimelineProject::new_with_preset("sfx", ProjectPreset::ShortDrama9x16);
    p.add_sfx("a.wav", 2.0, 0.35, 0.0, None, -6.0, None)
        .unwrap();
    p.add_sfx("b.wav", 0.2, 0.5, 0.1, None, -4.0, None).unwrap();

    let insp = p.inspect();
    assert!((insp.sfx_placements[0].effective_start_sec - 1.65).abs() < 1e-6);
    assert!((insp.sfx_placements[0].effective_trim_start_sec - 0.0).abs() < 1e-6);
    assert!((insp.sfx_placements[1].effective_start_sec - 0.0).abs() < 1e-6);
    assert!((insp.sfx_placements[1].effective_trim_start_sec - 0.4).abs() < 1e-6);
}

#[test]
fn undo_redo_round_trip() {
    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("demo.timeline.json");

    let mut p = TimelineProject::new_with_preset("demo", ProjectPreset::Landscape16x9);
    save_project(&project_path, &p).unwrap();

    let before = p.clone();
    p.add_video_clip("a.mp4", 0.0, 4.0, 1.0, false, FitMode::Cover)
        .unwrap();
    push_undo_snapshot(&project_path, &before).unwrap();
    save_project(&project_path, &p).unwrap();
    assert_eq!(load_project(&project_path).unwrap().video_track.len(), 1);

    let after_undo = undo(&project_path).unwrap();
    assert_eq!(after_undo.video_track.len(), 0);
    assert_eq!(load_project(&project_path).unwrap().video_track.len(), 0);

    let after_redo = redo(&project_path).unwrap();
    assert_eq!(after_redo.video_track.len(), 1);
    assert_eq!(load_project(&project_path).unwrap().video_track.len(), 1);
}

#[test]
fn ass_generation_and_highlights() {
    assert_eq!(format_ass_time(65.239), "0:01:05.24");
    assert_eq!(
        convert_highlights("Wait **really**?", "Punch"),
        "Wait {\\c&H68D4FF&\\fscx108\\fscy108}really{\\c&HFFFFFF&\\fscx100\\fscy100}?"
    );

    let mut p = TimelineProject::new_with_preset("subtest", ProjectPreset::ShortDrama9x16);
    p.add_subtitle(
        0.5,
        2.5,
        "You **knew** it!\nNow run.",
        SubtitleStyle::Punch,
        SubtitlePosition::Center,
    )
    .unwrap();
    let ass = generate_ass(&p, Some("Arial"));
    assert!(ass.contains("PlayResX: 1080"));
    assert!(ass.contains("PlayResY: 1920"));
    assert!(ass.contains("Dialogue: 0,0:00:00.50,0:00:02.50,Punch,,0,0,0,,{\\an5}You {\\c&H68D4FF&\\fscx108\\fscy108}knew{\\c&HFFFFFF&\\fscx100\\fscy100} it!\\NNow run."));
}

#[test]
fn validation_catches_errors_and_warnings() {
    let mut p = TimelineProject::new_with_preset("val", ProjectPreset::Square1x1);
    let issues = validate_project(&p);
    assert!(issues.iter().any(|i| i.severity == IssueSeverity::Error));

    p.add_video_clip("nonexistent.mp4", 0.0, 2.0, 1.0, false, FitMode::Contain)
        .unwrap();
    p.add_subtitle(
        0.0,
        1.5,
        "One",
        SubtitleStyle::Default,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    p.add_subtitle(
        1.0,
        2.0,
        "Two",
        SubtitleStyle::Default,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    p.add_effect(
        EffectKind::FlashWhite {
            duration_sec: 0.2,
            opacity: 0.9,
        },
        0.5,
    )
    .unwrap();
    p.set_lut(Some(LutConfig {
        path: "missing.cube".to_string(),
        intensity: 1.0,
    }))
    .unwrap();

    let issues = validate_project(&p);
    assert!(!issues.iter().any(|i| i.severity == IssueSeverity::Error));
    assert!(
        issues
            .iter()
            .any(|i| i.message.contains("subtitle overlaps"))
    );
    assert!(issues.iter().any(|i| i.message.contains("LUT file")));
}

#[test]
fn remove_by_id_works_across_tracks() {
    let mut p = TimelineProject::new_with_preset("rm", ProjectPreset::ShortDrama9x16);
    let v1 = p
        .add_video_clip("a.mp4", 0.0, 3.0, 1.0, false, FitMode::Cover)
        .unwrap();
    let sfx1 = p
        .add_sfx("hit.wav", 1.0, 0.0, 0.0, None, -6.0, None)
        .unwrap();
    assert!(p.remove_by_id(&sfx1).unwrap());
    assert!(!p.remove_by_id("missing").unwrap());
    assert!(p.remove_by_id(&v1).unwrap());
    assert!(p.video_track.is_empty());
    assert!(p.sfx_track.is_empty());
}

#[test]
fn backward_compatible_v1_json_deserializes_with_defaults() {
    let legacy_json = r#"{
      "schema_version": 1,
      "name": "legacy_ep",
      "canvas": { "width": 1080, "height": 1920, "fps": 30.0 },
      "next_id_counters": { "v": 1 },
      "video_track": [
        { "id": "v1", "source": "a.mp4", "in_sec": 0.0, "out_sec": 4.0 }
      ],
      "sfx_track": [],
      "bgm_track": [],
      "subtitle_track": [],
      "effects": [
        { "id": "fx1", "kind": { "type": "flash_white", "duration_sec": 0.2 }, "start_sec": 1.0 }
      ]
    }"#;

    let project: TimelineProject = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(project.schema_version, TIMELINE_SCHEMA_VERSION);
    assert_eq!(project.video_track.len(), 1);
    assert!(project.video_track[0].keyframes.is_empty());
    assert!(project.overlay_track.is_empty());
    assert!(project.transitions.is_empty());
    assert!(project.ducking.is_empty());
    assert!(project.vector_overlays.is_empty());
    assert!(project.markers.is_empty());
    assert!((project.total_duration_sec() - 4.0).abs() < 1e-6);
}

#[test]
fn keyframes_evaluate_sorting_clamping_and_easings() {
    let kfs = vec![
        Keyframe {
            time_sec: 2.0,
            property: KeyframeProperty::Scale,
            value: 2.0,
            easing: EasingKind::Linear,
        },
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::Scale,
            value: 1.0,
            easing: EasingKind::Linear,
        },
        Keyframe {
            time_sec: 1.0,
            property: KeyframeProperty::Opacity,
            value: 0.5,
            easing: EasingKind::EaseInOut,
        },
    ];

    // Clamping outside [0.0, 2.0]
    assert!((evaluate_keyframes(&kfs, KeyframeProperty::Scale, -1.0, 9.0) - 1.0).abs() < 1e-6);
    assert!((evaluate_keyframes(&kfs, KeyframeProperty::Scale, 5.0, 9.0) - 2.0).abs() < 1e-6);
    // Midpoint linear
    assert!((evaluate_keyframes(&kfs, KeyframeProperty::Scale, 1.0, 9.0) - 1.5).abs() < 1e-6);
    // Missing property falls back to default
    assert!(
        (evaluate_keyframes(&kfs, KeyframeProperty::RotationDeg, 0.5, 45.0) - 45.0).abs() < 1e-6
    );

    // EaseIn / EaseOut / EaseInOut curves
    let ease_in = vec![
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::X,
            value: 0.0,
            easing: EasingKind::Linear,
        },
        Keyframe {
            time_sec: 1.0,
            property: KeyframeProperty::X,
            value: 100.0,
            easing: EasingKind::EaseIn,
        },
    ];
    let v_in = evaluate_keyframes(&ease_in, KeyframeProperty::X, 0.5, 0.0);
    assert!((v_in - 12.5).abs() < 1e-6); // 0.5^3 * 100

    let ease_out = vec![
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::X,
            value: 0.0,
            easing: EasingKind::Linear,
        },
        Keyframe {
            time_sec: 1.0,
            property: KeyframeProperty::X,
            value: 100.0,
            easing: EasingKind::EaseOut,
        },
    ];
    let v_out = evaluate_keyframes(&ease_out, KeyframeProperty::X, 0.5, 0.0);
    assert!((v_out - 87.5).abs() < 1e-6); // (1 - 0.5^3) * 100

    let ease_inout = vec![
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::X,
            value: 0.0,
            easing: EasingKind::Linear,
        },
        Keyframe {
            time_sec: 1.0,
            property: KeyframeProperty::X,
            value: 100.0,
            easing: EasingKind::EaseInOut,
        },
    ];
    let v_q = evaluate_keyframes(&ease_inout, KeyframeProperty::X, 0.25, 0.0);
    assert!((v_q - 15.625).abs() < 1e-6); // 0.25^2 * (3 - 0.5) * 100
}

#[test]
fn transitions_overlap_timing_split_and_remove_reindex() {
    let all_18 = [
        TransitionKind::Crossfade,
        TransitionKind::WipeLeft,
        TransitionKind::WipeRight,
        TransitionKind::WipeUp,
        TransitionKind::WipeDown,
        TransitionKind::SlideLeft,
        TransitionKind::SlideRight,
        TransitionKind::ZoomIn,
        TransitionKind::RadialWipe,
        TransitionKind::CircleOpen,
        TransitionKind::CircleClose,
        TransitionKind::Pixelize,
        TransitionKind::DirectionalBlur,
        TransitionKind::GlitchSlice,
        TransitionKind::FlashCut,
        TransitionKind::BurnBlack,
        TransitionKind::DreamyDissolve,
        TransitionKind::SpinSwirl,
    ];
    assert_eq!(all_18.len(), 18);
    let roundtrip: Vec<TransitionKind> =
        serde_json::from_str(&serde_json::to_string(&all_18).unwrap()).unwrap();
    assert_eq!(roundtrip, all_18);

    // Overlap formula clamping
    assert!((effective_transition_overlap_sec(1.0, 2.0, 1.0) - 0.45).abs() < 1e-6);
    assert!((effective_transition_overlap_sec(3.0, 3.0, 0.5) - 0.5).abs() < 1e-6);

    let mut p = TimelineProject::new_with_preset("tr", ProjectPreset::ShortDrama9x16);
    let v1 = p
        .add_video_clip("a.mp4", 0.0, 4.0, 1.0, false, FitMode::Cover)
        .unwrap();
    let v2 = p
        .add_video_clip("b.mp4", 0.0, 4.0, 1.0, false, FitMode::Cover)
        .unwrap();
    let v3 = p
        .add_video_clip("c.mp4", 0.0, 4.0, 1.0, false, FitMode::Cover)
        .unwrap();

    let tr1 = p.add_transition(0, TransitionKind::Crossfade, 0.5).unwrap();
    let tr2 = p
        .add_transition(1, TransitionKind::GlitchSlice, 0.8)
        .unwrap();
    assert_eq!(tr1, "tr1");
    assert_eq!(tr2, "tr2");

    // 4.0 + 4.0 + 4.0 - 0.5 - 0.8 = 10.7
    assert!((p.total_duration_sec() - 10.7).abs() < 1e-6);
    let insp = p.inspect();
    assert!((insp.video_clips[0].timeline_start_sec - 0.0).abs() < 1e-6);
    assert!((insp.video_clips[0].timeline_end_sec - 4.0).abs() < 1e-6);
    assert!((insp.video_clips[1].timeline_start_sec - 3.5).abs() < 1e-6);
    assert!((insp.video_clips[1].timeline_end_sec - 7.5).abs() < 1e-6);
    assert!((insp.video_clips[2].timeline_start_sec - 6.7).abs() < 1e-6);
    assert!((insp.video_clips[2].timeline_end_sec - 10.7).abs() < 1e-6);

    // Split v1 (index 0): [v1(0..2), v4(2..4), v2(0..4), v3(0..4)]
    // tr1 moves from after_clip_index 0 -> 1 (right half's outgoing boundary), tr2 moves 1 -> 2
    let (_, v4) = p.split_video_clip(&v1, 2.0).unwrap();
    assert_eq!(v4, "v4");
    assert_eq!(p.transitions[0].after_clip_index, 1);
    assert_eq!(p.transitions[1].after_clip_index, 2);

    // Remove v4 (index 1): tr1 (after_clip_index == 1) is removed; tr2 shifts 2 -> 1 (between v2 and v3)
    assert!(p.remove_by_id(&v4).unwrap());
    assert_eq!(p.transitions.len(), 1);
    assert_eq!(p.transitions[0].id, tr2);
    assert_eq!(p.transitions[0].after_clip_index, 1);

    // Remove last clip v3 (index 2): tr2 (after_clip_index == 1) is orphaned and removed
    assert!(p.remove_by_id(&v3).unwrap());
    assert!(p.transitions.is_empty());

    // Remove v2, leaving v1
    assert!(p.remove_by_id(&v2).unwrap());
    assert_eq!(p.video_track.len(), 1);
}

#[test]
fn all_new_tracks_add_validate_and_remove_by_id() {
    let mut p = TimelineProject::new_with_preset("tracks", ProjectPreset::ShortDrama9x16);
    p.add_video_clip("main.mp4", 0.0, 5.0, 1.0, false, FitMode::Cover)
        .unwrap();
    let bgm1 = p
        .add_bgm("bgm.wav", 0.0, Some(5.0), -18.0, true, 0.1, 0.2, None)
        .unwrap();

    let ov1 = p
        .add_overlay(OverlayParams {
            source: "green.mp4".into(),
            kind: OverlayKind::ChromaKey,
            in_sec: 0.0,
            out_sec: 3.0,
            timeline_start_sec: 0.5,
            x: 0.1,
            y: 0.1,
            width: 0.4,
            height: 0.4,
            fit_mode: None,
            opacity: 0.9,
            blend_mode: BlendMode::Screen,
            chroma_key: Some(ChromaKeyConfig {
                color: "#00FF00".into(),
                similarity: 0.25,
                blend: 0.10,
            }),
            volume: 1.0,
            mute: true,
            ..OverlayParams::default()
        })
        .unwrap();
    assert_eq!(ov1, "ov1");

    p.add_keyframe(
        &ov1,
        Keyframe {
            time_sec: 0.5,
            property: KeyframeProperty::X,
            value: 0.2,
            easing: EasingKind::EaseOut,
        },
    )
    .unwrap();

    let duck1 = p
        .add_ducking(DuckingParams {
            target_bgm_id: Some(bgm1.clone()),
            sidechain_source: SidechainSource::MainDialogue,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(duck1, "duck1");

    let vec1 = p
        .add_vector_overlay(
            0.5,
            2.5,
            0.5,
            0.2,
            VectorOverlayKind::FancyCaption {
                text: "**SHOCK**".into(),
                preset: FancyCaptionPreset::GoldImpact,
                font_size: 64.0,
                position: SubtitlePosition::Center,
            },
        )
        .unwrap();
    assert_eq!(vec1, "vec1");

    let m1 = p
        .add_marker(
            1.25,
            "Slap Impact",
            Some("#EF4444".into()),
            "human",
            Some("Tighten reaction cut".into()),
        )
        .unwrap();
    assert_eq!(m1, "m1");

    // Add all 6 new EffectKind variants
    for fx in [
        EffectKind::ZoomPunch {
            duration_sec: 0.2,
            scale: 1.18,
        },
        EffectKind::Vignette {
            duration_sec: 1.0,
            intensity: 0.5,
        },
        EffectKind::ChromaticAberration {
            duration_sec: 0.25,
            intensity: 8.0,
        },
        EffectKind::Grayscale { duration_sec: 1.0 },
        EffectKind::Blur {
            duration_sec: 0.5,
            radius: 6.0,
        },
        EffectKind::FlashRed {
            duration_sec: 0.15,
            opacity: 0.7,
        },
    ] {
        p.add_effect(fx, 0.5).unwrap();
    }

    let insp = p.inspect();
    assert_eq!(insp.overlay_count, 1);
    assert_eq!(insp.ducking_count, 1);
    assert_eq!(insp.vector_overlay_count, 1);
    assert_eq!(insp.marker_count, 1);
    assert_eq!(insp.effect_count, 6);
    assert!(
        !insp
            .issues
            .iter()
            .any(|i| i.severity == IssueSeverity::Error)
    );

    // Validate warnings on missing ducking targets & out-of-range marker/vector
    p.add_ducking(DuckingParams {
        target_bgm_id: Some("bgm999".into()),
        sidechain_source: SidechainSource::TrackId {
            id: "missing_track".into(),
        },
        ..Default::default()
    })
    .unwrap();
    let m2 = p.add_marker(9.0, "Late marker", None, "ai", None).unwrap();
    let issues = validate_project(&p);
    assert!(
        issues
            .iter()
            .any(|i| i.message.contains("target_bgm_id 'bgm999'"))
    );
    assert!(
        issues
            .iter()
            .any(|i| i.message.contains("TrackId 'missing_track'"))
    );
    assert!(issues.iter().any(|i| i.message.contains("marker time_sec")));

    // remove_by_id across all new tracks
    assert!(p.remove_by_id(&ov1).unwrap());
    assert!(p.remove_by_id(&duck1).unwrap());
    assert!(p.remove_by_id(&vec1).unwrap());
    assert!(p.remove_by_id(&m1).unwrap());
    assert!(p.remove_by_id(&m2).unwrap());
    assert!(p.overlay_track.is_empty());
    assert_eq!(p.ducking.len(), 1);
    assert!(p.vector_overlays.is_empty());
    assert!(p.markers.is_empty());
}

#[test]
fn director_macros_expand_and_undo_atomically() {
    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("macro.timeline.json");

    let mut p = TimelineProject::new_with_preset("macro", ProjectPreset::ShortDrama9x16);
    p.add_video_clip("ep.mp4", 0.0, 12.0, 1.0, false, FitMode::Cover)
        .unwrap();
    save_project(&project_path, &p).unwrap();

    // Test atomic undo on slap_combo
    let before = p.clone();
    let slap = apply_macro(
        &mut p,
        "drama.slap_combo",
        &MacroParams {
            at_sec: Some(2.0),
            sfx_source: Some("slap.wav".into()),
            hit_point_sec: Some(0.1),
            text: Some("PA!".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(slap.created_ids.len(), 5);
    assert_eq!(p.effects.len(), 3);
    assert_eq!(p.sfx_track.len(), 1);
    assert_eq!(p.subtitle_track.len(), 1);

    push_undo_snapshot(&project_path, &before).unwrap();
    save_project(&project_path, &p).unwrap();

    let reverted = undo(&project_path).unwrap();
    assert!(reverted.effects.is_empty());
    assert!(reverted.sfx_track.is_empty());
    assert!(reverted.subtitle_track.is_empty());

    // Exercise remaining 4 macros
    let fb = apply_macro(
        &mut p,
        "drama.flashback",
        &MacroParams {
            start_sec: Some(3.0),
            end_sec: Some(6.0),
            sfx_source: Some("whoosh.wav".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(fb.created_ids.len(), 4);

    let freeze = apply_macro(
        &mut p,
        "drama.cliffhanger_freeze",
        &MacroParams {
            at_sec: Some(10.0),
            duration_sec: Some(2.0),
            sfx_source: Some("boom.wav".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(freeze.created_ids.len(), 3);

    let wc = apply_macro(
        &mut p,
        "drama.wechat_reveal",
        &MacroParams {
            start_sec: Some(1.0),
            end_sec: Some(3.5),
            sender: Some("CEO".into()),
            text: Some("You are fired.".into()),
            theme: Some(WeChatTheme::Dark),
            unread_count: Some(1),
            sfx_source: Some("ping.wav".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(wc.created_ids.len(), 2);

    let intro = apply_macro(
        &mut p,
        "drama.character_intro",
        &MacroParams {
            start_sec: Some(0.5),
            end_sec: Some(2.5),
            character_name: Some("Lin Wan".into()),
            role_title: Some("Heiress".into()),
            align: Some(NameplateAlign::Right),
            sfx_source: Some("swoosh.wav".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(intro.created_ids.len(), 2);

    assert!(apply_macro(&mut p, "drama.nonexistent", &MacroParams::default()).is_err());
}

#[test]
fn preview_state_roundtrip_and_concurrent_atomic_writes() {
    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("collab.timeline.json");

    let mut p = TimelineProject::new_with_preset("collab", ProjectPreset::ShortDrama9x16);
    p.add_video_clip("a.mp4", 0.0, 5.0, 1.0, false, FitMode::Cover)
        .unwrap();
    save_project(&project_path, &p).unwrap();

    assert!(load_preview_state(&project_path).unwrap().is_none());
    assert_eq!(
        preview_state_path(&project_path),
        dir.path().join("collab.timeline.json.preview.json")
    );

    let s1 = touch_preview_state(&project_path, "mcp").unwrap();
    assert_eq!(s1.revision, 1);
    assert_eq!(s1.last_updated_by, "mcp");
    assert!(s1.render_dirty);

    let mut s2 = load_or_init_preview_state(&project_path, 30.0).unwrap();
    s2.playhead_sec = 2.0;
    s2.playhead_frame = 60;
    s2.last_updated_by = "ui".to_string();
    s2.render_dirty = false;
    save_preview_state(&project_path, &s2).unwrap();

    let loaded = load_preview_state(&project_path).unwrap().unwrap();
    assert_eq!(loaded.playhead_frame, 60);
    assert_eq!(loaded.last_updated_by, "ui");

    // Stress concurrent writers across threads
    let shared_path = Arc::new(project_path.clone());
    let mut handles = Vec::new();
    for t in 0..6 {
        let pp = Arc::clone(&shared_path);
        let proj = p.clone();
        handles.push(thread::spawn(move || {
            for i in 0..10 {
                if (t + i) % 2 == 0 {
                    touch_preview_state(&pp, "mcp").unwrap();
                } else {
                    save_project(&pp, &proj).unwrap();
                }
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    let final_proj = load_project(&project_path).unwrap();
    assert_eq!(final_proj.name, "collab");
    let final_state: PreviewState = load_preview_state(&project_path).unwrap().unwrap();
    assert!(final_state.revision >= 30);
}

#[test]
fn concurrent_update_project_locked_preserves_all_30_markers_and_reenters_cleanly() {
    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("rmw_stress.timeline.json");

    let mut p = TimelineProject::new_with_preset("rmw", ProjectPreset::ShortDrama9x16);
    p.add_video_clip("a.mp4", 0.0, 20.0, 1.0, false, FitMode::Cover)
        .unwrap();
    save_project(&project_path, &p).unwrap();

    // Verify re-entrant with_project_lock does not deadlock when nested with save/touch/mutate
    with_project_lock(&project_path, || {
        let proj = load_project(&project_path)?;
        save_project(&project_path, &proj)?;
        let st = mutate_preview_state_locked(&project_path, "ui", |s| {
            s.playhead_frame = 12;
            Ok(())
        })?;
        assert_eq!(st.playhead_frame, 12);
        touch_preview_state(&project_path, "cli")?;
        Ok(())
    })
    .unwrap();

    let baseline_rev = load_preview_state(&project_path).unwrap().unwrap().revision;
    assert_eq!(baseline_rev, 2);

    // 3 threads (simulating UI, MCP, CLI) each perform 10 concurrent update_project_locked add_marker calls
    let shared_path = Arc::new(project_path.clone());
    let actors = ["ui", "mcp", "cli"];
    let mut handles = Vec::new();
    for (t_idx, actor) in actors.iter().enumerate() {
        let pp = Arc::clone(&shared_path);
        let actor_name = (*actor).to_string();
        handles.push(thread::spawn(move || {
            for i in 0..10 {
                let label = format!("{actor_name}-{i}");
                let time_sec = (t_idx as f64) * 2.0 + (i as f64) * 0.1;
                let (_, _, id) = update_project_locked(&pp, &actor_name, |proj| {
                    proj.add_marker(time_sec, label, None, actor_name.clone(), None)
                })
                .unwrap();
                assert!(id.starts_with('m'));
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    let final_proj = load_project(&project_path).unwrap();
    assert_eq!(final_proj.markers.len(), 30);
    let unique_ids: HashSet<_> = final_proj.markers.iter().map(|m| m.id.as_str()).collect();
    let unique_labels: HashSet<_> = final_proj
        .markers
        .iter()
        .map(|m| m.label.as_str())
        .collect();
    assert_eq!(unique_ids.len(), 30);
    assert_eq!(unique_labels.len(), 30);

    let final_state = load_preview_state(&project_path).unwrap().unwrap();
    assert_eq!(final_state.revision, baseline_rev + 30);
}

#[test]
fn nle_trim_move_update_subtitle_and_cjk_ass_style() {
    let mut p = TimelineProject::new_with_preset("nle", ProjectPreset::ShortDrama9x16);
    let v1 = p
        .add_video_clip("a.mp4", 1.0, 6.0, 1.0, false, FitMode::Cover)
        .unwrap();
    p.trim_video_clip(&v1, 1.5, 5.0).unwrap();
    assert!((p.video_track[0].duration_sec() - 3.5).abs() < 1e-6);

    p.update_video_clip_audio(&v1, 0.7, true).unwrap();
    assert!((p.video_track[0].volume - 0.7).abs() < 1e-6);
    assert!(p.video_track[0].mute);

    let sub1 = p
        .add_subtitle(
            0.5,
            2.0,
            "你好 **世界**",
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    assert!(p.move_item_time(&sub1, 1.0).unwrap());
    assert!((p.subtitle_track[0].start_sec - 1.0).abs() < 1e-6);
    assert!((p.subtitle_track[0].end_sec - 2.5).abs() < 1e-6);

    p.update_subtitle(&sub1, Some("真相**反转**".into()), None, None, None, None)
        .unwrap();
    let ass = generate_ass(&p, None);
    assert!(
        ass.contains("Microsoft YaHei"),
        "expected CJK font auto-selection in ASS"
    );
    assert!(
        ass.contains("Style: Punch,Microsoft YaHei,") && ass.contains(",&H00FFFFFF,&H0000FFFF,"),
        "expected crisp white base color on Punch style"
    );
}

#[test]
fn jl_cut_audio_overlap_ops_split_and_validation() {
    let mut p = TimelineProject::new_with_preset("jl_test", ProjectPreset::ShortDrama9x16);
    let v1 = p
        .add_video_clip("a.mp4", 1.0, 6.0, 1.0, false, FitMode::Cover)
        .unwrap();
    let v2 = p
        .add_video_clip("b.mp4", 0.5, 4.5, 1.0, false, FitMode::Cover)
        .unwrap();

    p.set_clip_audio_overlap(&v1, 0.2, 0.35).unwrap();
    p.set_clip_audio_overlap(&v2, 0.4, 0.1).unwrap();
    let insp = p.inspect();
    assert!((insp.video_clips[0].audio_lead_sec - 0.2).abs() < 1e-6);
    assert!((insp.video_clips[0].audio_lag_sec - 0.35).abs() < 1e-6);
    assert!((insp.video_clips[1].audio_lead_sec - 0.4).abs() < 1e-6);
    assert!((insp.video_clips[1].audio_lag_sec - 0.1).abs() < 1e-6);

    // Invalid negative overlap rejected
    assert!(p.set_clip_audio_overlap(&v1, -0.1, 0.0).is_err());
    assert!(p.set_clip_audio_overlap(&v1, 0.0, f64::NAN).is_err());
    assert!(p.set_clip_audio_overlap("missing", 0.1, 0.1).is_err());

    // Splitting clears internal audio overlaps so audio is not doubled
    let (left, right) = p.split_video_clip(&v1, 2.0).unwrap();
    let split_insp = p.inspect();
    let left_span = split_insp
        .video_clips
        .iter()
        .find(|c| c.id == left)
        .unwrap();
    let right_span = split_insp
        .video_clips
        .iter()
        .find(|c| c.id == right)
        .unwrap();
    assert!((left_span.audio_lead_sec - 0.2).abs() < 1e-6);
    assert!((left_span.audio_lag_sec - 0.0).abs() < 1e-6);
    assert!((right_span.audio_lead_sec - 0.0).abs() < 1e-6);
    assert!((right_span.audio_lag_sec - 0.35).abs() < 1e-6);

    // Validation warns when audio_lead_sec > in_sec and errors on negative values
    p.set_clip_audio_overlap(&v2, 0.8, 0.0).unwrap();
    let issues = validate_project(&p);
    assert!(
        issues
            .iter()
            .any(|i| i.severity == IssueSeverity::Warning && i.item_id.as_deref() == Some("v2"))
    );

    p.video_track.last_mut().unwrap().audio_lag_sec = -0.2;
    let issues_err = validate_project(&p);
    assert!(
        issues_err
            .iter()
            .any(|i| i.severity == IssueSeverity::Error && i.item_id.as_deref() == Some("v2"))
    );

    // Backwards-compatible serde default when fields are omitted
    let legacy_json = serde_json::json!({
        "id": "v9",
        "source": "legacy.mp4",
        "in_sec": 0.0,
        "out_sec": 3.0
    });
    let clip: kumocut_timeline::VideoClip = serde_json::from_value(legacy_json).unwrap();
    assert_eq!(clip.audio_lead_sec, 0.0);
    assert_eq!(clip.audio_lag_sec, 0.0);
    assert_eq!(clip.speed, 1.0);
}

#[test]
fn speed_update_clip_bgm_and_atomic_batch_ops() {
    use kumocut_timeline::TimelineBatchOp;

    let mut p = TimelineProject::new_with_preset("batch_test", ProjectPreset::Landscape16x9);
    let ops = vec![
        TimelineBatchOp::AddClip {
            source: "a.mp4".into(),
            in_sec: 1.0,
            out_sec: 3.0,
            volume: 0.8,
            mute: false,
            fit_mode: FitMode::Cover,
            speed: 0.5,
            speed_end: None,
            motion: kumocut_timeline::ClipMotion::SlowZoomIn,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            audio_lead_sec: 0.0,
            audio_lag_sec: 0.0,
        },
        TimelineBatchOp::AddClip {
            source: "b.mp4".into(),
            in_sec: 0.0,
            out_sec: 4.0,
            volume: 1.0,
            mute: false,
            fit_mode: FitMode::Cover,
            speed: 2.0,
            speed_end: None,
            motion: kumocut_timeline::ClipMotion::None,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            audio_lead_sec: 0.2,
            audio_lag_sec: 0.0,
        },
        TimelineBatchOp::AddBgm {
            source: "bgm.wav".into(),
            source_in_sec: 0.0,
            start_sec: 0.0,
            end_sec: None,
            volume_db: -12.0,
            loop_audio: true,
            fade_in_sec: 0.4,
            fade_out_sec: 1.0,
            asset_id: None,
        },
        TimelineBatchOp::AddSubtitle {
            start_sec: 0.5,
            end_sec: 3.5,
            text: "初稿".into(),
            style: SubtitleStyle::Default,
            position: SubtitlePosition::Bottom,
            animation: kumocut_timeline::SubtitleAnimation::None,
            fade_in_ms: None,
            fade_out_ms: None,
        },
    ];
    let created = p.apply_batch(&ops).unwrap();
    assert_eq!(created.len(), 4);
    // 2.0s @ 0.5x = 4.0s, 4.0s @ 2.0x = 2.0s => total 6.0s
    assert!((p.total_duration_sec() - 6.0).abs() < 1e-6);

    p.update_video_clip(
        &created[0],
        None,
        None,
        Some(0.6),
        None,
        None,
        None,
        Some(0.15),
    )
    .unwrap();
    assert!((p.video_track[0].volume - 0.6).abs() < 1e-6);
    assert!((p.video_track[0].audio_lag_sec - 0.15).abs() < 1e-6);

    // Split slow-mo clip (duration 4.0s @ 0.5x, source 1.0..3.0s) at timeline offset 2.0s -> source 2.0s
    let (left, right) = p.split_video_clip(&created[0], 2.0).unwrap();
    let insp = p.inspect();
    let l = insp.video_clips.iter().find(|c| c.id == left).unwrap();
    let r = insp.video_clips.iter().find(|c| c.id == right).unwrap();
    assert!((l.in_sec - 1.0).abs() < 1e-6 && (l.out_sec - 2.0).abs() < 1e-6);
    assert!((r.in_sec - 2.0).abs() < 1e-6 && (r.out_sec - 3.0).abs() < 1e-6);
    assert!((l.speed - 0.5).abs() < 1e-6 && (r.speed - 0.5).abs() < 1e-6);

    p.update_bgm(
        &created[2],
        Some(0.5),
        Some(Some(5.5)),
        Some(-8.0),
        Some(0.2),
        Some(1.5),
        Some(false),
    )
    .unwrap();
    assert!((p.bgm_track[0].start_sec - 0.5).abs() < 1e-6);
    assert_eq!(p.bgm_track[0].end_sec, Some(5.5));
    assert!((p.bgm_track[0].volume_db - (-8.0)).abs() < 1e-6);
    assert!(!p.bgm_track[0].loop_audio);

    assert!(
        p.update_video_clip(&created[1], None, None, None, None, Some(5.0), None, None)
            .is_err()
    );
    p.video_track[1].speed = 0.1;
    assert!(
        validate_project(&p)
            .iter()
            .any(|i| i.severity == IssueSeverity::Error && i.message.contains("speed"))
    );
}

#[test]
fn cinema_subtitles_fade_highlights_source_in_and_look_validation() {
    use kumocut_timeline::{CinemaLook, CinemaStyleConfig, ClipMotion};

    let mut p = TimelineProject::new_with_preset("cinema_v05", ProjectPreset::Landscape16x9);
    let v1 = p
        .add_video_clip("a.mp4", 0.0, 4.0, 1.0, false, FitMode::Cover)
        .unwrap();
    p.update_video_clip_style(
        &v1,
        Some(ClipMotion::SlowZoomIn),
        Some(0.05),
        Some(1.1),
        Some(0.95),
    )
    .unwrap();
    p.set_cinema(Some(CinemaStyleConfig {
        look: CinemaLook::Filmic,
        letterbox_ratio: Some(2.35),
        vignette_strength: 0.25,
        film_grain: 0.12,
    }))
    .unwrap();
    let b1 = p
        .add_bgm("score.wav", 0.0, None, -6.0, false, 0.3, 1.0, None)
        .unwrap();
    p.set_bgm_source_in(&b1, 12.5).unwrap();
    assert!((p.bgm_track[0].source_in_sec - 12.5).abs() < 1e-6);

    p.add_subtitle(
        0.5,
        3.0,
        "我们总以为 **很远** 的东西",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    let meta_id = p
        .add_subtitle(
            0.5,
            3.0,
            "2026.04.01 · 佛罗里达",
            SubtitleStyle::CornerMeta,
            SubtitlePosition::TopRight,
        )
        .unwrap();
    p.set_subtitle_fade(&meta_id, Some(200), Some(300)).unwrap();

    let ass = generate_ass(&p, Some("Noto Serif SC"));
    assert!(ass.contains("Style: Cinema,Noto Serif SC,"));
    assert!(ass.contains("Style: CornerMeta,Noto Serif SC,"));
    assert!(ass.contains("{\\an2\\fad(320,280)}"));
    assert!(ass.contains("{\\an9\\fad(200,300)}"));
    assert!(
        ass.contains("{\\c&H68D4FF&\\fscx108\\fscy108}很远{\\c&HF4F2EC&\\fscx100\\fscy100}"),
        "highlight reset must preserve \\an and \\fad without \\r reset: {ass}"
    );
    assert!(!ass.contains("{\\rCinema}"));

    // Simultaneous subtitles at different positions (Bottom + TopRight) must not warn!
    let overlap_warnings: Vec<_> = validate_project(&p)
        .into_iter()
        .filter(|i| i.message.contains("overlap"))
        .collect();
    assert!(
        overlap_warnings.is_empty(),
        "expected no overlap warning across different positions: {overlap_warnings:?}"
    );

    assert!(p.set_bgm_source_in(&b1, -1.0).is_err());
    assert!(
        p.set_cinema(Some(CinemaStyleConfig {
            look: CinemaLook::Filmic,
            letterbox_ratio: Some(6.0),
            vignette_strength: 0.2,
            film_grain: 0.1,
        }))
        .is_err()
    );
}

#[test]
fn v06_ae_engine_speed_ramp_layers_and_kinetic_ass() {
    use kumocut_timeline::{OverlayLayer, SubtitleAnimation, TimelineBatchOp};

    let mut p = TimelineProject::new_with_preset("v06_ae", ProjectPreset::Landscape16x9);
    // 1. Speed ramp closed-form duration: ds=4.0, v0=2.0 -> ve=0.5
    let v1 = p
        .add_video_clip("launch.mp4", 0.0, 4.0, 1.0, true, FitMode::Cover)
        .unwrap();
    p.update_video_clip(&v1, None, None, None, None, Some(2.0), None, None)
        .unwrap();
    p.set_clip_speed_end(&v1, Some(0.5)).unwrap();
    let expected_dur = 4.0 * ((1.0 / 2.0_f64) - (1.0 / 0.5_f64)) / (0.5_f64 / 2.0_f64).ln();
    let actual_dur = p.video_track[0].duration_sec();
    assert!((actual_dur - expected_dur).abs() < 1e-6);

    // Invalid speed_end rejected
    assert!(p.set_clip_speed_end(&v1, Some(10.0)).is_err());

    // Exact speed-ramped split preserves total duration & continuous instantaneous speed
    let (left_id, right_id) = p.split_video_clip(&v1, 1.5).unwrap();
    let left = p.video_track.iter().find(|c| c.id == left_id).unwrap();
    let right = p.video_track.iter().find(|c| c.id == right_id).unwrap();
    assert!((left.duration_sec() + right.duration_sec() - expected_dur).abs() < 1e-5);
    assert!((left.effective_speed_end() - right.effective_speed()).abs() < 1e-5);

    // 2. TimelineBatchOp::AddOverlay with layer, fades, and keyframes
    let batch_ops = vec![TimelineBatchOp::AddOverlay {
        source: "vfx_flare.png".into(),
        kind: OverlayKind::LightLeak,
        layer: OverlayLayer::OverCinema,
        in_sec: 0.0,
        out_sec: 3.0,
        timeline_start_sec: 0.2,
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
        opacity: 0.8,
        fade_in_sec: 0.4,
        fade_out_sec: 0.5,
        blend_mode: BlendMode::Screen,
        chroma_key: None,
        volume: 1.0,
        mute: true,
        border_width: 0,
        border_color: None,
        keyframes: vec![Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::X,
            value: -0.05,
            easing: EasingKind::EaseOut,
        }],
    }];
    let ids = p.apply_batch(&batch_ops).unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(p.overlay_track[0].layer, OverlayLayer::OverCinema);
    assert!((p.overlay_track[0].fade_in_sec - 0.4).abs() < 1e-6);
    assert_eq!(p.overlay_track[0].keyframes.len(), 1);

    // Invalid overlay fades rejected
    assert!(
        p.add_overlay(OverlayParams {
            source: "x.png".into(),
            in_sec: 0.0,
            out_sec: 2.0,
            fade_in_sec: -0.2,
            ..OverlayParams::default()
        })
        .is_err()
    );

    // 3. ChapterTitle, KineticBig, and all 5 SubtitleAnimation ASS generators
    let s_glow = p
        .add_subtitle(
            0.0,
            3.0,
            "很荣幸走过 **2026**",
            SubtitleStyle::ChapterTitle,
            SubtitlePosition::Center,
        )
        .unwrap();
    p.set_subtitle_animation(&s_glow, SubtitleAnimation::GlowReveal)
        .unwrap();

    let s_track = p
        .add_subtitle(
            0.2,
            2.5,
            "告诉我 你看到了什么",
            SubtitleStyle::TitleCard,
            SubtitlePosition::Top,
        )
        .unwrap();
    p.set_subtitle_animation(&s_track, SubtitleAnimation::CinemaTracking)
        .unwrap();

    let s_slide = p
        .add_subtitle(
            0.5,
            2.5,
            "每一次仰望星空",
            SubtitleStyle::Cinema,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    p.set_subtitle_animation(&s_slide, SubtitleAnimation::SlideUp)
        .unwrap();

    let s_pop = p
        .add_subtitle(
            1.0,
            3.0,
            "2026",
            SubtitleStyle::KineticBig,
            SubtitlePosition::Center,
        )
        .unwrap();
    p.set_subtitle_animation(&s_pop, SubtitleAnimation::KineticPop)
        .unwrap();

    let s_tw = p
        .add_subtitle(
            3.0,
            5.0,
            "你好 **2027** 曙光",
            SubtitleStyle::Quote,
            SubtitlePosition::BottomLeft,
        )
        .unwrap();
    p.set_subtitle_animation(&s_tw, SubtitleAnimation::Typewriter)
        .unwrap();

    let ass = generate_ass(&p, Some("Noto Serif SC"));
    assert!(ass.contains("Style: ChapterTitle,Noto Serif SC,"));
    assert!(ass.contains("Style: KineticBig,Noto Serif SC,"));
    // GlowReveal emits two synchronized layers (Layer 0 halo + Layer 1 crisp fg)
    assert!(ass.contains("Dialogue: 0,0:00:00.00,0:00:03.00,ChapterTitle,"));
    assert!(ass.contains("Dialogue: 1,0:00:00.00,0:00:03.00,ChapterTitle,"));
    assert!(ass.contains("\\blur16\\1a&HFF&\\3a&H86&"));
    // CinemaTracking
    assert!(ass.contains("\\blur6\\fsp2\\t("));
    // SlideUp
    assert!(ass.contains("\\move("));
    // KineticPop
    assert!(ass.contains("\\fscx128\\fscy128\\blur3\\t("));
    // Typewriter preserves UTF-8 CJK + ASCII highlight tags
    assert!(ass.contains("\\alpha&HFF&\\t(") && ass.contains("}你") && ass.contains("}2"));
    assert!(ass.contains("\\c&H68D4FF&\\fscx108\\fscy108\\alpha&HFF&"));
}

#[test]
fn v07_audio_beds_bgm_keyframes_blur_fill_and_broadcast_vectors() {
    use kumocut_timeline::{AudioBedKind, AudioBedParams, TimelineBatchOp};

    let mut p = TimelineProject::new_with_preset("v07_test", ProjectPreset::Landscape16x9);
    let v1 = p
        .add_video_clip("a.mp4", 0.0, 5.0, 1.0, true, FitMode::BlurFill)
        .unwrap();
    assert_eq!(p.video_track[0].fit_mode, FitMode::BlurFill);

    let bgm = p
        .add_bgm("score.wav", 0.0, Some(5.0), -10.0, false, 0.2, 0.5, None)
        .unwrap();
    p.add_keyframe(
        &bgm,
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::VolumeDb,
            value: 0.0,
            easing: EasingKind::Linear,
        },
    )
    .unwrap();
    p.add_keyframe(
        &bgm,
        Keyframe {
            time_sec: 2.0,
            property: KeyframeProperty::VolumeDb,
            value: -8.0,
            easing: EasingKind::EaseInOut,
        },
    )
    .unwrap();
    assert_eq!(p.bgm_track[0].keyframes.len(), 2);

    let bed_id = p
        .add_audio_bed(AudioBedParams {
            source: "vo.wav".into(),
            kind: AudioBedKind::Voiceover,
            start_sec: 0.5,
            end_sec: Some(4.0),
            volume_db: 0.0,
            voice_polish: true,
            ..AudioBedParams::default()
        })
        .unwrap();
    assert_eq!(p.inspect().audio_bed_count, 1);

    let ids = p
        .apply_batch(&[
            TimelineBatchOp::AddVectorOverlay {
                start_sec: 0.5,
                end_sec: 3.0,
                x: 0.22,
                y: 0.80,
                kind: VectorOverlayKind::LowerThird {
                    title: "阿尔忒弥斯 II".into(),
                    subtitle: "时隔 54 年重返月球轨道".into(),
                    accent_color: "#38BDF8".into(),
                    align: NameplateAlign::Left,
                },
                keyframes: vec![],
            },
            TimelineBatchOp::AddVectorOverlay {
                start_sec: 1.0,
                end_sec: 3.5,
                x: 0.78,
                y: 0.28,
                kind: VectorOverlayKind::InfoCard {
                    heading: "地月距离".into(),
                    body: "远地点突破 40 万公里".into(),
                    badge: Some("科普".into()),
                    accent_color: "#38BDF8".into(),
                },
                keyframes: vec![],
            },
            TimelineBatchOp::AddVectorOverlay {
                start_sec: 2.0,
                end_sec: 4.5,
                x: 0.5,
                y: 0.5,
                kind: VectorOverlayKind::StatCallout {
                    value: "54 年".into(),
                    label: "人类首次重返深空".into(),
                    accent_color: "#FFD468".into(),
                },
                keyframes: vec![],
            },
        ])
        .unwrap();
    assert_eq!(ids.len(), 3);
    assert_eq!(p.vector_overlays.len(), 3);
    assert!(p.move_item_time(&bed_id, 0.8).unwrap());
    assert!((p.audio_beds[0].start_sec - 0.8).abs() < 1e-6);
    assert!(p.remove_by_id(&bed_id).unwrap());
    assert_eq!(p.audio_beds.len(), 0);
    assert!(!v1.is_empty());
}

#[test]
fn v201_word_synced_karaoke_pop_ass_emits_exact_timings() {
    use kumocut_timeline::{
        ProjectPreset, SubtitleAnimation, SubtitlePosition, SubtitleStyle, TimedWord, generate_ass,
    };

    let mut p = TimelineProject::new_with_preset("word_karaoke", ProjectPreset::ShortDrama9x16);
    let words = vec![
        TimedWord {
            text: "欢迎".into(),
            start_sec: 1.0,
            end_sec: 1.45,
            confidence: Some(1.0),
            is_filler: false,
        },
        TimedWord {
            text: "来到".into(),
            start_sec: 1.50,
            end_sec: 1.95,
            confidence: Some(1.0),
            is_filler: false,
        },
        TimedWord {
            text: "未来".into(),
            start_sec: 2.00,
            end_sec: 2.60,
            confidence: Some(1.0),
            is_filler: false,
        },
    ];
    let id = p
        .add_subtitle_with_words(
            1.0,
            2.6,
            "欢迎来到未来",
            SubtitleStyle::Default,
            SubtitlePosition::Bottom,
            SubtitleAnimation::KaraokePop,
            words,
        )
        .unwrap();
    assert!(id.starts_with("sub"));
    let ass = generate_ass(&p, None);
    // Relative ms: welcome=0..450, come=500..950, future=1000..1600
    assert!(ass.contains(r"\t(0,45,"));
    assert!(ass.contains(r"\t(500,545,"));
    assert!(ass.contains(r"\t(1000,1045,"));
    assert!(ass.contains("欢迎"));
    assert!(ass.contains("未来"));
    // Backwards-compatibility: empty words JSON still deserializes cleanly
    let legacy = r#"{"id":"sub1","start_sec":0.0,"end_sec":1.0,"text":"Hi"}"#;
    let parsed: kumocut_timeline::SubtitleItem = serde_json::from_str(legacy).unwrap();
    assert!(parsed.words.is_empty());
}

#[test]
fn v210_interop_fcpxml_1_10_and_cmx3600_edl() {
    use kumocut_timeline::{
        AudioBedKind, AudioBedParams, ProtectedZoneKind, SubtitleSource, VoicePolishPreset,
        export_edl, export_fcpxml,
    };

    let mut p =
        TimelineProject::new_with_preset("Night & <Dawn> \"2026\"", ProjectPreset::Landscape16x9);
    p.canvas.fps = 24.0;
    p.add_video_clip(
        r"C:\media\scene & 1.mp4",
        0.0,
        4.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    // Reuse identical source to test <asset> deduplication in FCPXML
    p.add_video_clip(
        r"C:\media\scene & 1.mp4",
        5.0,
        9.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    p.add_transition(0, TransitionKind::Crossfade, 0.5).unwrap();
    p.add_bgm(
        r"C:\media\bgm.wav",
        0.0,
        Some(7.5),
        -18.0,
        false,
        0.2,
        0.2,
        None,
    )
    .unwrap();
    p.add_audio_bed(AudioBedParams {
        source: r"C:\media\narration.wav".to_string(),
        kind: AudioBedKind::Voiceover,
        source_in_sec: 0.0,
        start_sec: 1.0,
        end_sec: Some(3.0),
        volume_db: -2.0,
        loop_audio: false,
        fade_in_sec: 0.05,
        fade_out_sec: 0.05,
        voice_polish: false,
        voice_preset: VoicePolishPreset::Standard,
    })
    .unwrap();
    p.add_subtitle_with_source(
        0.5,
        2.5,
        "Hello <World> & friends",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
        SubtitleSource::LiveDialogue,
    )
    .unwrap();
    p.add_marker(2.0, "Beat Hit", None, "ai", Some("Cue & accent".into()))
        .unwrap();
    p.add_protected_zone(
        0.2,
        1.8,
        ProtectedZoneKind::LiveDialogue,
        Some("Keep raw".into()),
        true,
    )
    .unwrap();

    let xml = export_fcpxml(&p);
    assert!(xml.contains(r#"<fcpxml version="1.10">"#));
    assert!(xml.contains("Night &amp; &lt;Dawn&gt; &quot;2026&quot;"));
    assert!(xml.contains("Hello &lt;World&gt; &amp; friends"));
    // Identical video source must appear only once as an <asset> declaration
    assert_eq!(xml.matches(r#"name="scene &amp; 1.mp4""#).count(), 3); // 1 <asset> + 2 <asset-clip>
    assert!(xml.contains(r#"<asset id="a1""#));
    assert!(xml.contains(r#"<transition name="Cross Dissolve""#));
    assert!(xml.contains(r#"lane="1""#));
    assert!(xml.contains(r#"lane="-1""#));
    assert!(xml.contains(r#"lane="-2""#));
    assert!(xml.contains(r#"audioRole="music""#));
    assert!(xml.contains(r#"audioRole="dialogue""#));
    assert!(xml.contains(r#"value="[Protected:LiveDialogue] Keep raw""#));
    assert!(xml.contains("file:///C:/media/scene%20%26%201.mp4"));

    let edl = export_edl(&p);
    assert!(edl.starts_with("TITLE: Night & <Dawn> \"2026\""));
    assert!(edl.contains("FCM: NON-DROP FRAME"));
    assert!(
        edl.contains(
            "001  KUMO0001 V     C        00:00:00:00 00:00:04:00 00:00:00:00 00:00:04:00"
        )
    );
    assert!(
        edl.contains(
            "002  KUMO0002 V     D    012 00:00:05:00 00:00:09:00 00:00:03:12 00:00:07:12"
        )
    );
    assert!(edl.contains("* FROM CLIP NAME: scene & 1.mp4"));
    assert!(edl.contains(r"* SOURCE FILE: C:\media\scene & 1.mp4"));
    assert!(edl.contains("* LOC: 00:00:02:00 YELLOW  Beat Hit"));
    assert!(edl.contains("* LOC: 00:00:00:05 CYAN    [Protected:LiveDialogue] Keep raw"));
}

#[test]
fn v2017_bilingual_subtitles_srt_vtt_and_chapters_export() {
    use kumocut_timeline::{
        VectorOverlayKind, WeChatTheme, export_chapters_text, export_srt, export_vtt,
    };

    let mut p = TimelineProject::new_with_preset("v2017_bilingual", ProjectPreset::Landscape16x9);
    let sid = p
        .add_subtitle(
            0.5,
            3.2,
            "清晨的**山手线**醒来",
            SubtitleStyle::Cinema,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    p.subtitle_track
        .iter_mut()
        .find(|s| s.id == sid)
        .unwrap()
        .secondary_text = Some("The morning Yamanote line wakes up".to_string());
    p.add_vector_overlay(
        0.2,
        5.0,
        0.5,
        0.06,
        VectorOverlayKind::ChapterBar {
            chapters: vec!["山手线".into(), "海岸线".into()],
            active_index: 0,
            accent_color: "#D6A35D".into(),
            theme: WeChatTheme::Dark,
        },
    )
    .unwrap();
    p.add_vector_overlay(
        5.0,
        12.0,
        0.5,
        0.06,
        VectorOverlayKind::ChapterBar {
            chapters: vec!["山手线".into(), "海岸线".into()],
            active_index: 1,
            accent_color: "#D6A35D".into(),
            theme: WeChatTheme::Dark,
        },
    )
    .unwrap();
    p.add_marker(62.4, "日落转场", None, "ai", None).unwrap();

    let ass = generate_ass(&p, Some("Microsoft YaHei"));
    assert!(ass.contains(r"\N{\fs"));
    assert!(ass.contains("The morning Yamanote line wakes up"));
    assert!(
        ass.contains(r"\bord3.0\shad2.8\3c&H080A0C&"),
        "expected hardened bilingual primary contrast override, got:\n{ass}"
    );
    assert!(
        ass.contains(r"\c&H00F2F5F8&\3c&H080A0C&\3a&H00&\bord2.5\shad2.4\b0}"),
        "expected hardened bilingual secondary contrast tags, got:\n{ass}"
    );

    let srt = export_srt(&p);
    assert!(srt.contains("00:00:00,500 --> 00:00:03,200"));
    assert!(srt.contains("清晨的山手线醒来"));
    assert!(srt.contains("The morning Yamanote line wakes up"));
    assert!(!srt.contains("**"));

    let vtt = export_vtt(&p);
    assert!(vtt.starts_with("WEBVTT\n\n"));
    assert!(vtt.contains("00:00:00.500 --> 00:00:03.200"));
    assert!(vtt.contains("The morning Yamanote line wakes up"));

    let chapters = export_chapters_text(&p);
    assert!(chapters.contains("00:00 山手线"));
    assert!(chapters.contains("00:05 海岸线"));
    assert!(chapters.contains("01:02 日落转场"));
}

#[test]
fn v2026_bilingual_srt_and_batch_translation_import() {
    use kumocut_timeline::{apply_bilingual_translations, import_bilingual_srt};

    let srt = "\u{feff}1\r\n00:00:00,500 --> 00:00:02,800\r\n第一句\r\nFirst line\r\n\r\n2\r\n00:00:03,000 --> 00:00:05,200\r\n第二句\r\nSecond line\r\ncontinued\r\n";
    let mut p = TimelineProject::new_with_preset("v2026_bi", ProjectPreset::Landscape16x9);
    let ids =
        import_bilingual_srt(&mut p, srt, SubtitleStyle::Cinema, SubtitlePosition::Bottom).unwrap();
    assert_eq!(ids.len(), 2);
    assert_eq!(p.subtitle_track[0].text, "第一句");
    assert_eq!(
        p.subtitle_track[0].secondary_text.as_deref(),
        Some("First line")
    );
    assert_eq!(
        p.subtitle_track[1].secondary_text.as_deref(),
        Some("Second line continued")
    );

    let updated = apply_bilingual_translations(
        &mut p,
        &["Updated EN 1".to_string(), "Updated EN 2".to_string()],
    );
    assert_eq!(updated, 2);
    assert_eq!(
        p.subtitle_track[0].secondary_text.as_deref(),
        Some("Updated EN 1")
    );
}

#[test]
fn v2034_normalize_subtitles_clamps_overlap_and_words() {
    use kumocut_timeline::{SubtitleAnimation, TimedWord, normalize_subtitles};

    let mut p = TimelineProject::new_with_preset("norm_test", ProjectPreset::Landscape16x9);
    let _ = p.add_subtitle_with_words(
        0.5,
        2.69,
        " 第一句 ",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
        SubtitleAnimation::None,
        vec![TimedWord {
            text: "第一句".into(),
            start_sec: 0.4,
            end_sec: 2.8,
            confidence: Some(0.9),
            is_filler: false,
        }],
    );
    let _ = p.add_subtitle(
        2.68,
        4.0,
        "第二句",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    );
    p.subtitle_track.push(kumocut_timeline::SubtitleItem {
        id: "sub_blank".into(),
        start_sec: 4.2,
        end_sec: 4.8,
        text: "   ".into(),
        style: SubtitleStyle::Cinema,
        position: SubtitlePosition::Bottom,
        animation: SubtitleAnimation::None,
        fade_in_ms: None,
        fade_out_ms: None,
        words: vec![],
        source: kumocut_timeline::SubtitleSource::Standard,
        secondary_text: None,
    });

    let rep = normalize_subtitles(&mut p, 0.02, 0.0);
    assert_eq!(rep.empty_removed, 1);
    assert_eq!(rep.overlaps_fixed, 1);
    assert_eq!(p.subtitle_track.len(), 2);
    assert_eq!(p.subtitle_track[0].text, "第一句");
    assert!(p.subtitle_track[0].end_sec <= p.subtitle_track[1].start_sec - 0.02 + 1e-6);
    assert!(p.subtitle_track[0].words[0].start_sec >= p.subtitle_track[0].start_sec);
    assert!(p.subtitle_track[0].words[0].end_sec <= p.subtitle_track[0].end_sec);
}

#[test]
fn v2065_vertical_safe_margins_and_cinema_contrast() {
    let mut vp = TimelineProject::new_with_preset("v2065_vert", ProjectPreset::ShortDrama9x16);
    vp.add_subtitle(
        0.2,
        2.4,
        "竖屏安全区测试",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    let vass = generate_ass(&vp, Some("Microsoft YaHei"));
    assert!(
        vass.contains(
            "Style: Cinema,Microsoft YaHei,65,&H00F4F2EC,&H0068D4FF,&H08080A0C,&H48000000,0,0,0,0,100,100,4,0,1,3,3,2,86,86,307,1"
        ),
        "unexpected vertical Cinema style:\n{vass}"
    );
    assert!(
        vass.contains("365,1"),
        "expected vertical Default MarginV=365 (19% of 1920):\n{vass}"
    );

    let mut lp = TimelineProject::new_with_preset("v2065_land", ProjectPreset::Landscape16x9);
    let sid = lp
        .add_subtitle(
            0.2,
            2.4,
            "浪花与海风",
            SubtitleStyle::Cinema,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    lp.subtitle_track
        .iter_mut()
        .find(|s| s.id == sid)
        .unwrap()
        .secondary_text = Some("Waves and ocean wind".into());
    let lass = generate_ass(&lp, Some("Microsoft YaHei"));
    assert!(
        lass.contains(",1,3,3,2,115,115,43,1"),
        "expected landscape Cinema MarginV=43 & Outline=3:\n{lass}"
    );
    assert!(
        lass.contains(r"\bord3.0\shad2.8\3c&H080A0C&\3a&H00&\4c&H000000&\4a&H38&\blur0.6"),
        "expected hardened bilingual primary override:\n{lass}"
    );
    assert!(
        lass.contains(
            r"\4c&H000000&\4a&H38&\blur0.5\c&H00F2F5F8&\3c&H080A0C&\3a&H00&\bord2.5\shad2.4\b0}"
        ),
        "expected hardened bilingual secondary override:\n{lass}"
    );
}

#[test]
fn v2085_karaoke_pop_preserves_markdown_keyword_emphasis() {
    use kumocut_timeline::{SubtitleAnimation, TimedWord};

    let mut p = TimelineProject::new_with_preset("v2085_kw", ProjectPreset::ShortDrama9x16);
    let _ = p.add_subtitle_with_words(
        0.0,
        2.0,
        "把**判断力**留给创作者",
        SubtitleStyle::Default,
        SubtitlePosition::Bottom,
        SubtitleAnimation::KaraokePop,
        vec![
            TimedWord {
                text: "把".into(),
                start_sec: 0.0,
                end_sec: 0.3,
                confidence: Some(1.0),
                is_filler: false,
            },
            TimedWord {
                text: "判断力".into(),
                start_sec: 0.3,
                end_sec: 1.0,
                confidence: Some(1.0),
                is_filler: false,
            },
            TimedWord {
                text: "留给创作者".into(),
                start_sec: 1.0,
                end_sec: 2.0,
                confidence: Some(1.0),
                is_filler: false,
            },
        ],
    );
    let ass = generate_ass(&p, Some("Microsoft YaHei"));
    assert!(
        ass.contains(r"\c&H68D4FF&\fscx108\fscy108"),
        "expected champagne-gold emphasized word in word-timed KaraokePop:\n{ass}"
    );
    assert!(
        ass.contains(r"\c&H38D8FF&\fscx114\fscy114"),
        "expected active spoken peak highlight:\n{ass}"
    );
}
