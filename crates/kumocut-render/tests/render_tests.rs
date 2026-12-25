use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

use kumocut_assets::{analyze_wav, synthesize_starter_sfx};
use kumocut_render::{
    ContactSheetOptions, RenderOptions, audit_audio, escape_ffmpeg_filter_path,
    generate_contact_sheet, probe_media, render_project,
};
use kumocut_timeline::{
    EffectKind, FitMode, LutConfig, ProjectPreset, SubtitlePosition, SubtitleStyle, TimelineProject,
};

#[test]
fn escape_windows_ffmpeg_filter_path() {
    let p = Path::new(r"C:\Users\Test User\sub[1]'s.ass");
    assert_eq!(
        escape_ffmpeg_filter_path(p),
        r"C\:/Users/Test User/sub\[1\]\'s.ass"
    );
}

#[test]
fn end_to_end_render_contact_sheet_and_audio_audit() {
    let dir = TempDir::new().unwrap();
    let input_mp4 = dir.path().join("input.mp4");
    let output_mp4 = dir.path().join("output.mp4");
    let grid_jpg = dir.path().join("grid.jpg");
    let sfx_dir = dir.path().join("sfx");

    // Generate 3s 360x640 synthetic 9:16 video with 440Hz tone
    let status = Command::new("ffmpeg")
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=3:size=360x640:rate=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=3",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
            "-y",
            input_mp4.to_str().unwrap(),
        ])
        .output()
        .expect("ffmpeg must be installed for e2e test");
    assert!(
        status.status.success(),
        "synthetic video failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );

    let probed_in = probe_media(&input_mp4).unwrap();
    assert_eq!(probed_in.width, Some(360));
    assert_eq!(probed_in.height, Some(640));
    assert!(probed_in.has_audio);
    assert!((probed_in.duration_sec - 3.0).abs() < 0.25);

    let sfx_files = synthesize_starter_sfx(&sfx_dir).unwrap();
    let slap_path = &sfx_files[1]; // sfx_slap_impact_01.wav
    let boom_path = &sfx_files[2]; // sfx_sub_boom_01.wav
    let slap_analysis = analyze_wav(slap_path).unwrap();

    // Locate starter LUT in workspace
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lut_path = manifest_dir
        .join("../../packs/starter-cc0/luts/warm_memory.cube")
        .canonicalize()
        .unwrap();

    let mut project = TimelineProject::new_with_preset("e2e", ProjectPreset::ShortDrama9x16);
    // Keep test render fast with 360x640 canvas
    project.canvas.width = 360;
    project.canvas.height = 640;

    let v1 = project
        .add_video_clip(
            input_mp4.to_string_lossy().to_string(),
            0.0,
            3.0,
            0.8,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project.split_video_clip(&v1, 1.5).unwrap();

    project
        .add_sfx(
            slap_path.to_string_lossy().to_string(),
            1.5,
            slap_analysis.hit_point_sec,
            0.0,
            None,
            -4.0,
            Some("a1".to_string()),
        )
        .unwrap();
    project
        .add_bgm(
            boom_path.to_string_lossy().to_string(),
            0.0,
            Some(3.0),
            -18.0,
            true,
            0.1,
            0.3,
            None,
        )
        .unwrap();
    project
        .add_effect(
            EffectKind::FlashWhite {
                duration_sec: 0.2,
                opacity: 0.85,
            },
            1.5,
        )
        .unwrap();
    project
        .add_effect(
            EffectKind::Shake {
                duration_sec: 0.25,
                intensity: 10.0,
            },
            1.5,
        )
        .unwrap();
    project
        .set_lut(Some(LutConfig {
            path: lut_path.to_string_lossy().to_string(),
            intensity: 1.0,
        }))
        .unwrap();
    project
        .add_subtitle(
            0.2,
            2.6,
            "You **really** did it!",
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();

    let rendered = render_project(&project, &RenderOptions::new(&output_mp4)).unwrap();
    assert!(output_mp4.exists());
    assert_eq!(rendered.video_clips_rendered, 2);
    assert_eq!(rendered.sfx_clips_rendered, 1);
    assert_eq!(rendered.bgm_clips_rendered, 1);
    assert_eq!(rendered.subtitles_rendered, 1);

    let probed_out = probe_media(&output_mp4).unwrap();
    assert_eq!(probed_out.width, Some(360));
    assert_eq!(probed_out.height, Some(640));
    assert!(probed_out.has_audio);
    assert!((probed_out.duration_sec - 3.0).abs() < 0.3);

    let sheet = generate_contact_sheet(
        &output_mp4,
        &grid_jpg,
        &ContactSheetOptions {
            start_sec: 0.0,
            end_sec: None,
            cols: 2,
            rows: 2,
            tile_width: 180,
            show_timestamps: true,
        },
    )
    .unwrap();
    assert!(grid_jpg.exists());
    assert_eq!(sheet.frame_count, 4);
    assert_eq!(sheet.frame_timestamps_sec.len(), 4);

    let audit = audit_audio(&output_mp4, -40.0, 0.5).unwrap();
    assert!(audit.mean_volume_db.is_some());
    assert!(audit.max_volume_db.is_some());
}
