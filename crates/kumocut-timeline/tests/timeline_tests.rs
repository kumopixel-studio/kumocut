use tempfile::TempDir;

use kumocut_timeline::subtitle_ass::{convert_highlights, format_ass_time};
use kumocut_timeline::{
    EffectKind, FitMode, IssueSeverity, LutConfig, ProjectPreset, SubtitlePosition, SubtitleStyle,
    TimelineProject, generate_ass, load_project, push_undo_snapshot, redo, save_project, undo,
    validate_project,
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
        "Wait {\\c&H00FFFF&\\fscx115\\fscy115}really{\\rPunch}?"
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
    assert!(ass.contains("Dialogue: 0,0:00:00.50,0:00:02.50,Punch,,0,0,0,,{\\an5}You {\\c&H00FFFF&\\fscx115\\fscy115}knew{\\rPunch} it!\\NNow run."));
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
