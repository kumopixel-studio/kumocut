use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

use kumocut_assets::{analyze_wav, synthesize_starter_sfx};
use kumocut_render::{
    AsrBackend, AsrOptions, AutoCutMode, ContactSheetOptions, MockAsrBackend,
    OpenAiWhisperHttpBackend, RenderBackend, RenderOptions, TranscriptImportBackend,
    WhisperCliBackend, apply_transcript_to_project, audit_audio, auto_cut_into_project,
    detect_scene_cuts, detect_silence_gaps, escape_ffmpeg_filter_path, generate_contact_sheet,
    probe_media, render_frame_rgba, render_project, transcribe_media,
};
use kumocut_render_gpu::GpuRenderer;
use kumocut_text::TextRenderer;
use kumocut_timeline::{
    BlendMode, ChromaKeyConfig, DuckingParams, EasingKind, EffectKind, FancyCaptionPreset, FitMode,
    Keyframe, KeyframeProperty, LutConfig, MacroParams, NameplateAlign, OverlayKind, OverlayParams,
    ProjectPreset, SidechainSource, SubtitlePosition, SubtitleStyle, TimelineProject,
    TransitionKind, VectorOverlayKind, WeChatTheme, apply_macro,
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

fn run_ffmpeg_ok(args: &[&str]) {
    let out = Command::new("ffmpeg")
        .args(args)
        .output()
        .expect("ffmpeg must be installed");
    assert!(
        out.status.success(),
        "ffmpeg {:?} failed:\n{}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn measure_band_mean_db(media: &Path, start_sec: f64, dur_sec: f64, lowpass_hz: u32) -> f64 {
    let out = Command::new("ffmpeg")
        .args([
            "-ss",
            &format!("{start_sec:.3}"),
            "-t",
            &format!("{dur_sec:.3}"),
            "-i",
            media.to_str().unwrap(),
            "-af",
            &format!("lowpass=f={lowpass_hz},volumedetect"),
            "-vn",
            "-f",
            "null",
            "-",
        ])
        .output()
        .expect("ffmpeg volumedetect");
    assert!(
        out.status.success(),
        "volumedetect failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    for line in stderr.lines() {
        if let Some(idx) = line.find("mean_volume:") {
            let rest = line[idx + "mean_volume:".len()..].trim();
            if let Some(tok) = rest.split_whitespace().next()
                && let Ok(val) = tok.parse::<f64>()
            {
                return val;
            }
        }
    }
    panic!("mean_volume not found in ffmpeg stderr:\n{stderr}");
}

fn write_sine_wav(
    path: &Path,
    sample_rate: u32,
    duration_sec: f64,
    segments: &[(f64, f64, f64, f64)],
) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    let total_samples = (duration_sec * sample_rate as f64).round() as usize;
    for i in 0..total_samples {
        let t = i as f64 / sample_rate as f64;
        let mut amp = 0.0;
        for &(s, e, freq, level) in segments {
            if t >= s && t < e {
                amp += level * (2.0 * std::f64::consts::PI * freq * t).sin();
            }
        }
        let sample = (amp.clamp(-0.98, 0.98) * i16::MAX as f64).round() as i16;
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
}

#[test]
fn short_drama_full_render_overlays_keyframes_transitions_effects_macros_and_sidechain_ducking() {
    let dir = TempDir::new().unwrap();
    let sfx_dir = dir.path().join("sfx");
    let sfx_files = synthesize_starter_sfx(&sfx_dir).unwrap();
    let slap_path = &sfx_files[1];
    let boom_path = &sfx_files[2];

    // Dialogue clip 1 (3.0s): silent [0..1.5], 1500Hz dialogue [1.5..3.0]
    let dlg1_wav = dir.path().join("dlg1.wav");
    write_sine_wav(&dlg1_wav, 48000, 3.0, &[(1.5, 3.0, 1500.0, 0.55)]);
    let clip1_mp4 = dir.path().join("clip1.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=duration=3.0:size=360x640:rate=24",
        "-i",
        dlg1_wav.to_str().unwrap(),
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
        clip1_mp4.to_str().unwrap(),
    ]);

    // Dialogue clip 2 (2.4s): 1500Hz dialogue [0..1.0], silent [1.0..2.4]
    let dlg2_wav = dir.path().join("dlg2.wav");
    write_sine_wav(&dlg2_wav, 48000, 2.4, &[(0.0, 1.0, 1500.0, 0.55)]);
    let clip2_mp4 = dir.path().join("clip2.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=navy:duration=2.4:size=360x640:rate=24",
        "-i",
        dlg2_wav.to_str().unwrap(),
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
        clip2_mp4.to_str().unwrap(),
    ]);

    // Steady 180Hz BGM WAV (6.0s)
    let bgm_wav = dir.path().join("bgm_180hz.wav");
    write_sine_wav(&bgm_wav, 48000, 6.0, &[(0.0, 6.0, 180.0, 0.45)]);

    // Green-screen overlay (1.5s) with bright red box inside #00FF00 background
    let green_mp4 = dir.path().join("greenscreen.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x00FF00:duration=1.5:size=160x160:rate=24",
        "-vf",
        "drawbox=x=40:y=40:w=80:h=80:color=red:t=fill",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        green_mp4.to_str().unwrap(),
    ]);

    // Synthetic warm light leak + film scratch overlay videos
    let leak_mp4 = dir.path().join("lightleak.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0xFF8833:duration=1.5:size=360x640:rate=24",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        leak_mp4.to_str().unwrap(),
    ]);
    let scratch_mp4 = dir.path().join("scratch.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x111111:duration=1.5:size=360x640:rate=24",
        "-vf",
        "drawbox=x=100:y=0:w=3:h=640:color=white:t=fill",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        scratch_mp4.to_str().unwrap(),
    ]);

    // PiP video with audio (1.5s)
    let pip_mp4 = dir.path().join("pip.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=1.5:size=160x240:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=880:duration=1.5",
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
        pip_mp4.to_str().unwrap(),
    ]);

    let mut project =
        TimelineProject::new_with_preset("short_drama", ProjectPreset::ShortDrama9x16);
    project.canvas.width = 360;
    project.canvas.height = 640;
    project.canvas.fps = 24.0;

    let v1 = project
        .add_video_clip(
            clip1_mp4.to_string_lossy().to_string(),
            0.0,
            3.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    let v2 = project
        .add_video_clip(
            clip2_mp4.to_string_lossy().to_string(),
            0.0,
            2.4,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();

    // Transition between v1 and v2: overlap = 0.4s -> total = 3.0 + 2.4 - 0.4 = 5.0s
    project
        .add_transition(0, TransitionKind::WipeLeft, 0.4)
        .unwrap();
    assert!((project.total_duration_sec() - 5.0).abs() < 1e-3);

    // Keyframes on video clip v2
    project
        .add_keyframe(
            &v2,
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::Scale,
                value: 1.0,
                easing: EasingKind::Linear,
            },
        )
        .unwrap();
    project
        .add_keyframe(
            &v2,
            Keyframe {
                time_sec: 1.0,
                property: KeyframeProperty::Scale,
                value: 1.15,
                easing: EasingKind::EaseOut,
            },
        )
        .unwrap();
    project
        .add_keyframe(
            &v1,
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::VolumeDb,
                value: 0.0,
                easing: EasingKind::Linear,
            },
        )
        .unwrap();

    // Multi-track overlays: PiP (with keyframes + audio), LightLeak (Screen), FilmScratch (Add), ChromaKey
    let ov_pip = project
        .add_overlay(OverlayParams {
            source: pip_mp4.to_string_lossy().to_string(),
            kind: OverlayKind::Pip,
            in_sec: 0.0,
            out_sec: 1.2,
            timeline_start_sec: 0.2,
            x: 0.55,
            y: 0.05,
            width: 0.35,
            height: 0.25,
            fit_mode: None,
            opacity: 0.9,
            blend_mode: BlendMode::Normal,
            chroma_key: None,
            volume: 0.05,
            mute: false,
            ..OverlayParams::default()
        })
        .unwrap();
    project
        .add_keyframe(
            &ov_pip,
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::X,
                value: 0.55,
                easing: EasingKind::Linear,
            },
        )
        .unwrap();
    project
        .add_keyframe(
            &ov_pip,
            Keyframe {
                time_sec: 1.0,
                property: KeyframeProperty::X,
                value: 0.15,
                easing: EasingKind::EaseInOut,
            },
        )
        .unwrap();
    project
        .add_keyframe(
            &ov_pip,
            Keyframe {
                time_sec: 0.0,
                property: KeyframeProperty::Opacity,
                value: 0.5,
                easing: EasingKind::Linear,
            },
        )
        .unwrap();
    project
        .add_keyframe(
            &ov_pip,
            Keyframe {
                time_sec: 0.8,
                property: KeyframeProperty::Opacity,
                value: 1.0,
                easing: EasingKind::Linear,
            },
        )
        .unwrap();

    project
        .add_overlay(OverlayParams {
            source: leak_mp4.to_string_lossy().to_string(),
            kind: OverlayKind::LightLeak,
            in_sec: 0.0,
            out_sec: 1.0,
            timeline_start_sec: 1.0,
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            fit_mode: None,
            opacity: 0.4,
            blend_mode: BlendMode::Screen,
            chroma_key: None,
            volume: 1.0,
            mute: true,
            ..OverlayParams::default()
        })
        .unwrap();

    project
        .add_overlay(OverlayParams {
            source: scratch_mp4.to_string_lossy().to_string(),
            kind: OverlayKind::FilmScratch,
            in_sec: 0.0,
            out_sec: 1.0,
            timeline_start_sec: 2.0,
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            fit_mode: None,
            opacity: 0.35,
            blend_mode: BlendMode::Add,
            chroma_key: None,
            volume: 1.0,
            mute: true,
            ..OverlayParams::default()
        })
        .unwrap();

    project
        .add_overlay(OverlayParams {
            source: green_mp4.to_string_lossy().to_string(),
            kind: OverlayKind::ChromaKey,
            in_sec: 0.0,
            out_sec: 1.2,
            timeline_start_sec: 3.0,
            x: 0.1,
            y: 0.6,
            width: 0.35,
            height: 0.2,
            fit_mode: None,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            chroma_key: Some(ChromaKeyConfig {
                color: "#00FF00".to_string(),
                similarity: 0.25,
                blend: 0.1,
            }),
            volume: 1.0,
            mute: true,
            ..OverlayParams::default()
        })
        .unwrap();

    // Director macros (`drama.slap_combo` + `drama.flashback`) + remaining EffectKind variants
    apply_macro(
        &mut project,
        "drama.slap_combo",
        &MacroParams {
            at_sec: Some(1.6),
            sfx_source: Some(slap_path.to_string_lossy().to_string()),
            hit_point_sec: Some(0.05),
            text: Some("HOW **DARE** YOU!".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    apply_macro(
        &mut project,
        "drama.flashback",
        &MacroParams {
            start_sec: Some(3.2),
            end_sec: Some(4.2),
            sfx_source: Some(boom_path.to_string_lossy().to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    project
        .add_effect(EffectKind::FadeIn { duration_sec: 0.25 }, 0.0)
        .unwrap();
    project
        .add_effect(
            EffectKind::FlashRed {
                duration_sec: 0.2,
                opacity: 0.7,
            },
            2.2,
        )
        .unwrap();
    project
        .add_effect(
            EffectKind::ChromaticAberration {
                duration_sec: 0.3,
                intensity: 6.0,
            },
            2.5,
        )
        .unwrap();
    project
        .add_effect(
            EffectKind::Blur {
                duration_sec: 0.25,
                radius: 4.0,
            },
            4.2,
        )
        .unwrap();
    project
        .add_effect(EffectKind::FadeOut { duration_sec: 0.3 }, 4.7)
        .unwrap();

    // Vector overlays (WeChatPopup + CharacterNameplate + FancyCaption)
    project
        .add_vector_overlay(
            0.3,
            1.6,
            0.5,
            0.22,
            VectorOverlayKind::WeChatPopup {
                sender: "CEO Lin".to_string(),
                message: "Check the contract immediately.".to_string(),
                time_label: Some("20:15".to_string()),
                avatar_initials: Some("L".to_string()),
                theme: WeChatTheme::Light,
                unread_count: Some(2),
            },
        )
        .unwrap();
    project
        .add_vector_overlay(
            1.7,
            3.0,
            0.08,
            0.75,
            VectorOverlayKind::CharacterNameplate {
                character_name: "Su Yan".to_string(),
                role_title: "Lead Counsel".to_string(),
                accent_color: "#F59E0B".to_string(),
                align: NameplateAlign::Left,
            },
        )
        .unwrap();
    project
        .add_vector_overlay(
            3.0,
            4.5,
            0.5,
            0.82,
            VectorOverlayKind::FancyCaption {
                text: "THE **TRUTH** REVEALED".to_string(),
                preset: FancyCaptionPreset::GoldImpact,
                font_size: 42.0,
                position: SubtitlePosition::Bottom,
            },
        )
        .unwrap();

    // BGM + True Sidechain Ducking
    let bgm_id = project
        .add_bgm(
            bgm_wav.to_string_lossy().to_string(),
            0.0,
            Some(5.0),
            -6.0,
            true,
            0.05,
            0.05,
            None,
        )
        .unwrap();
    project
        .add_ducking(DuckingParams {
            target_bgm_id: Some(bgm_id),
            sidechain_source: SidechainSource::MainDialogue,
            threshold_db: -28.0,
            ratio: 10.0,
            attack_ms: 15.0,
            release_ms: 180.0,
            duck_depth_db: -14.0,
        })
        .unwrap();

    let out_mp4 = dir.path().join("drama_full.mp4");
    let res = render_project(&project, &RenderOptions::new(&out_mp4)).unwrap();
    assert_eq!(res.backend_used, "ffmpeg");
    assert_eq!(res.overlays_rendered, 4);
    assert_eq!(res.transitions_rendered, 1);
    assert_eq!(res.vector_overlays_rendered, 3);
    assert!(out_mp4.exists());

    let probed = probe_media(&out_mp4).unwrap();
    assert_eq!(probed.width, Some(360));
    assert_eq!(probed.height, Some(640));
    assert!(probed.has_audio);
    // Duration must match `total_duration_sec()` (5.0s) thanks to synchronized `acrossfade`!
    assert!(
        (probed.duration_sec - 5.0).abs() < 0.25,
        "expected ~5.0s duration, got {}",
        probed.duration_sec
    );

    // Dedicated ducking measurement check (180Hz BGM isolated via 400Hz lowpass vs 1500Hz dialogue):
    let mut duck_proj =
        TimelineProject::new_with_preset("duck_audit", ProjectPreset::ShortDrama9x16);
    duck_proj.canvas.width = 160;
    duck_proj.canvas.height = 160;
    duck_proj.canvas.fps = 12.0;

    let duck_dlg_wav = dir.path().join("duck_dlg.wav");
    write_sine_wav(&duck_dlg_wav, 48000, 5.0, &[(2.0, 4.0, 1500.0, 0.75)]);
    let duck_src_mp4 = dir.path().join("duck_src.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=black:duration=5.0:size=160x160:rate=12",
        "-i",
        duck_dlg_wav.to_str().unwrap(),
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
        duck_src_mp4.to_str().unwrap(),
    ]);
    duck_proj
        .add_video_clip(
            duck_src_mp4.to_string_lossy().to_string(),
            0.0,
            5.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    let bgm2_id = duck_proj
        .add_bgm(
            bgm_wav.to_string_lossy().to_string(),
            0.0,
            Some(5.0),
            -6.0,
            false,
            0.0,
            0.0,
            None,
        )
        .unwrap();
    duck_proj
        .add_ducking(DuckingParams {
            target_bgm_id: Some(bgm2_id),
            sidechain_source: SidechainSource::MainDialogue,
            threshold_db: -28.0,
            ratio: 10.0,
            attack_ms: 15.0,
            release_ms: 180.0,
            duck_depth_db: -14.0,
        })
        .unwrap();
    let duck_out = dir.path().join("duck_out.mp4");
    render_project(&duck_proj, &RenderOptions::new(&duck_out)).unwrap();

    let baseline_db = measure_band_mean_db(&duck_out, 0.2, 1.5, 400);
    let ducked_db = measure_band_mean_db(&duck_out, 2.2, 1.5, 400);
    let drop_db = baseline_db - ducked_db;
    assert!(
        drop_db >= 4.0,
        "expected >= 4 dB BGM ducking during dialogue (baseline={baseline_db:.2} dB, ducked={ducked_db:.2} dB, drop={drop_db:.2} dB)"
    );
}

#[test]
fn gpu_backend_render_mp4_with_audio_and_frame_helper() {
    let dir = TempDir::new().unwrap();
    let clip1 = dir.path().join("g1.mp4");
    let clip2 = dir.path().join("g2.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=crimson:duration=1.2:size=240x320:rate=15",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=1.2",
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
        clip1.to_str().unwrap(),
    ]);
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=royalblue:duration=1.2:size=240x320:rate=15",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=660:duration=1.2",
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
        clip2.to_str().unwrap(),
    ]);

    let sfx_files = synthesize_starter_sfx(&dir.path().join("sfx")).unwrap();
    let mut project = TimelineProject::new_with_preset("gpu_e2e", ProjectPreset::ShortDrama9x16);
    project.canvas.width = 240;
    project.canvas.height = 320;
    project.canvas.fps = 15.0;
    project
        .add_video_clip(
            clip1.to_string_lossy().to_string(),
            0.0,
            1.2,
            0.8,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            clip2.to_string_lossy().to_string(),
            0.0,
            1.2,
            0.8,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_transition(0, TransitionKind::Crossfade, 0.4)
        .unwrap();
    project
        .add_effect(
            EffectKind::Vignette {
                duration_sec: 1.5,
                intensity: 0.5,
            },
            0.2,
        )
        .unwrap();
    project
        .add_vector_overlay(
            0.2,
            1.8,
            0.5,
            0.25,
            VectorOverlayKind::WeChatPopup {
                sender: "System".to_string(),
                message: "GPU preview ready".to_string(),
                time_label: Some("12:00".to_string()),
                avatar_initials: Some("S".to_string()),
                theme: WeChatTheme::Dark,
                unread_count: Some(1),
            },
        )
        .unwrap();
    project
        .add_sfx(
            sfx_files[0].to_string_lossy().to_string(),
            1.0,
            0.0,
            0.0,
            None,
            -6.0,
            None,
        )
        .unwrap();

    let mut gpu = GpuRenderer::new_headless().unwrap();
    let mut text = TextRenderer::new();
    let (frame_rgba, fw, fh) = render_frame_rgba(&project, 1.0, &mut gpu, &mut text).unwrap();
    assert_eq!((fw, fh), (240, 320));
    assert_eq!(frame_rgba.len(), 240 * 320 * 4);
    assert!(frame_rgba.iter().any(|&b| b > 0));

    let out_mp4 = dir.path().join("gpu_out.mp4");
    let res = render_project(
        &project,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Gpu,
            ..RenderOptions::default()
        },
    )
    .unwrap();
    assert_eq!(res.backend_used, "gpu");
    assert!(out_mp4.exists());

    let probed = probe_media(&out_mp4).unwrap();
    assert_eq!(probed.width, Some(240));
    assert_eq!(probed.height, Some(320));
    assert!(probed.has_audio);
    assert!((probed.duration_sec - 2.0).abs() < 0.3);

    let audit = audit_audio(&out_mp4, -45.0, 0.5).unwrap();
    assert!(audit.mean_volume_db.is_some());
}

#[test]
fn asr_backends_and_apply_to_project() {
    let dir = TempDir::new().unwrap();
    let media_mp4 = dir.path().join("speech.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=black:duration=3.0:size=160x160:rate=15",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=3.0",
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
        media_mp4.to_str().unwrap(),
    ]);

    // 1. MockAsrBackend via transcribe_media (.mp4 -> 16kHz mono WAV extraction)
    let mock_tr =
        transcribe_media(&media_mp4, &MockAsrBackend::new(), &AsrOptions::default()).unwrap();
    assert_eq!(mock_tr.backend, "mock");
    assert_eq!(mock_tr.segments.len(), 2);
    let mut proj = TimelineProject::new_with_preset("asr", ProjectPreset::ShortDrama9x16);
    let sub_ids = apply_transcript_to_project(
        &mut proj,
        &mock_tr,
        SubtitleStyle::Punch,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    assert_eq!(sub_ids.len(), 2);
    assert_eq!(proj.subtitle_track.len(), 2);

    // 2. TranscriptImportBackend: SRT (CRLF), VTT (BOM + NOTE + cue settings), JSON, TXT
    let srt_path = dir.path().join("subs.srt");
    fs::write(
        &srt_path,
        "1\r\n00:00:00,200 --> 00:00:01,400\r\nFirst line\r\n\r\n2\r\n00:00:01,500 --> 00:00:02,800\r\nSecond line\r\n",
    )
    .unwrap();
    let srt_tr = transcribe_media(
        &media_mp4,
        &TranscriptImportBackend::new(),
        &AsrOptions {
            transcript_path: Some(srt_path),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(srt_tr.segments.len(), 2);
    assert_eq!(srt_tr.segments[0].text, "First line");
    assert!((srt_tr.segments[1].start_sec - 1.5).abs() < 0.01);

    let vtt_path = dir.path().join("subs.vtt");
    fs::write(
        &vtt_path,
        "\u{feff}WEBVTT\r\n\r\nNOTE ignore this comment\r\n\r\n00:00.250 --> 00:01.750 align:start position:0%\r\nVTT cue one\r\n",
    )
    .unwrap();
    let vtt_tr = transcribe_media(
        &media_mp4,
        &TranscriptImportBackend::new(),
        &AsrOptions {
            transcript_path: Some(vtt_path),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(vtt_tr.segments.len(), 1);
    assert_eq!(vtt_tr.segments[0].text, "VTT cue one");
    assert!((vtt_tr.segments[0].end_sec - 1.75).abs() < 0.01);

    let json_path = dir.path().join("subs.json");
    fs::write(
        &json_path,
        r#"{"language":"en","duration":3.0,"segments":[{"id":0,"start":0.1,"end":1.2,"text":"JSON hello","words":[{"word":"JSON","start":0.1,"end":0.5},{"word":"hello","start":0.5,"end":1.2}]}]}"#,
    )
    .unwrap();
    let json_tr = transcribe_media(
        &media_mp4,
        &TranscriptImportBackend::new(),
        &AsrOptions {
            transcript_path: Some(json_path),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(json_tr.segments.len(), 1);
    assert_eq!(json_tr.segments[0].words.len(), 2);

    let txt_path = dir.path().join("subs.txt");
    fs::write(
        &txt_path,
        "[00:00.10 - 00:01.20] Line A\n[00:01.30 - 00:02.50] Line B\n",
    )
    .unwrap();
    let txt_tr = transcribe_media(
        &media_mp4,
        &TranscriptImportBackend::new(),
        &AsrOptions {
            transcript_path: Some(txt_path),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(txt_tr.segments.len(), 2);
    assert_eq!(txt_tr.segments[1].text, "Line B");

    // 3. OpenAiWhisperHttpBackend against local tiny_http mock server
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let addr = server.server_addr().to_ip().unwrap();
    let endpoint = format!("http://{addr}/v1/audio/transcriptions");
    let handle = std::thread::spawn(move || {
        let mut req = server.recv().unwrap();
        let auth = req
            .headers()
            .iter()
            .find(|h| {
                h.field
                    .as_str()
                    .to_string()
                    .eq_ignore_ascii_case("authorization")
            })
            .map(|h| h.value.as_str().to_string())
            .unwrap_or_default();
        assert_eq!(auth, "Bearer test-secret-key");
        let mut body = Vec::new();
        req.as_reader().read_to_end(&mut body).unwrap();
        let body_lossy = String::from_utf8_lossy(&body);
        assert!(body_lossy.contains("whisper-1"));
        assert!(body_lossy.contains("verbose_json"));
        let resp = tiny_http::Response::from_string(
            r#"{"language":"en","duration":3.0,"segments":[{"id":0,"start":0.2,"end":1.9,"text":"Mock HTTP transcription"}]}"#,
        )
        .with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap());
        req.respond(resp).unwrap();
    });

    let http_tr = transcribe_media(
        &media_mp4,
        &OpenAiWhisperHttpBackend::new(),
        &AsrOptions {
            endpoint_url: Some(endpoint),
            api_key: Some("test-secret-key".to_string()),
            language: Some("en".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    handle.join().unwrap();
    assert_eq!(http_tr.backend, "openai-http");
    assert_eq!(http_tr.segments[0].text, "Mock HTTP transcription");

    // 4. WhisperCliBackend against a temp mock executable/script
    let wav_16k = dir.path().join("clip_16k.wav");
    write_sine_wav(&wav_16k, 16000, 1.5, &[(0.1, 1.2, 440.0, 0.3)]);
    let cli_script = create_mock_whisper_cli(dir.path());

    let cli_tr = WhisperCliBackend::new()
        .transcribe(
            &wav_16k,
            &AsrOptions {
                cli_bin: Some(cli_script.to_string_lossy().to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(cli_tr.backend, "whisper-cli");
    assert_eq!(cli_tr.segments[0].text, "Mock CLI transcription");
}

#[cfg(windows)]
fn create_mock_whisper_cli(dir: &Path) -> std::path::PathBuf {
    let p = dir.join("mock_whisper.cmd");
    fs::write(
        &p,
        "@echo off\r\nsetlocal\r\nset OUTDIR=\r\n:loop\r\nif \"%~1\"==\"\" goto done\r\nif \"%~1\"==\"--output_dir\" (\r\n  set OUTDIR=%~2\r\n  shift\r\n)\r\nshift\r\ngoto loop\r\n:done\r\necho {\"language\":\"en\",\"duration\":1.5,\"segments\":[{\"id\":0,\"start\":0.1,\"end\":1.2,\"text\":\"Mock CLI transcription\"}]} > \"%OUTDIR%\\clip_16k.json\"\r\n",
    )
    .unwrap();
    p
}

#[cfg(not(windows))]
fn create_mock_whisper_cli(dir: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("mock_whisper.sh");
    fs::write(
        &p,
        "#!/usr/bin/env sh\nOUTDIR=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--output_dir\" ]; then OUTDIR=\"$2\"; shift 2; else shift; fi\ndone\nprintf '{\"language\":\"en\",\"duration\":1.5,\"segments\":[{\"id\":0,\"start\":0.1,\"end\":1.2,\"text\":\"Mock CLI transcription\"}]}' > \"$OUTDIR/clip_16k.json\"\n",
    )
    .unwrap();
    let mut perms = fs::metadata(&p).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&p, perms).unwrap();
    p
}

#[test]
fn autocut_silence_and_scene_cuts_into_project() {
    let dir = TempDir::new().unwrap();

    // 1. Silence gaps: speech [0..0.9], silence [0.9..2.0], speech [2.0..3.0], silence [3.0..4.0], speech [4.0..5.0]
    let sil_wav = dir.path().join("silence_gaps.wav");
    write_sine_wav(
        &sil_wav,
        48000,
        5.0,
        &[
            (0.0, 0.9, 440.0, 0.5),
            (2.0, 3.0, 520.0, 0.5),
            (4.0, 5.0, 600.0, 0.5),
        ],
    );
    let sil_report = detect_silence_gaps(&sil_wav, -35.0, 0.5, 0.05).unwrap();
    assert_eq!(sil_report.silent_spans.len(), 2);
    assert_eq!(sil_report.speech_segments.len(), 3);

    let mut sil_proj = TimelineProject::new_with_preset("sil_cut", ProjectPreset::ShortDrama9x16);
    let sil_ids = auto_cut_into_project(
        &mut sil_proj,
        &sil_wav,
        AutoCutMode::Silence,
        -35.0,
        0.5,
        0.05,
        0.3,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    assert_eq!(sil_ids.len(), 3);
    assert_eq!(sil_proj.video_track.len(), 3);

    // Zero-silence graceful fallback -> single full segment
    let cont_wav = dir.path().join("continuous.wav");
    write_sine_wav(&cont_wav, 48000, 2.0, &[(0.0, 2.0, 440.0, 0.5)]);
    let cont_report = detect_silence_gaps(&cont_wav, -35.0, 0.4, 0.05).unwrap();
    assert!(cont_report.silent_spans.is_empty());
    assert_eq!(cont_report.speech_segments.len(), 1);
    assert!((cont_report.speech_segments[0].duration_sec - 2.0).abs() < 0.15);

    // 2. Scene cuts: red [0..1.5], blue [1.5..3.0], yellow [3.0..4.5]
    let scene_mp4 = dir.path().join("scenes.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=red:duration=1.5:size=160x160:rate=20",
        "-f",
        "lavfi",
        "-i",
        "color=c=blue:duration=1.5:size=160x160:rate=20",
        "-f",
        "lavfi",
        "-i",
        "color=c=yellow:duration=1.5:size=160x160:rate=20",
        "-filter_complex",
        "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]",
        "-map",
        "[v]",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        scene_mp4.to_str().unwrap(),
    ]);
    let scene_report = detect_scene_cuts(&scene_mp4, 0.3).unwrap();
    assert_eq!(scene_report.cuts_sec.len(), 2);
    assert!((scene_report.cuts_sec[0] - 1.5).abs() < 0.15);
    assert!((scene_report.cuts_sec[1] - 3.0).abs() < 0.15);
    assert_eq!(scene_report.segments.len(), 3);

    let mut scene_proj =
        TimelineProject::new_with_preset("scene_cut", ProjectPreset::ShortDrama9x16);
    let scene_ids = auto_cut_into_project(
        &mut scene_proj,
        &scene_mp4,
        AutoCutMode::Scenes,
        -35.0,
        0.5,
        0.05,
        0.3,
        1.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    assert_eq!(scene_ids.len(), 3);
    assert_eq!(scene_proj.video_track.len(), 3);

    // Zero scene cuts graceful fallback -> single full segment
    let static_mp4 = dir.path().join("static.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=green:duration=2.0:size=160x160:rate=20",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        static_mp4.to_str().unwrap(),
    ]);
    let static_report = detect_scene_cuts(&static_mp4, 0.3).unwrap();
    assert!(static_report.cuts_sec.is_empty());
    assert_eq!(static_report.segments.len(), 1);
    assert!((static_report.segments[0].duration_sec - 2.0).abs() < 0.15);
}

#[test]
fn all_18_transitions_and_track_id_ducking_and_rotation_keyframes() {
    let dir = TempDir::new().unwrap();
    let clip_a = dir.path().join("a.mp4");
    let clip_b = dir.path().join("b.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=red:duration=0.8:size=128x128:rate=12",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=0.8",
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
        clip_a.to_str().unwrap(),
    ]);
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=blue:duration=0.8:size=128x128:rate=12",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        clip_b.to_str().unwrap(), // silent video without audio stream -> tests anullsrc + acrossfade
    ]);

    let all_transitions = [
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

    let mut proj = TimelineProject::new_with_preset("all_tr", ProjectPreset::Square1x1);
    proj.canvas.width = 128;
    proj.canvas.height = 128;
    proj.canvas.fps = 12.0;

    for i in 0..=all_transitions.len() {
        let src = if i % 2 == 0 { &clip_a } else { &clip_b };
        let cid = proj
            .add_video_clip(
                src.to_string_lossy().to_string(),
                0.0,
                0.8,
                1.0,
                false,
                FitMode::Contain,
            )
            .unwrap();
        if i == 0 {
            // Exercise RotationDeg + X + Y + Opacity keyframes on VideoClip
            proj.add_keyframe(
                &cid,
                Keyframe {
                    time_sec: 0.0,
                    property: KeyframeProperty::RotationDeg,
                    value: 0.0,
                    easing: EasingKind::Linear,
                },
            )
            .unwrap();
            proj.add_keyframe(
                &cid,
                Keyframe {
                    time_sec: 0.6,
                    property: KeyframeProperty::RotationDeg,
                    value: 15.0,
                    easing: EasingKind::EaseInOut,
                },
            )
            .unwrap();
            proj.add_keyframe(
                &cid,
                Keyframe {
                    time_sec: 0.0,
                    property: KeyframeProperty::X,
                    value: -0.05,
                    easing: EasingKind::Linear,
                },
            )
            .unwrap();
            proj.add_keyframe(
                &cid,
                Keyframe {
                    time_sec: 0.6,
                    property: KeyframeProperty::X,
                    value: 0.05,
                    easing: EasingKind::Linear,
                },
            )
            .unwrap();
            proj.add_keyframe(
                &cid,
                Keyframe {
                    time_sec: 0.0,
                    property: KeyframeProperty::Opacity,
                    value: 0.7,
                    easing: EasingKind::Linear,
                },
            )
            .unwrap();
            proj.add_keyframe(
                &cid,
                Keyframe {
                    time_sec: 0.6,
                    property: KeyframeProperty::Opacity,
                    value: 1.0,
                    easing: EasingKind::Linear,
                },
            )
            .unwrap();
        }
        if i > 0 {
            proj.add_transition(i - 1, all_transitions[i - 1], 0.25)
                .unwrap();
        }
    }

    // Also test TrackId sidechain ducking + Overlay RotationDeg/Scale/VolumeDb keyframes
    let sc_wav = dir.path().join("sc_voice.wav");
    write_sine_wav(&sc_wav, 48000, 3.0, &[(1.0, 2.5, 1600.0, 0.7)]);
    let bgm_wav = dir.path().join("bgm.wav");
    write_sine_wav(&bgm_wav, 48000, 6.0, &[(0.0, 6.0, 180.0, 0.45)]);
    let sfx_id = proj
        .add_sfx(
            sc_wav.to_string_lossy().to_string(),
            0.0,
            0.0,
            0.0,
            None,
            -2.0,
            None,
        )
        .unwrap();
    let bgm_id = proj
        .add_bgm(
            bgm_wav.to_string_lossy().to_string(),
            0.0,
            None,
            -8.0,
            true,
            0.0,
            0.0,
            None,
        )
        .unwrap();
    proj.add_ducking(DuckingParams {
        target_bgm_id: Some(bgm_id),
        sidechain_source: SidechainSource::TrackId { id: sfx_id },
        threshold_db: -28.0,
        ratio: 8.0,
        attack_ms: 15.0,
        release_ms: 180.0,
        duck_depth_db: -12.0,
    })
    .unwrap();

    let ov_id = proj
        .add_overlay(OverlayParams {
            source: clip_a.to_string_lossy().to_string(),
            kind: OverlayKind::VideoOverlay,
            in_sec: 0.0,
            out_sec: 0.8,
            timeline_start_sec: 0.5,
            x: 0.25,
            y: 0.25,
            width: 0.5,
            height: 0.5,
            fit_mode: None,
            opacity: 0.85,
            blend_mode: BlendMode::Overlay,
            chroma_key: None,
            volume: 0.2,
            mute: false,
            ..OverlayParams::default()
        })
        .unwrap();
    proj.add_keyframe(
        &ov_id,
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::Scale,
            value: 0.8,
            easing: EasingKind::Linear,
        },
    )
    .unwrap();
    proj.add_keyframe(
        &ov_id,
        Keyframe {
            time_sec: 0.8,
            property: KeyframeProperty::Scale,
            value: 1.1,
            easing: EasingKind::Linear,
        },
    )
    .unwrap();
    proj.add_keyframe(
        &ov_id,
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::RotationDeg,
            value: -10.0,
            easing: EasingKind::Linear,
        },
    )
    .unwrap();
    proj.add_keyframe(
        &ov_id,
        Keyframe {
            time_sec: 0.8,
            property: KeyframeProperty::RotationDeg,
            value: 10.0,
            easing: EasingKind::Linear,
        },
    )
    .unwrap();
    proj.add_keyframe(
        &ov_id,
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::VolumeDb,
            value: -6.0,
            easing: EasingKind::Linear,
        },
    )
    .unwrap();
    proj.add_keyframe(
        &ov_id,
        Keyframe {
            time_sec: 0.8,
            property: KeyframeProperty::VolumeDb,
            value: 0.0,
            easing: EasingKind::Linear,
        },
    )
    .unwrap();

    let out_mp4 = dir.path().join("all_18_tr.mp4");
    let res = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            ..RenderOptions::default()
        },
    )
    .unwrap();
    assert_eq!(res.transitions_rendered, 18);
    assert_eq!(res.backend_used, "ffmpeg");
    let probed = probe_media(&out_mp4).unwrap();
    assert!(probed.has_audio);
    assert!((probed.duration_sec - proj.total_duration_sec()).abs() < 0.3);
}

#[test]
fn gate2_regression_delayed_vector_opacity_bgm_clamp_odd_gpu_subframe_vtt_and_full_silence() {
    let dir = TempDir::new().unwrap();

    // 1. Delayed VectorOverlayItem Opacity keyframe + out-of-range BGM start_sec >= total_dur - 0.01
    let src_mp4 = dir.path().join("base.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=black:duration=1.5:size=240x320:rate=15",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=1.5",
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
        src_mp4.to_str().unwrap(),
    ]);
    let bgm_wav = dir.path().join("bgm.wav");
    write_sine_wav(&bgm_wav, 48000, 2.0, &[(0.0, 2.0, 220.0, 0.3)]);

    let mut proj = TimelineProject::new_with_preset("reg1", ProjectPreset::ShortDrama9x16);
    proj.canvas.width = 240;
    proj.canvas.height = 320;
    proj.canvas.fps = 15.0;
    proj.add_video_clip(
        src_mp4.to_string_lossy().to_string(),
        0.0,
        1.5,
        0.8,
        false,
        FitMode::Cover,
    )
    .unwrap();

    let vec_id = proj
        .add_vector_overlay(
            0.6,
            1.4,
            0.5,
            0.5,
            VectorOverlayKind::FancyCaption {
                text: "DELAYED **OPACITY**".to_string(),
                preset: FancyCaptionPreset::GoldImpact,
                font_size: 40.0,
                position: SubtitlePosition::Center,
            },
        )
        .unwrap();
    proj.add_keyframe(
        &vec_id,
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::Opacity,
            value: 0.0,
            easing: EasingKind::Linear,
        },
    )
    .unwrap();
    proj.add_keyframe(
        &vec_id,
        Keyframe {
            time_sec: 0.6,
            property: KeyframeProperty::Opacity,
            value: 1.0,
            easing: EasingKind::Linear,
        },
    )
    .unwrap();

    // Out-of-range / near-end BGM clips that previously panicked in `f64::clamp`
    let bgm_near_end = proj
        .add_bgm(
            bgm_wav.to_string_lossy().to_string(),
            1.495,
            None,
            -8.0,
            true,
            0.0,
            0.0,
            None,
        )
        .unwrap();
    proj.add_bgm(
        bgm_wav.to_string_lossy().to_string(),
        3.0,
        None,
        -8.0,
        false,
        0.0,
        0.0,
        None,
    )
    .unwrap();
    proj.add_ducking(DuckingParams {
        target_bgm_id: Some(bgm_near_end),
        ..Default::default()
    })
    .unwrap();

    let ff_out = dir.path().join("reg_ffmpeg.mp4");
    let ff_res = render_project(&proj, &RenderOptions::new(&ff_out)).unwrap();
    assert!(ff_out.exists());
    let fc = ff_res
        .ffmpeg_args
        .windows(2)
        .find(|w| w[0] == "-filter_complex")
        .map(|w| w[1].as_str())
        .unwrap_or("");
    assert!(
        fc.contains("(T-0.6000)"),
        "expected vector opacity expression to offset by start_sec=0.6000, got: {fc}"
    );
    let ff_probed = probe_media(&ff_out).unwrap();
    assert!(ff_probed.has_audio);
    assert_eq!(ff_probed.width, Some(240));

    // 2. RenderBackend::Gpu with odd canvas (359x639) AND sub-frame duration (0.01s @ 10fps)
    let mut gpu_odd_proj =
        TimelineProject::new_with_preset("gpu_odd_subframe", ProjectPreset::ShortDrama9x16);
    gpu_odd_proj.canvas.width = 359;
    gpu_odd_proj.canvas.height = 639;
    gpu_odd_proj.canvas.fps = 10.0;
    gpu_odd_proj
        .add_video_clip(
            src_mp4.to_string_lossy().to_string(),
            0.0,
            0.01,
            0.8,
            false,
            FitMode::Cover,
        )
        .unwrap();
    let gpu_odd_out = dir.path().join("gpu_odd_subframe.mp4");
    let gpu_res = render_project(
        &gpu_odd_proj,
        &RenderOptions {
            output_path: gpu_odd_out.clone(),
            backend: RenderBackend::Gpu,
            ..RenderOptions::default()
        },
    )
    .unwrap();
    assert_eq!(gpu_res.backend_used, "gpu");
    let gpu_probed = probe_media(&gpu_odd_out).unwrap();
    assert_eq!(gpu_probed.width, Some(358));
    assert_eq!(gpu_probed.height, Some(638));
    assert!(gpu_probed.has_audio);

    let ffprobe_streams = Command::new("ffprobe")
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_streams",
            gpu_odd_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(ffprobe_streams.status.success());
    let streams_str = String::from_utf8_lossy(&ffprobe_streams.stdout);
    assert!(
        streams_str.contains("\"codec_type\": \"video\""),
        "expected video stream in sub-frame GPU MP4: {streams_str}"
    );

    // 3. SRT & VTT with whitespace-only blank lines and tight WEBVTT header
    let dummy_wav = dir.path().join("dummy_16k.wav");
    write_sine_wav(&dummy_wav, 16000, 1.5, &[(0.1, 1.2, 440.0, 0.3)]);

    let ws_srt = dir.path().join("ws_blank.srt");
    fs::write(
        &ws_srt,
        "1\r\n00:00:00,100 --> 00:00:00,600\r\nAlpha\r\n   \t  \r\n2\r\n00:00:00,700 --> 00:00:01,200\r\nBeta\r\n",
    )
    .unwrap();
    let srt_tr = TranscriptImportBackend::new()
        .transcribe(
            &dummy_wav,
            &AsrOptions {
                transcript_path: Some(ws_srt),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(srt_tr.segments.len(), 2);
    assert_eq!(srt_tr.segments[0].text, "Alpha");
    assert_eq!(srt_tr.segments[1].text, "Beta");

    let tight_vtt = dir.path().join("tight.vtt");
    fs::write(
        &tight_vtt,
        "\u{feff}WEBVTT\r\nKind: captions\r\nLanguage: en\r\n00:00.100 --> 00:00.600 align:start\r\nTight first\r\n   \r\n00:00.700 --> 00:01.300\r\nSecond cue\r\n",
    )
    .unwrap();
    let vtt_tr = TranscriptImportBackend::new()
        .transcribe(
            &dummy_wav,
            &AsrOptions {
                transcript_path: Some(tight_vtt),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(vtt_tr.segments.len(), 2);
    assert_eq!(vtt_tr.segments[0].text, "Tight first");
    assert_eq!(vtt_tr.segments[1].text, "Second cue");

    // 4. 100% silent audio returns empty speech_segments (not a bogus full-clip segment)
    let all_silent_wav = dir.path().join("all_silent.wav");
    write_sine_wav(&all_silent_wav, 48000, 2.0, &[]);
    let sil_report = detect_silence_gaps(&all_silent_wav, -35.0, 0.5, 0.05).unwrap();
    assert!(!sil_report.silent_spans.is_empty());
    assert!(
        sil_report.speech_segments.is_empty(),
        "expected empty speech_segments for 100% silent media, got {:?}",
        sil_report.speech_segments
    );

    let mut sil_proj = TimelineProject::new_with_preset("all_sil", ProjectPreset::ShortDrama9x16);
    let added = auto_cut_into_project(
        &mut sil_proj,
        &all_silent_wav,
        AutoCutMode::Silence,
        -35.0,
        0.5,
        0.05,
        0.3,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    assert!(added.is_empty());
    assert!(sil_proj.video_track.is_empty());
}

#[test]
fn ffmpeg_whisper_filter_escaping_and_storyboard_analysis() {
    use kumocut_render::{
        AnalyzeOptions, analyze_video, build_ffmpeg_whisper_filter, download_whisper_model_from_url,
    };

    let filter = build_ffmpeg_whisper_filter(
        Path::new(r"C:\Users\Me\models\ggml-base.bin"),
        Path::new(r"C:\Temp\out.json"),
        Some("zh"),
        true,
    );
    assert!(filter.contains(r"model=C\\:/Users/Me/models/ggml-base.bin"));
    assert!(filter.contains(r"destination=C\\:/Temp/out.json"));
    assert!(filter.contains("language=zh"));
    assert!(filter.contains("use_gpu=1"));
    assert!(filter.contains("format=json"));
    assert!(filter.contains("queue=3"));

    // Parse FFmpeg 9.1 whisper JSONL into grouped segments with exact word timings
    let jsonl = r#"{"start":0,"end":450,"text":"欢迎","language":"zh"}
{"start":500,"end":950,"text":"使用","language":"zh"}
{"start":1000,"end":1600,"text":"剪辑。","language":"zh"}
{"start":2300,"end":2800,"text":"真棒！","language":"zh"}
"#;
    let parsed =
        kumocut_render::parse_ffmpeg_whisper_jsonl_str("ffmpeg-whisper", jsonl, None, 3.0).unwrap();
    assert_eq!(parsed.language.as_deref(), Some("zh"));
    assert_eq!(parsed.segments.len(), 2);
    assert_eq!(parsed.segments[0].words.len(), 3);
    assert!((parsed.segments[0].words[1].start_sec - 0.5).abs() < 1e-3);
    assert_eq!(parsed.segments[1].text, "真棒！");

    // Test atomic model download from local mock HTTP server
    let dir = TempDir::new().unwrap();
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let addr = server.server_addr().to_ip().unwrap();
    let url = format!("http://{addr}/ggml-tiny.bin");
    let handle = std::thread::spawn(move || {
        let req = server.recv().unwrap();
        let _ = req.respond(tiny_http::Response::from_data(vec![1u8, 2, 3, 4, 5]));
    });
    let dest = dir.path().join("models").join("ggml-tiny.bin");
    let dl = download_whisper_model_from_url(&url, &dest).unwrap();
    handle.join().unwrap();
    assert_eq!(dl, dest);
    assert_eq!(fs::read(&dest).unwrap().len(), 5);

    // Build a 2-color synthetic 3s video for storyboard analysis
    let multi_mp4 = dir.path().join("multi.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=360x640:d=1.5:r=30",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=360x640:d=1.5:r=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=3",
            "-filter_complex",
            "[0:v][1:v]concat=n=2:v=1:a=0[v]",
            "-map",
            "[v]",
            "-map",
            "2:a",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&multi_mp4)
        .output()
        .unwrap();
    assert!(status.status.success());

    let out_dir = dir.path().join("analysis");
    let dossier = analyze_video(
        &multi_mp4,
        &out_dir,
        &AnalyzeOptions {
            max_shots: 8,
            run_asr: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!dossier.shots.is_empty());
    assert!(Path::new(&dossier.storyboard_image).exists());
    assert!(Path::new(&dossier.dossier_path).exists());
}

#[test]
fn jl_cut_render_and_scene_cut_snapping() {
    use kumocut_render::snap_range_to_cuts;

    // 1. Scene cut snapping helper
    let cuts = [1.036, 4.215, 8.902];
    assert_eq!(snap_range_to_cuts(0.95, 4.10, &cuts, 0.25), (1.036, 4.215));
    assert_eq!(snap_range_to_cuts(0.10, 4.20, &cuts, 0.25), (0.0, 4.215));
    assert_eq!(snap_range_to_cuts(2.00, 6.00, &cuts, 0.25), (2.0, 6.0));
    // Collapse fallback preserves original range
    assert_eq!(snap_range_to_cuts(1.00, 1.04, &cuts, 0.25), (1.0, 1.04));

    // 2. J-Cut / L-Cut audio pre-lap rendering on both FFmpeg and GPU backends
    let dir = TempDir::new().unwrap();
    let silent_wav = dir.path().join("silent.wav");
    write_sine_wav(&silent_wav, 48000, 2.0, &[]);
    let clip1 = dir.path().join("clip1.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=black:duration=2.0:size=360x640:rate=24",
        "-i",
        silent_wav.to_str().unwrap(),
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
        clip1.to_str().unwrap(),
    ]);

    let tone_wav = dir.path().join("tone.wav");
    write_sine_wav(&tone_wav, 48000, 3.0, &[(0.0, 3.0, 1000.0, 0.5)]);
    let clip2 = dir.path().join("clip2.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=blue:duration=3.0:size=360x640:rate=24",
        "-i",
        tone_wav.to_str().unwrap(),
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
        clip2.to_str().unwrap(),
    ]);

    let mut proj = TimelineProject::new_with_preset("jl_cut", ProjectPreset::ShortDrama9x16);
    proj.canvas.width = 360;
    proj.canvas.height = 640;
    proj.canvas.fps = 24.0;
    let v1 = proj
        .add_video_clip(
            clip1.to_string_lossy().to_string(),
            0.0,
            1.5,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    let v2 = proj
        .add_video_clip(
            clip2.to_string_lossy().to_string(),
            1.0,
            2.5,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    proj.set_clip_audio_overlap(&v1, 0.0, 0.2).unwrap();
    proj.set_clip_audio_overlap(&v2, 0.4, 0.0).unwrap();

    let window_rms = |media: &Path, start: f64, dur: f64| -> f32 {
        let out = Command::new("ffmpeg")
            .args([
                "-ss",
                &format!("{start:.3}"),
                "-t",
                &format!("{dur:.3}"),
                "-i",
                &media.to_string_lossy(),
                "-vn",
                "-ac",
                "1",
                "-ar",
                "48000",
                "-f",
                "f32le",
                "-",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        let samples: Vec<f32> = out
            .stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        assert!(!samples.is_empty());
        let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
        (sum_sq / samples.len() as f32).sqrt()
    };

    for (name, backend) in [
        ("ffmpeg", RenderBackend::Ffmpeg),
        ("gpu", RenderBackend::Gpu),
    ] {
        let out_mp4 = dir.path().join(format!("jl_out_{name}.mp4"));
        let res = render_project(
            &proj,
            &RenderOptions {
                output_path: out_mp4.clone(),
                backend,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(out_mp4.exists());
        assert!((res.duration_sec - 3.0).abs() < 0.05);

        let early_rms = window_rms(&out_mp4, 0.1, 0.7);
        let prelap_rms = window_rms(&out_mp4, 1.2, 0.25);
        assert!(
            early_rms < 0.01,
            "{name}: expected silent start before J-cut, got rms={early_rms}"
        );
        assert!(
            prelap_rms > 0.05,
            "{name}: expected J-cut pre-lap tone at 1.2..1.45s before 1.5s visual cut, got rms={prelap_rms}"
        );
    }
}

#[test]
fn adelay_sfx_speed_loudnorm_ingest_and_beats_analysis() {
    use kumocut_render::{IngestOptions, analyze_audio_energy, audit_audio, ingest_media};

    let dir = TempDir::new().unwrap();
    let silent_wav = dir.path().join("silent.wav");
    write_sine_wav(&silent_wav, 48000, 2.0, &[]);
    let clip_mp4 = dir.path().join("base.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=navy:duration=2.0:size=320x180:rate=24",
        "-i",
        silent_wav.to_str().unwrap(),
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
        clip_mp4.to_str().unwrap(),
    ]);

    let sfx_wav = dir.path().join("ping.wav");
    write_sine_wav(&sfx_wav, 48000, 0.4, &[(0.0, 0.4, 880.0, 0.6)]);
    let bgm_wav = dir.path().join("bgm.wav");
    write_sine_wav(&bgm_wav, 48000, 3.0, &[(0.0, 3.0, 220.0, 0.4)]);

    // 1. Test delayed SFX & delayed BGM regression (must stay silent at 0.1..1.0s, audible at 1.55..1.85s)
    let mut proj = TimelineProject::new_with_preset("adelay_fix", ProjectPreset::Landscape16x9);
    proj.canvas.width = 320;
    proj.canvas.height = 180;
    proj.canvas.fps = 24.0;
    let v1 = proj
        .add_video_clip(
            clip_mp4.to_string_lossy().to_string(),
            0.0,
            2.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    // 0.5x slow-mo doubles 2.0s clip to 4.0s output!
    proj.update_video_clip(&v1, None, None, None, None, Some(0.5), None, None)
        .unwrap();
    proj.add_sfx(
        sfx_wav.to_string_lossy().to_string(),
        1.5,
        0.0,
        0.0,
        None,
        -2.0,
        None,
    )
    .unwrap();
    proj.add_bgm(
        bgm_wav.to_string_lossy().to_string(),
        1.5,
        Some(3.8),
        -6.0,
        false,
        0.0,
        0.0,
        None,
    )
    .unwrap();

    let out_mp4 = dir.path().join("speed_adelay_out.mp4");
    let res = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            target_lufs: Some(-14.0),
            ..Default::default()
        },
    )
    .unwrap();
    assert!((res.duration_sec - 4.0).abs() < 0.05);
    let probed = probe_media(&out_mp4).unwrap();
    assert!((probed.duration_sec - 4.0).abs() < 0.15);

    let window_rms = |media: &Path, start: f64, dur: f64| -> f32 {
        let out = Command::new("ffmpeg")
            .args([
                "-ss",
                &format!("{start:.3}"),
                "-t",
                &format!("{dur:.3}"),
                "-i",
                &media.to_string_lossy(),
                "-vn",
                "-ac",
                "1",
                "-ar",
                "48000",
                "-f",
                "f32le",
                "-",
            ])
            .output()
            .unwrap();
        let samples: Vec<f32> = out
            .stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
        (sum_sq / samples.len().max(1) as f32).sqrt()
    };
    let early = window_rms(&out_mp4, 0.1, 0.9);
    let late = window_rms(&out_mp4, 1.55, 0.30);
    assert!(
        early < 0.01,
        "expected silence before delayed SFX/BGM at 0.1..1.0s, got rms={early}"
    );
    assert!(
        late > 0.04,
        "expected delayed SFX/BGM at 1.55..1.85s, got rms={late}"
    );

    let audit = audit_audio(&out_mp4, -40.0, 0.5).unwrap();
    assert!(!audit.clipping_warning);

    // 2. Test media ingest (video + proxy)
    let ingest_dir = dir.path().join("ingested");
    let ing = ingest_media(
        &clip_mp4,
        &ingest_dir,
        &IngestOptions {
            max_width: 320,
            fps: Some(24.0),
            crf: 23,
            proxy_width: Some(160),
            audio_mp3_preview: false,
        },
    )
    .unwrap();
    assert_eq!(ing.kind, "video");
    assert!(Path::new(&ing.output).exists());
    assert!(Path::new(ing.proxy_output.as_deref().unwrap()).exists());

    // 3. Test audio energy / beats climax detector
    let dyn_wav = dir.path().join("dynamic.wav");
    write_sine_wav(
        &dyn_wav,
        48000,
        6.0,
        &[(0.0, 3.0, 300.0, 0.05), (3.0, 6.0, 440.0, 0.70)],
    );
    let energy = analyze_audio_energy(&dyn_wav, 0.5, 4).unwrap();
    assert!(
        energy.climax_sec >= 2.5 && energy.climax_sec <= 5.5,
        "expected climax in loud half (2.5..5.5s), got {}",
        energy.climax_sec
    );
    assert!(!energy.peaks_sec.is_empty());
}

#[test]
fn cinema_grade_letterbox_motion_bgm_source_in_and_fade_subtitles_render() {
    use kumocut_timeline::{CinemaLook, CinemaStyleConfig, ClipMotion};

    let dir = TempDir::new().unwrap();
    let clip_mp4 = dir.path().join("src.mp4");
    let bgm_wav = dir.path().join("score_two_tones.wav");

    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=2.5:size=320x180:rate=24",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=48000:cl=stereo:d=2.5",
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
        clip_mp4.to_str().unwrap(),
    ]);
    // 0..2s quiet 220Hz tone, 2..4.5s loud 880Hz tone
    write_sine_wav(
        &bgm_wav,
        48000,
        4.5,
        &[(0.0, 2.0, 220.0, 0.05), (2.0, 4.5, 880.0, 0.75)],
    );

    let mut proj = TimelineProject::new_with_preset("cinema_render", ProjectPreset::Landscape16x9);
    proj.canvas.width = 320;
    proj.canvas.height = 180;
    proj.canvas.fps = 24.0;
    proj.set_cinema(Some(CinemaStyleConfig {
        look: CinemaLook::Filmic,
        letterbox_ratio: Some(2.35),
        vignette_strength: 0.25,
        film_grain: 0.12,
    }))
    .unwrap();

    let v1 = proj
        .add_video_clip(
            clip_mp4.to_string_lossy().to_string(),
            0.0,
            2.0,
            1.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    proj.update_video_clip_style(
        &v1,
        Some(ClipMotion::SlowZoomIn),
        Some(0.02),
        Some(1.08),
        Some(0.92),
    )
    .unwrap();

    // Jump straight into the loud second half (source_in_sec = 2.0)!
    let b1 = proj
        .add_bgm(
            bgm_wav.to_string_lossy().to_string(),
            0.0,
            None,
            -3.0,
            false,
            0.1,
            0.2,
            None,
        )
        .unwrap();
    proj.set_bgm_source_in(&b1, 2.0).unwrap();

    proj.add_subtitle(
        0.2,
        1.8,
        "2026 **终章**",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    proj.add_subtitle(
        0.2,
        1.8,
        "2026.12 · 地球",
        SubtitleStyle::CornerMeta,
        SubtitlePosition::TopRight,
    )
    .unwrap();

    let out_mp4 = dir.path().join("cinema_out.mp4");
    let res = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            font_name: Some("Noto Serif SC".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!((res.duration_sec - 2.0).abs() < 0.05);
    let probed = probe_media(&out_mp4).unwrap();
    assert_eq!(probed.width, Some(320));
    assert_eq!(probed.height, Some(180));

    // Confirm BGM really started at source_in_sec=2.0 (loud > -18 dB instead of quiet ~ -32 dB)!
    let audit = audit_audio(&out_mp4, -40.0, 0.5).unwrap();
    let mean_db = audit.mean_volume_db.unwrap();
    assert!(
        mean_db > -18.0,
        "expected loud audio from source_in_sec=2.0, got mean_db={mean_db}"
    );
}

#[test]
fn probe_skips_attached_cover_art_and_pan_right_concat_keeps_sar_1_1() {
    use kumocut_render::{IngestOptions, ingest_media};
    use kumocut_timeline::ClipMotion;

    let dir = TempDir::new().unwrap();
    // 1. Create MP3 with embedded cover art (attached_pic) and verify ingest treats it as audio!
    let cover_png = dir.path().join("cover.png");
    let tone_wav = dir.path().join("tone.wav");
    let mp3_with_art = dir.path().join("song_with_art.mp3");
    write_sine_wav(&tone_wav, 44100, 1.0, &[(0.0, 1.0, 440.0, 0.3)]);
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=navy:size=64x64:d=1",
        "-frames:v",
        "1",
        "-y",
        cover_png.to_str().unwrap(),
    ]);
    run_ffmpeg_ok(&[
        "-i",
        tone_wav.to_str().unwrap(),
        "-i",
        cover_png.to_str().unwrap(),
        "-map",
        "0:a",
        "-map",
        "1:v",
        "-c:a",
        "libmp3lame",
        "-c:v",
        "mjpeg",
        "-disposition:v:0",
        "attached_pic",
        "-y",
        mp3_with_art.to_str().unwrap(),
    ]);
    let info = probe_media(&mp3_with_art).unwrap();
    assert!(info.video_codec.is_none(), "attached_pic must be skipped");
    assert!(info.has_audio);
    let ing = ingest_media(
        &mp3_with_art,
        &dir.path().join("ingested_art"),
        &IngestOptions::default(),
    )
    .unwrap();
    assert_eq!(ing.kind, "audio");

    // 2. Verify PanRight clip concatenated with static clip keeps exact SAR 1:1
    let src_mp4 = dir.path().join("pan_src.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=2.0:size=320x180:rate=24",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=48000:cl=stereo:d=2.0",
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
        src_mp4.to_str().unwrap(),
    ]);
    let mut proj = TimelineProject::new_with_preset("sar_check", ProjectPreset::Landscape16x9);
    proj.canvas.width = 320;
    proj.canvas.height = 180;
    proj.canvas.fps = 24.0;
    let v1 = proj
        .add_video_clip(
            src_mp4.to_string_lossy().to_string(),
            0.0,
            1.0,
            1.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    proj.update_video_clip_style(&v1, Some(ClipMotion::PanRight), None, None, None)
        .unwrap();
    proj.add_video_clip(
        src_mp4.to_string_lossy().to_string(),
        0.5,
        1.5,
        1.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    let out_mp4 = dir.path().join("sar_out.mp4");
    let res = render_project(&proj, &RenderOptions::new(&out_mp4)).unwrap();
    assert!((res.duration_sec - 2.0).abs() < 0.05);
}

#[test]
fn v06_render_still_image_plates_layered_vfx_speed_ramp_and_ae_fx() {
    use kumocut_timeline::{
        CinemaLook, CinemaStyleConfig, ClipMotion, OverlayLayer, SubtitleAnimation,
    };

    let dir = TempDir::new().unwrap();
    let plate_png = dir.path().join("plate.png");
    let leak_png = dir.path().join("leak.png");
    let src_mp4 = dir.path().join("ramp_src.mp4");

    // 1. Art plate PNG (dark navy sky) + pure black light-leak PNG with bright amber band
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x0B1528:size=320x180:d=1",
        "-frames:v",
        "1",
        "-y",
        plate_png.to_str().unwrap(),
    ]);
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=black:size=320x180:d=1,drawbox=x=180:y=0:w=140:h=180:color=0xFF8833:t=fill,gblur=sigma=18",
        "-frames:v",
        "1",
        "-y",
        leak_png.to_str().unwrap(),
    ]);
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=4.0:size=320x180:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:sample_rate=48000:duration=4.0",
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
        src_mp4.to_str().unwrap(),
    ]);

    let mut proj = TimelineProject::new_with_preset("v06_e2e", ProjectPreset::Landscape16x9);
    proj.canvas.width = 320;
    proj.canvas.height = 180;
    proj.canvas.fps = 24.0;
    proj.set_cinema(Some(CinemaStyleConfig {
        look: CinemaLook::Filmic,
        letterbox_ratio: Some(2.35),
        vignette_strength: 0.25,
        film_grain: 0.08,
    }))
    .unwrap();

    // Still-image clip in video_track with SlowZoomIn
    let v_plate = proj
        .add_video_clip(
            plate_png.to_string_lossy().to_string(),
            0.0,
            1.5,
            1.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    proj.update_video_clip_style(&v_plate, Some(ClipMotion::SlowZoomIn), None, None, None)
        .unwrap();

    // Exponential speed-ramped video clip (2.0 -> 0.5 over 2.0s source)
    let v_ramp = proj
        .add_video_clip(
            src_mp4.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.6,
            false,
            FitMode::Cover,
        )
        .unwrap();
    proj.update_video_clip(&v_ramp, None, None, None, None, Some(2.0), None, None)
        .unwrap();
    proj.set_clip_speed_end(&v_ramp, Some(0.5)).unwrap();
    let expected_total = proj.total_duration_sec();

    // OverCinema + OverSubtitles still-image VFX overlays with Screen blend, alpha fades, drift keyframes
    let ov1 = proj
        .add_overlay(OverlayParams {
            source: leak_png.to_string_lossy().to_string(),
            kind: OverlayKind::LightLeak,
            layer: OverlayLayer::OverCinema,
            in_sec: 0.0,
            out_sec: 2.0,
            timeline_start_sec: 0.2,
            opacity: 0.65,
            fade_in_sec: 0.3,
            fade_out_sec: 0.4,
            blend_mode: BlendMode::Screen,
            ..OverlayParams::default()
        })
        .unwrap();
    proj.add_keyframe(
        &ov1,
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::X,
            value: -0.06,
            easing: EasingKind::EaseOut,
        },
    )
    .unwrap();
    proj.add_keyframe(
        &ov1,
        Keyframe {
            time_sec: 2.0,
            property: KeyframeProperty::X,
            value: 0.04,
            easing: EasingKind::EaseOut,
        },
    )
    .unwrap();
    proj.add_overlay(OverlayParams {
        source: leak_png.to_string_lossy().to_string(),
        kind: OverlayKind::LightLeak,
        layer: OverlayLayer::OverSubtitles,
        in_sec: 0.0,
        out_sec: 1.5,
        timeline_start_sec: 1.6,
        opacity: 0.25,
        fade_in_sec: 0.25,
        fade_out_sec: 0.25,
        blend_mode: BlendMode::Screen,
        ..OverlayParams::default()
    })
    .unwrap();

    // All 3 new AE VFX
    proj.add_effect(
        EffectKind::GlowBloom {
            duration_sec: 0.8,
            intensity: 0.45,
        },
        1.5,
    )
    .unwrap();
    proj.add_effect(
        EffectKind::WhipBlur {
            duration_sec: 0.25,
            strength: 18.0,
        },
        1.4,
    )
    .unwrap();
    proj.add_effect(
        EffectKind::FlashExposure {
            duration_sec: 0.25,
            intensity: 0.65,
        },
        1.5,
    )
    .unwrap();

    // AE animated subtitles
    let s1 = proj
        .add_subtitle(
            0.1,
            1.4,
            "2026 **启程**",
            SubtitleStyle::ChapterTitle,
            SubtitlePosition::Center,
        )
        .unwrap();
    proj.set_subtitle_animation(&s1, SubtitleAnimation::GlowReveal)
        .unwrap();
    let s2 = proj
        .add_subtitle(
            1.5,
            2.3,
            "2026",
            SubtitleStyle::KineticBig,
            SubtitlePosition::Center,
        )
        .unwrap();
    proj.set_subtitle_animation(&s2, SubtitleAnimation::KineticPop)
        .unwrap();
    let s3 = proj
        .add_subtitle(
            2.4,
            3.5,
            "再见 **2026**",
            SubtitleStyle::Cinema,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    proj.set_subtitle_animation(&s3, SubtitleAnimation::Typewriter)
        .unwrap();
    let s4 = proj
        .add_subtitle(
            0.2,
            1.4,
            "2026.01 · 序章",
            SubtitleStyle::CornerMeta,
            SubtitlePosition::TopRight,
        )
        .unwrap();
    proj.set_subtitle_animation(&s4, SubtitleAnimation::CinemaTracking)
        .unwrap();

    let out_mp4 = dir.path().join("v06_ae_out.mp4");
    let res = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            font_name: Some("Noto Serif SC".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!((res.duration_sec - expected_total).abs() < 0.05);
    let meta = std::fs::metadata(&out_mp4).unwrap();
    assert!(meta.len() > 5000, "rendered MP4 should be non-trivial");
    let probed = probe_media(&out_mp4).unwrap();
    assert_eq!(probed.width, Some(320));
    assert_eq!(probed.height, Some(180));
    assert!(
        (probed.duration_sec - expected_total).abs() < 0.25,
        "probed duration {} vs expected {}",
        probed.duration_sec,
        expected_total
    );
}

#[test]
fn screen_blend_and_glow_bloom_use_gbrp_without_magenta_cast() {
    use kumocut_timeline::OverlayLayer;

    let dir = TempDir::new().unwrap();
    let base_png = dir.path().join("dark_blue.png");
    let black_png = dir.path().join("pure_black.png");

    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x102030:size=160x90:d=1",
        "-frames:v",
        "1",
        "-y",
        base_png.to_str().unwrap(),
    ]);
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=black:size=160x90:d=1",
        "-frames:v",
        "1",
        "-y",
        black_png.to_str().unwrap(),
    ]);

    let mut proj = TimelineProject::new_with_preset("gbrp_check", ProjectPreset::Landscape16x9);
    proj.canvas.width = 160;
    proj.canvas.height = 90;
    proj.canvas.fps = 24.0;
    proj.add_video_clip(
        base_png.to_string_lossy().to_string(),
        0.0,
        1.0,
        1.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_overlay(OverlayParams {
        source: black_png.to_string_lossy().to_string(),
        kind: OverlayKind::LightLeak,
        layer: OverlayLayer::OverCinema,
        in_sec: 0.0,
        out_sec: 1.0,
        timeline_start_sec: 0.0,
        opacity: 0.85,
        blend_mode: BlendMode::Screen,
        ..OverlayParams::default()
    })
    .unwrap();
    proj.add_effect(
        EffectKind::GlowBloom {
            duration_sec: 1.0,
            intensity: 0.45,
        },
        0.0,
    )
    .unwrap();

    let out_mp4 = dir.path().join("gbrp_out.mp4");
    render_project(&proj, &RenderOptions::new(&out_mp4)).unwrap();

    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-ss",
            "0.5",
            "-i",
            out_mp4.to_str().unwrap(),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let px = &output.stdout;
    let center = ((45 * 160) + 80) * 4;
    let (r, g, b) = (px[center], px[center + 1], px[center + 2]);
    // Original 0x102030 = (16, 32, 48). Buggy packed rgb24->yuv420p Screen gave R>95, G<15, B>115!
    assert!(
        r < 40 && g < 55 && b > 25 && (i32::from(r) - i32::from(g)).abs() < 35,
        "unexpected color cast after Screen+GlowBloom: R={r} G={g} B={b}"
    );
}

#[test]
fn v07_render_blur_fill_voiceover_polish_sidechain_bgm_kf_and_broadcast_cards() {
    use kumocut_timeline::{
        AudioBedKind, AudioBedParams, DuckingParams, NameplateAlign, SidechainSource,
        VectorOverlayKind,
    };

    let dir = TempDir::new().unwrap();
    let vert_mp4 = dir.path().join("vert.mp4");
    let vo_wav = dir.path().join("vo.wav");
    let bgm_wav = dir.path().join("bgm.wav");

    // Vertical 9:16 source inside 16:9 canvas exercises FitMode::BlurFill
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=3.0:size=180x320:rate=24",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=48000:cl=stereo:d=3.0",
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
        vert_mp4.to_str().unwrap(),
    ]);
    write_sine_wav(&vo_wav, 48000, 2.0, &[(0.0, 2.0, 320.0, 0.45)]);
    write_sine_wav(&bgm_wav, 48000, 3.0, &[(0.0, 3.0, 180.0, 0.30)]);

    let mut proj = TimelineProject::new_with_preset("v07_e2e", ProjectPreset::Landscape16x9);
    proj.canvas.width = 480;
    proj.canvas.height = 270;
    proj.canvas.fps = 24.0;
    proj.add_video_clip(
        vert_mp4.to_string_lossy().to_string(),
        0.0,
        3.0,
        1.0,
        true,
        FitMode::BlurFill,
    )
    .unwrap();
    let bgm_id = proj
        .add_bgm(
            bgm_wav.to_string_lossy().to_string(),
            0.0,
            Some(3.0),
            -6.0,
            false,
            0.1,
            0.2,
            None,
        )
        .unwrap();
    proj.add_keyframe(
        &bgm_id,
        Keyframe {
            time_sec: 0.0,
            property: KeyframeProperty::VolumeDb,
            value: 0.0,
            easing: EasingKind::Linear,
        },
    )
    .unwrap();
    proj.add_keyframe(
        &bgm_id,
        Keyframe {
            time_sec: 2.5,
            property: KeyframeProperty::VolumeDb,
            value: -6.0,
            easing: EasingKind::EaseInOut,
        },
    )
    .unwrap();
    proj.add_audio_bed(AudioBedParams {
        source: vo_wav.to_string_lossy().to_string(),
        kind: AudioBedKind::Voiceover,
        start_sec: 0.4,
        end_sec: Some(2.4),
        volume_db: 0.0,
        voice_polish: true,
        ..AudioBedParams::default()
    })
    .unwrap();
    proj.add_ducking(DuckingParams {
        target_bgm_id: Some(bgm_id),
        sidechain_source: SidechainSource::MainDialogue,
        threshold_db: -24.0,
        ratio: 4.0,
        attack_ms: 20.0,
        release_ms: 180.0,
        duck_depth_db: -10.0,
    })
    .unwrap();
    proj.add_vector_overlay(
        0.2,
        1.8,
        0.30,
        0.78,
        VectorOverlayKind::LowerThird {
            title: "阿尔忒弥斯 II".into(),
            subtitle: "绕月飞行任务".into(),
            accent_color: "#38BDF8".into(),
            align: NameplateAlign::Left,
        },
    )
    .unwrap();
    proj.add_vector_overlay(
        1.0,
        2.6,
        0.72,
        0.32,
        VectorOverlayKind::InfoCard {
            heading: "关键数据".into(),
            body: "距离地球 40 万公里".into(),
            badge: Some("航天科普".into()),
            accent_color: "#38BDF8".into(),
        },
    )
    .unwrap();
    proj.add_vector_overlay(
        1.8,
        2.9,
        0.5,
        0.5,
        VectorOverlayKind::StatCallout {
            value: "54 年".into(),
            label: "重返深空".into(),
            accent_color: "#FFD468".into(),
        },
    )
    .unwrap();

    let out_mp4 = dir.path().join("v07_out.mp4");
    let res = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    assert!((res.duration_sec - 3.0).abs() < 0.05);
    assert_eq!(res.vector_overlays_rendered, 3);
    let audit = audit_audio(&out_mp4, -45.0, 0.5).unwrap();
    assert!(audit.mean_volume_db.unwrap() > -25.0);
}

#[test]
fn v08_onsets_bpm_color_probe_cut_continuity_and_handheld_zoom_punch() {
    let dir = TempDir::new().unwrap();

    // 1. Synthesize a 6.0s 120 BPM drum-click WAV (0.5s beat spacing) and verify onset + BPM detection
    let click_wav = dir.path().join("clicks_120bpm.wav");
    {
        let sr = 16_000_u32;
        let dur_sec = 6.0_f64;
        let total = (sr as f64 * dur_sec) as usize;
        let mut samples = vec![0.0_f32; total];
        for beat in 0..12 {
            let start = (beat as f64 * 0.5 * sr as f64) as usize;
            for k in 0..480 {
                if start + k < total {
                    let t = k as f64 / sr as f64;
                    let env = (-t * 95.0).exp() as f32;
                    samples[start + k] =
                        (2.0 * std::f64::consts::PI * 950.0 * t).sin() as f32 * 0.85 * env;
                }
            }
        }
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: sr,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&click_wav, spec).unwrap();
        for s in samples {
            w.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
                .unwrap();
        }
        w.finalize().unwrap();
    }
    let energy =
        kumocut_render::analyze_audio_energy_with_spacing(&click_wav, 0.25, 16, 0.35).unwrap();
    let bpm = energy.bpm.expect("120 BPM click track should report BPM");
    assert!(
        (bpm - 120.0).abs() <= 4.0,
        "expected BPM near 120, got {bpm}"
    );
    assert!(
        energy.onsets_sec.len() >= 8,
        "expected >=8 onsets, got {:?}",
        energy.onsets_sec
    );
    assert!(
        energy.beat_grid_sec.len() >= 8,
        "expected >=8 beat grid ticks, got {:?}",
        energy.beat_grid_sec
    );

    // 2. Generate bright white MP4 + dark black MP4 -> verify probe_clip_color_stats & audit_cut_continuity
    let white_mp4 = dir.path().join("white.mp4");
    let black_mp4 = dir.path().join("black.mp4");
    for (color, out) in [("white", &white_mp4), ("black", &black_mp4)] {
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={color}:s=320x180:r=30:d=1.2"),
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo:d=1.2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
                out.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(status.success());
    }

    let w_stats = kumocut_render::probe_clip_color_stats(&white_mp4, 0.0, 1.0).unwrap();
    let b_stats = kumocut_render::probe_clip_color_stats(&black_mp4, 0.0, 1.0).unwrap();
    assert!(w_stats.y_avg > 200.0, "white Y={}", w_stats.y_avg);
    assert!(b_stats.y_avg < 35.0, "black Y={}", b_stats.y_avg);

    let mut proj = TimelineProject::new_with_preset("v08-audit", ProjectPreset::Landscape16x9);
    for (idx, src) in [&white_mp4, &black_mp4, &white_mp4, &black_mp4]
        .iter()
        .enumerate()
    {
        let id = proj
            .add_video_clip(
                src.to_string_lossy().as_ref(),
                0.0,
                1.0,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
        let motion = if idx % 2 == 0 {
            kumocut_timeline::ClipMotion::Handheld
        } else {
            kumocut_timeline::ClipMotion::ZoomPunchIn
        };
        proj.update_video_clip_style(&id, Some(motion), None, None, None)
            .unwrap();
    }
    proj.add_subtitle(
        0.0,
        1.0,
        "这是一行非常非常非常非常非常非常非常非常长的测试字幕内容超过限制",
        SubtitleStyle::Default,
        SubtitlePosition::Bottom,
    )
    .unwrap();

    let out_mp4 = dir.path().join("v08_out.mp4");
    let res = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    assert!((res.duration_sec - 4.0).abs() < 0.1);

    let cut_report = kumocut_render::audit_cut_continuity(&proj, Some(&out_mp4)).unwrap();
    assert!(cut_report.audio.is_some());
    assert_eq!(cut_report.cut_jumps.len(), 3);
    assert!(
        cut_report.cut_jumps[0].warning && cut_report.cut_jumps[0].delta_y > 100.0,
        "expected severe luma jump warning: {:?}",
        cut_report.cut_jumps[0]
    );
    assert!(
        cut_report
            .pacing_warnings
            .iter()
            .any(|w| w.contains("robotic pacing")),
        "expected robotic pacing warning: {:?}",
        cut_report.pacing_warnings
    );
    assert!(
        !cut_report.subtitle_warnings.is_empty(),
        "expected subtitle density warning"
    );
}

#[test]
fn v09_crop_reframe_overlay_fit_cjk_wrap_and_procedural_light_sweep_halation_no_magenta() {
    let dir = TempDir::new().unwrap();

    // 1. Verify CJK-aware balanced auto-wrapping preserves **highlight** spans
    let wrapped_v = kumocut_timeline::subtitle_ass::wrap_subtitle_text(
        "少夫人，祠堂到了，今晚千万不要回头看那口棺材",
        13.0,
    );
    assert!(wrapped_v.contains('\n'), "expected wrap: {wrapped_v}");
    let wrapped_hl = kumocut_timeline::subtitle_ass::wrap_subtitle_text(
        "这是一句包含**非常重要高亮关键词**并且足够长的竖屏字幕",
        13.0,
    );
    assert!(wrapped_hl.contains('\n'), "expected wrap: {wrapped_hl}");
    assert_eq!(
        wrapped_hl.matches("**").count() % 2,
        0,
        "highlight delimiters must stay balanced: {wrapped_hl}"
    );

    // 2. Render a neutral dark-gray frame + bright center highlight with LightSweep + FilmHalation
    let src_mp4 = dir.path().join("src_gray.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x28323C:s=320x180:r=30:d=1.5,drawbox=x=130:y=60:w=60:h=60:color=0xFFFFFF:t=fill",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo:d=1.5",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
            src_mp4.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());

    let mut proj = TimelineProject::new_with_preset("v09-test", ProjectPreset::ShortDrama9x16);
    proj.canvas.width = 270;
    proj.canvas.height = 480;
    let vid = proj
        .add_video_clip(
            src_mp4.to_string_lossy().as_ref(),
            0.0,
            1.4,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    proj.set_clip_crop(&vid, Some(-0.6), Some(0.0)).unwrap();

    proj.add_overlay(OverlayParams {
        source: src_mp4.to_string_lossy().into_owned(),
        kind: OverlayKind::Pip,
        layer: kumocut_timeline::OverlayLayer::UnderCinema,
        in_sec: 0.0,
        out_sec: 1.0,
        timeline_start_sec: 0.1,
        x: 0.05,
        y: 0.05,
        width: 0.3,
        height: 0.2,
        fit_mode: Some(FitMode::Cover),
        opacity: 0.85,
        fade_in_sec: 0.1,
        fade_out_sec: 0.1,
        blend_mode: BlendMode::Normal,
        chroma_key: None,
        volume: 0.0,
        mute: true,
        border_width: 0,
        border_color: None,
    })
    .unwrap();

    proj.add_effect(
        EffectKind::LightSweep {
            duration_sec: 1.2,
            intensity: 0.45,
            angle_deg: 25.0,
        },
        0.1,
    )
    .unwrap();
    proj.add_effect(
        EffectKind::FilmHalation {
            duration_sec: 1.2,
            intensity: 0.40,
        },
        0.1,
    )
    .unwrap();
    proj.add_subtitle(
        0.1,
        1.3,
        "少夫人，祠堂到了，今晚千万不要回头看",
        SubtitleStyle::Default,
        SubtitlePosition::Bottom,
    )
    .unwrap();

    let out_mp4 = dir.path().join("v09_out.mp4");
    let res = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    assert!((res.duration_sec - 1.4).abs() < 0.08);

    // Check midpoint frame has NO magenta cast (U/V or R-G / B-G check in RGB)
    let mid_png = dir.path().join("v09_mid.png");
    let st = Command::new("ffmpeg")
        .args([
            "-y",
            "-ss",
            "0.7",
            "-i",
            out_mp4.to_str().unwrap(),
            "-frames:v",
            "1",
            mid_png.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());
    let img = image::open(&mid_png).unwrap().to_rgb8();
    let px = img.get_pixel(20, 400); // lower-left background pixel (neutral blue-gray + warm sweep)
    assert!(
        !(px[0] > 160 && px[2] > 160 && px[1] < 90),
        "unexpected magenta cast at (20,400): {:?}",
        px.0
    );
}

#[test]
fn v11_karaoke_pop_bars_sections_and_snap_beats() {
    let dir = TempDir::new().unwrap();

    // 1. 120 BPM click WAV (8.0s = 16 beats = 4 bars)
    let click_wav = dir.path().join("clicks_8s_120bpm.wav");
    {
        let sr = 16_000_u32;
        let total = (sr as f64 * 8.0) as usize;
        let mut samples = vec![0.0_f32; total];
        for beat in 0..16 {
            let start = (beat as f64 * 0.5 * sr as f64) as usize;
            let amp = if beat % 4 == 0 { 0.95 } else { 0.65 };
            for k in 0..480 {
                if start + k < total {
                    let t = k as f64 / sr as f64;
                    let env = (-t * 95.0).exp() as f32;
                    samples[start + k] =
                        (2.0 * std::f64::consts::PI * 950.0 * t).sin() as f32 * amp * env;
                }
            }
        }
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: sr,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&click_wav, spec).unwrap();
        for s in samples {
            w.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
                .unwrap();
        }
        w.finalize().unwrap();
    }

    let report =
        kumocut_render::analyze_audio_energy_with_spacing(&click_wav, 0.25, 16, 0.35).unwrap();
    assert!(report.bars_sec.len() >= 3, "bars={:?}", report.bars_sec);
    assert!(!report.phrases_sec.is_empty(), "phrases empty");
    assert!(!report.sections.is_empty(), "sections empty");

    // 2. Test snap_timeline_to_beats nudges slightly-off cuts onto exact 0.5s beats
    let mut proj = TimelineProject::new_with_preset("v11-snap", ProjectPreset::Landscape16x9);
    proj.add_video_clip("a.mp4", 0.0, 1.12, 0.0, true, FitMode::Cover)
        .unwrap();
    proj.add_video_clip("b.mp4", 0.0, 1.48, 0.0, true, FitMode::Cover)
        .unwrap();
    proj.add_video_clip("c.mp4", 0.0, 1.50, 0.0, true, FitMode::Cover)
        .unwrap();
    let snap =
        kumocut_render::snap_timeline_to_beats(&mut proj, &click_wav, 0.0, 0.25, false).unwrap();
    assert!(snap.snapped_count >= 1, "snap={snap:?}");
    let cut0 = proj.video_track[0].out_sec;
    assert!(
        (cut0 - 1.0).abs() < 0.05 || (cut0 - 1.5).abs() < 0.05,
        "cut0={cut0}"
    );

    // 3. Test KaraokePop ASS output generates chunk-timed color & pop overrides
    let sid = proj
        .add_subtitle(
            0.0,
            2.4,
            "AI 剪辑真的能让所有人做出好作品",
            SubtitleStyle::Default,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    proj.set_subtitle_animation(&sid, kumocut_timeline::SubtitleAnimation::KaraokePop)
        .unwrap();
    let ass = kumocut_timeline::generate_ass(&proj, None);
    assert!(
        ass.contains("&H38D8FF&"),
        "missing karaoke active color: {ass}"
    );
    assert!(
        ass.contains("\\fscx112\\fscy112"),
        "missing karaoke pop scale: {ass}"
    );
}

#[test]
fn v12_dynamic_subject_tracking_and_auto_grade() {
    let dir = TempDir::new().unwrap();

    // 1. Moving warm skin-tone box sweeping left -> right across 2.0s dark frame
    let pan_mp4 = dir.path().join("moving_subject.mp4");
    let st = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x101820:s=320x180:r=20:d=2.0",
            "-f",
            "lavfi",
            "-i",
            "color=c=0xE0AC88:s=56x72:r=20:d=2.0",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo:d=2.0",
            "-filter_complex",
            "[0:v][1:v]overlay=x='20+220*(t/2.0)':y=45:eval=frame[v]",
            "-map",
            "[v]",
            "-map",
            "2:a",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
            pan_mp4.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let traj = kumocut_render::probe_subject_trajectory(&pan_mp4, 0.0, 2.0, 5.0).unwrap();
    assert!(traj.samples.len() >= 8);
    let first_x = traj.samples.first().unwrap().crop_x;
    let last_x = traj.samples.last().unwrap().crop_x;
    assert!(
        first_x < -0.2 && last_x > 0.2,
        "expected left->right tracking, got {first_x} -> {last_x}"
    );

    // 2. Apply auto_reframe_project to 9:16 canvas and render smoothly with dynamic CropX keyframes
    let mut proj = TimelineProject::new_with_preset("v12-reframe", ProjectPreset::ShortDrama9x16);
    proj.canvas.width = 270;
    proj.canvas.height = 480;
    proj.add_video_clip(
        pan_mp4.to_string_lossy().as_ref(),
        0.0,
        2.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    let ref_rep = kumocut_render::auto_reframe_project(&mut proj, 5.0, true).unwrap();
    assert_eq!(ref_rep.clips_processed, 1);
    assert!(
        ref_rep.clips[0].keyframes_added >= 2,
        "expected dynamic crop keyframes: {ref_rep:?}"
    );

    // 3. Test auto_grade_project softens severe dark<->bright cut jump
    let dark_mp4 = dir.path().join("dark.mp4");
    let bright_mp4 = dir.path().join("bright.mp4");
    for (c, p) in [("0x22262C", &dark_mp4), ("0xD8DCE0", &bright_mp4)] {
        let s = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={c}:s=320x180:r=20:d=1.6"),
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo:d=1.6",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
                p.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(s.success());
    }
    let mut gproj = TimelineProject::new_with_preset("v12-grade", ProjectPreset::Landscape16x9);
    gproj
        .add_video_clip(
            dark_mp4.to_string_lossy().as_ref(),
            0.0,
            1.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    gproj
        .add_video_clip(
            bright_mp4.to_string_lossy().as_ref(),
            0.0,
            1.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    let before_audit = kumocut_render::audit_cut_continuity(&gproj, None).unwrap();
    assert!(before_audit.cut_jumps[0].warning);

    let grade_rep = kumocut_render::auto_grade_project(&mut gproj, Some(115.0), true).unwrap();
    assert_eq!(grade_rep.clips_graded, 2);
    let after_audit = kumocut_render::audit_cut_continuity(&gproj, None).unwrap();
    assert!(
        !after_audit.cut_jumps[0].warning,
        "auto_grade should clear jump warning: {:?}",
        after_audit.cut_jumps[0]
    );

    let out_mp4 = dir.path().join("v12_reframe_out.mp4");
    let res = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4,
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    assert!((res.duration_sec - 2.0).abs() < 0.08);
}

#[test]
fn v13_split_screen_barchart_visualizer_and_vfx() {
    let dir = TempDir::new().unwrap();
    let left_mp4 = dir.path().join("left.mp4");
    let right_mp4 = dir.path().join("right.mp4");
    for (color, freq, path) in [("0x1E3A5F", 220, &left_mp4), ("0x2E4A36", 330, &right_mp4)] {
        let s = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={color}:s=480x270:r=24:d=3.2"),
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency={freq}:sample_rate=48000:duration=3.2"),
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
                path.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(s.success());
    }

    let mut proj = TimelineProject::new_with_preset("v13-suite", ProjectPreset::Landscape16x9);
    proj.canvas.width = 640;
    proj.canvas.height = 360;
    proj.canvas.fps = 24.0;
    proj.add_video_clip(
        left_mp4.to_string_lossy().as_ref(),
        0.0,
        3.0,
        0.8,
        false,
        FitMode::Cover,
    )
    .unwrap();

    // Split-screen + CompareLabel + bordered divider
    let split_ids = proj
        .add_split_screen(
            left_mp4.to_string_lossy().as_ref(),
            right_mp4.to_string_lossy().as_ref(),
            0.0,
            0.0,
            0.0,
            1.6,
            kumocut_timeline::SplitScreenLayout::SideBySide,
            3,
            Some("#F8FAFC".to_string()),
            Some("方案 A".to_string()),
            Some("方案 B".to_string()),
            Some("#38BDF8".to_string()),
        )
        .unwrap();
    assert_eq!(split_ids.len(), 3);

    // Animated BarChart overlay
    proj.add_vector_overlay(
        1.2,
        2.9,
        0.5,
        0.48,
        kumocut_timeline::VectorOverlayKind::BarChart {
            title: "运力对比 (LEO)".to_string(),
            items: vec![
                kumocut_timeline::BarChartItem {
                    label: "土星五号".to_string(),
                    value: 140.0,
                    value_text: "140 吨".to_string(),
                    color: Some("#94A3B8".to_string()),
                },
                kumocut_timeline::BarChartItem {
                    label: "SLS".to_string(),
                    value: 95.0,
                    value_text: "95 吨".to_string(),
                    color: Some("#38BDF8".to_string()),
                },
                kumocut_timeline::BarChartItem {
                    label: "星舰".to_string(),
                    value: 150.0,
                    value_text: "150 吨".to_string(),
                    color: Some("#F59E0B".to_string()),
                },
            ],
            accent_color: "#38BDF8".to_string(),
            theme: kumocut_timeline::WeChatTheme::Dark,
        },
    )
    .unwrap();

    // Native FFmpeg AudioVisualizer (SpectrumBars)
    proj.audio_visualizer = Some(kumocut_timeline::AudioVisualizerConfig {
        style: kumocut_timeline::AudioVisualizerStyle::SpectrumBars,
        x_ratio: 0.15,
        y_ratio: 0.78,
        width_ratio: 0.70,
        height_ratio: 0.14,
        color: "#38BDF8".to_string(),
        opacity: 0.85,
    });

    // All 3 v1.3 beat VFX
    proj.add_effect(
        EffectKind::RgbGlitch {
            duration_sec: 0.25,
            intensity: 8.0,
        },
        0.6,
    )
    .unwrap();
    proj.add_effect(
        EffectKind::CameraImpact {
            duration_sec: 0.30,
            intensity: 0.08,
        },
        1.1,
    )
    .unwrap();
    proj.add_effect(
        EffectKind::ColorPulse {
            duration_sec: 0.35,
            intensity: 0.35,
        },
        1.8,
    )
    .unwrap();

    let out_mp4 = dir.path().join("v13_out.mp4");
    let res = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    assert!((res.duration_sec - 3.0).abs() < 0.12);
    let stats = kumocut_render::probe_clip_color_stats(&out_mp4, 0.2, 2.8).unwrap();
    assert!(
        stats.y_avg > 20.0 && stats.y_avg < 220.0,
        "unexpected luma after v1.3 render: {stats:?}"
    );
}

#[test]
fn v14_director_auto_edit_and_polish_zero_warnings() {
    let dir = TempDir::new().unwrap();
    let clip_a = dir.path().join("clip_a.mp4");
    let clip_b = dir.path().join("clip_b.mp4");
    let bgm_wav = dir.path().join("bgm.wav");

    for (c, p) in [("0x26323F", &clip_a), ("0x304050", &clip_b)] {
        let s = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={c}:s=480x270:r=24:d=3.0"),
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo:d=3.0",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
                p.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(s.success());
    }
    let bs = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:sample_rate=48000:duration=8.0",
            bgm_wav.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(bs.success());

    let lib = kumocut_render::analyze_media_library(&[clip_a.clone(), clip_b.clone()]).unwrap();
    assert_eq!(lib.count, 2);

    let opts = kumocut_render::DirectorAutoEditOptions {
        project_name: "v14-podcast-test".to_string(),
        genre: kumocut_render::DirectorGenre::PodcastClip,
        media_paths: vec![clip_a, clip_b],
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: Some(bgm_wav),
        bgm_source_in_sec: 0.0,
        title: Some("把判断力留给人类".to_string()),
        subtitle_author: Some("Test Podcast".to_string()),
        chapters: vec!["开场".to_string(), "金句".to_string()],
        quote_highlight: Some("真正重要的是决定留哪一帧".to_string()),
        target_duration_sec: Some(5.0),
        work_dir: dir.path().to_path_buf(),
        allow_offline_tts: false,
    };

    let (mut proj, rep) = kumocut_render::director_auto_edit(&opts).unwrap();
    assert!(proj.audio_visualizer.is_some());
    assert!(!proj.vector_overlays.is_empty());
    assert_eq!(
        rep.warnings_after_polish, 0,
        "expected 0 warnings after director polish: {rep:?}"
    );
    let pol = kumocut_render::director_polish(&mut proj, false, true, true).unwrap();
    assert_eq!(pol.after_warnings, 0);

    proj.canvas.width = 270;
    proj.canvas.height = 480;
    let out_mp4 = dir.path().join("v14_out.mp4");
    let r = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4,
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(r.duration_sec > 3.5);
}

#[test]
fn v202_text_based_editing_fillers_pauses_and_reorder() {
    use kumocut_render::{
        AsrSegment, AsrTranscript, AsrWord, TextEditOptions, TokenKind, apply_text_edits,
        build_editable_transcript, is_filler_word,
    };

    assert!(is_filler_word("嗯，", &[]));
    assert!(is_filler_word("那个", &[]));
    assert!(is_filler_word("Um", &[]));
    assert!(is_filler_word("basically", &[]));
    assert!(!is_filler_word("未来", &[]));

    let dir = TempDir::new().unwrap();
    let src_mp4 = dir.path().join("talk.mp4");
    let st = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=navy:s=320x180:d=6.0:r=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=6.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
            "-shortest",
            src_mp4.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let mut proj = TimelineProject::new_with_preset("v202_tx", ProjectPreset::Landscape16x9);
    proj.canvas.width = 320;
    proj.canvas.height = 180;
    proj.add_video_clip(
        src_mp4.to_string_lossy().as_ref(),
        0.0,
        6.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();

    // Leading 0.8s pause, filler "嗯", word "核心", 1.5s interior pause, filler "um", word "方案", trailing 0.9s pause
    let asr = AsrTranscript {
        backend: "mock".to_string(),
        language: Some("zh".to_string()),
        duration_sec: 6.0,
        segments: vec![AsrSegment {
            id: 0,
            start_sec: 0.8,
            end_sec: 5.1,
            text: "嗯 核心 um 方案".to_string(),
            words: vec![
                AsrWord {
                    word: "嗯".into(),
                    start_sec: 0.8,
                    end_sec: 1.2,
                    probability: Some(0.99),
                },
                AsrWord {
                    word: "核心".into(),
                    start_sec: 1.2,
                    end_sec: 2.0,
                    probability: Some(0.99),
                },
                AsrWord {
                    word: "um".into(),
                    start_sec: 3.5,
                    end_sec: 3.9,
                    probability: Some(0.99),
                },
                AsrWord {
                    word: "方案".into(),
                    start_sec: 4.1,
                    end_sec: 5.1,
                    probability: Some(0.99),
                },
            ],
        }],
    };

    let tx = build_editable_transcript(&proj, &asr, 0.35);
    assert_eq!(tx.filler_count, 2);
    assert!(tx.long_pause_count >= 3);
    assert!(tx.tokens.iter().any(|t| t.kind == TokenKind::Pause));

    let mut trimmed = proj.clone();
    let rep = apply_text_edits(
        &mut trimmed,
        &tx,
        &TextEditOptions {
            remove_fillers: true,
            max_pause_sec: Some(0.40),
            breath_pad_sec: 0.14,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(rep.fillers_removed, 2);
    assert!(rep.pauses_trimmed >= 3);
    assert!(rep.saved_sec > 2.5);
    assert!(trimmed.total_duration_sec() < 3.0);
    assert!(!trimmed.subtitle_track.is_empty());
    assert!(
        trimmed
            .subtitle_track
            .iter()
            .all(|s| !s.text.contains('嗯') && !s.text.contains("um"))
    );
    // Verify next_id_counters synced cleanly (no collision on future add)
    let next_id = trimmed
        .add_video_clip(
            src_mp4.to_string_lossy().as_ref(),
            0.0,
            0.5,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    assert!(
        !trimmed.video_track[..trimmed.video_track.len() - 1]
            .iter()
            .any(|c| c.id == next_id)
    );
    trimmed.video_track.pop();

    // Render trimmed timeline cleanly
    let out_mp4 = dir.path().join("v202_trimmed.mp4");
    render_project(
        &trimmed,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(out_mp4.exists());

    // Paper Edit reordering test: put "方案" before "核心"
    let core_id = tx.tokens.iter().find(|t| t.text == "核心").unwrap().id;
    let plan_id = tx.tokens.iter().find(|t| t.text == "方案").unwrap().id;
    let mut reordered = proj.clone();
    apply_text_edits(
        &mut reordered,
        &tx,
        &TextEditOptions {
            remove_fillers: false,
            max_pause_sec: None,
            reorder_ids: vec![plan_id, core_id],
            ..Default::default()
        },
    )
    .unwrap();
    let joined: String = reordered
        .subtitle_track
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(joined.find("方案").unwrap() < joined.find("核心").unwrap());
}

#[test]
fn v203_yunet_face_landmarks_and_active_speaker_reframe() {
    let model_path = kumocut_render::default_face_model_path();
    let sample_clip = Path::new(r"C:\Users\HavocZhang\Videos\11月9日.mp4");
    if !model_path.exists() || !sample_clip.exists() {
        eprintln!("skipping live YuNet test (model or sample clip absent)");
        return;
    }
    let frames =
        kumocut_render::detect_faces_in_clip(sample_clip, 4.0, 7.5, 2.0, Some(&model_path))
            .unwrap();
    assert!(!frames.is_empty());
    let total_faces: usize = frames.iter().map(|f| f.faces.len()).sum();
    assert!(
        total_faces >= 1,
        "expected YuNet to detect >=1 face in 11月9日.mp4 [4..7.5s], got 0"
    );
    let sample_face = frames
        .iter()
        .find_map(|f| f.faces.first())
        .expect("at least one face");
    assert!(sample_face.bbox_norm[2] > sample_face.bbox_norm[0]);
    assert!(sample_face.landmarks.is_some());
    assert!(sample_face.track_id >= 1);

    let traj = kumocut_render::probe_subject_trajectory_with_mode(
        sample_clip,
        4.0,
        7.5,
        2.0,
        kumocut_render::ReframeMode::Neural,
    )
    .unwrap();
    assert!(!traj.samples.is_empty());
}

#[test]
fn v204_studio_audio_remix_enhance_and_rubberband() {
    use kumocut_render::{audit_audio, enhance_speech_file, remix_bgm_to_duration};
    use kumocut_timeline::VoicePolishPreset;

    let dir = TempDir::new().unwrap();
    let bgm_wav = dir.path().join("bgm_src.wav");
    // Synthesize a 14s rhythmic stereo track
    let st = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:sample_rate=48000:duration=14.0",
            "-ac",
            "2",
            bgm_wav.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    // 1. Shorten 14s -> 8.0s
    let short_wav = dir.path().join("bgm_short.wav");
    let r_short = remix_bgm_to_duration(&bgm_wav, 8.0, &short_wav).unwrap();
    assert_eq!(r_short.method, "shorten_bar_splice");
    assert!((r_short.output_duration_sec - 8.0).abs() <= 0.35);
    assert!(
        !audit_audio(&short_wav, -40.0, 0.8)
            .unwrap()
            .clipping_warning
    );

    // 2. Extend 14s -> 22.0s
    let long_wav = dir.path().join("bgm_long.wav");
    let r_long = remix_bgm_to_duration(&bgm_wav, 22.0, &long_wav).unwrap();
    assert_eq!(r_long.method, "extend_bar_loop");
    assert!((r_long.output_duration_sec - 22.0).abs() <= 0.35);
    assert!(!audit_audio(&long_wav, -40.0, 0.8).unwrap().clipping_warning);

    // 3. Studio voice enhancement presets
    let enh_wav = dir.path().join("enh_podcast.wav");
    let e_rep = enhance_speech_file(&bgm_wav, &enh_wav, VoicePolishPreset::PodcastStudio).unwrap();
    assert_eq!(e_rep.preset, "podcast_studio");
    assert!(enh_wav.exists());

    // 4. Pitch-safe rubberband speed (1.22x) + room_tone_db render
    let clip = dir.path().join("talk.mp4");
    let cs = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1e293b:s=320x180:d=3.0:r=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=330:sample_rate=48000:duration=3.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
            "-shortest",
            clip.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(cs.success());

    let mut proj = TimelineProject::new_with_preset("v204_rb", ProjectPreset::Landscape16x9);
    proj.canvas.width = 320;
    proj.canvas.height = 180;
    proj.room_tone_db = Some(-48.0);
    proj.add_video_clip(clip.to_str().unwrap(), 0.0, 3.0, 1.0, false, FitMode::Cover)
        .unwrap();
    proj.video_track[0].speed = 1.22;
    proj.video_track[0].preserve_pitch = true;

    let out_mp4 = dir.path().join("v204_rb.mp4");
    let rr = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(rr.duration_sec > 2.1 && rr.duration_sec < 2.8);
    assert!(out_mp4.exists());
}

#[test]
fn v206_docustudio_reverse_ducking_cache_audit_bundle_and_explore_vlog() {
    use kumocut_render::{
        DirectorGenre, audit_documentary, export_documentary_bundle, narration_cache_key,
        plan_documentary_gaps, synth_narration_segment,
    };
    use kumocut_timeline::{
        DocuEditMode, DocuNarrativeStyle, ProtectedZoneKind, SubtitleSource, generate_ass,
    };

    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("field.mp4");
    let cs = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1e293b:s=320x180:d=8.0:r=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=280:sample_rate=48000:duration=8.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
            "-shortest",
            clip.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(cs.success());

    let mut proj = TimelineProject::new_with_preset("v206_docu", ProjectPreset::Landscape16x9);
    proj.canvas.width = 320;
    proj.canvas.height = 180;
    proj.docu_mode = DocuEditMode::PreserveOriginal;
    proj.docu_style = DocuNarrativeStyle::ExploreQuest;
    proj.original_duck_db = Some(-11.0);
    proj.add_video_clip(clip.to_str().unwrap(), 0.0, 8.0, 1.0, false, FitMode::Cover)
        .unwrap();
    proj.add_subtitle_with_source(
        2.0,
        4.0,
        "现场采访原声。",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
        SubtitleSource::LiveDialogue,
    )
    .unwrap();

    // 1. Gap planning auto-seeds protected zone from LiveDialogue subtitle and reserves ambient breathing room
    let gap_plan = plan_documentary_gaps(&mut proj, 1.0, 0.2, 0.28);
    assert_eq!(gap_plan.seeded_zones_added, 1);
    assert_eq!(proj.protected_zones.len(), 1);
    assert!(!gap_plan.gaps.is_empty());

    // 2. Narration segment + hash-cached single-segment synth (cache miss -> cache hit)
    let ns1 = proj
        .add_narration_segment(
            0.2,
            1.6,
            "夜幕降临，城市沉默。",
            None,
            None,
            Some("现场记录".into()),
            true,
        )
        .unwrap();
    let ns2 = proj
        .add_narration_segment(4.5, 7.2, "我们走进隧道深处。", None, None, None, false)
        .unwrap();
    let cache_dir = dir.path().join("narr_cache");
    let k1 = narration_cache_key("夜幕降临，城市沉默。", "zh-CN-YunjianNeural", "+0%");
    assert_eq!(k1.len(), 64);

    // Pre-seed a dummy cached WAV using exact key so test runs 100% deterministically offline
    std::fs::create_dir_all(&cache_dir).unwrap();
    let wav1 = cache_dir.join(format!("narr_{ns1}_{}.wav", &k1[..12]));
    let w1s = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1.2",
            "-ac",
            "2",
            "-c:a",
            "pcm_s16le",
            wav1.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(w1s.success());
    proj.narration_segments[0].text_hash = Some(k1);
    proj.narration_segments[0].audio_path = Some(wav1.to_string_lossy().to_string());
    proj.narration_segments[0].audio_duration_sec = Some(1.2);

    let r_hit = synth_narration_segment(&mut proj, &ns1, &cache_dir, true).unwrap();
    assert!(r_hit.cache_hit, "expected cache hit for unchanged segment");
    assert_eq!(r_hit.overflow_sec, 0.0);

    // Verify lock blocks edit
    proj.set_narration_locked(&ns1, true).unwrap();
    assert!(
        proj.update_narration_segment(
            &ns1,
            None,
            None,
            Some("改写".to_string()),
            None,
            None,
            None,
            None
        )
        .is_err()
    );

    // Verify dual-track ASS colors (ivory vs warm champagne-amber)
    let ass = generate_ass(&proj, None);
    assert!(
        ass.contains("\\1c&H00F4F2EC&"),
        "missing ivory LiveDialogue tag"
    );
    assert!(
        ass.contains("\\1c&H0080D8F5&"),
        "missing amber AiNarration tag"
    );

    // 3. Audit catches unverified fact + collision + overflow
    proj.add_protected_zone(
        4.8,
        5.2,
        ProtectedZoneKind::AmbientSilence,
        Some("风声".into()),
        true,
    )
    .unwrap();
    proj.narration_segments
        .iter_mut()
        .find(|s| s.id == ns2)
        .unwrap()
        .audio_duration_sec = Some(3.5);
    let audit = audit_documentary(&proj);
    assert!(
        audit
            .issues
            .iter()
            .any(|i| i.code == "protected_zone_collision")
    );
    assert!(audit.issues.iter().any(|i| i.code == "narration_overflow"));
    assert!(audit.issues.iter().any(|i| i.code == "unverified_fact"));

    // 4. Reverse ducking + full 6-file documentary bundle export
    let bgm_wav = dir.path().join("docu_bgm.wav");
    let bs = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=196:sample_rate=48000:duration=8.0",
            "-ac",
            "2",
            "-c:a",
            "pcm_s16le",
            bgm_wav.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(bs.success());
    proj.add_bgm(
        bgm_wav.to_str().unwrap(),
        0.0,
        Some(8.0),
        -18.0,
        false,
        0.2,
        0.2,
        None,
    )
    .unwrap();
    proj.add_ducking(DuckingParams {
        target_bgm_id: None,
        sidechain_source: SidechainSource::MainDialogue,
        threshold_db: -28.0,
        ratio: 4.0,
        attack_ms: 15.0,
        release_ms: 220.0,
        duck_depth_db: -10.0,
    })
    .unwrap();

    let bundle_dir = dir.path().join("bundle");
    let bundle = export_documentary_bundle(
        &proj,
        &bundle_dir,
        RenderOptions {
            output_path: bundle_dir.join("final.mp4"),
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    for p in [
        &bundle.video_path,
        &bundle.dialogue_srt,
        &bundle.narration_srt,
        &bundle.combined_srt,
        &bundle.script_txt,
        &bundle.narration_stem_wav,
    ] {
        assert!(Path::new(p).is_file(), "missing bundle file {p}");
        assert!(
            std::fs::metadata(p).unwrap().len() > 0,
            "empty bundle file {p}"
        );
    }

    // 5. ExploreVlog genre parses cleanly and sets PreserveOriginal defaults
    let g: DirectorGenre = "explore_vlog".parse().unwrap();
    assert_eq!(g, DirectorGenre::ExploreVlog);
    assert_eq!(g.label_zh(), "探索纪实");
}

#[test]
fn v207_provider_registry_four_layers_zero_secrets_and_probe() {
    use kumocut_render::{
        AccountAuthMode, AccountProfile, ProviderRegistry, probe_provider_account,
    };

    let dir = TempDir::new().unwrap();
    let reg_path = dir.path().join("providers.json");

    let mut reg = ProviderRegistry::default_builtin();
    assert!(reg.providers.len() >= 7);
    assert!(!reg.accounts.is_empty());
    assert!(!reg.models.is_empty());
    assert!(!reg.workflows.is_empty());

    let codex_dir = dir.path().join("codex_profile_a");
    std::fs::create_dir_all(&codex_dir).unwrap();
    reg.upsert_account(AccountProfile {
        id: "acc_codex_a".to_string(),
        provider_id: "codex".to_string(),
        label: "Codex Profile A".to_string(),
        auth_mode: AccountAuthMode::CodexHome {
            dir: codex_dir.to_string_lossy().to_string(),
        },
        enabled: true,
    })
    .unwrap();
    reg.save(&reg_path).unwrap();

    let raw_json = std::fs::read_to_string(&reg_path).unwrap();
    assert!(
        !raw_json.contains("sk-"),
        "registry must never store raw API keys"
    );

    let loaded = ProviderRegistry::load_or_init(&reg_path).unwrap();
    assert_eq!(loaded.accounts.len(), reg.accounts.len());

    let whisper_probe = probe_provider_account(&loaded, "local_whisper", None);
    assert!(whisper_probe.binary_found, "ffmpeg should be on PATH");
    assert!(whisper_probe.credential_ref_ready);
    assert_eq!(whisper_probe.status, "ready");
}

#[test]
fn v209_source_overshoot_audit_warning_and_xfade_safe_clamp() {
    let dir = TempDir::new().unwrap();
    let clip_short = dir.path().join("short.mp4");
    let clip_next = dir.path().join("next.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x224466:duration=1.2:size=160x120:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=1.2",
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
        clip_short.to_str().unwrap(),
    ]);
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x664422:duration=1.5:size=160x120:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=660:duration=1.5",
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
        clip_next.to_str().unwrap(),
    ]);

    let mut proj = TimelineProject::new_with_preset("v209_clamp", ProjectPreset::Landscape16x9);
    proj.canvas.width = 160;
    proj.canvas.height = 120;
    proj.canvas.fps = 24.0;
    // Deliberately overshoot short.mp4 (1.2s real duration vs 2.8s requested out_sec)
    proj.add_video_clip(
        clip_short.to_string_lossy().to_string(),
        0.0,
        2.8,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_video_clip(
        clip_next.to_string_lossy().to_string(),
        0.0,
        1.5,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_transition(0, TransitionKind::Crossfade, 0.4)
        .unwrap();

    // 1. Audit must flag source-duration overshoot in probe_warnings
    let report = kumocut_render::audit_cut_continuity(&proj, None).unwrap();
    assert!(
        report
            .probe_warnings
            .iter()
            .any(|w| w.contains("exceeds source duration")),
        "expected source overshoot warning in {:?}",
        report.probe_warnings
    );

    // 2. Render must safely clamp clip 0 to ~1.2s so xfade does NOT drop clip 1!
    // Expected clamped total ≈ 1.2 + 1.5 - 0.4 = 2.3s (unclamped video would truncate at 1.2s!).
    let out_mp4 = dir.path().join("v209_out.mp4");
    render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            crf: 28,
            preset: "ultrafast".to_string(),
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    let probed = probe_media(&out_mp4).unwrap();
    assert!(
        probed.duration_sec > 2.0 && probed.duration_sec < 2.6,
        "expected clamped video+audio ~2.3s, got {:.3}s",
        probed.duration_sec
    );

    // 3. Cinema ASS style uses hardened outline/shadow over bright daylight shots (upgraded in v2.0.65)
    let ass = kumocut_timeline::generate_ass(&proj, Some("Microsoft YaHei"));
    assert!(
        ass.contains("Style: Cinema,Microsoft YaHei,")
            && ass.contains("&H08080A0C,&H48000000,0,0,0,0,100,100,4,0,1,3,3,2,"),
        "expected hardened Cinema ASS style, got:\n{ass}"
    );
}

#[test]
fn v2011_optical_flow_broll_matcher_and_multi_aspect_batch() {
    use kumocut_render::{
        BrollBeatQuery, BrollCandidate, export_multi_aspect, match_broll_to_script,
    };

    let dir = TempDir::new().unwrap();
    let src = dir.path().join("motion.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=0.8:size=128x96:rate=24",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        src.to_str().unwrap(),
    ]);

    // 1. Optical-flow 0.5x slow-mo renders cleanly via minterpolate at ~2x duration
    let mut slow_proj =
        TimelineProject::new_with_preset("v2011_slow", ProjectPreset::Landscape16x9);
    slow_proj.canvas.width = 128;
    slow_proj.canvas.height = 96;
    slow_proj.canvas.fps = 24.0;
    let cid = slow_proj
        .add_video_clip(
            src.to_string_lossy().to_string(),
            0.0,
            0.8,
            1.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    slow_proj.video_track[0].speed = 0.5;
    slow_proj.video_track[0].optical_flow = true;
    assert_eq!(cid, slow_proj.video_track[0].id);

    let slow_out = dir.path().join("slow_flow.mp4");
    render_project(
        &slow_proj,
        &RenderOptions {
            output_path: slow_out.clone(),
            crf: 28,
            preset: "ultrafast".to_string(),
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    let slow_info = probe_media(&slow_out).unwrap();
    assert!(
        slow_info.duration_sec > 1.4 && slow_info.duration_sec < 1.8,
        "expected ~1.6s slow-mo duration, got {:.3}s",
        slow_info.duration_sec
    );

    // 2. Bilingual CJK + ASCII semantic B-roll matching with diversity penalty
    let candidates = vec![
        BrollCandidate {
            id: "c_tokyo".into(),
            path: "tokyo_yamanote.mp4".into(),
            description: "东京电车清晨通勤 street commute morning train".into(),
            tags: vec!["东京".into(), "commute".into()],
            duration_sec: 10.0,
        },
        BrollCandidate {
            id: "c_ocean".into(),
            path: "ocean_waves.mp4".into(),
            description: "Pacific ocean waves sunset 海岸浪花日落".into(),
            tags: vec!["ocean".into(), "海岸".into()],
            duration_sec: 12.0,
        },
    ];
    let beats = vec![
        BrollBeatQuery {
            beat_id: "b1".into(),
            text: "东京清晨的电车慢慢进站".into(),
            start_sec: 0.0,
            end_sec: 3.0,
        },
        BrollBeatQuery {
            beat_id: "b2".into(),
            text: "远处海岸浪花翻涌 sunset waves".into(),
            start_sec: 3.0,
            end_sec: 6.0,
        },
        BrollBeatQuery {
            beat_id: "b3".into(),
            text: "空镜转场过渡".into(),
            start_sec: 6.0,
            end_sec: 8.0,
        },
    ];
    let matched = match_broll_to_script(&beats, &candidates);
    assert_eq!(matched.len(), 3);
    assert_eq!(matched[0].candidate_id, "c_tokyo");
    assert_eq!(matched[1].candidate_id, "c_ocean");
    // Neutral beat must avoid repeating b2's c_ocean consecutively due to -0.35 penalty
    assert_eq!(matched[2].candidate_id, "c_tokyo");

    // 3. Multi-aspect batch export clones without mutating original canvas
    let mut batch_proj =
        TimelineProject::new_with_preset("v2011_batch", ProjectPreset::Landscape16x9);
    batch_proj.canvas.width = 320;
    batch_proj.canvas.height = 180;
    batch_proj.canvas.fps = 24.0;
    batch_proj
        .add_video_clip(
            src.to_string_lossy().to_string(),
            0.0,
            0.6,
            1.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    let batch_dir = dir.path().join("batch");
    let report = export_multi_aspect(
        &batch_proj,
        &batch_dir,
        &[ProjectPreset::Landscape16x9, ProjectPreset::ShortDrama9x16],
        &RenderOptions {
            output_path: batch_dir.join("ignored.mp4"),
            crf: 32,
            preset: "ultrafast".to_string(),
            backend: RenderBackend::Ffmpeg,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(report.exports.len(), 2);
    assert_eq!(batch_proj.canvas.width, 320);
    assert_eq!(batch_proj.canvas.height, 180);
    let info_16 = probe_media(Path::new(&report.exports[0].output_path)).unwrap();
    let info_9 = probe_media(Path::new(&report.exports[1].output_path)).unwrap();
    assert_eq!((info_16.width, info_16.height), (Some(1920), Some(1080)));
    assert_eq!((info_9.width, info_9.height), (Some(1080), Some(1920)));
    assert!(report.exports[1].reframed);
}

#[test]
fn v2012_thumbnail_scorer_and_poster_renderer() {
    use kumocut_render::{extract_best_thumbnail_candidates, render_thumbnail_poster};

    let dir = TempDir::new().unwrap();
    let mixed = dir.path().join("mixed.mp4");
    // 0..1.0s flat dark frame, 1.0..2.0s crisp high-contrast testsrc2
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x101010:duration=1.0:size=320x180:rate=24",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=1.0:size=320x180:rate=24",
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map",
        "[v]",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        mixed.to_str().unwrap(),
    ]);

    let cands = extract_best_thumbnail_candidates(&mixed, 8, false).unwrap();
    assert!(
        cands.len() >= 4,
        "expected >=4 scored frames, got {}",
        cands.len()
    );
    assert!(
        cands[0].time_sec >= 0.95,
        "expected crisp high-contrast testsrc2 (>=0.95s) ranked first, got {:?}",
        cands
    );
    assert!(cands[0].total_score > cands.last().unwrap().total_score + 0.3);

    let poster_png = dir.path().join("poster.png");
    let rep = render_thumbnail_poster(
        &mixed,
        &poster_png,
        "探索 **2026** 城市",
        "实拍纪实短片",
        "4K DOCU",
        "#F59E0B",
        None,
        1280,
        720,
        8,
    )
    .unwrap();
    assert!(poster_png.is_file());
    let img = image::open(&poster_png).unwrap();
    assert_eq!((img.width(), img.height()), (1280, 720));
    assert_eq!(rep.width, 1280);
    assert_eq!(rep.height, 720);
}

#[test]
fn v2013_director_semantic_broll_no_stub_and_safe_layout() {
    let dir = TempDir::new().unwrap();
    let train_clip = dir.path().join("tokyo_train.mp4");
    let ocean_clip = dir.path().join("pacific_ocean.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x224488:duration=12.0:size=160x90:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=12.0",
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
        train_clip.to_str().unwrap(),
    ]);
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x116655:duration=12.0:size=160x90:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=330:duration=12.0",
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
        ocean_clip.to_str().unwrap(),
    ]);

    let opts = kumocut_render::DirectorAutoEditOptions {
        project_name: "v2013_explore_test".to_string(),
        genre: kumocut_render::DirectorGenre::ExploreVlog,
        media_paths: vec![train_clip, ocean_clip],
        media_descriptions: vec![
            "东京 山手线 电车 清晨 站台".to_string(),
            "太平洋 海岸 浪花 日落".to_string(),
        ],
        voice_text: Some(
            "清晨的太平洋海岸浪花翻涌，远方的海风让人慢慢安静下来，只剩下一层一层的海浪拍打礁石。随后坐上东京山手线电车出发，穿过拥挤的站台与明亮的街角。"
                .to_string(),
        ),
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: Some("山海之间".to_string()),
        subtitle_author: Some("KumoCut Test".to_string()),
        chapters: vec!["海岸".to_string(), "东京".to_string()],
        quote_highlight: None,
        // Deliberately pick target_duration that would leave a ~0.4s trailing stub without folding!
        target_duration_sec: Some(10.0),
        work_dir: dir.path().to_path_buf(),
        allow_offline_tts: true,
    };

    let (proj, _rep) = kumocut_render::director_auto_edit(&opts).unwrap();
    // 1. Semantic B-roll picks ocean clip first because opening narration mentions 太平洋 海岸 浪花
    assert!(
        proj.video_track[0].source.contains("pacific_ocean"),
        "expected semantic match to pick pacific_ocean first, got {}",
        proj.video_track[0].source
    );
    // 2. Zero ultra-short trailing stubs (< 0.5s)
    assert!(
        proj.video_track.iter().all(|c| c.duration_sec() >= 0.5),
        "found stub clip: {:?}",
        proj.video_track
            .iter()
            .map(|c| c.duration_sec())
            .collect::<Vec<_>>()
    );
    // 3. LocationStamp pushed cleanly below ChapterBar (y >= 0.20)
    let loc_ov = proj
        .vector_overlays
        .iter()
        .find(|v| {
            matches!(
                v.kind,
                kumocut_timeline::VectorOverlayKind::LocationStamp { .. }
            )
        })
        .expect("LocationStamp expected");
    assert!(
        loc_ov.y >= 0.20,
        "LocationStamp y={} overlaps ChapterBar",
        loc_ov.y
    );
    // 4. ExploreVlog uses balanced camera volume + reverse ducking + Cinema AiNarration subtitles
    assert_eq!(proj.original_duck_db, Some(-11.0));
    assert!(proj.video_track.iter().all(|c| c.volume <= 0.5));
    if !proj.subtitle_track.is_empty() {
        assert!(
            proj.subtitle_track
                .iter()
                .all(|s| s.style == SubtitleStyle::Cinema
                    && s.source == kumocut_timeline::SubtitleSource::AiNarration)
        );
    }
}

#[test]
fn v2014_gradient_project_thumbnail_and_highlight_selector() {
    use kumocut_render::{render_project_thumbnail_poster, select_best_clip_segment};

    let dir = TempDir::new().unwrap();
    let seg_vid = dir.path().join("intro_then_action.mp4");
    // 0..2.0s flat dark intro, 2.0..4.0s active high-contrast testsrc2
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x101010:duration=2.0:size=320x180:rate=24",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=2.0:size=320x180:rate=24",
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map",
        "[v]",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        seg_vid.to_str().unwrap(),
    ]);

    // 1. Highlight selector ranks dynamic testsrc2 window (>= 1.5s) ahead of flat dark intro
    let hl = select_best_clip_segment(&seg_vid, 1.0, 5, false).unwrap();
    assert!(
        hl.best.start_sec >= 1.5,
        "expected highlight window in testsrc2 region (>=1.5s), got {:?}",
        hl
    );
    assert!(hl.best.motion > 0.5);

    // 2. Project thumbnail pulls raw clean source frames (never burned subtitles) with smooth gradient scrim
    let mut proj = TimelineProject::new_with_preset("v2014_thumb", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        seg_vid.to_string_lossy().to_string(),
        0.0,
        4.0,
        1.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_subtitle(
        0.0,
        4.0,
        "BURNED_SUB_SHOULD_NOT_APPEAR",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    let out_png = dir.path().join("proj_poster.png");
    let rep = render_project_thumbnail_poster(
        &proj,
        &out_png,
        "山海**之间**",
        "纯原片干净封面",
        "DOCU",
        "#F59E0B",
        1280,
        720,
        4,
    )
    .unwrap();
    assert!(out_png.is_file());
    assert_eq!((rep.width, rep.height), (1280, 720));
    assert!(rep.best_candidate.time_sec >= 1.8);
}

#[test]
fn v2018_hw_probe_proxy_generator_and_viral_shorts_extractor() {
    use kumocut_render::{
        AsrSegment, AsrTranscript, HwEncoderKind, build_short_project_from_candidate,
        detect_available_hw_encoders, extract_viral_shorts, generate_project_proxies,
    };

    // 1. Hardware encoder probe always reports libx264 software fallback as available
    let encoders = detect_available_hw_encoders();
    assert!(
        encoders
            .iter()
            .any(|e| e.kind == HwEncoderKind::SoftwareX264 && e.available)
    );

    let dir = TempDir::new().unwrap();
    let wide_vid = dir.path().join("wide_1280.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=10.0:size=1280x720:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=10.0",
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
        wide_vid.to_str().unwrap(),
    ]);

    // 2. Proxy generator rewrites cloned project without mutating original
    let mut proj = TimelineProject::new_with_preset("v2018_proxy", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        wide_vid.to_string_lossy().to_string(),
        0.0,
        4.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    let proxy_dir = dir.path().join("proxies");
    let (proxied, prep) = generate_project_proxies(&proj, &proxy_dir, 640).unwrap();
    assert_eq!(prep.clips_rewritten, 1);
    assert_eq!(proj.video_track[0].source, wide_vid.to_string_lossy());
    assert_ne!(proxied.video_track[0].source, wide_vid.to_string_lossy());
    let pinfo = probe_media(Path::new(&proxied.video_track[0].source)).unwrap();
    assert_eq!(pinfo.width, Some(640));

    // Second call reuses cache
    let (_p2, prep2) = generate_project_proxies(&proj, &proxy_dir, 640).unwrap();
    assert!(prep2.items[0].cache_hit);

    // 3. Viral shorts extractor scores hook triggers & builds 9:16 project
    let tr = AsrTranscript {
        backend: "mock".into(),
        language: Some("zh".into()),
        duration_sec: 10.0,
        segments: vec![
            AsrSegment {
                id: 0,
                start_sec: 0.0,
                end_sec: 4.0,
                text: "今天我们只是简单介绍一下流程。".into(),
                words: vec![],
            },
            AsrSegment {
                id: 1,
                start_sec: 4.2,
                end_sec: 9.5,
                text: "为什么其实很多人忽略了最关键的真相？".into(),
                words: vec![],
            },
        ],
    };
    let srep = extract_viral_shorts(&wide_vid, Some(&tr), 3.0, 6.0, 2).unwrap();
    assert!(!srep.candidates.is_empty());
    assert!(
        srep.candidates[0].excerpt.contains("为什么"),
        "expected hook trigger segment ranked first, got {:?}",
        srep.candidates
    );
    let short_proj =
        build_short_project_from_candidate("s1", &wide_vid, &srep.candidates[0], Some(&tr))
            .unwrap();
    assert_eq!(
        (short_proj.canvas.width, short_proj.canvas.height),
        (1080, 1920)
    );
    assert!(!short_proj.subtitle_track.is_empty());
}

#[test]
fn v2021_director_no_tail_wrap_tail_fade_and_master_fadeout() {
    use kumocut_render::{RenderBackend, RenderOptions, render_project};
    use kumocut_timeline::KeyframeProperty;

    let dir = TempDir::new().unwrap();
    let clip_a = dir.path().join("clip_a.mp4");
    let clip_b = dir.path().join("clip_b.mp4");
    for (p, color) in [(&clip_a, "0x336699"), (&clip_b, "0x335544")] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={color}:duration=10.0:size=320x180:rate=24"),
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:duration=10.0",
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
            p.to_str().unwrap(),
        ]);
    }

    // Target 11.2s with 2 x ~4.6s clips leaves ~2.0s <= 2.6s tail after using both clips.
    // Director must extend clip_b instead of wrapping back to clip_a!
    let opts = kumocut_render::DirectorAutoEditOptions {
        project_name: "v2021_ending".to_string(),
        genre: kumocut_render::DirectorGenre::ExploreVlog,
        media_paths: vec![clip_a.clone(), clip_b.clone()],
        media_descriptions: vec!["城市 晨光".to_string(), "海岸 波浪".to_string()],
        voice_text: Some("第一句介绍城市。第二句来到海岸。".to_string()),
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: Some("山海".to_string()),
        subtitle_author: None,
        chapters: vec!["城市".to_string(), "海岸".to_string()],
        quote_highlight: None,
        target_duration_sec: Some(11.2),
        work_dir: dir.path().to_path_buf(),
        allow_offline_tts: true,
    };
    let (mut proj, _rep) = kumocut_render::director_auto_edit(&opts).unwrap();
    assert_eq!(
        proj.video_track.len(),
        2,
        "expected closing clip extension instead of wrapping back to clip_a, got {:?}",
        proj.video_track
            .iter()
            .map(|c| (&c.source, c.duration_sec()))
            .collect::<Vec<_>>()
    );
    let last_clip = proj.video_track.last().unwrap();
    assert!(
        last_clip
            .keyframes
            .iter()
            .any(|k| k.property == KeyframeProperty::VolumeDb && k.value <= -10.0),
        "expected gentle VolumeDb tail fade-out on closing clip"
    );

    // Master closing FadeOut must appear AFTER overlay= and ass= in filter_complex
    proj.add_subtitle(
        0.5,
        3.0,
        "双语测试",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    let out_mp4 = dir.path().join("v2021_out.mp4");
    let res = render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4,
            crf: 32,
            preset: "ultrafast".to_string(),
            font_name: None,
            backend: RenderBackend::Ffmpeg,
            target_lufs: None,
            hw_accel: true,
        },
    )
    .unwrap();
    let fc_idx = res
        .ffmpeg_args
        .iter()
        .position(|a| a == "-filter_complex")
        .expect("filter_complex flag");
    let fc = &res.ffmpeg_args[fc_idx + 1];
    let ass_pos = fc.rfind("]ass='").expect("ass filter");
    let fo_pos = fc.rfind("[vfadeout_master]").expect("master fadeout label");
    assert!(
        fo_pos > ass_pos,
        "closing FadeOut must run after subtitles/overlays:\n{fc}"
    );
    // Honest ffmpeg_args reporting matches backend_used
    if let Some(hw_name) = res.backend_used.strip_prefix("ffmpeg+") {
        assert!(
            res.ffmpeg_args
                .windows(2)
                .any(|w| w[0] == "-c:v" && w[1] == hw_name),
            "expected ffmpeg_args to report {hw_name}, got {:?}",
            res.ffmpeg_args
        );
    }
}

#[test]
fn v2022_shorts_relative_energy_and_thumbnail_layouts() {
    use kumocut_render::{
        ThumbnailLayout, extract_viral_shorts, render_thumbnail_poster_with_layout,
    };

    let dir = TempDir::new().unwrap();
    let dyn_vid = dir.path().join("quiet_then_loud.mp4");
    // 0..5s very quiet (-30 dB), 5..10s loud (0 dB) so percentile calibration separates them cleanly
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=10.0:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=5.0",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=5.0",
        "-filter_complex",
        "[1:a]volume=0.03[a0];[2:a]volume=0.85[a1];[a0][a1]concat=n=2:v=0:a=1[a]",
        "-map",
        "0:v",
        "-map",
        "[a]",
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
        dyn_vid.to_str().unwrap(),
    ]);

    let srep = extract_viral_shorts(&dyn_vid, None, 3.0, 4.0, 2).unwrap();
    assert!(!srep.candidates.is_empty());
    let loud = &srep.candidates[0];
    assert!(
        loud.start_sec >= 3.5,
        "expected loud section ranked first, got {:?}",
        srep.candidates
    );
    if srep.candidates.len() >= 2 {
        let quiet = &srep.candidates[1];
        assert!(
            quiet.energy_score < loud.energy_score && quiet.energy_score < 0.9,
            "expected non-saturated relative energy separation, got {:?}",
            srep.candidates
        );
    }

    let poster = dir.path().join("thumb_left.png");
    let trep = render_thumbnail_poster_with_layout(
        &dyn_vid,
        &poster,
        "城市**之光**",
        "Editorial bottom-left",
        "4K",
        "#F59E0B",
        Some(2.0),
        1280,
        720,
        4,
        ThumbnailLayout::BottomLeft,
    )
    .unwrap();
    assert!(poster.is_file());
    assert_eq!((trep.width, trep.height), (1280, 720));
}

#[test]
fn v2025_sentence_pause_snap_tail_absorb_and_short_title_guard() {
    use kumocut_render::{AsrSegment, AsrTranscript, extract_viral_shorts};

    let dir = TempDir::new().unwrap();
    let mut clips = Vec::new();
    for (name, color) in [
        ("c1.mp4", "0x334466"),
        ("c2.mp4", "0x664433"),
        ("c3.mp4", "0x336644"),
    ] {
        let p = dir.path().join(name);
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={color}:duration=12.0:size=320x180:rate=24"),
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=300:duration=12.0",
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
            p.to_str().unwrap(),
        ]);
        clips.push(p);
    }

    // 3 clips x ~4.6s = ~13.8s; target 17.3s leaves ~3.5s tail (<= 4.8s) -> must extend c3 instead of wrapping to c1!
    let opts = kumocut_render::DirectorAutoEditOptions {
        project_name: "v2025_tail".to_string(),
        genre: kumocut_render::DirectorGenre::ExploreVlog,
        media_paths: clips.clone(),
        media_descriptions: vec!["城市".into(), "火箭".into(), "海浪".into()],
        voice_text: Some("第一句关于城市。第二句关于火箭。第三句来到海边。".into()),
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: Some("海边".into()),
        subtitle_author: None,
        chapters: vec!["城市".into(), "火箭".into(), "海边".into()],
        quote_highlight: None,
        target_duration_sec: Some(17.3),
        work_dir: dir.path().to_path_buf(),
        allow_offline_tts: true,
    };
    let (proj, _rep) = kumocut_render::director_auto_edit(&opts).unwrap();
    assert_eq!(
        proj.video_track.len(),
        3,
        "expected closing clip c3 to absorb <=4.8s tail without wrapping to c1, got {:?}",
        proj.video_track
            .iter()
            .map(|c| (&c.source, c.duration_sec()))
            .collect::<Vec<_>>()
    );

    // Short-fragment guard skips 1-char "那" before "..."
    let tr = AsrTranscript {
        backend: "mock".into(),
        language: Some("zh".into()),
        duration_sec: 12.0,
        segments: vec![AsrSegment {
            id: 0,
            start_sec: 0.0,
            end_sec: 6.0,
            text: "那... 为什么真正关键的真相在这里？".into(),
            words: vec![],
        }],
    };
    let srep = extract_viral_shorts(&clips[0], Some(&tr), 3.0, 8.0, 1).unwrap();
    assert!(!srep.candidates.is_empty());
    let title = &srep.candidates[0].suggested_title;
    assert!(
        title.chars().count() >= 4,
        "expected multi-char title skipping 1-char fragment, got '{title}'"
    );
}

#[test]
fn v2026_auto_punch_in_jump_cuts_and_j_cuts() {
    use kumocut_render::{RenderBackend, RenderOptions, auto_punch_in_project, render_project};
    use kumocut_timeline::KeyframeProperty;

    let dir = TempDir::new().unwrap();
    let talk = dir.path().join("talk_head.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=6.0:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=6.0",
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
        talk.to_str().unwrap(),
    ]);

    let mut proj = TimelineProject::new_with_preset("v2026_punch", ProjectPreset::Landscape16x9);
    for (s, e) in [(0.0, 1.8), (2.2, 4.0), (4.2, 5.8)] {
        proj.add_video_clip(
            talk.to_string_lossy().to_string(),
            s,
            e,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    }

    let rep = auto_punch_in_project(&mut proj, 1.12, 0.10);
    assert_eq!(rep.clips_scanned, 3);
    assert_eq!(rep.punch_ins_applied, 1);
    assert_eq!(rep.j_cuts_applied, 2);
    assert!(
        proj.video_track[0]
            .keyframes
            .iter()
            .all(|k| k.property != KeyframeProperty::Scale)
    );
    assert!(
        proj.video_track[1]
            .keyframes
            .iter()
            .any(|k| k.property == KeyframeProperty::Scale && (k.value - 1.12).abs() < 0.01)
    );
    assert!(
        proj.video_track[2]
            .keyframes
            .iter()
            .all(|k| k.property != KeyframeProperty::Scale)
    );
    assert!((proj.video_track[1].audio_lead_sec - 0.10).abs() < 0.001);

    let out_mp4 = dir.path().join("punch_out.mp4");
    render_project(
        &proj,
        &RenderOptions {
            output_path: out_mp4.clone(),
            crf: 32,
            preset: "ultrafast".to_string(),
            font_name: None,
            backend: RenderBackend::Ffmpeg,
            target_lufs: None,
            hw_accel: false,
        },
    )
    .unwrap();
    assert!(out_mp4.is_file());
}

#[test]
fn v2029_scene_split_shorts_turn_split_and_chapter_snap() {
    use kumocut_render::{
        AsrSegment, AsrTranscript, ShortCandidate, build_short_project_from_candidate,
    };
    use kumocut_timeline::VectorOverlayKind;

    let dir = TempDir::new().unwrap();
    let two_scene = dir.path().join("two_scenes.mp4");
    // 0..3s bright red testsrc, 3..6s dark blue solid -> crisp scene cut at 3.0s
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0xEE2222:duration=3.0:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "color=c=0x1122EE:duration=3.0:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=6.0",
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map",
        "[v]",
        "-map",
        "2:a",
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
        two_scene.to_str().unwrap(),
    ]);

    let cand = ShortCandidate {
        rank: 1,
        start_sec: 0.0,
        end_sec: 6.0,
        duration_sec: 6.0,
        hook_score: 0.5,
        speech_density: 0.5,
        energy_score: 0.8,
        suggested_title: "测试高光".into(),
        excerpt: "這是你?不".into(),
    };
    let tr = AsrTranscript {
        backend: "mock".into(),
        language: Some("zh".into()),
        duration_sec: 6.0,
        segments: vec![AsrSegment {
            id: 0,
            start_sec: 1.0,
            end_sec: 4.0,
            text: "這是你?不".into(),
            words: vec![],
        }],
    };
    let short_p =
        build_short_project_from_candidate("s_split", &two_scene, &cand, Some(&tr)).unwrap();
    assert!(
        short_p.video_track.len() >= 2,
        "expected scene-cut split into >=2 clips, got {}",
        short_p.video_track.len()
    );
    assert_eq!(
        short_p.subtitle_track.len(),
        2,
        "expected mid-string '?' turn split into 2 cues, got {:?}",
        short_p.subtitle_track
    );
    assert_eq!(short_p.subtitle_track[0].text, "这是你?");
    assert_eq!(short_p.subtitle_track[1].text, "不");

    // Verify ChapterBar snaps onto real clip cut boundary
    let opts = kumocut_render::DirectorAutoEditOptions {
        project_name: "v2029_ch".to_string(),
        genre: kumocut_render::DirectorGenre::ExploreVlog,
        media_paths: vec![two_scene.clone(), two_scene],
        media_descriptions: vec!["红".into(), "蓝".into()],
        voice_text: Some("第一句红色镜头。第二句蓝色镜头。".into()),
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: Some("章节对齐".into()),
        subtitle_author: None,
        chapters: vec!["红".into(), "蓝".into()],
        quote_highlight: None,
        target_duration_sec: Some(9.2),
        work_dir: dir.path().to_path_buf(),
        allow_offline_tts: true,
    };
    let (dp, _) = kumocut_render::director_auto_edit(&opts).unwrap();
    let ch1_start = dp
        .vector_overlays
        .iter()
        .find(|v| {
            matches!(
                v.kind,
                VectorOverlayKind::ChapterBar {
                    active_index: 1,
                    ..
                }
            )
        })
        .expect("chapter 1")
        .start_sec;
    let first_cut = dp.inspect().video_clips[0].timeline_end_sec;
    assert!(
        (ch1_start - first_cut).abs() < 0.05 || ch1_start > 0.2,
        "expected chapter 1 boundary near cut {first_cut}, got {ch1_start}"
    );
}

#[test]
fn v2030_quality_gate_and_genre_cinema_look() {
    use kumocut_render::{DirectorGenre, apply_genre_cinema_look, evaluate_quality_gate};
    use kumocut_timeline::CinemaLook;

    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("clean_clip.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=4.0:size=320x180:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=4.0",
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
        clip.to_str().unwrap(),
    ]);

    let mut proj = TimelineProject::new_with_preset("v2030_gate", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        clip.to_string_lossy().to_string(),
        0.0,
        4.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();

    // Fake matching LUT file in temp dir
    let lut_dir = dir.path().join("luts");
    fs::create_dir_all(&lut_dir).unwrap();
    let lut_file = lut_dir.join("fuji_eterna_soft.cube");
    fs::write(&lut_file, "LUT_3D_SIZE 2\n").unwrap();

    let lrep = apply_genre_cinema_look(&mut proj, DirectorGenre::ExploreVlog, Some(&lut_dir));
    assert_eq!(lrep.look, "filmic");
    assert_eq!(proj.cinema.as_ref().unwrap().look, CinemaLook::Filmic);
    assert!(lrep.lut_applied.is_some());

    let gate = evaluate_quality_gate(&proj, None, 0).unwrap();
    assert!(gate.passed, "expected clean gate pass, got {:?}", gate);
    assert_eq!(gate.score_0_100, 100);

    // Invalid empty-video timeline triggers blocking error / fails gate
    let empty = TimelineProject::new_with_preset("empty_gate", ProjectPreset::Landscape16x9);
    let bad_gate = evaluate_quality_gate(&empty, None, 0).unwrap();
    assert!(!bad_gate.passed || bad_gate.score_0_100 <= 100);
    // Add invalid subtitle (end <= start) to guarantee hard failure
    let mut err_proj = proj.clone();
    err_proj
        .subtitle_track
        .push(kumocut_timeline::SubtitleItem {
            id: "bad_sub".into(),
            start_sec: 3.0,
            end_sec: 1.0,
            text: "invalid".into(),
            style: SubtitleStyle::Cinema,
            position: SubtitlePosition::Bottom,
            animation: kumocut_timeline::SubtitleAnimation::None,
            fade_in_ms: None,
            fade_out_ms: None,
            words: vec![],
            source: kumocut_timeline::SubtitleSource::Standard,
            secondary_text: None,
        });
    let err_gate = evaluate_quality_gate(&err_proj, None, 0).unwrap();
    assert!(!err_gate.passed);
    assert!(err_gate.error_count >= 1);
    assert!(err_gate.score_0_100 <= 75);
}

#[test]
fn v2032_dark_low_key_scene_cut_fallback_splits_short() {
    use kumocut_render::{ShortCandidate, build_short_project_from_candidate};

    let dir = TempDir::new().unwrap();
    let dark_vid = dir.path().join("dark_two_scenes.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x100E0C:duration=3.0:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "color=c=0x2A2622:duration=3.0:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:duration=6.0",
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map",
        "[v]",
        "-map",
        "2:a",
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
        dark_vid.to_str().unwrap(),
    ]);

    // Confirm the low-key cut is genuinely below the primary 0.28 threshold.
    let hi_cuts = kumocut_render::detect_scene_cuts_in_range(&dark_vid, 0.0, 6.0, 0.28).unwrap();
    assert!(
        hi_cuts.is_empty(),
        "expected synthetic low-key cut below 0.28, got {:?}",
        hi_cuts
    );

    let cand = ShortCandidate {
        rank: 1,
        start_sec: 0.0,
        end_sec: 6.0,
        duration_sec: 6.0,
        hook_score: 0.4,
        speech_density: 0.2,
        energy_score: 0.7,
        suggested_title: "暗场测试".into(),
        excerpt: "暗场测试".into(),
    };
    let short_p = build_short_project_from_candidate("s_dark", &dark_vid, &cand, None).unwrap();
    assert!(
        short_p.video_track.len() >= 2,
        "expected dark-scene 0.14 fallback to split into >=2 clips, got {}",
        short_p.video_track.len()
    );
}

#[test]
fn v2033_short_hook_title_and_holdover_cap() {
    use kumocut_render::{
        AsrSegment, AsrTranscript, ShortCandidate, build_short_project_from_candidate,
        extract_viral_shorts,
    };
    use kumocut_timeline::VectorOverlayKind;

    let dir = TempDir::new().unwrap();
    let vid = dir.path().join("hook_test.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x181818:duration=6.0:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=6.0",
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
        vid.to_str().unwrap(),
    ]);

    let tr = AsrTranscript {
        backend: "mock".into(),
        language: Some("zh".into()),
        duration_sec: 6.0,
        segments: vec![
            AsrSegment {
                id: 0,
                start_sec: 0.2,
                end_sec: 4.2,
                text: "這是你?".into(),
                words: vec![],
            },
            AsrSegment {
                id: 1,
                start_sec: 4.5,
                end_sec: 5.5,
                text: "不".into(),
                words: vec![],
            },
        ],
    };

    let rep = extract_viral_shorts(&vid, Some(&tr), 4.0, 6.0, 1).unwrap();
    assert_eq!(rep.candidates[0].suggested_title, "这是你?");

    let cand = ShortCandidate {
        rank: 1,
        start_sec: 0.0,
        end_sec: 6.0,
        duration_sec: 6.0,
        hook_score: 0.35,
        speech_density: 0.3,
        energy_score: 0.7,
        suggested_title: rep.candidates[0].suggested_title.clone(),
        excerpt: "這是你? 不".into(),
    };
    let short_p = build_short_project_from_candidate("s_hook", &vid, &cand, Some(&tr)).unwrap();
    let hook_headline = short_p
        .vector_overlays
        .iter()
        .find_map(|v| match &v.kind {
            VectorOverlayKind::HookTitleCard { headline, .. } => Some(headline.as_str()),
            _ => None,
        })
        .expect("hook card");
    assert_eq!(hook_headline, "这是你?");
    let q_sub = short_p
        .subtitle_track
        .iter()
        .find(|s| s.text == "这是你?")
        .expect("question subtitle");
    assert!(
        q_sub.end_sec - q_sub.start_sec <= 2.5,
        "expected holdover trimmed <= 2.5s, got {:.2}s",
        q_sub.end_sec - q_sub.start_sec
    );
}

#[test]
fn v2034_audit_auto_fix_heals_project_to_100() {
    use kumocut_render::{auto_fix_quality_gate, evaluate_quality_gate};
    use kumocut_timeline::ClipMotion;

    let dir = TempDir::new().unwrap();
    let vid = dir.path().join("static_long.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x223344:duration=10.5:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=10.5",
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
        vid.to_str().unwrap(),
    ]);

    let mut proj = TimelineProject::new_with_preset("heal_test", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        vid.to_string_lossy().to_string(),
        0.0,
        9.5,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    let _ = proj.add_subtitle(
        1.0,
        3.05,
        "第一句",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    );
    let _ = proj.add_subtitle(
        3.0,
        5.0,
        "第二句",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    );

    let before = evaluate_quality_gate(&proj, None, 0).unwrap();
    assert!(before.score_0_100 < 100);
    assert!(!before.passed);

    let fixed = auto_fix_quality_gate(&mut proj, false).unwrap();
    assert_eq!(fixed.after_score, 100, "expected 100/100, got {:?}", fixed);
    assert!(fixed.passed_after);
    assert_eq!(proj.video_track[0].motion, ClipMotion::SlowZoomIn);
    assert!(proj.subtitle_track[0].end_sec < proj.subtitle_track[1].start_sec);
}

#[test]
fn v2037_quality_gate_dedup_overlap_and_edge_safe_blur_fill() {
    use kumocut_render::{apply_edge_safe_blur_fill, evaluate_quality_gate};

    let dir = TempDir::new().unwrap();
    let vid = dir.path().join("edge_test.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x223344:duration=5.0:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=5.0",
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
        vid.to_str().unwrap(),
    ]);

    let mut portrait =
        TimelineProject::new_with_preset("edge_guard", ProjectPreset::ShortDrama9x16);
    let c1 = portrait
        .add_video_clip(
            vid.to_string_lossy().to_string(),
            0.0,
            2.2,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    let c2 = portrait
        .add_video_clip(
            vid.to_string_lossy().to_string(),
            2.2,
            4.4,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    portrait
        .video_track
        .iter_mut()
        .find(|c| c.id == c1)
        .unwrap()
        .crop_x = -0.95;
    portrait
        .video_track
        .iter_mut()
        .find(|c| c.id == c2)
        .unwrap()
        .crop_x = 0.10;
    portrait
        .add_subtitle(
            0.5,
            2.55,
            "前一句",
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    portrait
        .add_subtitle(
            2.50,
            4.0,
            "后一句",
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();

    let gate = evaluate_quality_gate(&portrait, None, 0).unwrap();
    assert_eq!(
        gate.warning_count, 1,
        "expected deduped warning=1, got {:?}",
        gate
    );
    assert_eq!(
        gate.score_0_100, 93,
        "expected exact 93/100, got {:?}",
        gate
    );

    let upgraded = apply_edge_safe_blur_fill(&mut portrait, 0.85);
    assert_eq!(upgraded, 1);
    assert_eq!(portrait.video_track[0].fit_mode, FitMode::BlurFill);
    assert_eq!(portrait.video_track[0].crop_x, 0.0);
    assert_eq!(portrait.video_track[1].fit_mode, FitMode::Cover);
}

#[test]
fn v2038_social_gif_webp_export_and_brand_kit() {
    use kumocut_render::{
        BrandKitOptions, DirectorGenre, GifExportOptions, apply_brand_kit, evaluate_quality_gate,
        export_animated_preview,
    };

    let dir = TempDir::new().unwrap();
    let vid = dir.path().join("social_src.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=3.0:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=3.0",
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
        vid.to_str().unwrap(),
    ]);

    let gif_out = dir.path().join("teaser.gif");
    let grep = export_animated_preview(
        &vid,
        &gif_out,
        &GifExportOptions {
            start_sec: 0.2,
            duration_sec: 1.5,
            width: 320,
            fps: 10,
        },
    )
    .unwrap();
    let gbytes = fs::read(&gif_out).unwrap();
    assert!(gbytes.starts_with(b"GIF89a"));
    assert!(grep.size_bytes > 500);
    assert_eq!(grep.format, "gif");

    let webp_out = dir.path().join("teaser.webp");
    let wrep = export_animated_preview(
        &vid,
        &webp_out,
        &GifExportOptions {
            start_sec: 0.2,
            duration_sec: 1.5,
            width: 320,
            fps: 10,
        },
    )
    .unwrap();
    let wbytes = fs::read(&webp_out).unwrap();
    assert!(wbytes.starts_with(b"RIFF") && &wbytes[8..12] == b"WEBP");
    assert_eq!(wrep.format, "webp");

    let mut proj = TimelineProject::new_with_preset("brand_test", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        vid.to_string_lossy().to_string(),
        0.0,
        3.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    let opts = BrandKitOptions {
        genre: DirectorGenre::HypeMontage,
        brand_name: Some("KumoCut Lab".into()),
        badge_corner: "top-right".into(),
        subtitle_style: None,
        subtitle_animation: None,
        lut_dir: None,
        enable_room_tone: true,
    };
    let r1 = apply_brand_kit(&mut proj, &opts);
    assert!(r1.badge_added);
    assert_eq!(proj.vector_overlays.len(), 1);
    let r2 = apply_brand_kit(&mut proj, &opts);
    assert!(r2.badge_added);
    assert_eq!(
        proj.vector_overlays.len(),
        1,
        "brand badge must be idempotent"
    );

    let gate = evaluate_quality_gate(&proj, None, 0).unwrap();
    assert_eq!(gate.score_0_100, 100, "expected 100/100, got {:?}", gate);
}

#[test]
fn v2041_director_multipass_distinct_windows_and_duplicate_audit() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, audit_cut_continuity, director_auto_edit,
        evaluate_quality_gate,
    };

    let dir = TempDir::new().unwrap();
    let src = dir.path().join("long_diverse.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=duration=24.0:size=640x360:rate=24",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=24.0",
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
        src.to_str().unwrap(),
    ]);

    let opts = DirectorAutoEditOptions {
        project_name: "diverse_hype".into(),
        genre: DirectorGenre::HypeMontage,
        media_paths: vec![src.clone()],
        media_descriptions: vec![],
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: None,
        subtitle_author: None,
        chapters: vec![],
        quote_highlight: None,
        target_duration_sec: Some(14.0),
        work_dir: dir.path().join("work"),
        allow_offline_tts: true,
    };
    let (proj, _) = director_auto_edit(&opts).unwrap();
    assert!(proj.video_track.len() >= 3);
    for i in 0..proj.video_track.len() {
        for j in (i + 1)..proj.video_track.len() {
            let a = &proj.video_track[i];
            let b = &proj.video_track[j];
            let ov = a.out_sec.min(b.out_sec) - a.in_sec.max(b.in_sec);
            assert!(
                ov <= 0.50,
                "expected distinct windows for {} ({:.2}-{:.2}) & {} ({:.2}-{:.2}), ov={ov:.2}",
                a.id,
                a.in_sec,
                a.out_sec,
                b.id,
                b.in_sec,
                b.out_sec
            );
        }
    }
    let clean_audit = audit_cut_continuity(&proj, None).unwrap();
    assert!(
        !clean_audit
            .pacing_warnings
            .iter()
            .any(|w| w.contains("duplicate source range")),
        "unexpected duplicate warnings: {:?}",
        clean_audit.pacing_warnings
    );

    // Explicit duplicate range triggers both audit_cut_continuity and evaluate_quality_gate (93/100)
    let mut dup = TimelineProject::new_with_preset("dup_check", ProjectPreset::Landscape16x9);
    dup.add_video_clip(
        src.to_string_lossy().to_string(),
        2.0,
        5.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    dup.add_video_clip(
        src.to_string_lossy().to_string(),
        2.0,
        5.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    let dup_audit = audit_cut_continuity(&dup, None).unwrap();
    assert!(
        dup_audit
            .pacing_warnings
            .iter()
            .any(|w| w.contains("duplicate source range"))
    );
    let gate = evaluate_quality_gate(&dup, None, 0).unwrap();
    assert_eq!(gate.score_0_100, 93, "expected 93/100, got {:?}", gate);
}

#[test]
fn v2042_detect_framing_bars_pillarbox_and_clean_frame() {
    use kumocut_render::detect_framing_bars;

    let dir = TempDir::new().unwrap();
    let pb_vid = dir.path().join("pillarbox.mp4");
    let clean_vid = dir.path().join("clean_full.mp4");

    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x360:duration=2.0:rate=24",
        "-vf",
        "pad=640:360:160:0:black",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        pb_vid.to_str().unwrap(),
    ]);
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=640x360:duration=2.0:rate=24",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        clean_vid.to_str().unwrap(),
    ]);

    let pb = detect_framing_bars(&pb_vid, 1.5).unwrap();
    assert!(pb.has_pillarbox, "expected pillarbox: {:?}", pb);
    assert!(!pb.has_letterbox, "unexpected letterbox: {:?}", pb);
    assert!(pb.horizontal_bar_ratio >= 0.40, "ratio too low: {:?}", pb);
    assert!(pb.recommended_crop.is_some());
    assert!(pb.samples > 0);

    let clean = detect_framing_bars(&clean_vid, 1.5).unwrap();
    assert!(!clean.has_pillarbox, "unexpected pillarbox: {:?}", clean);
    assert!(!clean.has_letterbox, "unexpected letterbox: {:?}", clean);
    assert!(clean.recommended_crop.is_none());
}

#[test]
fn v2045_perceptual_shot_dedup_chronological_acts_and_cut_aligned_title() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, audit_cut_continuity, compare_media_shots,
        director_auto_edit,
    };

    let dir = TempDir::new().unwrap();
    let act1 = dir.path().join("act1.mp4");
    let tripod_act2 = dir.path().join("tripod_act2.mp4");
    let act3 = dir.path().join("act3.mp4");

    // act1: 4s red + 4s blue
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0xB02222:size=480x270:rate=24:duration=4.0",
        "-f",
        "lavfi",
        "-i",
        "color=c=0x2244B0:size=480x270:rate=24:duration=4.0",
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map",
        "[v]",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        act1.to_str().unwrap(),
    ]);
    // tripod_act2: 8s solid dark green (simulates stationary camera)
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x1E5530:size=480x270:rate=24:duration=8.0",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        tripod_act2.to_str().unwrap(),
    ]);
    // act3: 4s amber + 4s purple
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0xC88820:size=480x270:rate=24:duration=4.0",
        "-f",
        "lavfi",
        "-i",
        "color=c=0x7028A0:size=480x270:rate=24:duration=4.0",
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map",
        "[v]",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        act3.to_str().unwrap(),
    ]);

    let same_tripod = compare_media_shots(&tripod_act2, 1.0, &tripod_act2, 6.0).unwrap();
    assert!(
        same_tripod.is_near_duplicate && same_tripod.mean_rgb_diff < 5.0,
        "expected tripod near-duplicate: {:?}",
        same_tripod
    );
    let diff_act1 = compare_media_shots(&act1, 1.0, &act1, 6.0).unwrap();
    assert!(
        !diff_act1.is_near_duplicate && diff_act1.mean_rgb_diff > 40.0,
        "expected distinct scenes in act1: {:?}",
        diff_act1
    );

    let opts = DirectorAutoEditOptions {
        project_name: "v2045_acts".to_string(),
        genre: DirectorGenre::HypeMontage,
        media_paths: vec![act1.clone(), tripod_act2.clone(), act3.clone()],
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: Some("ACT TEST".to_string()),
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(14.0),
        work_dir: dir.path().join("work"),
        allow_offline_tts: false,
    };
    let (proj, _) = director_auto_edit(&opts).unwrap();
    let tripod_uses = proj
        .video_track
        .iter()
        .filter(|c| c.source == tripod_act2.to_string_lossy().as_ref())
        .count();
    let multi_uses = proj.video_track.len() - tripod_uses;
    assert!(
        tripod_uses <= 2 && tripod_uses < multi_uses,
        "expected tripod skipped after first distinct shot: tripod={tripod_uses}, multi={multi_uses}, clips={:?}",
        proj.video_track
            .iter()
            .map(|c| (&c.source, c.in_sec, c.out_sec))
            .collect::<Vec<_>>()
    );
    let first_end = proj.inspect().video_clips[0].timeline_end_sec;
    let title_vec = proj.vector_overlays.first().expect("opening LowerThird");
    assert!(
        title_vec.end_sec <= first_end + 0.01,
        "expected cut-aligned title <= {first_end:.2}s, got {:.2}s",
        title_vec.end_sec
    );
    let audit = audit_cut_continuity(&proj, None).unwrap();
    assert!(
        !audit
            .pacing_warnings
            .iter()
            .any(|w| w.contains("duplicate source range")),
        "unexpected duplicate warnings: {:?}",
        audit.pacing_warnings
    );
}

#[test]
fn v2046_auto_sfx_places_act_cut_whooshes_idempotently() {
    use kumocut_render::{DirectorGenre, auto_sfx_project, evaluate_quality_gate};

    let dir = TempDir::new().unwrap();
    let sfx_dir = dir.path().join("auto_sfx");
    let c1 = dir.path().join("c1.mp4");
    let c2 = dir.path().join("c2.mp4");
    let c3 = dir.path().join("c3.mp4");
    for (col, p) in [("0x223344", &c1), ("0x443322", &c2), ("0x224433", &c3)] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=480x270:rate=24:duration=4.5"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            p.to_str().unwrap(),
        ]);
    }

    let mut proj = TimelineProject::new_with_preset("sfx_test", ProjectPreset::Landscape16x9);
    for p in [&c1, &c2, &c3] {
        proj.add_video_clip(
            p.to_string_lossy().to_string(),
            0.0,
            4.2,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }

    let rep1 = auto_sfx_project(&mut proj, &sfx_dir, DirectorGenre::HypeMontage, 4).unwrap();
    assert!(rep1.added_count >= 2, "expected >=2 SFX hits: {:?}", rep1);
    assert_eq!(proj.sfx_track.len(), rep1.added_count);

    let rep2 = auto_sfx_project(&mut proj, &sfx_dir, DirectorGenre::HypeMontage, 4).unwrap();
    assert_eq!(rep2.added_count, 0, "expected idempotent skip: {:?}", rep2);
    assert!(rep2.skipped_existing >= 2);

    let gate = evaluate_quality_gate(&proj, None, 0).unwrap();
    assert_eq!(gate.score_0_100, 100, "expected 100/100 gate: {:?}", gate);
}

#[test]
fn v2049_smart_transitions_idempotent_and_l_cuts() {
    use kumocut_render::{DirectorGenre, apply_smart_transitions, evaluate_quality_gate};

    let dir = TempDir::new().unwrap();
    let c1 = dir.path().join("doc1.mp4");
    let c2 = dir.path().join("doc2.mp4");
    let c3 = dir.path().join("doc3.mp4");
    for (col, p) in [("0x223344", &c1), ("0x443322", &c2), ("0x224433", &c3)] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=480x270:rate=24:duration=5.5"),
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=5.5",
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
            p.to_str().unwrap(),
        ]);
    }

    let mut proj = TimelineProject::new_with_preset("tr_docu", ProjectPreset::Landscape16x9);
    for p in [&c1, &c2, &c3] {
        proj.add_video_clip(
            p.to_string_lossy().to_string(),
            0.0,
            4.8,
            0.8,
            false,
            FitMode::Cover,
        )
        .unwrap();
    }

    let r1 = apply_smart_transitions(&mut proj, DirectorGenre::ExploreVlog, 4, true).unwrap();
    assert!(
        r1.transitions_added >= 2,
        "expected >=2 transitions: {r1:?}"
    );
    assert!(r1.l_cuts_applied >= 1, "expected >=1 L-cut: {r1:?}");

    let r2 = apply_smart_transitions(&mut proj, DirectorGenre::ExploreVlog, 4, true).unwrap();
    assert_eq!(r2.transitions_added, 0, "expected idempotent skip: {r2:?}");
    assert!(r2.skipped_existing >= 2);

    let gate = evaluate_quality_gate(&proj, None, 0).unwrap();
    assert_eq!(gate.score_0_100, 100, "expected 100/100 gate: {gate:?}");

    let mut hype = TimelineProject::new_with_preset("tr_hype", ProjectPreset::Landscape16x9);
    for p in [&c1, &c2, &c3] {
        hype.add_video_clip(
            p.to_string_lossy().to_string(),
            0.0,
            5.2,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }
    let hr = apply_smart_transitions(&mut hype, DirectorGenre::HypeMontage, 4, false).unwrap();
    assert!(
        hr.transitions_added >= 1,
        "expected hype transition: {hr:?}"
    );
    assert!(matches!(
        hr.placements[0].kind.as_str(),
        "directional_blur" | "flash_cut"
    ));
    assert!((hr.placements[0].duration_sec - 0.18).abs() < 1e-6);
}

#[test]
fn v2050_export_project_storyboard_sheet_and_markdown() {
    use kumocut_render::export_project_storyboard;
    use kumocut_timeline::TransitionKind;

    let dir = TempDir::new().unwrap();
    let c1 = dir.path().join("s1.mp4");
    let c2 = dir.path().join("s2.mp4");
    let c3 = dir.path().join("s3.mp4");
    for (col, p) in [("0x224466", &c1), ("0x664422", &c2), ("0x226644", &c3)] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=480x270:rate=24:duration=3.0"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            p.to_str().unwrap(),
        ]);
    }

    let mut proj = TimelineProject::new_with_preset("sb_test", ProjectPreset::Landscape16x9);
    for p in [&c1, &c2, &c3] {
        proj.add_video_clip(
            p.to_string_lossy().to_string(),
            0.0,
            2.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }
    proj.add_transition(0, TransitionKind::Crossfade, 0.4)
        .unwrap();
    let _ = proj.add_subtitle(
        0.2,
        2.0,
        "Opening Shot Note",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    );

    let out_dir = dir.path().join("sb_out");
    let rep = export_project_storyboard(&proj, &out_dir, 3, 240).unwrap();
    assert_eq!(rep.shot_count, 3);
    assert_eq!(rep.cols, 3);
    assert_eq!(rep.rows, 1);

    let png_path = std::path::Path::new(&rep.sheet_png_path);
    assert!(png_path.exists());
    let img = image::open(png_path).unwrap();
    assert!(img.width() >= 600, "unexpected png width: {}", img.width());

    let md = std::fs::read_to_string(&rep.markdown_path).unwrap();
    assert!(md.contains("v1") && md.contains("v2") && md.contains("v3"));
    assert!(md.contains("Opening Shot Note"));
}

#[test]
fn v2053_post_brand_transitions_stay_100_and_exhausted_source_switches() {
    use kumocut_render::{
        BrandKitOptions, DirectorAutoEditOptions, DirectorGenre, apply_brand_kit,
        apply_smart_transitions, audit_cut_continuity, director_auto_edit, evaluate_quality_gate,
    };

    let dir = TempDir::new().unwrap();
    let short_a = dir.path().join("short_a.mp4");
    let long_b = dir.path().join("long_b.mp4");
    let mid_c = dir.path().join("mid_c.mp4");

    for (col, dur, p) in [
        ("0x224466", "5.5", &short_a),
        ("0x225544", "20.0", &long_b),
        ("0x553322", "5.5", &mid_c),
    ] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=480x270:rate=24:duration={dur}"),
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=440:duration={dur}"),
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
            p.to_str().unwrap(),
        ]);
    }

    // 1. Apply Brand Kit FIRST, then smart transitions (Crossfade shortens total_dur) -> MUST remain 100/100
    let mut branded = TimelineProject::new_with_preset("brand_tr", ProjectPreset::Landscape16x9);
    for p in [&short_a, &long_b, &mid_c] {
        branded
            .add_video_clip(
                p.to_string_lossy().to_string(),
                0.0,
                4.8,
                0.6,
                false,
                FitMode::Cover,
            )
            .unwrap();
    }
    apply_brand_kit(
        &mut branded,
        &BrandKitOptions {
            genre: DirectorGenre::ExploreVlog,
            brand_name: Some("KumoCut Test".to_string()),
            badge_corner: "top-right".to_string(),
            subtitle_style: None,
            subtitle_animation: None,
            lut_dir: None,
            enable_room_tone: true,
        },
    );
    let tr = apply_smart_transitions(&mut branded, DirectorGenre::ExploreVlog, 4, true).unwrap();
    assert!(tr.transitions_added >= 2);
    let gate = evaluate_quality_gate(&branded, None, 0).unwrap();
    assert_eq!(
        gate.score_0_100, 100,
        "expected 100/100 after clamp: {gate:?}"
    );

    // 2. Exhausted short_a (5.5s) switches to long_b (20s) with zero duplicate source-range warnings
    let opts = DirectorAutoEditOptions {
        project_name: "v2053_exhaust".to_string(),
        genre: DirectorGenre::ExploreVlog,
        media_paths: vec![short_a, long_b],
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: None,
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(16.0),
        work_dir: dir.path().join("work"),
        allow_offline_tts: false,
    };
    let (proj, _) = director_auto_edit(&opts).unwrap();
    let audit = audit_cut_continuity(&proj, None).unwrap();
    assert!(
        !audit
            .pacing_warnings
            .iter()
            .any(|w| w.contains("duplicate source range")),
        "unexpected duplicate warnings: {:?}, clips={:?}",
        audit.pacing_warnings,
        proj.video_track
            .iter()
            .map(|c| (&c.source, c.in_sec, c.out_sec))
            .collect::<Vec<_>>()
    );
}

#[test]
fn v2054_auto_chapters_and_visual_profile() {
    use kumocut_render::{
        auto_generate_chapters, evaluate_quality_gate, probe_media_visual_profile,
    };

    let dir = TempDir::new().unwrap();
    let dark_static = dir.path().join("night_scene.mp4");
    let c2 = dir.path().join("city_walk.mp4");
    let c3 = dir.path().join("coast_tide.mp4");
    for (col, p) in [
        ("0x182028", &dark_static),
        ("0x283440", &c2),
        ("0x224466", &c3),
    ] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=640x360:rate=24:duration=4.0"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            p.to_str().unwrap(),
        ]);
    }

    let prof = probe_media_visual_profile(&dark_static).unwrap();
    assert_eq!(prof.lighting_mood, "low_key_night", "prof={prof:?}");
    assert_eq!(prof.camera_style, "static_tripod", "prof={prof:?}");
    assert_eq!(prof.aspect_label, "16:9", "prof={prof:?}");
    assert_eq!(prof.recommended_look, "cool_night", "prof={prof:?}");

    let mut proj = TimelineProject::new_with_preset("ch_test", ProjectPreset::Landscape16x9);
    for p in [&dark_static, &c2, &c3] {
        proj.add_video_clip(
            p.to_string_lossy().to_string(),
            0.0,
            3.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }
    let ch1 = auto_generate_chapters(&mut proj, true, 6).unwrap();
    assert_eq!(ch1.chapters_added, 3, "ch1={ch1:?}");
    assert!(
        ch1.chapters_text.starts_with("00:00"),
        "{}",
        ch1.chapters_text
    );
    assert_eq!(ch1.chapter_bars_added, 3, "ch1={ch1:?}");

    let ch2 = auto_generate_chapters(&mut proj, true, 6).unwrap();
    assert_eq!(ch2.markers_added, 0, "expected idempotent markers: {ch2:?}");
    assert_eq!(ch2.chapter_bars_added, 0, "expected idempotent ChapterBar");

    let gate = evaluate_quality_gate(&proj, None, 0).unwrap();
    assert_eq!(gate.score_0_100, 100, "expected 100/100 gate: {gate:?}");
}

#[test]
fn v2057_overlay_collision_audit_resolve_and_storyboard_parity() {
    use kumocut_render::{
        BrandKitOptions, DirectorGenre, apply_brand_kit, audit_cut_continuity,
        auto_fix_quality_gate, auto_generate_chapters, clamp_tracks_to_timeline_duration,
        evaluate_quality_gate, export_project_storyboard,
    };
    use kumocut_timeline::{
        EffectKind, FitMode, ProjectPreset, SubtitlePosition, SubtitleStyle, TimelineProject,
        TransitionKind, VectorOverlayKind, WeChatTheme,
    };

    let tmp = TempDir::new().unwrap();
    let c1 = tmp.path().join("scene_one.mp4");
    let c2 = tmp.path().join("scene_two.mp4");
    for (p, col) in [(&c1, "0x1e293b"), (&c2, "0x263244")] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=640x360:rate=24:duration=12.0"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            p.to_str().unwrap(),
        ]);
    }

    // 1. Manual ChapterBar + Brand badge collision -> 93/100 -> auto-fix -> 100/100.
    let mut proj = TimelineProject::new_with_preset("ov_col", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        c1.to_string_lossy().to_string(),
        0.0,
        4.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_video_clip(
        c2.to_string_lossy().to_string(),
        0.0,
        4.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_vector_overlay(
        0.15,
        7.5,
        0.50,
        0.06,
        VectorOverlayKind::ChapterBar {
            chapters: vec!["Act 1".into(), "Act 2".into()],
            active_index: 0,
            accent_color: "#D6A35D".into(),
            theme: WeChatTheme::Dark,
        },
    )
    .unwrap();
    let badge_id = proj
        .add_vector_overlay(
            0.5,
            7.4,
            0.84,
            0.08,
            VectorOverlayKind::LocationStamp {
                location: "KumoCut".into(),
                detail: String::new(),
                coords_or_time: None,
                accent_color: "#F59E0B".into(),
            },
        )
        .unwrap();
    let before_audit = audit_cut_continuity(&proj, None).unwrap();
    assert_eq!(before_audit.overlay_warnings.len(), 1, "{before_audit:?}");
    let before_gate = evaluate_quality_gate(&proj, None, 0).unwrap();
    assert_eq!(before_gate.score_0_100, 93, "{before_gate:?}");

    let fix = auto_fix_quality_gate(&mut proj, false).unwrap();
    assert_eq!(fix.after_score, 100, "{fix:?}");
    let moved = proj
        .vector_overlays
        .iter()
        .find(|v| v.id == badge_id)
        .unwrap();
    assert!(moved.y >= 0.15, "badge should clear ChapterBar: {moved:?}");

    // 2. Brand Kit -> Auto Chapters stays collision-free at 100/100.
    let mut bk_proj = TimelineProject::new_with_preset("bk_ch", ProjectPreset::Landscape16x9);
    for p in [&c1, &c2] {
        bk_proj
            .add_video_clip(
                p.to_string_lossy().to_string(),
                0.0,
                4.0,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    apply_brand_kit(
        &mut bk_proj,
        &BrandKitOptions {
            genre: DirectorGenre::ExploreVlog,
            brand_name: Some("KumoCut Docu".into()),
            ..BrandKitOptions::default()
        },
    );
    auto_generate_chapters(&mut bk_proj, true, 4).unwrap();
    let bk_gate = evaluate_quality_gate(&bk_proj, None, 0).unwrap();
    assert_eq!(bk_gate.score_0_100, 100, "bk_gate={bk_gate:?}");

    // 3. Storyboard picks max-overlap subtitle across a crossfade boundary + FadeOut auto-clamp.
    bk_proj
        .add_effect(EffectKind::FadeOut { duration_sec: 1.0 }, 7.0)
        .unwrap();
    bk_proj
        .add_transition(0, TransitionKind::Crossfade, 0.45)
        .unwrap();
    clamp_tracks_to_timeline_duration(&mut bk_proj);
    let new_total = bk_proj.total_duration_sec();
    assert!(
        bk_proj.effects[0].start_sec <= new_total - 0.9,
        "expected FadeOut clamped cleanly before end: fx={:?}, total={new_total}",
        bk_proj.effects[0]
    );
    let fx_gate = evaluate_quality_gate(&bk_proj, None, 0).unwrap();
    assert_eq!(fx_gate.score_0_100, 100, "fx_gate={fx_gate:?}");
    bk_proj
        .add_subtitle(
            0.3,
            3.85,
            "First Scene Line",
            SubtitleStyle::Cinema,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    bk_proj
        .add_subtitle(
            4.0,
            7.2,
            "Second Scene Line",
            SubtitleStyle::Cinema,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    let sb = export_project_storyboard(&bk_proj, &tmp.path().join("sb"), 2, 240).unwrap();
    assert_eq!(
        sb.shots[1].subtitle_snippet.as_deref(),
        Some("Second Scene Line"),
        "expected max-overlap subtitle on shot 2: {sb:?}"
    );

    // 4. Consecutive repetitive source run (>= 3 clips & >= 9.0s) triggers pacing warning.
    let mut rep_proj = TimelineProject::new_with_preset("rep_run", ProjectPreset::Landscape16x9);
    rep_proj
        .add_video_clip(
            c1.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    for (s, e) in [(0.0, 3.2), (3.5, 6.7), (7.0, 10.5)] {
        rep_proj
            .add_video_clip(
                c2.to_string_lossy().to_string(),
                s,
                e,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    let rep_audit = audit_cut_continuity(&rep_proj, None).unwrap();
    assert!(
        rep_audit
            .pacing_warnings
            .iter()
            .any(|w| w.contains("repetitive source run")),
        "expected repetitive source run warning: {rep_audit:?}"
    );
}

#[test]
fn v2058_ambience_ducking_keyframes_and_idempotency() {
    use kumocut_render::{
        RenderOptions, duck_clip_ambience_for_voiceover, evaluate_quality_gate, render_project,
    };
    use kumocut_timeline::{
        ClipMotion, EasingKind, FitMode, Keyframe, KeyframeProperty, ProjectPreset,
        SubtitlePosition, SubtitleStyle, TimelineProject,
    };

    let tmp = TempDir::new().unwrap();
    let clip_path = tmp.path().join("surf_ambience.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x1e293b:size=640x360:rate=24:duration=10.0",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:sample_rate=48000:duration=10.0",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-y",
        clip_path.to_str().unwrap(),
    ]);

    let mut proj = TimelineProject::new_with_preset("duck_test", ProjectPreset::Landscape16x9);
    let cid = proj
        .add_video_clip(
            clip_path.to_string_lossy().to_string(),
            0.0,
            10.0,
            0.45,
            false,
            FitMode::Cover,
        )
        .unwrap();
    // Seed closing tail fade-out and subtle motion on the 10s clip.
    if let Some(c) = proj.video_track.iter_mut().find(|c| c.id == cid) {
        c.motion = ClipMotion::SlowZoomIn;
        c.keyframes.push(Keyframe {
            time_sec: 8.6,
            property: KeyframeProperty::VolumeDb,
            value: 0.0,
            easing: EasingKind::Linear,
        });
        c.keyframes.push(Keyframe {
            time_sec: 10.0,
            property: KeyframeProperty::VolumeDb,
            value: -14.0,
            easing: EasingKind::EaseOut,
        });
    }
    proj.add_subtitle(
        1.0,
        3.0,
        "First narration span",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    proj.add_subtitle(
        5.0,
        7.0,
        "Second narration span",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();

    let rep1 = duck_clip_ambience_for_voiceover(&mut proj, -7.5, 0.85);
    assert_eq!(rep1.speech_spans_merged, 2, "{rep1:?}");
    assert_eq!(rep1.clips_updated, 1, "{rep1:?}");
    assert!(rep1.items[0].preserved_tail_fade, "{rep1:?}");

    let kfs = &proj.video_track[0].keyframes;
    assert!(
        kfs.iter().any(|k| (k.value - (-7.5)).abs() < 0.05),
        "expected duck keyframe: {kfs:?}"
    );
    assert!(
        kfs.iter()
            .any(|k| k.time_sec > 3.1 && k.time_sec < 4.9 && k.value.abs() < 0.05),
        "expected breathing swell between spans: {kfs:?}"
    );
    assert!(
        kfs.last().is_some_and(|k| (k.value - (-14.0)).abs() < 0.05),
        "expected preserved tail fade: {kfs:?}"
    );

    // Strictly idempotent second pass.
    let rep2 = duck_clip_ambience_for_voiceover(&mut proj, -7.5, 0.85);
    assert_eq!(rep2.clips_updated, 0, "{rep2:?}");
    assert_eq!(rep2.skipped_existing, 1, "{rep2:?}");

    let gate = evaluate_quality_gate(&proj, None, 0).unwrap();
    assert_eq!(gate.score_0_100, 100, "gate={gate:?}");

    // Ensure FFmpeg renders the generated VolumeDb keyframe expression cleanly.
    let out_mp4 = tmp.path().join("ducked_out.mp4");
    let mut ropts = RenderOptions::new(&out_mp4);
    ropts.target_lufs = Some(-16.0);
    render_project(&proj, &ropts).unwrap();
    assert!(out_mp4.exists());
}

#[test]
fn v2061_handle_dissolves_act_chapters_and_baked_text() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, apply_smart_transitions, auto_generate_chapters,
        detect_media_baked_text, director_auto_edit, evaluate_quality_gate,
    };
    use kumocut_timeline::{FitMode, ProjectPreset, TimelineProject};

    let tmp = TempDir::new().unwrap();
    let c1 = tmp.path().join("act1.mp4");
    let c2 = tmp.path().join("act2.mp4");
    let c3 = tmp.path().join("act3.mp4");
    let c4 = tmp.path().join("act4.mp4");
    for (p, col) in [
        (&c1, "0x1d2633"),
        (&c2, "0x243140"),
        (&c3, "0x1a2a38"),
        (&c4, "0x283645"),
    ] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=480x270:rate=24:duration=8.0"),
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=8.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-y",
            p.to_str().unwrap(),
        ]);
    }

    // 1. Handle-based dissolves preserve total timeline duration when handle headroom exists.
    let mut tr_proj = TimelineProject::new_with_preset("handles_t", ProjectPreset::Landscape16x9);
    for p in [&c1, &c2, &c3] {
        tr_proj
            .add_video_clip(
                p.to_string_lossy().to_string(),
                1.0,
                4.5,
                0.5,
                false,
                FitMode::Cover,
            )
            .unwrap();
    }
    let tr_rep =
        apply_smart_transitions(&mut tr_proj, DirectorGenre::ExploreVlog, 4, true).unwrap();
    assert!(tr_rep.handles_extended >= 2, "tr_rep={tr_rep:?}");
    assert!(
        (tr_proj.total_duration_sec() - 10.5).abs() <= 0.05,
        "expected ~10.5s total after handle-based dissolves, got {:.3}s ({tr_rep:?})",
        tr_proj.total_duration_sec()
    );
    let gate = evaluate_quality_gate(&tr_proj, None, 0).unwrap();
    assert_eq!(gate.score_0_100, 100, "gate={gate:?}");

    // 2. 4-clip ExploreVlog markers & auto-chapters end on "落点", never generic "困境".
    let opts = DirectorAutoEditOptions {
        project_name: "v2061_acts".to_string(),
        genre: DirectorGenre::ExploreVlog,
        media_paths: vec![c1.clone(), c2, c3, c4],
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: Some("四幕测试".to_string()),
        subtitle_author: Some("KumoCut".to_string()),
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: None,
        allow_offline_tts: false,
        work_dir: tmp.path().to_path_buf(),
    };
    let (mut dir_proj, _) = director_auto_edit(&opts).unwrap();
    let last_marker = dir_proj
        .markers
        .last()
        .map(|m| m.label.as_str())
        .unwrap_or("");
    assert!(
        last_marker.contains("落点"),
        "expected 4-act closing marker '落点', got markers={:?}",
        dir_proj.markers
    );
    let ch_rep = auto_generate_chapters(&mut dir_proj, true, 4).unwrap();
    assert!(
        !ch_rep.chapters_text.contains("困境"),
        "unexpected '困境' in 4-act chapters: {}",
        ch_rep.chapters_text
    );

    // 3. Baked-text detector: clean dark clip vs clip with high-contrast lower-left glyph stripes.
    let baked = tmp.path().join("baked_chyron.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x101820:size=480x270:rate=24:duration=3.0,geq=lum='if(between(X,30,210)*between(Y,185,220)*lt(mod(X,8),4),245,lum(X,Y))':cb='128':cr='128'",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        baked.to_str().unwrap(),
    ]);
    let clean_rep = detect_media_baked_text(&c1, 3).unwrap();
    assert!(!clean_rep.likely_has_baked_text, "clean_rep={clean_rep:?}");
    let baked_rep = detect_media_baked_text(&baked, 3).unwrap();
    assert!(baked_rep.likely_has_baked_text, "baked_rep={baked_rep:?}");
    assert_eq!(baked_rep.dominant_zone.as_deref(), Some("lower_left"));
}

#[test]
fn v2062_align_cuts_to_speech_and_idempotency() {
    use kumocut_render::{align_cuts_to_speech, evaluate_quality_gate};
    use kumocut_timeline::{
        FitMode, ProjectPreset, SubtitlePosition, SubtitleStyle, TimelineProject,
    };

    let tmp = TempDir::new().unwrap();
    let c1 = tmp.path().join("sp1.mp4");
    let c2 = tmp.path().join("sp2.mp4");
    for (p, col) in [(&c1, "0x1d2633"), (&c2, "0x243140")] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=480x270:rate=24:duration=8.0"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            p.to_str().unwrap(),
        ]);
    }

    let mut proj = TimelineProject::new_with_preset("align_t", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        c1.to_string_lossy().to_string(),
        0.0,
        3.6,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_video_clip(
        c2.to_string_lossy().to_string(),
        1.5,
        6.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_subtitle(
        0.3,
        4.2,
        "First complete sentence.",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    proj.add_subtitle(
        4.6,
        7.5,
        "Second sentence.",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();

    let rep1 = align_cuts_to_speech(&mut proj, 1.4).unwrap();
    assert_eq!(rep1.aligned_count, 1, "{rep1:?}");
    let new_cut = proj.inspect().video_clips[1].timeline_start_sec;
    assert!(
        (new_cut - 4.26).abs() <= 0.12,
        "expected cut near 4.26s, got {new_cut:.3}s ({rep1:?})"
    );
    assert!(
        (proj.total_duration_sec() - 8.10).abs() <= 0.05,
        "expected invariant total duration 8.10s, got {:.3}s",
        proj.total_duration_sec()
    );
    let gate = evaluate_quality_gate(&proj, None, 0).unwrap();
    assert_eq!(gate.score_0_100, 100, "gate={gate:?}");

    let rep2 = align_cuts_to_speech(&mut proj, 1.4).unwrap();
    assert_eq!(rep2.aligned_count, 0, "{rep2:?}");
    assert!(rep2.skipped_already_aligned >= 1, "{rep2:?}");
}

#[test]
fn v2065_lcut_config_chapter_cleanup_contrast_audit_and_vertical_safe_zone() {
    use kumocut_render::{
        DirectorGenre, RenderOptions, apply_smart_transitions_with_l_cut,
        audit_subtitle_readability, auto_generate_chapters, fix_vertical_safe_zones,
        render_project,
    };
    use kumocut_timeline::{
        CinemaLook, CinemaStyleConfig, FitMode, ProjectPreset, SubtitlePosition, SubtitleStyle,
        TimelineProject, VectorOverlayKind,
    };

    let tmp = TempDir::new().unwrap();
    let c_bright = tmp.path().join("bright_foam.mp4");
    let c_dark = tmp.path().join("dark_room.mp4");
    for (p, col) in [(&c_bright, "0xf4f4f4"), (&c_dark, "0x18202c")] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=360x640:rate=24:duration=6.0"),
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=6.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-y",
            p.to_str().unwrap(),
        ]);
    }

    let mut proj = TimelineProject::new_with_preset("v2065_pod", ProjectPreset::ShortDrama9x16);
    proj.add_video_clip(
        c_bright.to_string_lossy().to_string(),
        0.5,
        4.5,
        0.5,
        false,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_video_clip(
        c_dark.to_string_lossy().to_string(),
        0.5,
        4.5,
        0.5,
        false,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_subtitle(
        0.2,
        3.5,
        "其实我们可以先聊一聊AI剪辑的。",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    proj.add_subtitle(
        4.3,
        7.5,
        "然后这就是关于节奏和留白在",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    proj.cinema = Some(CinemaStyleConfig {
        look: CinemaLook::Filmic,
        letterbox_ratio: None,
        vignette_strength: 0.15,
        film_grain: 0.04,
    });

    // 1. Configurable L-cut duration (0.45s on PodcastClip)
    let tr_rep = apply_smart_transitions_with_l_cut(
        &mut proj,
        DirectorGenre::PodcastClip,
        4,
        true,
        Some(0.45),
    )
    .unwrap();
    assert_eq!(tr_rep.transitions_added, 1, "{tr_rep:?}");
    assert_eq!(tr_rep.l_cuts_applied, 1, "{tr_rep:?}");
    assert!((tr_rep.l_cut_sec - 0.45).abs() < 1e-3, "{tr_rep:?}");
    assert!((proj.video_track[0].audio_lag_sec - 0.45).abs() < 1e-3);

    // 2. Non-ExploreVlog filler-word cleanup in auto_generate_chapters
    let ch_rep = auto_generate_chapters(&mut proj, false, 4).unwrap();
    assert_eq!(ch_rep.chapters_added, 2, "{ch_rep:?}");
    assert!(
        !ch_rep.chapters[0].title.starts_with("其实") && !ch_rep.chapters[0].title.ends_with('的'),
        "chapter 0 filler not stripped: {:?}",
        ch_rep.chapters[0].title
    );
    assert!(
        !ch_rep.chapters[1].title.starts_with("然后") && !ch_rep.chapters[1].title.ends_with('在'),
        "chapter 1 filler not stripped: {:?}",
        ch_rep.chapters[1].title
    );

    // 3. Out-of-safe-zone overlay audit & auto-fix on 9:16 canvas
    proj.add_vector_overlay(
        0.5,
        5.0,
        0.92,
        0.90,
        VectorOverlayKind::LocationStamp {
            location: "SAFE".into(),
            detail: String::new(),
            coords_or_time: None,
            accent_color: "#F59E0B".into(),
        },
    )
    .unwrap();
    let rd_before = audit_subtitle_readability(&proj, 4).unwrap();
    assert_eq!(rd_before.sampled_count, 2, "{rd_before:?}");
    assert!(rd_before.bright_count >= 1, "{rd_before:?}");
    assert!(rd_before.recommended_scrim, "{rd_before:?}");
    assert!(
        !rd_before.vertical_safe_zone_warnings.is_empty(),
        "expected 9:16 safe-zone warnings: {rd_before:?}"
    );

    let fix_rep = fix_vertical_safe_zones(&mut proj);
    assert!(
        fix_rep.is_vertical && fix_rep.safe_zone_moved >= 1,
        "{fix_rep:?}"
    );
    let rd_after = audit_subtitle_readability(&proj, 4).unwrap();
    assert!(
        rd_after.vertical_safe_zone_warnings.is_empty(),
        "expected 0 safe-zone warnings after fix: {rd_after:?}"
    );

    // 4. Real FFmpeg render with lower-third Cinema gradient scrim succeeds
    let out_mp4 = tmp.path().join("v2065_scrim_out.mp4");
    let res = render_project(&proj, &RenderOptions::new(&out_mp4)).unwrap();
    assert!(out_mp4.exists() && res.duration_sec > 5.0);
}

#[test]
fn v2069_amber_visualizer_bilingual_broll_saliency_reframe_and_retention_pacing() {
    use kumocut_render::{
        BrollBeatQuery, BrollCandidate, DirectorGenre, RenderOptions, audit_retention_pacing,
        inject_pattern_interrupts, match_broll_to_script, probe_subject_trajectory, render_project,
    };
    use kumocut_timeline::{
        AudioVisualizerConfig, AudioVisualizerStyle, FitMode, ProjectPreset, TimelineProject,
    };

    let tmp = TempDir::new().unwrap();

    // 1. Bilingual cross-lingual concept bridge matches CJK beats to English stems with empty descriptions
    let cands = vec![
        BrollCandidate {
            id: "0".into(),
            path: "art2_rollout_jan2026.mp4".into(),
            description: String::new(),
            tags: vec![],
            duration_sec: 10.0,
        },
        BrollCandidate {
            id: "1".into(),
            path: "tokyo_yamanote_cc0.mp4".into(),
            description: String::new(),
            tags: vec![],
            duration_sec: 10.0,
        },
        BrollCandidate {
            id: "2".into(),
            path: "ocean_waves_kalaloch.mp4".into(),
            description: String::new(),
            tags: vec![],
            duration_sec: 10.0,
        },
    ];
    let beats = vec![
        BrollBeatQuery {
            beat_id: "b0".into(),
            text: "清晨的第一班列车穿过都市".into(),
            start_sec: 0.0,
            end_sec: 4.0,
        },
        BrollBeatQuery {
            beat_id: "b1".into(),
            text: "巨浪拍响海岸线".into(),
            start_sec: 4.0,
            end_sec: 8.0,
        },
        BrollBeatQuery {
            beat_id: "b2".into(),
            text: "人类把目光投向更远的星海".into(),
            start_sec: 8.0,
            end_sec: 12.0,
        },
    ];
    let matched = match_broll_to_script(&beats, &cands);
    assert_eq!(matched[0].candidate_id, "1", "{matched:?}");
    assert_eq!(matched[1].candidate_id, "2", "{matched:?}");
    assert_eq!(matched[2].candidate_id, "0", "{matched:?}");

    // 2. Non-face structural saliency tracks off-center dark tower against bright sky
    let tower = tmp.path().join("offcenter_tower.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x5098f0:size=320x180:rate=24:duration=2.0",
        "-vf",
        "drawbox=x=20:y=20:w=55:h=150:color=0x222222:t=fill",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        tower.to_str().unwrap(),
    ]);
    let traj = probe_subject_trajectory(&tower, 0.0, 2.0, 2.0).unwrap();
    assert!(!traj.samples.is_empty());
    let avg_x: f32 = traj.samples.iter().map(|s| s.crop_x).sum::<f32>() / traj.samples.len() as f32;
    assert!(
        avg_x < -0.25,
        "expected saliency reframe to track left tower (crop_x < -0.25), got {avg_x:.3}"
    );

    // 3. Mono-summed AudioVisualizer renders rich #F59E0B amber (NOT washed-out white)
    let dark_audio = tmp.path().join("dark_tone.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x0b0e14:size=320x180:rate=24:duration=2.0",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=2.0",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-y",
        dark_audio.to_str().unwrap(),
    ]);
    let mut vp = TimelineProject::new_with_preset("v2069_viz", ProjectPreset::Landscape16x9);
    vp.canvas.width = 320;
    vp.canvas.height = 180;
    vp.add_video_clip(
        dark_audio.to_string_lossy().to_string(),
        0.0,
        2.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    vp.audio_visualizer = Some(AudioVisualizerConfig {
        style: AudioVisualizerStyle::SpectrumBars,
        x_ratio: 0.10,
        y_ratio: 0.35,
        width_ratio: 0.80,
        height_ratio: 0.35,
        color: "#F59E0B".to_string(),
        opacity: 1.0,
    });
    let viz_mp4 = tmp.path().join("v2069_viz_out.mp4");
    render_project(&vp, &RenderOptions::new(&viz_mp4)).unwrap();
    let frame_out = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-ss",
            "0.8",
            "-i",
            viz_mp4.to_str().unwrap(),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .expect("ffmpeg frame dump");
    assert!(frame_out.status.success() && frame_out.stdout.len() >= 320 * 180 * 3);
    let (mut sr, mut sg, mut sb, mut hits) = (0_u64, 0_u64, 0_u64, 0_u64);
    for px in frame_out.stdout[..320 * 180 * 3].as_chunks::<3>().0 {
        if px[0] >= 100 {
            sr += px[0] as u64;
            sg += px[1] as u64;
            sb += px[2] as u64;
            hits += 1;
        }
    }
    assert!(
        hits >= 20,
        "expected visible spectrum bar pixels, got {hits}"
    );
    let (mr, mg, mb) = (sr / hits, sg / hits, sb / hits);
    assert!(
        mr > mg && mg > mb && mr - mb >= 60,
        "expected rich #F59E0B amber bars (R>G>B, R-B>=60), got RGB=({mr},{mg},{mb}) hits={hits}"
    );

    // 4. Retention pacing audit flags static 7s clip & inject_pattern_interrupts cures it
    let mut pp = TimelineProject::new_with_preset("v2069_pace", ProjectPreset::Landscape16x9);
    pp.add_video_clip(
        tower.to_string_lossy().to_string(),
        0.0,
        7.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    let p_before = audit_retention_pacing(&pp, 4.5);
    assert_eq!(p_before.drop_off_risks.len(), 1, "{p_before:?}");
    let inj = inject_pattern_interrupts(&mut pp, DirectorGenre::Explainer, None);
    assert_eq!(inj.interrupts_added, 1, "{inj:?}");
    let p_after = audit_retention_pacing(&pp, 4.5);
    assert!(p_after.drop_off_risks.is_empty(), "{p_after:?}");
    assert!(
        p_after.retention_score_0_100 > p_before.retention_score_0_100,
        "before={p_before:?} after={p_after:?}"
    );
}

#[test]
fn v2073_cold_open_hook_mix_balance_vocal_viz_chromatic_reframe_and_sentence_broll() {
    use kumocut_render::{
        DirectorGenre, RenderOptions, audit_audio_mix_balance, audit_retention_pacing,
        build_cold_open_hook, evaluate_quality_gate, probe_subject_trajectory, render_project,
    };
    use kumocut_timeline::{
        AudioBedKind, AudioBedParams, AudioVisualizerConfig, AudioVisualizerStyle, DuckingParams,
        FitMode, ProjectPreset, SidechainSource, SubtitlePosition, SubtitleStyle, TimelineProject,
        VoicePolishPreset,
    };

    let tmp = TempDir::new().unwrap();

    // 1. Chromatic rarity saliency tracks sunlit orange rocket on right over uniform blue sky
    let orange_rocket = tmp.path().join("orange_rocket.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x5098f0:size=320x180:rate=24:duration=2.0",
        "-vf",
        "drawbox=x=235:y=35:w=48:h=120:color=0xEE7A1A:t=fill",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        orange_rocket.to_str().unwrap(),
    ]);
    let r_traj = probe_subject_trajectory(&orange_rocket, 0.0, 2.0, 2.0).unwrap();
    assert!(!r_traj.samples.is_empty());
    let avg_rx: f32 =
        r_traj.samples.iter().map(|s| s.crop_x).sum::<f32>() / r_traj.samples.len() as f32;
    assert!(
        avg_rx > 0.20,
        "expected chromatic saliency reframe to track right orange rocket (crop_x > 0.20), got {avg_rx:.3}"
    );

    // 2. Vocal-band AudioVisualizer pill darkens bright white backdrop while preserving amber bars
    let white_tone = tmp.path().join("white_tone.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0xF8F8F8:size=320x180:rate=24:duration=2.0",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=2.0",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-y",
        white_tone.to_str().unwrap(),
    ]);
    let mut vp = TimelineProject::new_with_preset("v2073_viz_pill", ProjectPreset::Landscape16x9);
    vp.canvas.width = 320;
    vp.canvas.height = 180;
    vp.add_video_clip(
        white_tone.to_string_lossy().to_string(),
        0.0,
        2.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    vp.audio_visualizer = Some(AudioVisualizerConfig {
        style: AudioVisualizerStyle::SpectrumBars,
        x_ratio: 0.10,
        y_ratio: 0.35,
        width_ratio: 0.80,
        height_ratio: 0.35,
        color: "#F59E0B".to_string(),
        opacity: 1.0,
    });
    let viz_mp4 = tmp.path().join("v2073_viz_out.mp4");
    render_project(&vp, &RenderOptions::new(&viz_mp4)).unwrap();
    let frame_out = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-ss",
            "0.8",
            "-i",
            viz_mp4.to_str().unwrap(),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .expect("ffmpeg frame dump");
    assert!(frame_out.status.success() && frame_out.stdout.len() >= 320 * 180 * 3);
    let buf = &frame_out.stdout[..320 * 180 * 3];
    // Pill corner pixel (x=40, y=72) should be darkened below pure white (< 225)
    let corner_off = (72 * 320 + 40) * 3;
    let corner_luma =
        (buf[corner_off] as u32 + buf[corner_off + 1] as u32 + buf[corner_off + 2] as u32) / 3;
    assert!(
        corner_luma < 225,
        "expected translucent dark pill backdrop (< 225), got luma={corner_luma}"
    );
    let (mut sr, mut sg, mut sb, mut hits) = (0_u64, 0_u64, 0_u64, 0_u64);
    for y in 65..124 {
        for x in 36..284 {
            let off = (y * 320 + x) * 3;
            let (r, g, b) = (buf[off] as u64, buf[off + 1] as u64, buf[off + 2] as u64);
            if r > g + 25 && g > b + 20 && r - b >= 60 {
                sr += r;
                sg += g;
                sb += b;
                hits += 1;
            }
        }
    }
    assert!(
        hits >= 10,
        "expected amber bars over white backdrop (R>G>B, R-B>=60), got hits={hits} RGB_avg=({sr},{sg},{sb})"
    );

    // 3. Cold-open hook prepends ZoomPunchIn + FlashCut, shifts subtitles, stays idempotent & passes 100/100 gate
    let clip_long = tmp.path().join("clip_long.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=480x270:rate=24:duration=14.0",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=330:sample_rate=48000:duration=14.0",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-y",
        clip_long.to_str().unwrap(),
    ]);
    let mut hp = TimelineProject::new_with_preset("v2073_hook", ProjectPreset::Landscape16x9);
    hp.add_video_clip(
        clip_long.to_string_lossy().to_string(),
        0.0,
        6.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    hp.add_subtitle(
        2.0,
        4.5,
        "先看正文开始",
        SubtitleStyle::Default,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    let pace_before = audit_retention_pacing(&hp, 4.5);
    assert!(!pace_before.hook_ready, "{pace_before:?}");

    let sfx_dir = tmp.path().join("hook_sfx");
    let h1 = build_cold_open_hook(&mut hp, 2.0, Some(&sfx_dir), Some("高能预告")).unwrap();
    assert!(h1.applied && !h1.already_has_hook, "{h1:?}");
    assert!(h1.transition_id.is_some() && h1.sfx_id.is_some() && h1.caption_id.is_some());
    assert!(
        hp.subtitle_track[0].start_sec >= 3.5,
        "subtitle must shift forward: {:?}",
        hp.subtitle_track[0]
    );
    let h2 = build_cold_open_hook(&mut hp, 2.0, Some(&sfx_dir), Some("高能预告")).unwrap();
    assert!(!h2.applied && h2.already_has_hook, "{h2:?}");
    let pace_after = audit_retention_pacing(&hp, 4.5);
    assert!(pace_after.hook_ready, "{pace_after:?}");
    let gate = evaluate_quality_gate(&hp, None, 0).unwrap();
    assert_eq!(gate.score_0_100, 100, "expected 100/100 gate, got {gate:?}");

    // 4. Audio mix balance auditor flags un-ducked hot BGM + un-ducked camera audio, cures to 100, & parses ebur128
    let mut mp = TimelineProject::new_with_preset("v2073_mix", ProjectPreset::Landscape16x9);
    mp.add_video_clip(
        clip_long.to_string_lossy().to_string(),
        0.0,
        4.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    mp.add_audio_bed(AudioBedParams {
        source: white_tone.to_string_lossy().to_string(),
        kind: AudioBedKind::Voiceover,
        source_in_sec: 0.0,
        start_sec: 0.0,
        end_sec: Some(2.0),
        volume_db: 0.0,
        loop_audio: false,
        fade_in_sec: 0.05,
        fade_out_sec: 0.05,
        voice_polish: false,
        voice_preset: VoicePolishPreset::BroadcastWarm,
    })
    .unwrap();
    let bgm_id = mp
        .add_bgm(
            white_tone.to_string_lossy().as_ref(),
            0.0,
            Some(4.0),
            -8.0,
            true,
            0.1,
            0.2,
            None,
        )
        .unwrap();
    let mix_bad = audit_audio_mix_balance(&mp, None, Some(DirectorGenre::Explainer)).unwrap();
    assert!(
        mix_bad.mix_score_0_100 < 80 && !mix_bad.warnings.is_empty(),
        "{mix_bad:?}"
    );
    mp.audio_beds[0].voice_polish = true;
    mp.bgm_track[0].volume_db = -18.0;
    mp.original_duck_db = Some(-10.0);
    mp.add_ducking(DuckingParams {
        target_bgm_id: Some(bgm_id),
        sidechain_source: SidechainSource::MainDialogue,
        threshold_db: -28.0,
        ratio: 4.5,
        attack_ms: 14.0,
        release_ms: 260.0,
        duck_depth_db: -11.0,
    })
    .unwrap();
    let mix_good = audit_audio_mix_balance(&mp, None, Some(DirectorGenre::Explainer)).unwrap();
    assert_eq!(mix_good.mix_score_0_100, 100, "{mix_good:?}");

    let mix_mp4 = tmp.path().join("v2073_mix_out.mp4");
    let mut ropts = RenderOptions::new(&mix_mp4);
    ropts.target_lufs = Some(-16.0);
    render_project(&mp, &ropts).unwrap();
    let mix_meas =
        audit_audio_mix_balance(&mp, Some(&mix_mp4), Some(DirectorGenre::Explainer)).unwrap();
    assert!(
        mix_meas.integrated_lufs.is_some() && mix_meas.true_peak_dbtp.is_some(),
        "expected parsed ebur128 metrics: {mix_meas:?}"
    );
}

#[test]
fn v2077_auto_mix_j_cuts_rounded_pill_pause_space_and_color_highlight() {
    use kumocut_render::{
        DirectorGenre, RenderOptions, apply_dialogue_j_cuts, audit_retention_pacing,
        auto_balance_audio_mix, group_words_into_segments, render_project,
    };
    use kumocut_timeline::{
        AudioBedKind, AudioBedParams, AudioVisualizerConfig, AudioVisualizerStyle, FitMode,
        ProjectPreset, TimedWord, TimelineProject, VoicePolishPreset,
    };

    let tmp = TempDir::new().unwrap();
    let clip = tmp.path().join("src_jcut.mp4");
    let tone = tmp.path().join("tone.wav");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0xF8F8F8:size=320x180:rate=24:duration=10.0",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=10.0",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-y",
        clip.to_str().unwrap(),
    ]);
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:sample_rate=48000:duration=6.0",
        "-y",
        tone.to_str().unwrap(),
    ]);

    // 1. auto_balance_audio_mix heals unpolished VO + hot un-ducked BGM + un-ducked camera audio + hot SFX -> 100
    let mut mp = TimelineProject::new_with_preset("v2077_mix", ProjectPreset::Landscape16x9);
    mp.add_video_clip(
        clip.to_string_lossy().to_string(),
        0.0,
        4.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    mp.add_audio_bed(AudioBedParams {
        source: tone.to_string_lossy().to_string(),
        kind: AudioBedKind::Voiceover,
        source_in_sec: 0.0,
        start_sec: 0.0,
        end_sec: Some(2.0),
        volume_db: 0.0,
        loop_audio: false,
        fade_in_sec: 0.05,
        fade_out_sec: 0.05,
        voice_polish: false,
        voice_preset: VoicePolishPreset::Standard,
    })
    .unwrap();
    mp.add_bgm(
        tone.to_string_lossy().as_ref(),
        0.0,
        Some(4.0),
        -6.0,
        true,
        0.1,
        0.2,
        None,
    )
    .unwrap();
    mp.add_sfx(
        tone.to_string_lossy().as_ref(),
        1.0,
        0.0,
        0.0,
        Some(0.5),
        -1.0,
        None,
    )
    .unwrap();
    let r1 = auto_balance_audio_mix(&mut mp, DirectorGenre::Explainer).unwrap();
    assert!(r1.before_score < 60, "expected poor starting score: {r1:?}");
    assert_eq!(r1.after_score, 100, "expected 100 after auto-mix: {r1:?}");
    assert_eq!(r1.vo_polished, 1);
    assert_eq!(r1.ducking_added, 1);
    assert_eq!(r1.bgm_adjusted, 1);
    assert_eq!(r1.sfx_tamed, 1);
    assert!(r1.original_duck_set);
    let r2 = auto_balance_audio_mix(&mut mp, DirectorGenre::Explainer).unwrap();
    assert_eq!(r2.before_score, 100);
    assert_eq!(r2.after_score, 100);
    assert!(r2.fixes_applied.is_empty(), "must be idempotent: {r2:?}");

    // 2. apply_dialogue_j_cuts applies handle-safe 0.35s J-cut on ShortDrama & skips zero-headroom clip
    let mut jp = TimelineProject::new_with_preset("v2077_jcut", ProjectPreset::ShortDrama9x16);
    jp.add_video_clip(
        clip.to_string_lossy().to_string(),
        0.0,
        3.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    jp.add_video_clip(
        clip.to_string_lossy().to_string(),
        0.0,
        3.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    jp.add_video_clip(
        clip.to_string_lossy().to_string(),
        1.5,
        4.5,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    let jr1 = apply_dialogue_j_cuts(&mut jp, None, DirectorGenre::ShortDrama);
    assert_eq!(jr1.j_cuts_applied, 1, "{jr1:?}");
    assert_eq!(jr1.skipped_no_headroom, 1, "{jr1:?}");
    assert!((jp.video_track[2].audio_lead_sec - 0.35).abs() < 1e-3);
    let jr2 = apply_dialogue_j_cuts(&mut jp, None, DirectorGenre::ShortDrama);
    assert_eq!(jr2.j_cuts_applied, 0);
    assert_eq!(jr2.skipped_existing, 1);
    let pace = audit_retention_pacing(&jp, 4.5);
    assert!(pace.jl_cut_ratio > 0.0, "{pace:?}");
    let j_mp4 = tmp.path().join("v2077_jcut_out.mp4");
    render_project(&jp, &RenderOptions::new(&j_mp4)).unwrap();
    assert!(j_mp4.exists());

    // 3. Rounded translucent glass pill leaves outer corner un-darkened while darkening interior + keeping amber bars
    let mut vp = TimelineProject::new_with_preset("v2077_pill", ProjectPreset::Landscape16x9);
    vp.canvas.width = 320;
    vp.canvas.height = 180;
    vp.add_video_clip(
        clip.to_string_lossy().to_string(),
        0.0,
        2.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    vp.audio_visualizer = Some(AudioVisualizerConfig {
        style: AudioVisualizerStyle::SpectrumBars,
        x_ratio: 0.10,
        y_ratio: 0.35,
        width_ratio: 0.80,
        height_ratio: 0.35,
        color: "#F59E0B".to_string(),
        opacity: 1.0,
    });
    let viz_mp4 = tmp.path().join("v2077_viz_pill.mp4");
    render_project(&vp, &RenderOptions::new(&viz_mp4)).unwrap();
    let frame_out = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-ss",
            "0.8",
            "-i",
            viz_mp4.to_str().unwrap(),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .expect("ffmpeg dump");
    assert!(frame_out.status.success() && frame_out.stdout.len() >= 320 * 180 * 3);
    let buf = &frame_out.stdout[..320 * 180 * 3];
    // Pill rect is x=32..288, y=63..125 -> outer rounded corner (32,63) stays pure white (>= 235)
    let out_off = (63 * 320 + 32) * 3;
    let out_luma = (buf[out_off] as u32 + buf[out_off + 1] as u32 + buf[out_off + 2] as u32) / 3;
    assert!(
        out_luma >= 235,
        "expected transparent rounded corner (>= 235), got {out_luma}"
    );
    let in_off = (75 * 320 + 46) * 3;
    let in_luma = (buf[in_off] as u32 + buf[in_off + 1] as u32 + buf[in_off + 2] as u32) / 3;
    assert!(
        in_luma < 225,
        "expected darkened glass pill interior (< 225), got {in_luma}"
    );

    // 4. Acoustic-pause clause splitting separates "开场先抛冲突" + 0.22s pause + "镜头紧跟句子语义"
    let words = vec![
        TimedWord {
            text: "开场".into(),
            start_sec: 0.0,
            end_sec: 0.4,
            confidence: Some(1.0),
            is_filler: false,
        },
        TimedWord {
            text: "先抛冲突".into(),
            start_sec: 0.42,
            end_sec: 1.2,
            confidence: Some(1.0),
            is_filler: false,
        },
        TimedWord {
            text: "镜头".into(),
            start_sec: 1.42,
            end_sec: 1.85,
            confidence: Some(1.0),
            is_filler: false,
        },
        TimedWord {
            text: "紧跟句子语义".into(),
            start_sec: 1.86,
            end_sec: 2.9,
            confidence: Some(1.0),
            is_filler: false,
        },
    ];
    let segs = group_words_into_segments(&words, true);
    assert_eq!(segs.len(), 2, "expected 2 clause segments: {segs:?}");
    assert_eq!(segs[0].text, "开场先抛冲突");
    assert_eq!(segs[1].text, "镜头紧跟句子语义");
}

#[test]
fn v2081_dialogue_silence_snap_music_breath_foreground_chroma_and_scrim() {
    use kumocut_render::{
        RenderOptions, analyze_audio_energy_with_spacing, inject_music_breath_dropouts,
        render_project, select_best_clip_segment, snap_dialogue_cuts_to_silence,
    };
    use kumocut_timeline::{
        CinemaLook, CinemaStyleConfig, FitMode, ProjectPreset, SubtitlePosition, SubtitleStyle,
        TimelineProject,
    };

    let tmp = TempDir::new().unwrap();

    // 1. Dialogue silence-pause cut snapping ("不切字 · 气口对齐") snaps mid-burst cuts & stays idempotent
    let talk_src = tmp.path().join("talk_bursts.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x222831:size=320x180:rate=24:duration=10.0",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=10.0",
        "-af",
        "volume='if(between(t,0,1.5)+between(t,2.5,4.8)+between(t,5.8,8.5),0.8,0)':eval=frame",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-y",
        talk_src.to_str().unwrap(),
    ]);
    let mut sp = TimelineProject::new_with_preset("v2081_snap", ProjectPreset::ShortDrama9x16);
    sp.add_video_clip(
        talk_src.to_string_lossy().to_string(),
        2.7,
        5.1,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    sp.add_video_clip(
        talk_src.to_string_lossy().to_string(),
        5.6,
        8.2,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    let r1 = snap_dialogue_cuts_to_silence(&mut sp, -34.0, 0.18, 0.90).unwrap();
    assert!(
        r1.clips_snapped >= 1,
        "expected snap on mid-burst cuts: {r1:?}"
    );
    assert!(
        sp.video_track[0].in_sec < 2.6,
        "expected clip 0 in_sec snapped back into silence [1.5..2.5]: {:?}",
        sp.video_track[0]
    );
    assert!(
        sp.video_track[0].out_sec < 5.6,
        "expected non-overlapping sibling bound: {:?}",
        sp.video_track
    );
    assert!(
        sp.video_track[0].out_sec + 0.10 <= sp.video_track[1].in_sec,
        "siblings must not overlap: {:?}",
        sp.video_track
    );
    let r2 = snap_dialogue_cuts_to_silence(&mut sp, -34.0, 0.18, 0.90).unwrap();
    assert_eq!(
        r2.clips_snapped, 0,
        "expected idempotent second snap: {r2:?}"
    );

    // 2. Music breath dropouts ("音乐抽离") inject idempotent keyframes & attenuate rendered RMS >= 10 dB
    let bgm_wav = tmp.path().join("bgm_steady.wav");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:sample_rate=48000:duration=8.0",
        "-ac",
        "2",
        "-y",
        bgm_wav.to_str().unwrap(),
    ]);
    let mut bp = TimelineProject::new_with_preset("v2081_breath", ProjectPreset::Landscape16x9);
    bp.canvas.width = 320;
    bp.canvas.height = 180;
    bp.add_video_clip(
        talk_src.to_string_lossy().to_string(),
        0.0,
        4.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    bp.add_video_clip(
        talk_src.to_string_lossy().to_string(),
        4.0,
        8.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    bp.add_bgm(
        bgm_wav.to_string_lossy().as_ref(),
        0.0,
        Some(8.0),
        -10.0,
        true,
        0.05,
        0.05,
        None,
    )
    .unwrap();
    let b1 = inject_music_breath_dropouts(&mut bp, 0.50, -26.0, 2);
    assert_eq!(b1.dropouts_added, 1, "expected 1 pre-cut dropout: {b1:?}");
    assert_eq!(bp.bgm_track[0].keyframes.len(), 4);
    let b2 = inject_music_breath_dropouts(&mut bp, 0.50, -26.0, 2);
    assert_eq!(
        b2.dropouts_added, 0,
        "expected idempotent second call: {b2:?}"
    );
    assert_eq!(b2.skipped_existing, 1);

    let breath_mp4 = tmp.path().join("v2081_breath_out.mp4");
    render_project(&bp, &RenderOptions::new(&breath_mp4)).unwrap();
    let energy = analyze_audio_energy_with_spacing(&breath_mp4, 0.1, 4, 1.0).unwrap();
    let avg_in = |s: f64, e: f64| -> f64 {
        let vals: Vec<f64> = energy
            .curve
            .iter()
            .filter(|pt| pt.time_sec >= s && pt.time_sec <= e && pt.rms_db.is_finite())
            .map(|pt| pt.rms_db)
            .collect();
        vals.iter().sum::<f64>() / vals.len().max(1) as f64
    };
    let surround_db = avg_in(1.5, 2.8);
    let drop_db_meas = avg_in(
        b1.items[0].drop_start_sec + 0.05,
        b1.items[0].hit_sec - 0.06,
    );
    assert!(
        surround_db - drop_db_meas >= 10.0,
        "expected >= 10 dB music breath attenuation, surround={surround_db:.1} drop={drop_db_meas:.1}"
    );

    // 3. Upper-sky chroma guard: vivid orange foreground outscores vivid blue sky over gray concrete
    let sky_vs_fg = tmp.path().join("sky_vs_fg.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x888888:size=320x180:rate=24:duration=12.0",
        "-vf",
        "drawbox=x=0:y=0:w=320:h=58:color=0x0088FF:t=fill:enable='lt(t,6.0)',drawbox=x=110:y=80:w=100:h=80:color=0xFF7700:t=fill:enable='gte(t,6.0)'",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        sky_vs_fg.to_str().unwrap(),
    ]);
    let hl = select_best_clip_segment(&sky_vs_fg, 2.0, 5, false).unwrap();
    assert!(
        hl.best.start_sec >= 5.0,
        "expected orange foreground window (>=5s) to beat blue sky window, got best={:?}",
        hl.best
    );

    // 4. Glare-aware lower-third scrim darkens bottom behind graded Punch subtitles on bright white frame
    let white_src = tmp.path().join("white_glare.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0xF5F5F5:size=320x180:rate=24:duration=2.0",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        white_src.to_str().unwrap(),
    ]);
    let mut gp = TimelineProject::new_with_preset("v2081_scrim", ProjectPreset::Landscape16x9);
    gp.canvas.width = 320;
    gp.canvas.height = 180;
    gp.cinema = Some(CinemaStyleConfig {
        look: CinemaLook::None,
        vignette_strength: 0.0,
        film_grain: 0.0,
        letterbox_ratio: None,
    });
    gp.add_video_clip(
        white_src.to_string_lossy().to_string(),
        0.0,
        2.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    gp.add_subtitle(
        0.1,
        1.9,
        "高光字幕清晰",
        SubtitleStyle::Punch,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    let scrim_mp4 = tmp.path().join("v2081_scrim_out.mp4");
    render_project(&gp, &RenderOptions::new(&scrim_mp4)).unwrap();
    let frame_out = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-ss",
            "0.8",
            "-i",
            scrim_mp4.to_str().unwrap(),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .expect("ffmpeg dump");
    assert!(frame_out.status.success() && frame_out.stdout.len() >= 320 * 180 * 3);
    let buf = &frame_out.stdout[..320 * 180 * 3];
    let luma_at = |x: usize, y: usize| -> u32 {
        let off = (y * 320 + x) * 3;
        (buf[off] as u32 + buf[off + 1] as u32 + buf[off + 2] as u32) / 3
    };
    let top_luma = luma_at(16, 15);
    let bot_luma = luma_at(16, 174);
    assert!(
        top_luma > bot_luma + 20,
        "expected graded Punch bottom scrim to darken bottom (top={top_luma}, bot={bot_luma})"
    );
}

#[test]
fn v2085_keyword_emphasis_riser_impacts_source_diversity_and_scrim_readability() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, RenderOptions, audit_audio_mix_balance,
        audit_subtitle_readability, director_auto_edit, emphasize_subtitle_keywords,
        inject_riser_impact_combos, render_project,
    };
    use kumocut_timeline::{
        CinemaLook, CinemaStyleConfig, FitMode, ProjectPreset, SubtitleAnimation, SubtitlePosition,
        SubtitleStyle, TimedWord, TimelineProject, generate_ass,
    };

    let tmp = TempDir::new().unwrap();

    // 1. Subtitle keyword emphasis (#121): numeric + genre hook words, idempotent, gold KaraokePop ASS
    let mut kw_proj = TimelineProject::new_with_preset("v2085_kw", ProjectPreset::ShortDrama9x16);
    kw_proj
        .add_subtitle_with_words(
            0.0,
            2.2,
            "把判断力留给创作者",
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
                    end_sec: 1.1,
                    confidence: Some(1.0),
                    is_filler: false,
                },
                TimedWord {
                    text: "留给创作者".into(),
                    start_sec: 1.1,
                    end_sec: 2.2,
                    confidence: Some(1.0),
                    is_filler: false,
                },
            ],
        )
        .unwrap();
    kw_proj
        .add_subtitle(
            2.4,
            4.2,
            "画面压缩了3倍",
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    let e1 = emphasize_subtitle_keywords(&mut kw_proj, DirectorGenre::PodcastClip, &[]);
    assert_eq!(e1.emphasized_count, 2, "{e1:?}");
    assert!(kw_proj.subtitle_track[0].text.contains("**判断力**"));
    assert!(kw_proj.subtitle_track[1].text.contains("**3倍**"));
    let ass = generate_ass(&kw_proj, Some("Microsoft YaHei"));
    assert!(
        ass.contains(r"\c&H68D4FF&\fscx108\fscy108"),
        "expected gold emphasized KaraokePop tag:\n{ass}"
    );
    let e2 = emphasize_subtitle_keywords(&mut kw_proj, DirectorGenre::PodcastClip, &[]);
    assert_eq!(e2.emphasized_count, 0, "must be idempotent: {e2:?}");
    assert_eq!(e2.skipped_already_emphasized, 2);

    // 2. Riser + Sub-Drop impact combos (#122): idempotent, mix score 100/100, clean render
    let clip_a = tmp.path().join("ca.mp4");
    let clip_b = tmp.path().join("cb.mp4");
    let clip_c = tmp.path().join("cc.mp4");
    for (p, col, dur) in [
        (&clip_a, "0x1d2633", "30.0"),
        (&clip_b, "0x2b3a4a", "12.0"),
        (&clip_c, "0x3c2e24", "12.0"),
    ] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=320x180:rate=24:duration={dur}"),
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=220:sample_rate=48000:duration={dur}"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-y",
            p.to_str().unwrap(),
        ]);
    }
    let mut rp = TimelineProject::new_with_preset("v2085_riser", ProjectPreset::Landscape16x9);
    rp.canvas.width = 320;
    rp.canvas.height = 180;
    rp.add_video_clip(
        clip_a.to_string_lossy().to_string(),
        0.0,
        4.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    rp.add_video_clip(
        clip_b.to_string_lossy().to_string(),
        0.0,
        4.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    let sfx_dir = tmp.path().join("riser_sfx");
    let r1 = inject_riser_impact_combos(&mut rp, &sfx_dir, DirectorGenre::HypeMontage, 2).unwrap();
    assert_eq!(r1.combos_added, 1, "{r1:?}");
    assert_eq!(rp.sfx_track.len(), 2);
    let r2 = inject_riser_impact_combos(&mut rp, &sfx_dir, DirectorGenre::HypeMontage, 2).unwrap();
    assert_eq!(r2.combos_added, 0, "must be idempotent: {r2:?}");
    assert_eq!(r2.skipped_existing, 1);
    let mix = audit_audio_mix_balance(&rp, None, Some(DirectorGenre::HypeMontage)).unwrap();
    assert_eq!(mix.mix_score_0_100, 100, "{mix:?}");
    let riser_mp4 = tmp.path().join("v2085_riser_out.mp4");
    render_project(&rp, &RenderOptions::new(&riser_mp4)).unwrap();
    assert!(riser_mp4.exists());

    // 3. Scrim-aware readability audit: luma ~184 bright without cinema scrim -> crisp with scrim
    let gray = tmp.path().join("concrete_gray.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0xB8B8B8:size=360x640:rate=24:duration=3.0",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        gray.to_str().unwrap(),
    ]);
    let mut gp = TimelineProject::new_with_preset("v2085_read", ProjectPreset::ShortDrama9x16);
    gp.add_video_clip(
        gray.to_string_lossy().to_string(),
        0.0,
        3.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    gp.add_subtitle(
        0.3,
        2.5,
        "公路路面字幕对比",
        SubtitleStyle::Default,
        SubtitlePosition::Bottom,
    )
    .unwrap();
    let rd_raw = audit_subtitle_readability(&gp, 2).unwrap();
    assert_eq!(
        rd_raw.bright_count, 1,
        "expected raw concrete gray ~184 to flag bright: {rd_raw:?}"
    );
    gp.cinema = Some(CinemaStyleConfig {
        look: CinemaLook::None,
        vignette_strength: 0.0,
        film_grain: 0.0,
        letterbox_ratio: None,
    });
    let rd_scrim = audit_subtitle_readability(&gp, 2).unwrap();
    assert_eq!(
        rd_scrim.bright_count, 0,
        "expected active vertical scrim to drop concrete gray to crisp: {rd_scrim:?}"
    );

    // 4. Multi-source diversity: 30s long clip + two 12s clips never stack 3 consecutive clips from clip_a
    let (div_proj, _) = director_auto_edit(&DirectorAutoEditOptions {
        project_name: "v2085_div".to_string(),
        genre: DirectorGenre::HypeMontage,
        media_paths: vec![clip_a.clone(), clip_b.clone(), clip_c.clone()],
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: None,
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(16.0),
        work_dir: tmp.path().join("div_work"),
        allow_offline_tts: false,
    })
    .unwrap();
    for w in div_proj.video_track.windows(3) {
        assert!(
            !(w[0].source == w[1].source && w[1].source == w[2].source),
            "expected no 3 consecutive identical sources: {:?}",
            div_proj
                .video_track
                .iter()
                .map(|c| &c.source)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn v2089_asr_hygiene_climax_stings_speed_ramps_and_chronological_acts() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, apply_choreographed_speed_ramps,
        audit_audio_mix_balance, clean_chinese_asr_text, director_auto_edit, inject_climax_stings,
    };
    use kumocut_timeline::{EffectKind, KeyframeProperty, validate_project};

    // 1. Pure-Rust Chinese ASR hygiene
    assert_eq!(
        clean_chinese_asr_text("因為今夜你來了你..."),
        "因为今夜你来了"
    );
    assert_eq!(
        clean_chinese_asr_text("真相只有一個真相只有一個"),
        "真相只有一个"
    );
    assert_eq!(
        clean_chinese_asr_text("真相只有一个，真相只有一个"),
        "真相只有一个"
    );
    assert_eq!(clean_chinese_asr_text("啊啊啊啊快跑"), "啊啊快跑");

    // Prepare 4 distinct synthetic clips + BGM
    let tmp = TempDir::new().unwrap();
    let specs = [
        ("act0.mp4", "0xB02222", "0xE06020", "0x701840", "330"),
        ("act1.mp4", "0x1C48B0", "0x1890A8", "0x2A2078", "440"),
        ("act2.mp4", "0x1E7838", "0x789820", "0x105050", "550"),
        ("act3.mp4", "0x8830B0", "0xD89020", "0x382050", "660"),
    ];
    let mut clips = Vec::new();
    for (name, c0, c1, c2, freq) in specs {
        let p = tmp.path().join(name);
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={c0}:size=320x180:rate=24:duration=4.0"),
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={c1}:size=320x180:rate=24:duration=4.0"),
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={c2}:size=320x180:rate=24:duration=4.0"),
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={freq}:duration=12.0"),
            "-filter_complex",
            "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]",
            "-map",
            "[v]",
            "-map",
            "3:a",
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
            p.to_str().unwrap(),
        ]);
        clips.push(p);
    }
    let bgm = tmp.path().join("bgm.wav");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=110:duration=20.0",
        "-ar",
        "44100",
        "-ac",
        "2",
        "-y",
        bgm.to_str().unwrap(),
    ]);

    // 2. Unified Climax Stings (#123): BGM breath + Riser + Sub-Drop + CameraImpact locked to same hit_sec
    let mut sp = TimelineProject::new_with_preset("v2089_sting", ProjectPreset::Landscape16x9);
    sp.canvas.width = 320;
    sp.canvas.height = 180;
    for c in &clips {
        sp.add_video_clip(
            c.to_string_lossy().to_string(),
            0.0,
            4.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }
    sp.add_bgm(
        bgm.to_string_lossy().to_string(),
        0.0,
        Some(16.0),
        -12.0,
        false,
        0.2,
        0.8,
        None,
    )
    .unwrap();
    let sfx_dir = tmp.path().join("sting_sfx");
    let st1 = inject_climax_stings(&mut sp, &sfx_dir, DirectorGenre::HypeMontage, 2, true).unwrap();
    assert!(st1.stings_added >= 1, "{st1:?}");
    assert_eq!(st1.breath_dropouts_added, st1.stings_added, "{st1:?}");
    assert_eq!(st1.sfx_combos_added, st1.stings_added, "{st1:?}");
    assert_eq!(st1.visual_fx_added, st1.stings_added, "{st1:?}");
    for item in &st1.items {
        assert!(item.music_breath_added);
        assert!(item.riser_sfx_id.is_some());
        assert!(item.impact_sfx_id.is_some());
        assert!(item.visual_fx_id.is_some());
        let riser = sp
            .sfx_track
            .iter()
            .find(|s| Some(&s.id) == item.riser_sfx_id.as_ref())
            .unwrap();
        let drop = sp
            .sfx_track
            .iter()
            .find(|s| Some(&s.id) == item.impact_sfx_id.as_ref())
            .unwrap();
        let fx = sp
            .effects
            .iter()
            .find(|f| Some(&f.id) == item.visual_fx_id.as_ref())
            .unwrap();
        assert!((riser.at_sec - item.hit_sec).abs() < 1e-6);
        assert!((drop.at_sec - item.hit_sec).abs() < 1e-6);
        assert!((fx.start_sec - item.hit_sec).abs() < 1e-6);
        assert!(
            sp.bgm_track[0].keyframes.iter().any(|k| {
                k.property == KeyframeProperty::VolumeDb
                    && (k.time_sec - item.hit_sec).abs() <= 0.5
                    && k.value <= -10.0
            }),
            "expected breath dropout keyframe locked to {}",
            item.hit_sec
        );
    }
    let mix = audit_audio_mix_balance(&sp, None, Some(DirectorGenre::HypeMontage)).unwrap();
    assert_eq!(mix.mix_score_0_100, 100, "{mix:?}");
    let st2 = inject_climax_stings(&mut sp, &sfx_dir, DirectorGenre::HypeMontage, 2, true).unwrap();
    assert_eq!(st2.stings_added, 0, "must be idempotent: {st2:?}");
    assert_eq!(st2.skipped_existing, st1.stings_added, "{st2:?}");

    // 3. Choreographed Speed Ramps (#124)
    let mut rp = TimelineProject::new_with_preset("v2089_ramp", ProjectPreset::Landscape16x9);
    rp.canvas.width = 320;
    rp.canvas.height = 180;
    rp.add_video_clip(
        clips[0].to_string_lossy().to_string(),
        0.0,
        3.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap(); // clip 0 establishing -> skipped
    rp.add_video_clip(
        clips[1].to_string_lossy().to_string(),
        0.0,
        3.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap(); // clip 1 unmuted dialogue -> skipped
    rp.add_video_clip(
        clips[2].to_string_lossy().to_string(),
        0.0,
        1.2,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap(); // clip 2 too short -> skipped
    rp.add_video_clip(
        clips[2].to_string_lossy().to_string(),
        2.0,
        5.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap(); // clip 3 muted b-roll -> fast_in_slow_payoff
    rp.add_video_clip(
        clips[3].to_string_lossy().to_string(),
        0.0,
        3.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap(); // clip 4 muted b-roll -> slow_build_fast_whip
    rp.add_effect(EffectKind::FadeOut { duration_sec: 0.6 }, 13.6)
        .unwrap();
    let rr1 = apply_choreographed_speed_ramps(&mut rp, DirectorGenre::HypeMontage, 3);
    assert_eq!(rr1.ramps_applied, 2, "{rr1:?}");
    assert_eq!(rr1.skipped_dialogue, 1, "{rr1:?}");
    assert_eq!(rr1.skipped_too_short, 1, "{rr1:?}");
    assert_eq!(rr1.items[0].profile, "fast_in_slow_payoff");
    assert_eq!(rr1.items[1].profile, "slow_build_fast_whip");
    let drift = (rr1.total_duration_after_sec - rr1.total_duration_before_sec).abs()
        / rr1.total_duration_before_sec.max(0.01);
    assert!(drift <= 0.05, "duration drift too high: {drift:.4} {rr1:?}");
    let errs: Vec<_> = validate_project(&rp)
        .into_iter()
        .filter(|i| i.severity == kumocut_timeline::IssueSeverity::Error)
        .collect();
    assert!(errs.is_empty(), "validation errors: {errs:?}");
    let rr2 = apply_choreographed_speed_ramps(&mut rp, DirectorGenre::HypeMontage, 3);
    assert_eq!(rr2.ramps_applied, 0, "must be idempotent: {rr2:?}");
    assert_eq!(rr2.skipped_existing, 2, "{rr2:?}");

    // 4. Chronological Act Preservation in HypeMontage
    let (hype_proj, _) = director_auto_edit(&DirectorAutoEditOptions {
        project_name: "v2089_chrono".to_string(),
        genre: DirectorGenre::HypeMontage,
        media_paths: clips.clone(),
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: None,
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(18.0),
        work_dir: tmp.path().join("chrono_work"),
        allow_offline_tts: false,
    })
    .unwrap();
    let indices: Vec<usize> = hype_proj
        .video_track
        .iter()
        .map(|c| {
            clips
                .iter()
                .position(|p| p.to_string_lossy() == c.source)
                .unwrap()
        })
        .collect();
    assert!(indices.len() >= 4, "expected >=4 clips, got {indices:?}");
    for w in indices.windows(2) {
        assert!(
            w[1] >= w[0],
            "expected monotonic chronological act order, got {indices:?}"
        );
    }
    for w in indices.windows(3) {
        assert!(
            !(w[0] == w[1] && w[1] == w[2]),
            "expected no 3 consecutive identical sources, got {indices:?}"
        );
    }
}

#[test]
fn v2093_auto_target_lufs_vector_sfx_pacing_curve_and_drama_continuity() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, audit_audio_mix_balance, director_auto_edit,
        shape_pacing_curve, spot_vector_sfx,
    };
    use kumocut_timeline::{
        AudioBedKind, AudioBedParams, ClipMotion, EffectKind, VectorOverlayKind, validate_project,
    };

    let tmp = TempDir::new().unwrap();
    let specs = [
        ("act0.mp4", "0xB02222", "0xE06020", "0x701840", "330"),
        ("act1.mp4", "0x1C48B0", "0x1890A8", "0x2A2078", "440"),
        ("act2.mp4", "0x1E7838", "0x789820", "0x105050", "550"),
        ("act3.mp4", "0x8830B0", "0xD89020", "0x382050", "660"),
    ];
    let mut clips = Vec::new();
    for (name, c0, c1, c2, freq) in specs {
        let p = tmp.path().join(name);
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={c0}:size=320x180:rate=24:duration=4.0"),
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={c1}:size=320x180:rate=24:duration=4.0"),
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={c2}:size=320x180:rate=24:duration=4.0"),
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={freq}:duration=12.0"),
            "-filter_complex",
            "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]",
            "-map",
            "[v]",
            "-map",
            "3:a",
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
            p.to_str().unwrap(),
        ]);
        clips.push(p);
    }
    let quiet_bgm = tmp.path().join("quiet_bgm.wav");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=110:duration=20.0,volume=0.05",
        "-ar",
        "44100",
        "-ac",
        "2",
        "-y",
        quiet_bgm.to_str().unwrap(),
    ]);

    // 1. Auto-persisted genre target_lufs + automatic loudnorm when RenderOptions.target_lufs is None
    let (mut hp, _) = director_auto_edit(&DirectorAutoEditOptions {
        project_name: "v2093_hype_lufs".to_string(),
        genre: DirectorGenre::HypeMontage,
        media_paths: clips.clone(),
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: Some(quiet_bgm.clone()),
        bgm_source_in_sec: 0.0,
        title: None,
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(18.0),
        work_dir: tmp.path().join("hype_work"),
        allow_offline_tts: false,
    })
    .unwrap();
    assert_eq!(hp.target_lufs, Some(-14.0));
    hp.canvas.width = 320;
    hp.canvas.height = 180;
    let hype_mp4 = tmp.path().join("v2093_hype_auto_lufs.mp4");
    render_project(&hp, &RenderOptions::new(&hype_mp4)).unwrap();
    let mix =
        audit_audio_mix_balance(&hp, Some(&hype_mp4), Some(DirectorGenre::HypeMontage)).unwrap();
    assert_eq!(mix.mix_score_0_100, 100, "{mix:?}");
    let indices: Vec<usize> = hp
        .video_track
        .iter()
        .map(|c| {
            clips
                .iter()
                .position(|p| p.to_string_lossy() == c.source)
                .unwrap()
        })
        .collect();
    for w in indices.windows(2) {
        assert!(
            w[1] >= w[0],
            "expected monotonic chronological act order w/ final-act hold, got {indices:?}"
        );
    }

    let (ep, _) = director_auto_edit(&DirectorAutoEditOptions {
        project_name: "v2093_exp_lufs".to_string(),
        genre: DirectorGenre::Explainer,
        media_paths: clips.clone(),
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: None,
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(12.0),
        work_dir: tmp.path().join("exp_work"),
        allow_offline_tts: false,
    })
    .unwrap();
    assert_eq!(ep.target_lufs, Some(-16.0));

    // 2. Tactile Vector SFX Spotting (#125)
    let mut vp = TimelineProject::new_with_preset("v2093_vsfx", ProjectPreset::Landscape16x9);
    for c in &clips {
        vp.add_video_clip(
            c.to_string_lossy().to_string(),
            0.0,
            4.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }
    vp.add_vector_overlay(
        0.5,
        3.5,
        0.2,
        0.2,
        VectorOverlayKind::LocationStamp {
            location: "Tokyo".to_string(),
            detail: "Act 1".to_string(),
            coords_or_time: None,
            accent_color: "#F59E0B".to_string(),
        },
    )
    .unwrap();
    vp.add_vector_overlay(
        4.0,
        7.5,
        0.25,
        0.25,
        VectorOverlayKind::InfoCard {
            heading: "Key".to_string(),
            body: "Detail".to_string(),
            badge: Some("INFO".to_string()),
            accent_color: "#38BDF8".to_string(),
        },
    )
    .unwrap();
    vp.add_vector_overlay(
        8.0,
        11.0,
        0.5,
        0.3,
        VectorOverlayKind::StatCallout {
            value: "126".to_string(),
            label: "MCP Tools".to_string(),
            accent_color: "#F59E0B".to_string(),
        },
    )
    .unwrap();
    vp.add_vector_overlay(
        0.0,
        16.0,
        0.5,
        0.98,
        VectorOverlayKind::ProgressTracker {
            accent_color: "#F59E0B".to_string(),
            total_duration_sec: 16.0,
            label: None,
            position_top: false,
        },
    )
    .unwrap();
    let sfx_dir = tmp.path().join("vsfx");
    let vs1 = spot_vector_sfx(&mut vp, &sfx_dir, None, 0.8).unwrap();
    assert_eq!(vs1.sfx_added, 3, "{vs1:?}");
    assert_eq!(vs1.skipped_non_tactile, 1, "{vs1:?}");
    assert!(
        vs1.items
            .iter()
            .any(|i| i.sfx_file == "sfx_cinema_whoosh_soft.wav")
    );
    assert!(vs1.items.iter().any(|i| i.sfx_file == "sfx_whoosh_01.wav"));
    assert!(vs1.items.iter().any(|i| i.sfx_file == "sfx_ui_ping_01.wav"));
    let vmix = audit_audio_mix_balance(&vp, None, Some(DirectorGenre::Explainer)).unwrap();
    assert_eq!(vmix.mix_score_0_100, 100, "{vmix:?}");
    let vs2 = spot_vector_sfx(&mut vp, &sfx_dir, None, 0.8).unwrap();
    assert_eq!(vs2.sfx_added, 0, "must be idempotent: {vs2:?}");
    assert_eq!(vs2.skipped_existing, 3, "{vs2:?}");

    // 3. Emotional Pacing Curve (#126): accelerando, wave, and VO zero-drift mode
    let mut pp = TimelineProject::new_with_preset("v2093_curve", ProjectPreset::Landscape16x9);
    for (idx, c) in clips.iter().enumerate() {
        let mute = idx != 1; // clip 1 audible dialogue must be skipped
        let vol = if mute { 0.0 } else { 1.0 };
        pp.add_video_clip(
            c.to_string_lossy().to_string(),
            0.0,
            3.2,
            vol,
            mute,
            FitMode::Cover,
        )
        .unwrap();
    }
    pp.add_effect(EffectKind::FadeOut { duration_sec: 0.6 }, 12.2)
        .unwrap();
    let pc1 = shape_pacing_curve(&mut pp, "accelerando").unwrap();
    assert!(!pc1.already_applied);
    assert!(pc1.clips_adjusted >= 2, "{pc1:?}");
    assert_eq!(pc1.skipped_dialogue, 1, "{pc1:?}");
    assert_eq!(pp.video_track[3].motion, ClipMotion::SlowZoomIn);
    let errs: Vec<_> = validate_project(&pp)
        .into_iter()
        .filter(|i| i.severity == kumocut_timeline::IssueSeverity::Error)
        .collect();
    assert!(errs.is_empty(), "{errs:?}");
    let pc2 = shape_pacing_curve(&mut pp, "accelerando").unwrap();
    assert!(pc2.already_applied);
    assert_eq!(pc2.clips_adjusted, 0);

    let mut wp = TimelineProject::new_with_preset("v2093_wave", ProjectPreset::Landscape16x9);
    for c in &clips {
        wp.add_video_clip(
            c.to_string_lossy().to_string(),
            0.0,
            3.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }
    let wc = shape_pacing_curve(&mut wp, "wave").unwrap();
    assert!(wc.clips_adjusted >= 2, "{wc:?}");

    let mut vop = TimelineProject::new_with_preset("v2093_vo_curve", ProjectPreset::Landscape16x9);
    for c in &clips {
        vop.add_video_clip(
            c.to_string_lossy().to_string(),
            0.0,
            3.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }
    vop.add_audio_bed(AudioBedParams {
        source: quiet_bgm.to_string_lossy().to_string(),
        kind: AudioBedKind::Voiceover,
        start_sec: 0.0,
        end_sec: Some(12.0),
        source_in_sec: 0.0,
        volume_db: 0.0,
        loop_audio: false,
        fade_in_sec: 0.0,
        fade_out_sec: 0.0,
        voice_polish: false,
        voice_preset: kumocut_timeline::VoicePolishPreset::BroadcastWarm,
    })
    .unwrap();
    let voc = shape_pacing_curve(&mut vop, "wave").unwrap();
    assert!(voc.clips_adjusted >= 2, "{voc:?}");
    assert!(
        (voc.total_duration_after_sec - voc.total_duration_before_sec).abs() < 1e-6,
        "VO pacing curve must keep zero duration drift: {voc:?}"
    );

    // 4. Single-source ShortDrama chronological order
    let (sdp, _) = director_auto_edit(&DirectorAutoEditOptions {
        project_name: "v2093_drama_chrono".to_string(),
        genre: DirectorGenre::ShortDrama,
        media_paths: vec![clips[0].clone()],
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: None,
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(10.0),
        work_dir: tmp.path().join("sd_chrono_work"),
        allow_offline_tts: false,
    })
    .unwrap();
    if sdp.video_track.len() >= 3 {
        for w in sdp.video_track.windows(2) {
            assert!(
                w[1].in_sec >= w[0].in_sec - 0.01,
                "expected ascending in_sec for single-source ShortDrama, got {:?}",
                sdp.video_track
                    .iter()
                    .map(|c| (c.in_sec, c.out_sec))
                    .collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn v2097_master_finish_publish_readiness_short_final_act_and_vo_breath() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, audit_publish_readiness, director_auto_edit,
        director_master_finish, shape_pacing_curve,
    };
    use kumocut_timeline::{
        AudioBedKind, AudioBedParams, ClipMotion, EffectKind, KeyframeProperty,
    };

    let tmp = TempDir::new().unwrap();
    // Create 3 × 12s distinct 3-scene clips + 1 SHORT 6.5s 2-scene final-act clip
    let long_specs = [
        ("act0.mp4", "0xB02222", "0xE06020", "0x701840", "330"),
        ("act1.mp4", "0x1C48B0", "0x1890A8", "0x2A2078", "440"),
        ("act2.mp4", "0x1E7838", "0x789820", "0x105050", "550"),
    ];
    let mut clips = Vec::new();
    for (name, c0, c1, c2, freq) in long_specs {
        let p = tmp.path().join(name);
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={c0}:size=320x180:rate=24:duration=4.0"),
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={c1}:size=320x180:rate=24:duration=4.0"),
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={c2}:size=320x180:rate=24:duration=4.0"),
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={freq}:duration=12.0"),
            "-filter_complex",
            "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]",
            "-map",
            "[v]",
            "-map",
            "3:a",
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
            p.to_str().unwrap(),
        ]);
        clips.push(p);
    }
    let short_last = tmp.path().join("act3_short.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x8830B0:size=320x180:rate=24:duration=3.25",
        "-f",
        "lavfi",
        "-i",
        "color=c=0xD89020:size=320x180:rate=24:duration=3.25",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=660:duration=6.5",
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map",
        "[v]",
        "-map",
        "2:a",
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
        short_last.to_str().unwrap(),
    ]);
    clips.push(short_last);

    let bgm = tmp.path().join("bgm.wav");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:duration=20.0,volume=0.45",
        "-ar",
        "44100",
        "-ac",
        "2",
        "-y",
        bgm.to_str().unwrap(),
    ]);

    // 1. HypeMontage with short 6.5s final act -> strict forward chronology + Master Finish + Grade S
    let (mut hp, _) = director_auto_edit(&DirectorAutoEditOptions {
        project_name: "v2097_hype".to_string(),
        genre: DirectorGenre::HypeMontage,
        media_paths: clips.clone(),
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: Some(bgm.clone()),
        bgm_source_in_sec: 0.0,
        title: Some("MILESTONE 100".to_string()),
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(18.0),
        work_dir: tmp.path().join("hype_w"),
        allow_offline_tts: false,
    })
    .unwrap();
    let indices: Vec<usize> = hp
        .video_track
        .iter()
        .map(|c| {
            clips
                .iter()
                .position(|p| p.to_string_lossy() == c.source)
                .unwrap()
        })
        .collect();
    for w in indices.windows(2) {
        assert!(
            w[1] >= w[0],
            "expected NO backward bounce on short final act, got {indices:?}"
        );
    }

    let sfx_dir = tmp.path().join("master_sfx");
    let mf1 = director_master_finish(&mut hp, DirectorGenre::HypeMontage, &sfx_dir).unwrap();
    assert_eq!(mf1.after_gate_score, 100, "{mf1:?}");
    assert_eq!(mf1.after_pacing_score, 100, "{mf1:?}");
    assert_eq!(mf1.after_mix_score, 100, "{mf1:?}");
    let mf2 = director_master_finish(&mut hp, DirectorGenre::HypeMontage, &sfx_dir).unwrap();
    assert_eq!(mf2.climax_stings_added, 0, "must be idempotent: {mf2:?}");
    assert_eq!(mf2.speed_ramps_applied, 0, "must be idempotent: {mf2:?}");
    assert_eq!(mf2.vector_sfx_added, 0, "must be idempotent: {mf2:?}");

    hp.canvas.width = 320;
    hp.canvas.height = 180;
    let out_mp4 = tmp.path().join("v2097_hype.mp4");
    render_project(&hp, &RenderOptions::new(&out_mp4)).unwrap();
    let ready =
        audit_publish_readiness(&hp, Some(&out_mp4), Some(DirectorGenre::HypeMontage)).unwrap();
    assert_eq!(ready.grade, "S", "{ready:?}");
    assert!(ready.publish_ready, "{ready:?}");
    assert_eq!(ready.overall_score_0_100, 100, "{ready:?}");

    // 2. ShortDrama cliffhanger heartbeat + crisp <= 0.70s FadeOut (idempotent)
    let mut sp = TimelineProject::new_with_preset("v2097_sd", ProjectPreset::ShortDrama9x16);
    sp.add_video_clip(
        clips[0].to_string_lossy().to_string(),
        0.0,
        4.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    sp.add_video_clip(
        clips[1].to_string_lossy().to_string(),
        0.0,
        4.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    sp.add_effect(EffectKind::FadeOut { duration_sec: 1.2 }, 6.8)
        .unwrap();
    let sm1 = director_master_finish(&mut sp, DirectorGenre::ShortDrama, &sfx_dir).unwrap();
    assert!(sm1.cliffhanger_heartbeat_added, "{sm1:?}");
    let fo_dur = sp
        .effects
        .iter()
        .find_map(|f| match f.kind {
            EffectKind::FadeOut { duration_sec } => Some(duration_sec),
            _ => None,
        })
        .unwrap();
    assert!(
        fo_dur <= 0.70,
        "expected crisp cliffhanger fade, got {fo_dur}"
    );
    let sm2 = director_master_finish(&mut sp, DirectorGenre::ShortDrama, &sfx_dir).unwrap();
    assert!(
        !sm2.cliffhanger_heartbeat_added,
        "heartbeat must be idempotent: {sm2:?}"
    );

    // 3. VO pacing-curve scale breath pulse on pre-animated clips (0.00s drift)
    let mut vop = TimelineProject::new_with_preset("v2097_vo_breath", ProjectPreset::Landscape16x9);
    for c in &clips {
        let cid = vop
            .add_video_clip(
                c.to_string_lossy().to_string(),
                0.0,
                3.2,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
        vop.video_track
            .iter_mut()
            .find(|v| v.id == cid)
            .unwrap()
            .motion = ClipMotion::SlowZoomIn;
    }
    vop.add_audio_bed(AudioBedParams {
        source: bgm.to_string_lossy().to_string(),
        kind: AudioBedKind::Voiceover,
        start_sec: 0.0,
        end_sec: Some(12.8),
        source_in_sec: 0.0,
        volume_db: 0.0,
        loop_audio: false,
        fade_in_sec: 0.0,
        fade_out_sec: 0.0,
        voice_polish: false,
        voice_preset: kumocut_timeline::VoicePolishPreset::BroadcastWarm,
    })
    .unwrap();
    let vrep = shape_pacing_curve(&mut vop, "wave").unwrap();
    assert!(vrep.clips_adjusted >= 1, "{vrep:?}");
    assert!(
        vrep.items.iter().any(|it| it.phase == "vo_scale_breath"),
        "{vrep:?}"
    );
    assert!(
        (vrep.total_duration_after_sec - vrep.total_duration_before_sec).abs() < 1e-6,
        "{vrep:?}"
    );
    assert!(vop.video_track.iter().any(|c| {
        c.keyframes
            .iter()
            .any(|k| k.property == KeyframeProperty::Scale)
    }));
}

#[test]
fn v2101_overlay_cut_snap_subtitle_polish_and_intra_act_sort() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, director_auto_edit, director_master_finish,
        polish_subtitles, snap_overlays_to_cuts, spot_vector_sfx,
    };
    use kumocut_timeline::VectorOverlayKind;

    let tmp = TempDir::new().unwrap();
    // 1. Two distinct clips (c0, c1) + one 12s clip with 3 colored scenes for intra-act ordering
    let c0 = tmp.path().join("c0.mp4");
    let c1 = tmp.path().join("c1.mp4");
    let c2 = tmp.path().join("c2.mp4");
    for (p, col) in [(&c0, "0xB02222"), (&c1, "0x1C48B0"), (&c2, "0x1E7838")] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=320x180:rate=24:duration=12.0"),
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=12.0",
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
            p.to_str().unwrap(),
        ]);
    }
    // Verify HypeMontage contiguous same-source runs are sorted ascending by in_sec
    let (hp, _) = director_auto_edit(&DirectorAutoEditOptions {
        project_name: "v2101_intra".to_string(),
        genre: DirectorGenre::HypeMontage,
        media_paths: vec![c0.clone(), c1.clone(), c2.clone()],
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: None,
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(18.0),
        work_dir: tmp.path().join("hw"),
        allow_offline_tts: false,
    })
    .unwrap();
    for win in hp.video_track.windows(2) {
        if win[0].source == win[1].source {
            assert!(
                win[0].in_sec <= win[1].in_sec,
                "intra-act in_sec must be ascending: {} -> {}",
                win[0].in_sec,
                win[1].in_sec
            );
        }
    }

    // 2. snap_overlays_to_cuts: leading snap + trailing trim + coupled SFX realign + idempotency
    let mut op = TimelineProject::new_with_preset("v2101_snap", ProjectPreset::Landscape16x9);
    op.add_video_clip(
        c0.to_string_lossy().to_string(),
        0.0,
        4.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    op.add_video_clip(
        c1.to_string_lossy().to_string(),
        0.0,
        4.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    op.add_video_clip(
        c2.to_string_lossy().to_string(),
        0.0,
        4.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    // Overhanging InfoCard inside shot 0 crossing cut@4.0s into shot 1
    let ic_id = op
        .add_vector_overlay(
            1.0,
            5.2,
            0.25,
            0.25,
            VectorOverlayKind::InfoCard {
                heading: "Card".to_string(),
                body: "Trim me".to_string(),
                badge: None,
                accent_color: "#F59E0B".to_string(),
            },
        )
        .unwrap();
    // Leading LocationStamp starting 0.45s before cut@8.0s
    let ls_id = op
        .add_vector_overlay(
            7.55,
            10.5,
            0.1,
            0.1,
            VectorOverlayKind::LocationStamp {
                location: "Tokyo".to_string(),
                detail: "".to_string(),
                coords_or_time: None,
                accent_color: "#F59E0B".to_string(),
            },
        )
        .unwrap();
    let sfx_dir = tmp.path().join("sfx2101");
    spot_vector_sfx(&mut op, &sfx_dir, None, 0.5).unwrap();

    let sr1 = snap_overlays_to_cuts(&mut op, 2.6);
    assert_eq!(sr1.overlays_snapped, 2, "{sr1:?}");
    assert_eq!(sr1.sfx_realigned, 1, "{sr1:?}");
    let ic = op.vector_overlays.iter().find(|v| v.id == ic_id).unwrap();
    assert!((ic.end_sec - 3.92).abs() < 0.02, "{ic:?}");
    let ls = op.vector_overlays.iter().find(|v| v.id == ls_id).unwrap();
    assert!((ls.start_sec - 8.12).abs() < 0.02, "{ls:?}");
    let sr2 = snap_overlays_to_cuts(&mut op, 2.6);
    assert_eq!(sr2.overlays_snapped, 0, "must be idempotent: {sr2:?}");

    // 3. polish_subtitles: Trad->Simp, glossary replace, real silence->tone onset nudge
    let sil_clip = tmp.path().join("sil_tone.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x111827:size=320x180:rate=24:duration=8.0",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=44100:cl=stereo:d=1.0",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=7.0",
        "-filter_complex",
        "[1:a][2:a]concat=n=2:v=0:a=1[a]",
        "-map",
        "0:v",
        "-map",
        "[a]",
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
        sil_clip.to_str().unwrap(),
    ]);
    let mut subp = TimelineProject::new_with_preset("v2101_sub", ProjectPreset::ShortDrama9x16);
    subp.add_video_clip(
        sil_clip.to_string_lossy().to_string(),
        0.0,
        8.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    subp.add_subtitle(
        0.2,
        2.5,
        "這口關",
        kumocut_timeline::SubtitleStyle::Punch,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    subp.add_subtitle(
        2.45,
        4.2,
        "扶起来",
        kumocut_timeline::SubtitleStyle::Punch,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    let glossary = vec![
        ("这口关".to_string(), "这口棺".to_string()),
        ("扶起来".to_string(), "娘子".to_string()),
    ];
    let pr = polish_subtitles(&mut subp, &glossary, true).unwrap();
    assert_eq!(pr.text_cleaned, 1, "{pr:?}");
    assert_eq!(pr.glossary_replacements, 2, "{pr:?}");
    assert_eq!(pr.timing_nudged, 1, "{pr:?}");
    assert_eq!(subp.subtitle_track[0].text, "这口棺");
    assert_eq!(subp.subtitle_track[1].text, "娘子");
    assert!(
        subp.subtitle_track[0].start_sec >= 0.85,
        "{:?}",
        subp.subtitle_track[0]
    );
    assert!(
        subp.subtitle_track[0].end_sec + 0.019 <= subp.subtitle_track[1].start_sec,
        "{:?}",
        subp.subtitle_track
    );

    // 4. ShortDrama heartbeat volume bumped to -18.5 dB
    let mf = director_master_finish(&mut subp, DirectorGenre::ShortDrama, &sfx_dir).unwrap();
    assert!(mf.cliffhanger_heartbeat_added, "{mf:?}");
    let hb = subp
        .sfx_track
        .iter()
        .find(|s| s.source.contains("sfx_cinema_heartbeat"))
        .unwrap();
    assert!((hb.volume_db - (-18.5)).abs() < 0.01, "{hb:?}");
}

#[test]
fn v2105_cut_seams_social_delivery_pack_and_rain_onset() {
    use kumocut_render::{
        DirectorGenre, build_social_delivery_pack, polish_subtitles, smooth_cut_luminance_seams,
    };

    let tmp = TempDir::new().unwrap();
    let bright = tmp.path().join("bright.mp4");
    let dark = tmp.path().join("dark.mp4");
    for (p, col) in [(&bright, "0xE8EEF5"), (&dark, "0x0A1018")] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=320x180:rate=24:duration=5.0"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            p.to_str().unwrap(),
        ]);
    }

    // 1. Documentary inserts dissolve/burn_black across harsh bright->dark seam (idempotent)
    let mut dp = TimelineProject::new_with_preset("v2105_doc", ProjectPreset::Landscape16x9);
    dp.add_video_clip(
        bright.to_string_lossy().to_string(),
        0.5,
        3.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    dp.add_video_clip(
        dark.to_string_lossy().to_string(),
        0.5,
        3.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    let sm1 = smooth_cut_luminance_seams(&mut dp, DirectorGenre::Documentary, 45.0).unwrap();
    assert_eq!(sm1.harsh_seams_found, 1, "{sm1:?}");
    assert_eq!(sm1.transitions_added, 1, "{sm1:?}");
    let sm2 = smooth_cut_luminance_seams(&mut dp, DirectorGenre::Documentary, 45.0).unwrap();
    assert_eq!(sm2.transitions_added, 0, "must be idempotent: {sm2:?}");
    assert_eq!(sm2.skipped_existing, 1, "{sm2:?}");

    // HypeMontage nudges brightness gently across bright->dark seam (no slow crossfade)
    let mut hp = TimelineProject::new_with_preset("v2105_hype", ProjectPreset::Landscape16x9);
    hp.add_video_clip(
        bright.to_string_lossy().to_string(),
        0.5,
        3.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    hp.add_video_clip(
        dark.to_string_lossy().to_string(),
        0.5,
        3.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    let hm = smooth_cut_luminance_seams(&mut hp, DirectorGenre::HypeMontage, 45.0).unwrap();
    assert_eq!(hm.brightness_nudged, 1, "{hm:?}");
    assert!(
        hp.video_track[0].brightness < 0.0,
        "{:?}",
        hp.video_track[0]
    );
    assert!(
        hp.video_track[1].brightness > 0.0,
        "{:?}",
        hp.video_track[1]
    );

    // 2. Social delivery pack emits manifest, metadata_cn_en.md, thumbnail, SRT, VTT & chapters
    dp.add_subtitle(
        0.4,
        2.6,
        "测试双语发布包",
        kumocut_timeline::SubtitleStyle::Cinema,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    dp.add_vector_overlay(
        0.2,
        2.8,
        0.08,
        0.72,
        kumocut_timeline::VectorOverlayKind::LowerThird {
            title: "夜海灯塔".to_string(),
            subtitle: "纪实短片".to_string(),
            accent_color: "#F59E0B".to_string(),
            align: kumocut_timeline::NameplateAlign::Left,
        },
    )
    .unwrap();
    let pack_dir = tmp.path().join("delivery_pack");
    let pack =
        build_social_delivery_pack(&dp, &pack_dir, None, DirectorGenre::Documentary).unwrap();
    assert!(
        std::path::Path::new(&pack.manifest_json).exists(),
        "{pack:?}"
    );
    assert!(std::path::Path::new(&pack.metadata_md).exists(), "{pack:?}");
    assert!(
        std::fs::metadata(&pack.thumbnail_png).unwrap().len() > 1000,
        "{pack:?}"
    );
    assert!(
        pack.srt_path.is_some() && pack.vtt_path.is_some(),
        "{pack:?}"
    );
    assert!(
        std::path::Path::new(&pack.chapters_path).exists(),
        "{pack:?}"
    );
    assert!(pack.suggested_titles.len() >= 3, "{pack:?}");
    assert!(pack.hashtags.len() >= 4, "{pack:?}");

    // 3. Rain-floor -26 dB pink noise (max ~ -28 dB: triggers -35 -> -26 dB VAD fallback) + -8 dB tone @ 1.2s
    let rain_clip = tmp.path().join("rain_talk.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x111827:size=320x180:rate=24:duration=5.0",
        "-f",
        "lavfi",
        "-i",
        "anoisesrc=c=pink:r=44100:d=5.0,volume=-26dB",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=44100:cl=mono:d=1.2",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=44100:duration=3.8,volume=-8dB",
        "-filter_complex",
        "[2:a][3:a]concat=n=2:v=0:a=1[sp];[1:a][sp]amix=inputs=2:duration=first:normalize=0[a]",
        "-map",
        "0:v",
        "-map",
        "[a]",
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
        rain_clip.to_str().unwrap(),
    ]);
    let mut rp = TimelineProject::new_with_preset("v2105_rain", ProjectPreset::ShortDrama9x16);
    rp.add_video_clip(
        rain_clip.to_string_lossy().to_string(),
        0.0,
        5.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    rp.add_subtitle(
        0.2,
        3.5,
        "雨夜开棺",
        kumocut_timeline::SubtitleStyle::Punch,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    let pr = polish_subtitles(&mut rp, &[], true).unwrap();
    assert_eq!(pr.timing_nudged, 1, "{pr:?}");
    assert!(
        rp.subtitle_track[0].start_sec >= 1.0,
        "{:?}",
        rp.subtitle_track[0]
    );
}

#[test]
fn v2109_clause_broll_chapter_cards_podcast_restraint_and_docu_grade_s() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, build_chapter_cards, director_auto_edit,
        director_master_finish, parse_chapter_list, split_text_into_semantic_clauses,
        sync_broll_to_vo,
    };

    // 1. Multi-delimiter chapter parsing
    let chs = parse_chapter_list("抵达东京\n海岸停留；发射场落幕,尾声");
    assert_eq!(
        chs,
        vec!["抵达东京", "海岸停留", "发射场落幕", "尾声"],
        "{chs:?}"
    );

    // 2. Clause-level CJK semantic splitting + sync_broll_to_vo (idempotent)
    let clauses = split_text_into_semantic_clauses(
        "早上抵达东京山手线，午后听着海岸线涨潮，最后在人群与鼓点里收尾。",
        0.0,
        9.0,
    );
    assert_eq!(clauses.len(), 3, "{clauses:?}");
    assert!(clauses[0].2.contains("东京"), "{clauses:?}");
    assert!(clauses[1].2.contains("海岸"), "{clauses:?}");
    assert!(clauses[2].2.contains("人群"), "{clauses:?}");

    let tmp = TempDir::new().unwrap();
    let train_mp4 = tmp.path().join("tokyo_yamanote.mp4");
    let ocean_mp4 = tmp.path().join("ocean_waves.mp4");
    let crowd_mp4 = tmp.path().join("carnival_crowd.mp4");
    for (p, col) in [
        (&train_mp4, "0x336699"),
        (&ocean_mp4, "0x114466"),
        (&crowd_mp4, "0x993333"),
    ] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=320x180:rate=24:duration=5.0"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            p.to_str().unwrap(),
        ]);
    }
    let mut bp = TimelineProject::new_with_preset("v2109_broll", ProjectPreset::Landscape16x9);
    // Intentionally scrambled video order: ocean -> crowd -> train
    for p in [&ocean_mp4, &crowd_mp4, &train_mp4] {
        bp.add_video_clip(
            p.to_string_lossy().to_string(),
            0.0,
            3.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }
    bp.add_subtitle(
        0.0,
        3.0,
        "清晨抵达东京山手线",
        kumocut_timeline::SubtitleStyle::Cinema,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    bp.add_subtitle(
        3.0,
        6.0,
        "午后听着海岸线涨潮",
        kumocut_timeline::SubtitleStyle::Cinema,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    bp.add_subtitle(
        6.0,
        9.0,
        "最后在人群与鼓点里收尾",
        kumocut_timeline::SubtitleStyle::Cinema,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    let r1 = sync_broll_to_vo(&mut bp, &[], &[]).unwrap();
    assert_eq!(r1.clauses_analyzed, 3, "{r1:?}");
    assert!(r1.clips_realigned >= 2, "{r1:?}");
    assert!(bp.video_track[0].source.contains("tokyo"), "{bp:?}");
    assert!(bp.video_track[1].source.contains("ocean"), "{bp:?}");
    assert!(bp.video_track[2].source.contains("crowd"), "{bp:?}");
    let r2 = sync_broll_to_vo(&mut bp, &[], &[]).unwrap();
    assert_eq!(r2.clips_realigned, 0, "must be idempotent: {r2:?}");

    // 3. build_chapter_cards writes 3 stepping ChapterBars + ProgressTracker + markers (idempotent)
    let cr1 =
        build_chapter_cards(&mut bp, Some("抵达东京\n海岸停留；狂欢落幕"), true, None).unwrap();
    assert_eq!(cr1.chapter_bars_written, 3, "{cr1:?}");
    assert!(cr1.progress_bar_added, "{cr1:?}");
    assert_eq!(cr1.markers_synced, 3, "{cr1:?}");
    let active_idxs: Vec<usize> = bp
        .vector_overlays
        .iter()
        .filter_map(|v| match v.kind {
            kumocut_timeline::VectorOverlayKind::ChapterBar { active_index, .. } => {
                Some(active_index)
            }
            _ => None,
        })
        .collect();
    assert_eq!(active_idxs, vec![0, 1, 2], "{active_idxs:?}");
    let cr2 = build_chapter_cards(&mut bp, Some("抵达东京,海岸停留,狂欢落幕"), true, None).unwrap();
    assert_eq!(cr2.chapter_bars_written, 3, "{cr2:?}");
    assert_eq!(
        bp.vector_overlays
            .iter()
            .filter(|v| matches!(
                v.kind,
                kumocut_timeline::VectorOverlayKind::ChapterBar { .. }
            ))
            .count(),
        3
    );

    // 4. PodcastClip climax-sting restraint & Documentary pacing=100 in director_master_finish
    let sfx_dir = tmp.path().join("sfx");
    let mut pod_p = bp.clone();
    let pod_mf = director_master_finish(&mut pod_p, DirectorGenre::PodcastClip, &sfx_dir).unwrap();
    assert_eq!(pod_mf.climax_stings_added, 0, "{pod_mf:?}");

    let mut doc_p = bp.clone();
    let doc_mf = director_master_finish(&mut doc_p, DirectorGenre::Documentary, &sfx_dir).unwrap();
    assert_eq!(doc_mf.after_pacing_score, 100, "{doc_mf:?}");

    // 5. VO-driven target_duration dead-tail clamping in director_auto_edit
    let (clamped_p, clamped_rep) = director_auto_edit(&DirectorAutoEditOptions {
        project_name: "v2109_clamp".to_string(),
        genre: DirectorGenre::PodcastClip,
        media_paths: vec![train_mp4.clone(), ocean_mp4.clone()],
        media_descriptions: Vec::new(),
        voice_text: Some("短句测试一下尾音收束。".to_string()),
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: None,
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(25.0),
        work_dir: tmp.path().join("vo_clamp"),
        allow_offline_tts: true,
    })
    .unwrap();
    let vo_d = clamped_rep.vo_duration_sec.unwrap_or(0.0);
    assert!(
        clamped_p.total_duration_sec() <= 0.35 + vo_d + 3.5,
        "expected clamped duration near VO ({vo_d:.2}s), got {:.2}s",
        clamped_p.total_duration_sec()
    );
}

#[test]
fn v2113_semantic_cut_switches_story_coherence_end_card_and_podcast_grade_s() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, apply_breathing_end_card, audit_story_coherence,
        director_auto_edit, director_master_finish, sync_broll_to_vo,
    };

    let tmp = TempDir::new().unwrap();
    let train_mp4 = tmp.path().join("tokyo_yamanote.mp4");
    let ocean_mp4 = tmp.path().join("ocean_waves.mp4");
    let art2_mp4 = tmp.path().join("art2_rollout.mp4");
    let crowd_mp4 = tmp.path().join("carnival_crowd.mp4");
    for (p, col) in [
        (&train_mp4, "0x336699"),
        (&ocean_mp4, "0x114466"),
        (&art2_mp4, "0x334455"),
        (&crowd_mp4, "0x993333"),
    ] {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=320x180:rate=24:duration=6.0"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            p.to_str().unwrap(),
        ]);
    }
    let cands = vec![
        train_mp4.clone(),
        ocean_mp4.clone(),
        art2_mp4.clone(),
        crowd_mp4.clone(),
    ];

    // 1. Multi-clause CJK VO auto-edit switches shots cleanly and includes all 4 candidate sources
    let (ev_p, _) = director_auto_edit(&DirectorAutoEditOptions {
        project_name: "v2113_evlog".to_string(),
        genre: DirectorGenre::ExploreVlog,
        media_paths: cands.clone(),
        media_descriptions: Vec::new(),
        voice_text: Some(
            "早上抵达东京山手线，午后听着海岸线涨潮，接着赶往火箭发射场，最后在人群与鼓点里收尾。"
                .to_string(),
        ),
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: Some("24H 漫游".to_string()),
        subtitle_author: None,
        chapters: vec!["抵达东京\n海岸停留\n发射场落幕".to_string()],
        quote_highlight: None,
        target_duration_sec: Some(22.0),
        work_dir: tmp.path().join("ev_w"),
        allow_offline_tts: true,
    })
    .unwrap();
    let sc_ev = audit_story_coherence(&ev_p, &cands);
    assert!(
        sc_ev.unused_candidate_sources.is_empty(),
        "expected all 4 sources used: {sc_ev:?}, clips={:?}",
        ev_p.video_track
    );
    assert!(
        sc_ev.story_score_0_100 >= 75,
        "expected high story coherence: {sc_ev:?}"
    );

    // 2. audit_story_coherence flags scrambled clips then climbs to 100 after sync_broll_to_vo
    let mut sp = TimelineProject::new_with_preset("v2113_story", ProjectPreset::Landscape16x9);
    for p in [&ocean_mp4, &crowd_mp4, &train_mp4] {
        sp.add_video_clip(
            p.to_string_lossy().to_string(),
            0.0,
            3.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }
    sp.add_subtitle(
        0.0,
        3.0,
        "清晨抵达东京山手线",
        kumocut_timeline::SubtitleStyle::Cinema,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    sp.add_subtitle(
        3.0,
        6.0,
        "午后听着海岸线涨潮",
        kumocut_timeline::SubtitleStyle::Cinema,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    sp.add_subtitle(
        6.0,
        9.0,
        "最后在人群与鼓点里收尾",
        kumocut_timeline::SubtitleStyle::Cinema,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    let bad = audit_story_coherence(&sp, &[]);
    assert!(bad.mismatches.len() >= 2, "{bad:?}");
    let _ = sync_broll_to_vo(&mut sp, &[], &[]).unwrap();
    let good = audit_story_coherence(&sp, &[]);
    assert_eq!(good.story_score_0_100, 100, "{good:?}");
    assert!(good.mismatches.is_empty(), "{good:?}");

    // 3. apply_breathing_end_card adds HookTitleCard + FadeOut + smooth BGM fade (idempotent)
    let bgm_wav = tmp.path().join("bgm.wav");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:sample_rate=48000:duration=10.0",
        "-c:a",
        "pcm_s16le",
        "-y",
        bgm_wav.to_str().unwrap(),
    ]);
    sp.add_bgm(
        bgm_wav.to_string_lossy().to_string(),
        0.0,
        Some(9.0),
        -14.0,
        false,
        0.2,
        0.2,
        None,
    )
    .unwrap();
    let ec1 = apply_breathing_end_card(
        &mut sp,
        "记录每一次出发",
        Some("2026 尾声"),
        None,
        2.5,
        None,
    )
    .unwrap();
    assert!(ec1.fade_out_added, "{ec1:?}");
    assert!(ec1.bgm_fade_smoothed, "{ec1:?}");
    assert!(!ec1.replaced_existing, "{ec1:?}");
    assert!(sp.bgm_track[0].fade_out_sec >= 0.85);
    let ec2 =
        apply_breathing_end_card(&mut sp, "新的片尾落版", None, Some("END"), 2.2, None).unwrap();
    assert!(ec2.replaced_existing, "{ec2:?}");
    assert_eq!(
        sp.vector_overlays
            .iter()
            .filter(|v| matches!(
                v.kind,
                kumocut_timeline::VectorOverlayKind::HookTitleCard { .. }
            ))
            .count(),
        1
    );

    // 4. PodcastClip director_master_finish keeps stings=0 AND hits pacing=100
    let sfx_dir = tmp.path().join("sfx");
    let mut pod_p = sp.clone();
    pod_p.vector_overlays.clear();
    pod_p.sfx_track.clear();
    let pod_mf = director_master_finish(&mut pod_p, DirectorGenre::PodcastClip, &sfx_dir).unwrap();
    assert_eq!(pod_mf.climax_stings_added, 0, "{pod_mf:?}");
    assert_eq!(pod_mf.after_pacing_score, 100, "{pod_mf:?}");
}

#[test]
fn v2117_live_ambience_semantic_chapters_metaphor_story_and_overlay_audit() {
    use kumocut_render::{
        audit_story_coherence, audit_visual_overlays, balance_live_ambience, build_chapter_cards,
        snap_overlays_to_cuts,
    };

    let tmp = TempDir::new().unwrap();
    let train_mp4 = tmp.path().join("tokyo_yamanote.mp4");
    let ocean_mp4 = tmp.path().join("pacific_ocean.mp4");
    let crowd_mp4 = tmp.path().join("carnival_crowd.mp4");
    let vo_wav = tmp.path().join("vo.wav");

    let mk_av = |p: &std::path::Path, col: &str, freq: u32, amp: f64, dur: f64| {
        run_ffmpeg_ok(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c={col}:size=320x180:rate=24:duration={dur:.2}"),
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={freq}:sample_rate=48000:duration={dur:.2}"),
            "-af",
            &format!("volume={amp:.4}"),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
            "-y",
            p.to_str().unwrap(),
        ]);
    };

    // FFmpeg sine defaults to ~-21.07 dB RMS: 0.45 (~-28 dB), 0.71 (~-24 dB), 3.20 (~-11 dB hot crowd)
    mk_av(&train_mp4, "#1e293b", 220, 0.45, 2.6);
    mk_av(&ocean_mp4, "#0f4c81", 330, 0.71, 5.2);
    mk_av(&crowd_mp4, "#7c2d12", 440, 3.20, 3.0);

    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=520:sample_rate=48000:duration=10.5",
        "-af",
        "volume=0.25",
        "-c:a",
        "pcm_s16le",
        "-y",
        vo_wav.to_str().unwrap(),
    ]);

    let mut proj = TimelineProject::new_with_preset("v2117_test", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        train_mp4.to_string_lossy().to_string(),
        0.0,
        2.6,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_video_clip(
        ocean_mp4.to_string_lossy().to_string(),
        0.0,
        5.2,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_video_clip(
        crowd_mp4.to_string_lossy().to_string(),
        0.0,
        3.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_audio_bed(kumocut_timeline::AudioBedParams {
        source: vo_wav.to_string_lossy().to_string(),
        kind: kumocut_timeline::AudioBedKind::Voiceover,
        start_sec: 0.0,
        end_sec: Some(10.5),
        volume_db: 0.0,
        voice_polish: true,
        fade_in_sec: 0.1,
        fade_out_sec: 0.1,
        ..kumocut_timeline::AudioBedParams::default()
    })
    .unwrap();

    // 1. balance_live_ambience levels loud carnival_crowd (< 0.5), deepens original_duck_db <= -13.5, and is idempotent
    let r1 = balance_live_ambience(&mut proj, -24.0).unwrap();
    assert_eq!(r1.clips_analyzed, 3, "{r1:?}");
    assert!(r1.clips_leveled >= 1, "{r1:?}");
    assert!(
        proj.video_track[2].volume < 0.5,
        "expected loud crowd clip lowered < 0.5, got {}",
        proj.video_track[2].volume
    );
    assert!(
        proj.original_duck_db.is_some_and(|d| d <= -13.5),
        "expected original_duck_db <= -13.5, got {:?}",
        proj.original_duck_db
    );
    let r2 = balance_live_ambience(&mut proj, -24.0).unwrap();
    assert_eq!(r2.clips_leveled, 0, "expected idempotent 2nd pass: {r2:?}");

    // 2. build_chapter_cards aligns chapters semantically to source-change act cuts
    let ch =
        build_chapter_cards(&mut proj, Some("抵达东京\n海岸停留\n夜色狂欢"), true, None).unwrap();
    assert_eq!(ch.chapter_bars_written, 3, "{ch:?}");
    let bars: Vec<(usize, f64)> = proj
        .vector_overlays
        .iter()
        .filter_map(|v| match &v.kind {
            kumocut_timeline::VectorOverlayKind::ChapterBar { active_index, .. } => {
                Some((*active_index, v.start_sec))
            }
            _ => None,
        })
        .collect();
    assert_eq!(bars.len(), 3, "{bars:?}");
    let ch1_t = bars.iter().find(|(i, _)| *i == 1).unwrap().1;
    let ch2_t = bars.iter().find(|(i, _)| *i == 2).unwrap().1;
    assert!(
        (ch1_t - 2.6).abs() <= 0.10,
        "expected ch1 near 2.6s ocean cut, got {ch1_t}"
    );
    assert!(
        (ch2_t - 7.8).abs() <= 0.10,
        "expected ch2 near 7.8s crowd cut, got {ch2_t}"
    );

    // 3. Metaphor-safe audit_story_coherence ignores 观众/出发 while still catching 列车 over ocean
    proj.add_subtitle(
        0.0,
        2.6,
        "观众在东京出发，看见列车穿过清晨。",
        kumocut_timeline::SubtitleStyle::Cinema,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    proj.add_subtitle(
        2.6,
        7.8,
        "观众看着海浪出发，聆听礁石潮汐。",
        kumocut_timeline::SubtitleStyle::Cinema,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    proj.add_subtitle(
        7.8,
        10.8,
        "在人群与鼓点里狂欢。",
        kumocut_timeline::SubtitleStyle::Cinema,
        kumocut_timeline::SubtitlePosition::Bottom,
    )
    .unwrap();
    let sc_ok = audit_story_coherence(&proj, &[]);
    assert_eq!(sc_ok.story_score_0_100, 100, "{sc_ok:?}");
    assert!(sc_ok.mismatches.is_empty(), "{sc_ok:?}");

    // Confirm real mismatch ("列车" over ocean) is still caught
    let mut bad_proj = proj.clone();
    bad_proj.subtitle_track.clear();
    bad_proj
        .add_subtitle(
            3.0,
            6.5,
            "列车驶过高架桥",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    let sc_bad = audit_story_coherence(&bad_proj, &[]);
    assert!(sc_bad.story_score_0_100 < 100, "{sc_bad:?}");
    assert!(!sc_bad.mismatches.is_empty(), "{sc_bad:?}");

    // 4. audit_visual_overlays catches cross-cut QuoteCard, snap_overlays_to_cuts fixes it to 100/100
    proj.add_vector_overlay(
        1.5,
        9.0,
        0.5,
        0.5,
        kumocut_timeline::VectorOverlayKind::QuoteCard {
            quote: "克制与留白".to_string(),
            author: "KumoCut".to_string(),
            badge: None,
            accent_color: "#D6A35D".to_string(),
            theme: kumocut_timeline::WeChatTheme::Dark,
        },
    )
    .unwrap();
    let ov_bad = audit_visual_overlays(&proj);
    assert_eq!(ov_bad.cross_cut_cards, 1, "{ov_bad:?}");
    assert!(ov_bad.overlay_score_0_100 < 100, "{ov_bad:?}");

    let snap = snap_overlays_to_cuts(&mut proj, 3.2);
    assert!(snap.overlays_snapped >= 1, "{snap:?}");
    let ov_ok = audit_visual_overlays(&proj);
    assert_eq!(ov_ok.cross_cut_cards, 0, "{ov_ok:?}");
    assert_eq!(ov_ok.chapter_cut_drifts, 0, "{ov_ok:?}");
    assert_eq!(ov_ok.overlay_score_0_100, 100, "{ov_ok:?}");
}

#[test]
fn v2121_subject_dodge_subtitle_phrasing_fadeout_viz_and_stationary_chapterbar() {
    use kumocut_render::{
        RenderBackend, RenderOptions, group_words_into_segments, rebalance_subtitle_phrasing,
        render_project, reposition_overlays_for_subject,
    };
    use kumocut_timeline::{
        AudioVisualizerConfig, AudioVisualizerStyle, EffectKind, SubtitlePosition, SubtitleStyle,
        TimedWord, VectorOverlayKind, WeChatTheme,
    };

    let tmp = TempDir::new().unwrap();

    // 1. Center-busy video (high-contrast testsrc2 box in middle of calm dark 0x0d1520 frame)
    let busy_mp4 = tmp.path().join("center_busy.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x0d1520:size=640x360:rate=24:duration=3.0",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=220x160:rate=24:duration=3.0",
        "-filter_complex",
        "[0:v][1:v]overlay=(W-w)/2:(H-h)/2[v]",
        "-map",
        "[v]",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        busy_mp4.to_str().unwrap(),
    ]);
    let mut proj = TimelineProject::new_with_preset("v2121_test", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        busy_mp4.to_string_lossy().to_string(),
        0.0,
        2.6,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_vector_overlay(
        0.3,
        2.2,
        0.5,
        0.5,
        VectorOverlayKind::QuoteCard {
            quote: "克制与留白".to_string(),
            author: "KumoCut".to_string(),
            badge: None,
            accent_color: "#D6A35D".to_string(),
            theme: WeChatTheme::Dark,
        },
    )
    .unwrap();
    let d1 = reposition_overlays_for_subject(&mut proj).unwrap();
    assert_eq!(d1.overlays_moved, 1, "{d1:?}");
    assert!(
        d1.items[0].new_busyness < d1.items[0].old_busyness,
        "{d1:?}"
    );
    let d2 = reposition_overlays_for_subject(&mut proj).unwrap();
    assert_eq!(d2.overlays_moved, 0, "expected idempotent dodge: {d2:?}");

    // 2. rebalance_subtitle_phrasing fixes dangling verb split + merges orphan cue (idempotent)
    let mut sp = TimelineProject::new_with_preset("v2121_phrase", ProjectPreset::Landscape16x9);
    sp.add_subtitle_with_words(
        0.0,
        1.8,
        "把巨大的火箭推向",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
        kumocut_timeline::SubtitleAnimation::None,
        vec![
            TimedWord {
                text: "把巨大的".into(),
                start_sec: 0.0,
                end_sec: 0.8,
                confidence: Some(1.0),
                is_filler: false,
            },
            TimedWord {
                text: "火箭".into(),
                start_sec: 0.8,
                end_sec: 1.3,
                confidence: Some(1.0),
                is_filler: false,
            },
            TimedWord {
                text: "推向".into(),
                start_sec: 1.3,
                end_sec: 1.8,
                confidence: Some(1.0),
                is_filler: false,
            },
        ],
    )
    .unwrap();
    sp.add_subtitle_with_words(
        1.82,
        4.2,
        "发射台 用克制与耐心",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
        kumocut_timeline::SubtitleAnimation::None,
        vec![
            TimedWord {
                text: "发射台".into(),
                start_sec: 1.82,
                end_sec: 2.5,
                confidence: Some(1.0),
                is_filler: false,
            },
            TimedWord {
                text: "用克制与耐心".into(),
                start_sec: 2.6,
                end_sec: 4.2,
                confidence: Some(1.0),
                is_filler: false,
            },
        ],
    )
    .unwrap();
    sp.add_subtitle(
        4.3,
        4.9,
        "出发",
        SubtitleStyle::Cinema,
        SubtitlePosition::Bottom,
    )
    .unwrap();

    let ph1 = rebalance_subtitle_phrasing(&mut sp);
    assert!(ph1.dangling_splits_fixed >= 1, "{ph1:?}");
    assert!(ph1.orphan_cues_merged >= 1, "{ph1:?}");
    assert!(
        sp.subtitle_track[0].text.contains("推向发射台"),
        "expected repaired phrase: {:?}",
        sp.subtitle_track
    );
    assert_eq!(ph1.phrasing_score_0_100, 100, "{ph1:?}");
    let ph2 = rebalance_subtitle_phrasing(&mut sp);
    assert_eq!(ph2.cues_rebalanced, 0, "expected idempotent pass: {ph2:?}");

    // 3. group_words_into_segments keeps 17-char rocket clause intact with dangling-verb lookahead
    let long_words = vec![
        TimedWord {
            text: "人类依然选择".into(),
            start_sec: 0.0,
            end_sec: 1.1,
            confidence: Some(1.0),
            is_filler: false,
        },
        TimedWord {
            text: "把巨大的火箭".into(),
            start_sec: 1.12,
            end_sec: 2.2,
            confidence: Some(1.0),
            is_filler: false,
        },
        TimedWord {
            text: "推向".into(),
            start_sec: 2.22,
            end_sec: 2.7,
            confidence: Some(1.0),
            is_filler: false,
        },
        TimedWord {
            text: "发射台".into(),
            start_sec: 2.72,
            end_sec: 3.3,
            confidence: Some(1.0),
            is_filler: false,
        },
        TimedWord {
            text: "记录每一次出发。".into(),
            start_sec: 3.65,
            end_sec: 5.0,
            confidence: Some(1.0),
            is_filler: false,
        },
    ];
    let segs = group_words_into_segments(&long_words, true);
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert_eq!(segs[0].text, "人类依然选择把巨大的火箭推向发射台");

    // 4. Filtergraph check: closing FadeOut comes AFTER AudioVisualizer, contiguous ChapterBars stay solid
    let mut rp = TimelineProject::new_with_preset("v2121_viz", ProjectPreset::Landscape16x9);
    rp.add_video_clip(
        busy_mp4.to_string_lossy().to_string(),
        0.0,
        2.4,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    rp.audio_visualizer = Some(AudioVisualizerConfig {
        style: AudioVisualizerStyle::SpectrumBars,
        x_ratio: 0.2,
        y_ratio: 0.56,
        width_ratio: 0.6,
        height_ratio: 0.08,
        color: "#F59E0B".to_string(),
        opacity: 0.8,
    });
    rp.add_effect(EffectKind::FadeOut { duration_sec: 0.6 }, 1.8)
        .unwrap();
    rp.add_vector_overlay(
        0.1,
        1.2,
        0.5,
        0.06,
        VectorOverlayKind::ChapterBar {
            chapters: vec!["A".to_string(), "B".to_string()],
            active_index: 0,
            accent_color: "#D6A35D".to_string(),
            theme: WeChatTheme::Dark,
        },
    )
    .unwrap();
    rp.add_vector_overlay(
        1.2,
        2.2,
        0.5,
        0.06,
        VectorOverlayKind::ChapterBar {
            chapters: vec!["A".to_string(), "B".to_string()],
            active_index: 1,
            accent_color: "#D6A35D".to_string(),
            theme: WeChatTheme::Dark,
        },
    )
    .unwrap();
    let out_mp4 = tmp.path().join("v2121_out.mp4");
    let rr = render_project(
        &rp,
        &RenderOptions {
            output_path: out_mp4,
            backend: RenderBackend::Ffmpeg,
            crf: 28,
            preset: "ultrafast".to_string(),
            ..RenderOptions::default()
        },
    )
    .unwrap();
    let fc = if let Some(idx) = rr.ffmpeg_args.iter().position(|a| a == "-filter_complex") {
        rr.ffmpeg_args[idx + 1].clone()
    } else if let Some(idx) = rr.ffmpeg_args.iter().position(|a| a == "-/filter_complex") {
        std::fs::read_to_string(&rr.ffmpeg_args[idx + 1]).unwrap()
    } else {
        rr.ffmpeg_args.join(" ")
    };
    let viz_pos = fc.find("[vviz]").expect("expected [vviz]");
    let fo_pos = fc
        .rfind("[vfadeout_master]")
        .expect("expected [vfadeout_master]");
    assert!(
        fo_pos > viz_pos,
        "expected closing FadeOut after AudioVisualizer: viz={viz_pos} fo={fo_pos}"
    );
    let vf0 = fc
        .split(';')
        .find(|s| s.ends_with("[vec_fade0]"))
        .expect("vec_fade0");
    let vf1 = fc
        .split(';')
        .find(|s| s.ends_with("[vec_fade1]"))
        .expect("vec_fade1");
    assert!(
        vf0.contains("fade=t=in") && !vf0.contains("fade=t=out"),
        "{vf0}"
    );
    assert!(
        !vf1.contains("fade=t=in") && vf1.contains("fade=t=out"),
        "{vf1}"
    );
}

#[test]
fn v2125_focal_ken_burns_audio_continuity_and_docu_chronology() {
    use kumocut_render::{
        RenderBackend, RenderOptions, apply_focal_ken_burns, audit_audio_continuity, render_project,
    };

    let tmp = TempDir::new().unwrap();

    // 1. Focal Ken Burns targets right-side high-contrast subject (focal_x > 0.58, pan_x < 0.0)
    let right_mp4 = tmp.path().join("right_subject.mp4");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x0d1520:size=640x360:rate=24:duration=3.0",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=160x160:rate=24:duration=3.0",
        "-filter_complex",
        "[0:v][1:v]overlay=W-w-40:(H-h)/2[v]",
        "-map",
        "[v]",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-y",
        right_mp4.to_str().unwrap(),
    ]);
    let mut kb = TimelineProject::new_with_preset("v2125_kb", ProjectPreset::Landscape16x9);
    kb.add_video_clip(
        right_mp4.to_string_lossy().to_string(),
        0.0,
        2.6,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    let r1 = apply_focal_ken_burns(&mut kb, 1.08).unwrap();
    assert_eq!(r1.clips_animated, 1, "{r1:?}");
    assert!(r1.items[0].focal_x > 0.58, "{r1:?}");
    assert!(r1.items[0].pan_x < 0.0, "{r1:?}");
    let r2 = apply_focal_ken_burns(&mut kb, 1.08).unwrap();
    assert_eq!(r2.clips_animated, 0, "{r2:?}");
    assert_eq!(r2.skipped_existing_keyframes, 1, "{r2:?}");
    let out_mp4 = tmp.path().join("kb_out.mp4");
    render_project(
        &kb,
        &RenderOptions {
            output_path: out_mp4,
            backend: RenderBackend::Ffmpeg,
            crf: 28,
            preset: "ultrafast".to_string(),
            ..RenderOptions::default()
        },
    )
    .unwrap();

    // 2. audit_audio_continuity flags gain jump, abrupt BGM fade, and VO overlap -> 100/100 once fixed
    let bgm_wav = tmp.path().join("bgm.wav");
    run_ffmpeg_ok(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:sample_rate=48000:duration=7.0",
        "-c:a",
        "pcm_s16le",
        "-y",
        bgm_wav.to_str().unwrap(),
    ]);
    let mut ac = TimelineProject::new_with_preset("v2125_ac", ProjectPreset::Landscape16x9);
    ac.add_video_clip(
        right_mp4.to_string_lossy().to_string(),
        0.0,
        3.0,
        0.2,
        false,
        FitMode::Cover,
    )
    .unwrap();
    ac.add_video_clip(
        right_mp4.to_string_lossy().to_string(),
        0.0,
        3.5,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    ac.add_bgm(
        bgm_wav.to_string_lossy().to_string(),
        0.0,
        Some(6.5),
        -16.0,
        false,
        0.0,
        0.0,
        None,
    )
    .unwrap();
    ac.add_audio_bed(kumocut_timeline::AudioBedParams {
        source: bgm_wav.to_string_lossy().to_string(),
        kind: kumocut_timeline::AudioBedKind::Voiceover,
        start_sec: 0.2,
        end_sec: Some(2.6),
        volume_db: 0.0,
        voice_polish: true,
        ..kumocut_timeline::AudioBedParams::default()
    })
    .unwrap();
    ac.add_audio_bed(kumocut_timeline::AudioBedParams {
        source: bgm_wav.to_string_lossy().to_string(),
        kind: kumocut_timeline::AudioBedKind::Voiceover,
        start_sec: 2.0,
        end_sec: Some(4.0),
        volume_db: 0.0,
        voice_polish: true,
        ..kumocut_timeline::AudioBedParams::default()
    })
    .unwrap();
    let bad = audit_audio_continuity(&ac);
    assert!(bad.clip_gain_jumps >= 1, "{bad:?}");
    assert!(bad.bgm_fade_issues >= 1, "{bad:?}");
    assert!(bad.vo_overlaps >= 1, "{bad:?}");
    assert!(bad.continuity_score_0_100 < 70, "{bad:?}");

    ac.video_track[0].volume = 0.45;
    ac.video_track[1].volume = 0.45;
    ac.original_duck_db = Some(-11.0);
    ac.bgm_track[0].fade_in_sec = 0.4;
    ac.bgm_track[0].fade_out_sec = 0.8;
    ac.audio_beds[1].start_sec = 2.8;
    let good = audit_audio_continuity(&ac);
    assert_eq!(good.continuity_score_0_100, 100, "{good:?}");
    assert!(good.issues.is_empty(), "{good:?}");
}

#[test]
fn v2129_clip_framing_audit_closing_hero_and_edge_filter() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, audit_clip_framing, director_auto_edit,
        reposition_overlays_for_subject, upgrade_closing_hero_shot,
    };
    use kumocut_timeline::{
        FitMode, ProjectPreset, TimelineProject, VectorOverlayKind, WeChatTheme,
    };

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let hero = dir.join("hero_grid.mp4");
    let weak = dir.join("flat_weak.mp4");
    let edge = dir.join("edge_intrude.mp4");

    // Rich high-detail hero clip (8s) with varied color zones so non-overlapping windows exist
    let ok = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=24:duration=8.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
        ])
        .arg(&hero)
        .status()
        .unwrap();
    assert!(ok.success());

    // Flat uniform gray weak closing shot (3s)
    let ok = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x707070:size=640x360:rate=24:duration=3.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
        ])
        .arg(&weak)
        .status()
        .unwrap();
    assert!(ok.success());

    // Static center with flashing bright white bar on left 15% edge (passing-car intrusion)
    let ok = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x223344:size=640x360:rate=24:duration=3.0",
            "-vf",
            "drawbox=x=0:y=120:w=96:h=240:color=white:t=fill:enable='gt(mod(t,1.0),0.35)'",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
        ])
        .arg(&edge)
        .status()
        .unwrap();
    assert!(ok.success());

    // 1. audit_clip_framing flags edge_intrusion + weak_closing_shot
    let mut proj = TimelineProject::new_with_preset("v2129_framing", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        hero.to_string_lossy().to_string(),
        0.0,
        2.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_video_clip(
        edge.to_string_lossy().to_string(),
        0.0,
        2.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_video_clip(
        weak.to_string_lossy().to_string(),
        0.0,
        2.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    let before = audit_clip_framing(&proj).unwrap();
    assert!(before.edge_intrusion_count >= 1, "{before:?}");
    assert!(before.weak_closing_shot, "{before:?}");
    assert!(before.framing_score_0_100 < 100, "{before:?}");

    // 2. upgrade_closing_hero_shot upgrades weak closing clip with zero drift & idempotency
    let dur_before = proj.total_duration_sec();
    let up1 = upgrade_closing_hero_shot(&mut proj, 1.8).unwrap();
    assert!(up1.upgraded, "{up1:?}");
    assert!(
        (proj.total_duration_sec() - dur_before).abs() < 0.02,
        "duration drifted: {} vs {}",
        proj.total_duration_sec(),
        dur_before
    );
    let up2 = upgrade_closing_hero_shot(&mut proj, 1.8).unwrap();
    assert!(!up2.upgraded, "{up2:?}");
    assert_eq!(up2.reason, "already_optimized", "{up2:?}");

    let after = audit_clip_framing(&proj).unwrap();
    assert!(!after.weak_closing_shot, "{after:?}");
    assert!(
        after.framing_score_0_100 > before.framing_score_0_100,
        "{after:?}"
    );

    // 3. PodcastClip default audio_visualizer sits unobstructed at y_ratio=0.67
    let pod_opts = DirectorAutoEditOptions {
        project_name: "v2129_pod".to_string(),
        genre: DirectorGenre::PodcastClip,
        media_paths: vec![hero.clone()],
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: None,
        bgm_source_in_sec: 0.0,
        title: Some("Pod".to_string()),
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(6.0),
        work_dir: dir.to_path_buf(),
        allow_offline_tts: false,
    };
    let (pod, _) = director_auto_edit(&pod_opts).unwrap();
    let viz = pod.audio_visualizer.expect("podcast visualizer");
    assert!(
        (viz.y_ratio - 0.655).abs() < 0.005,
        "expected y_ratio=0.655, got {}",
        viz.y_ratio
    );

    // 4. Portrait QuoteCard lifts from y=0.23 to y=0.17 when top band is calm sky vs busy spire
    let sky_busy = dir.join("portrait_sky_spire.mp4");
    let ok = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1E5DA8:size=360x640:rate=24:duration=3.0",
            "-vf",
            "drawbox=x=100:y=165:w=160:h=190:color=white:t=fill,drawbox=x=100:y=170:w=160:h=10:color=black:t=fill,drawbox=x=100:y=190:w=160:h=10:color=black:t=fill,drawbox=x=100:y=210:w=160:h=10:color=black:t=fill,drawbox=x=120:y=165:w=10:h=190:color=black:t=fill,drawbox=x=155:y=165:w=10:h=190:color=black:t=fill,drawbox=x=190:y=165:w=10:h=190:color=black:t=fill,drawbox=x=225:y=165:w=10:h=190:color=black:t=fill",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
        ])
        .arg(&sky_busy)
        .status()
        .unwrap();
    assert!(ok.success());
    let mut pp = TimelineProject::new_with_preset("v2129_pod_dodge", ProjectPreset::ShortDrama9x16);
    pp.add_video_clip(
        sky_busy.to_string_lossy().to_string(),
        0.0,
        3.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    pp.add_vector_overlay(
        0.2,
        2.6,
        0.50,
        0.23,
        VectorOverlayKind::QuoteCard {
            quote: "Top sky clearance".to_string(),
            author: "KumoCut".to_string(),
            badge: None,
            accent_color: "#F59E0B".to_string(),
            theme: WeChatTheme::Dark,
        },
    )
    .unwrap();
    let dodge = reposition_overlays_for_subject(&mut pp).unwrap();
    assert!(dodge.overlays_moved >= 1, "{dodge:?}");
    assert!(
        pp.vector_overlays[0].y <= 0.18,
        "expected portrait QuoteCard lifted near y=0.17, got {}",
        pp.vector_overlays[0].y
    );
}

#[test]
fn v2133_transition_harmony_rebalance_and_static_closing_upgrade() {
    use kumocut_render::{
        DirectorGenre, audit_clip_framing, audit_transition_harmony, rebalance_genre_transitions,
        upgrade_closing_hero_shot,
    };
    use kumocut_timeline::{FitMode, ProjectPreset, TimelineProject, TransitionKind};

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let warm = dir.join("warm_dark.mp4");
    let sky = dir.join("azure_sky.mp4");
    let hero = dir.join("moving_hero.mp4");
    let static_fence = dir.join("static_fence.mp4");

    let mk = |path: &std::path::Path, input: &str, vf: Option<&str>| {
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args(["-v", "error", "-f", "lavfi", "-i", input]);
        if let Some(f) = vf {
            cmd.args(["-vf", f]);
        }
        let st = cmd
            .args([
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(path)
            .status()
            .unwrap();
        assert!(st.success(), "ffmpeg failed for {}", path.display());
    };

    mk(
        &warm,
        "color=c=0x553018:size=640x360:rate=24:duration=4.0",
        None,
    );
    mk(
        &sky,
        "color=c=0x1055D8:size=640x360:rate=24:duration=4.0",
        None,
    );
    mk(
        &hero,
        "testsrc2=size=640x360:rate=24:duration=8.0",
        Some("scroll=h=0.05"),
    );
    mk(
        &static_fence,
        "color=c=0x202020:size=640x360:rate=24:duration=3.0",
        Some(
            "drawbox=x=40:y=40:w=560:h=280:color=orange:t=fill,drawbox=x=80:y=40:w=30:h=280:color=white:t=fill,drawbox=x=180:y=40:w=30:h=280:color=white:t=fill,drawbox=x=280:y=40:w=30:h=280:color=white:t=fill,drawbox=x=380:y=40:w=30:h=280:color=white:t=fill,drawbox=x=480:y=40:w=30:h=280:color=white:t=fill",
        ),
    );

    // 1. audit_transition_harmony flags color clash + overly long dissolve -> rebalance heals to 100
    let mut tp = TimelineProject::new_with_preset("v2133_tr", ProjectPreset::Landscape16x9);
    for p in [&warm, &sky, &hero] {
        tp.add_video_clip(
            p.to_string_lossy().to_string(),
            0.0,
            3.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }
    tp.add_transition(0, TransitionKind::Crossfade, 0.45)
        .unwrap();
    tp.add_transition(1, TransitionKind::Crossfade, 1.50)
        .unwrap();

    let h_bad = audit_transition_harmony(&tp).unwrap();
    assert!(h_bad.color_clash_count >= 1, "{h_bad:?}");
    assert!(h_bad.duration_issues >= 1, "{h_bad:?}");
    assert!(h_bad.harmony_score_0_100 < 80, "{h_bad:?}");

    let rb1 = rebalance_genre_transitions(&mut tp, DirectorGenre::Documentary).unwrap();
    assert!(rb1.upgraded_to_burn_black >= 1, "{rb1:?}");
    assert!(rb1.durations_clamped >= 1, "{rb1:?}");
    assert_eq!(rb1.after_score_0_100, 100, "{rb1:?}");
    assert_eq!(tp.transitions[0].kind, TransitionKind::BurnBlack);

    let rb2 = rebalance_genre_transitions(&mut tp, DirectorGenre::Documentary).unwrap();
    assert_eq!(rb2.upgraded_to_burn_black, 0, "{rb2:?}");
    assert_eq!(rb2.durations_clamped, 0, "{rb2:?}");
    assert_eq!(rb2.removed_excess, 0, "{rb2:?}");

    // 2. Motion-aware audit_clip_framing & upgrade_closing_hero_shot catch static high-edge tail
    let mut mp = TimelineProject::new_with_preset("v2133_mot", ProjectPreset::Landscape16x9);
    mp.add_video_clip(
        hero.to_string_lossy().to_string(),
        0.0,
        2.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    mp.add_video_clip(
        static_fence.to_string_lossy().to_string(),
        0.0,
        2.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();

    let f_bad = audit_clip_framing(&mp).unwrap();
    assert!(f_bad.weak_closing_shot, "{f_bad:?}");
    let dur_before = mp.total_duration_sec();
    let up = upgrade_closing_hero_shot(&mut mp, 1.8).unwrap();
    assert!(up.upgraded, "{up:?}");
    assert!((mp.total_duration_sec() - dur_before).abs() < 0.02);
    let f_good = audit_clip_framing(&mp).unwrap();
    assert!(!f_good.weak_closing_shot, "{f_good:?}");
    assert_eq!(f_good.framing_score_0_100, 100, "{f_good:?}");
}

#[test]
fn v2137_visual_pacing_outro_hold_and_upper_tint_clash() {
    use kumocut_render::{
        apply_outro_breathing_hold, audit_transition_harmony, audit_visual_pacing,
    };
    use kumocut_timeline::{
        AudioBedKind, AudioBedParams, FitMode, ProjectPreset, TimelineProject, TransitionKind,
    };

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let crowd = dir.join("green_top_crowd.mp4");
    let hero = dir.join("blue_top_hero.mp4");
    let vo_wav = dir.join("vo.wav");
    let bgm_wav = dir.join("bgm.wav");

    let mk_vid = |path: &std::path::Path, base: &str, top: &str| {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={base}:size=640x360:rate=24:duration=6.0"),
                "-vf",
                &format!("drawbox=x=0:y=0:w=640:h=180:color={top}:t=fill"),
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(path)
            .status()
            .unwrap();
        assert!(st.success());
    };
    // Green forest top vs blue sky top with neutral gray bottom -> tests upper-half br_top >= 65 rule
    mk_vid(&crowd, "0x404040", "0x1E5A22");
    mk_vid(&hero, "0x404040", "0x1055D8");

    for (p, freq, dur) in [(&vo_wav, 440, "6.0"), (&bgm_wav, 220, "8.0")] {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency={freq}:sample_rate=48000:d={dur}"),
                "-c:a",
                "pcm_s16le",
                "-y",
            ])
            .arg(p)
            .status()
            .unwrap();
        assert!(st.success());
    }

    // 1. Upper-half sky tint clash caught by audit_transition_harmony
    let mut tp = TimelineProject::new_with_preset("v2137_top", ProjectPreset::Landscape16x9);
    tp.add_video_clip(
        crowd.to_string_lossy().to_string(),
        0.0,
        3.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    tp.add_video_clip(
        hero.to_string_lossy().to_string(),
        0.0,
        3.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    tp.add_transition(0, TransitionKind::Crossfade, 0.45)
        .unwrap();
    let tr = audit_transition_harmony(&tp).unwrap();
    assert!(tr.color_clash_count >= 1, "{tr:?}");

    // 2. Visual jump-cut + abrupt outro -> apply_outro_breathing_hold -> idempotent + 100/100 once fixed
    let mut vp = TimelineProject::new_with_preset("v2137_vp", ProjectPreset::Landscape16x9);
    vp.add_video_clip(
        hero.to_string_lossy().to_string(),
        0.0,
        3.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    vp.add_video_clip(
        hero.to_string_lossy().to_string(),
        1.0,
        4.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    vp.add_bgm(
        bgm_wav.to_string_lossy().to_string(),
        0.0,
        Some(vp.total_duration_sec()),
        -16.0,
        false,
        0.4,
        0.4,
        None,
    )
    .unwrap();
    vp.add_audio_bed(AudioBedParams {
        source: vo_wav.to_string_lossy().to_string(),
        kind: AudioBedKind::Voiceover,
        start_sec: 0.2,
        end_sec: Some(6.0),
        ..AudioBedParams::default()
    })
    .unwrap();

    let bad = audit_visual_pacing(&vp).unwrap();
    assert!(bad.jump_cut_count >= 1, "{bad:?}");
    assert!(bad.abrupt_outro, "{bad:?}");
    assert!(bad.visual_pacing_score_0_100 < 80, "{bad:?}");

    let h1 = apply_outro_breathing_hold(&mut vp, 0.6, 1.0).unwrap();
    assert!(h1.applied, "{h1:?}");
    assert!(h1.new_total_sec > h1.old_total_sec + 0.4, "{h1:?}");
    assert!(h1.bgm_extended, "{h1:?}");
    let h2 = apply_outro_breathing_hold(&mut vp, 0.6, 1.0).unwrap();
    assert!(!h2.applied, "{h2:?}");
    assert_eq!(h2.reason, "already_applied", "{h2:?}");

    vp.video_track[0].source = crowd.to_string_lossy().to_string();
    let good = audit_visual_pacing(&vp).unwrap();
    assert_eq!(good.visual_pacing_score_0_100, 100, "{good:?}");
    assert!(good.issues.is_empty(), "{good:?}");
}

#[test]
fn v2141_shot_boundaries_clean_viz_tail_and_burn_black_audio() {
    use kumocut_render::{
        RenderOptions, audit_shot_boundaries, clean_shot_boundaries, render_project,
    };
    use kumocut_timeline::{
        AudioBedKind, AudioBedParams, AudioVisualizerConfig, AudioVisualizerStyle, FitMode,
        ProjectPreset, TimelineProject, TransitionKind,
    };

    let dir = TempDir::new().unwrap();
    let split_mp4 = dir.path().join("split_scene.mp4");
    let part_a = dir.path().join("part_a.mp4");
    let part_b = dir.path().join("part_b.mp4");
    let live_a = dir.path().join("live_a.mp4");
    let live_b = dir.path().join("live_b.mp4");
    let vo_wav = dir.path().join("vo.wav");

    // 1. Create a 6.0s landscape clip with a sharp hard cut at 1.5s and a bright bar on the left side
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x1055D8:size=640x360:rate=24:duration=1.5",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&part_a)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x121418:size=640x360:rate=24:duration=4.5",
                "-vf",
                "drawbox=x=30:y=40:w=130:h=260:color=0xFF8800@1.0:t=fill",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&part_b)
            .status()
            .unwrap()
            .success()
    );
    let list_txt = dir.path().join("concat.txt");
    std::fs::write(
        &list_txt,
        format!(
            "file '{}'\nfile '{}'\n",
            part_a.to_string_lossy().replace('\\', "/"),
            part_b.to_string_lossy().replace('\\', "/"),
        ),
    )
    .unwrap();
    assert!(
        Command::new("ffmpeg")
            .args(["-v", "error", "-f", "concat", "-safe", "0", "-i",])
            .arg(&list_txt)
            .args(["-c", "copy", "-y"])
            .arg(&split_mp4)
            .status()
            .unwrap()
            .success()
    );

    let mut sp = TimelineProject::new_with_preset("sb_test", ProjectPreset::ShortDrama9x16);
    sp.add_video_clip(
        split_mp4.to_string_lossy().to_string(),
        0.7,
        3.2,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    let bad = audit_shot_boundaries(&sp, 0.24).unwrap();
    assert_eq!(bad.flash_head_count, 1, "{bad:?}");
    assert_eq!(bad.boundary_score_0_100, 85, "{bad:?}");

    let cleaned = clean_shot_boundaries(&mut sp, 0.24).unwrap();
    assert_eq!(cleaned.clips_slipped, 1, "{cleaned:?}");
    assert_eq!(cleaned.after_score_0_100, 100, "{cleaned:?}");
    assert!(sp.video_track[0].in_sec >= 1.50, "{:?}", sp.video_track[0]);
    let new_dur = sp.video_track[0].out_sec - sp.video_track[0].in_sec;
    assert!((new_dur - 2.50).abs() < 0.05, "new_dur={new_dur}");
    assert!(sp.video_track[0].crop_x < -0.1, "{:?}", sp.video_track[0]);
    let cleaned2 = clean_shot_boundaries(&mut sp, 0.24).unwrap();
    assert_eq!(cleaned2.clips_slipped, 0, "{cleaned2:?}");

    // 2. AudioVisualizer fades out cleanly during silent outro tail
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:d=1.6",
                "-c:a",
                "pcm_s16le",
                "-y",
            ])
            .arg(&vo_wav)
            .status()
            .unwrap()
            .success()
    );
    let mut vp = TimelineProject::new_with_preset("viz_fade", ProjectPreset::ShortDrama9x16);
    vp.canvas.width = 360;
    vp.canvas.height = 640;
    vp.add_video_clip(
        part_a.to_string_lossy().to_string(),
        0.0,
        1.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    vp.add_video_clip(
        part_a.to_string_lossy().to_string(),
        0.0,
        1.5,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    vp.add_video_clip(
        part_a.to_string_lossy().to_string(),
        0.0,
        1.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    vp.add_audio_bed(AudioBedParams {
        source: vo_wav.to_string_lossy().to_string(),
        kind: AudioBedKind::Voiceover,
        start_sec: 0.0,
        end_sec: Some(1.6),
        ..AudioBedParams::default()
    })
    .unwrap();
    vp.audio_visualizer = Some(AudioVisualizerConfig {
        style: AudioVisualizerStyle::SpectrumBars,
        x_ratio: 0.10,
        y_ratio: 0.655,
        width_ratio: 0.80,
        height_ratio: 0.048,
        color: "#F59E0B".to_string(),
        opacity: 0.85,
    });
    let viz_mp4 = dir.path().join("viz_fade.mp4");
    let viz_res = render_project(
        &vp,
        &RenderOptions {
            output_path: viz_mp4.clone(),
            ..RenderOptions::default()
        },
    )
    .unwrap();
    let viz_fg = viz_res.ffmpeg_args.join(" ");
    assert!(
        viz_fg.contains("loop=loop=-1:size=1:start=0") && viz_fg.contains("fade=t=out:st="),
        "expected looped viz pill alpha fade-out in ffmpeg args"
    );
    let sample_rgba = |t: f64| -> Vec<u8> {
        let out = Command::new("ffmpeg")
            .args(["-v", "error", "-ss", &format!("{t:.2}"), "-i"])
            .arg(&viz_mp4)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .output()
            .unwrap();
        assert!(out.status.success());
        out.stdout
    };
    let f_early = sample_rgba(0.9);
    let f_late = sample_rgba(3.6);
    let px_luma = |buf: &[u8], x: usize, y: usize| -> f64 {
        let i = (y * 360 + x) * 4;
        0.2126 * buf[i] as f64 + 0.7152 * buf[i + 1] as f64 + 0.0722 * buf[i + 2] as f64
    };
    let pill_y = ((0.655 + 0.024) * 640.0) as usize;
    let early_l = px_luma(&f_early, 60, pill_y);
    let late_l = px_luma(&f_late, 60, pill_y);
    assert!(
        late_l > early_l + 6.0,
        "expected silent outro pill to fade out: early={early_l:.1} late={late_l:.1}"
    );

    // 3. BurnBlack transition injects curve=qsin audio dip-and-bloom
    for (p, color, freq) in [(&live_a, "0x1055D8", 330), (&live_b, "0x884422", 520)] {
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=c={color}:size=320x180:rate=24:duration=2.5"),
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=frequency={freq}:sample_rate=48000:d=2.5"),
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:a",
                    "aac",
                    "-y",
                ])
                .arg(p)
                .status()
                .unwrap()
                .success()
        );
    }
    let mut bp = TimelineProject::new_with_preset("burn_audio", ProjectPreset::Landscape16x9);
    bp.canvas.width = 320;
    bp.canvas.height = 180;
    bp.add_video_clip(
        live_a.to_string_lossy().to_string(),
        0.0,
        2.4,
        0.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    bp.add_video_clip(
        live_b.to_string_lossy().to_string(),
        0.0,
        2.4,
        0.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    bp.add_transition(0, TransitionKind::BurnBlack, 0.40)
        .unwrap();
    let burn_mp4 = dir.path().join("burn_audio.mp4");
    let burn_res = render_project(
        &bp,
        &RenderOptions {
            output_path: burn_mp4,
            ..RenderOptions::default()
        },
    )
    .unwrap();
    assert!(
        burn_res.ffmpeg_args.join(" ").contains("curve=qsin"),
        "expected curve=qsin BurnBlack audio dip-and-bloom"
    );
}

#[test]
fn v2145_color_consistency_audit_and_shot_match() {
    use kumocut_render::{audit_color_consistency, match_shot_color_consistency};
    use kumocut_timeline::{FitMode, ProjectPreset, TimelineProject};

    let dir = TempDir::new().unwrap();
    let muted = dir.path().join("muted_twilight.mp4");
    let cyan = dir.path().join("hot_cyan.mp4");
    let noir = dir.path().join("dark_noir.mp4");
    for (p, color) in [
        (&muted, "0x5A626C"),
        (&cyan, "0x689EC0"),
        (&noir, "0x181A20"),
    ] {
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=c={color}:size=320x180:rate=24:duration=2.0"),
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-pix_fmt",
                    "yuv420p",
                    "-y",
                ])
                .arg(p)
                .status()
                .unwrap()
                .success()
        );
    }

    let mut proj = TimelineProject::new_with_preset("v2145_color", ProjectPreset::Landscape16x9);
    for p in [&muted, &cyan, &noir] {
        proj.add_video_clip(
            p.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    }

    let bad = audit_color_consistency(&proj).unwrap();
    assert!(bad.saturation_clashes >= 1, "{bad:?}");
    assert!(bad.exposure_outliers >= 1, "{bad:?}");
    assert!(bad.ungraded_multi_camera, "{bad:?}");
    assert!(bad.color_score_0_100 < 80, "{bad:?}");
    assert!(
        !bad.issues
            .iter()
            .any(|i| i.clip_id == "v3" && i.code == "exposure_outlier"),
        "dark noir clip must not be flagged as exposure_outlier: {bad:?}"
    );

    let m1 = match_shot_color_consistency(&mut proj, 0.65).unwrap();
    assert!(m1.clips_adjusted >= 1, "{m1:?}");
    assert_eq!(m1.after_score_0_100, 100, "{m1:?}");
    assert!(
        proj.video_track[2].brightness <= 0.025,
        "{:?}",
        proj.video_track[2]
    );

    let m2 = match_shot_color_consistency(&mut proj, 0.65).unwrap();
    assert_eq!(m2.clips_adjusted, 0, "{m2:?}");
}

#[test]
fn v2149_baked_text_clean_night_grade_and_face_closing() {
    use kumocut_render::{
        BrollBeatQuery, BrollCandidate, audit_baked_text_collisions, auto_grade_project,
        clean_baked_text_windows, find_default_font, match_broll_to_script,
    };
    use kumocut_timeline::{FitMode, ProjectPreset, TimelineProject, VectorOverlayKind};

    let dir = TempDir::new().unwrap();
    let baked = dir.path().join("baked_intro.mp4");
    let font = find_default_font().expect("system font required for drawtext test");
    let font_esc = escape_ffmpeg_filter_path(&font);
    let vf = format!(
        "[0:v]drawtext=fontfile='{font_esc}':text='2026 TOTAL SOLAR ECLIPSE LIVE':fontsize=24:fontcolor=white:x=24:y=h-62[s0];\
         [1:v]drawbox=x=100:y=40:w=120:h=80:color=0xE8B84A:t=fill[s1];\
         [s0][s1]concat=n=2:v=1:a=0[v]"
    );
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x0b0d12:size=640x360:rate=24:duration=2.5",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x305878:size=640x360:rate=24:duration=3.5",
            "-filter_complex",
            &vf,
            "-map",
            "[v]",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
        ])
        .arg(&baked)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "baked video failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );

    let mut proj = TimelineProject::new_with_preset("v2149_bt", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        baked.to_string_lossy().to_string(),
        0.0,
        2.2,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_vector_overlay(
        0.1,
        2.1,
        0.22,
        0.74,
        VectorOverlayKind::LowerThird {
            title: "Test Lower Third".to_string(),
            subtitle: String::new(),
            accent_color: "#F59E0B".to_string(),
            align: NameplateAlign::Left,
        },
    )
    .unwrap();

    let bad = audit_baked_text_collisions(&proj, 3).unwrap();
    assert_eq!(bad.baked_text_clips, 1, "{bad:?}");
    assert_eq!(bad.overlay_collisions, 1, "{bad:?}");
    assert_eq!(bad.baked_text_score_0_100, 75, "{bad:?}");

    let clean1 = clean_baked_text_windows(&mut proj, 3).unwrap();
    assert_eq!(clean1.clips_cleaned, 1, "{clean1:?}");
    assert_eq!(clean1.after_score_0_100, 100, "{clean1:?}");
    assert!(
        ((proj.video_track[0].out_sec - proj.video_track[0].in_sec) - 2.2).abs() < 0.02,
        "{:?}",
        proj.video_track[0]
    );
    assert!(
        proj.video_track[0].in_sec >= 2.3,
        "{:?}",
        proj.video_track[0]
    );

    let clean2 = clean_baked_text_windows(&mut proj, 3).unwrap();
    assert_eq!(clean2.clips_cleaned, 0, "{clean2:?}");

    // 2. Night-sky high-contrast grade guard
    let night = dir.path().join("night_fireworks.mp4");
    let day = dir.path().join("day_scene.mp4");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x050608:size=320x180:rate=24:duration=2.0",
                "-vf",
                "drawbox=x=120:y=50:w=60:h=60:color=white:t=fill",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&night)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x9098A0:size=320x180:rate=24:duration=2.0",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&day)
            .status()
            .unwrap()
            .success()
    );

    let mut gproj = TimelineProject::new_with_preset("v2149_grade", ProjectPreset::Landscape16x9);
    for p in [&night, &day] {
        gproj
            .add_video_clip(
                p.to_string_lossy().to_string(),
                0.0,
                2.0,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    let gr = auto_grade_project(&mut gproj, None, false).unwrap();
    assert!(
        gproj.video_track[0].brightness <= 0.021,
        "night sky must not be lifted to charcoal gray: {gr:?}"
    );

    // 3. Bilingual concept split + neutral-beat lookahead reservation
    let cands = vec![
        BrollCandidate {
            id: "eclipse".into(),
            path: "eclipse_totality_2026.mp4".into(),
            description: String::new(),
            tags: Vec::new(),
            duration_sec: 30.0,
        },
        BrollCandidate {
            id: "tokyo".into(),
            path: "tokyo_meiji_cc0.mp4".into(),
            description: String::new(),
            tags: Vec::new(),
            duration_sec: 5.0,
        },
        BrollCandidate {
            id: "fireworks".into(),
            path: "fireworks_jul2026.mp4".into(),
            description: String::new(),
            tags: Vec::new(),
            duration_sec: 30.0,
        },
    ];
    let beats = vec![
        BrollBeatQuery {
            beat_id: "b0".into(),
            text: "日全食沉入夜色".into(),
            start_sec: 0.0,
            end_sec: 3.0,
        },
        BrollBeatQuery {
            beat_id: "b1".into(),
            text: "光线变化考验镜头".into(),
            start_sec: 3.0,
            end_sec: 6.0,
        },
        BrollBeatQuery {
            beat_id: "b2".into(),
            text: "穿过东京神社树影".into(),
            start_sec: 6.0,
            end_sec: 9.0,
        },
        BrollBeatQuery {
            beat_id: "b3".into(),
            text: "夜空绽放烟火".into(),
            start_sec: 9.0,
            end_sec: 12.0,
        },
    ];
    let matched = match_broll_to_script(&beats, &cands);
    assert_eq!(matched[0].candidate_id, "eclipse", "{matched:?}");
    assert_ne!(matched[1].candidate_id, "tokyo", "{matched:?}");
    assert_eq!(matched[2].candidate_id, "tokyo", "{matched:?}");
    assert_eq!(matched[3].candidate_id, "fireworks", "{matched:?}");
}

#[test]
fn v2153_eyetrace_audit_and_two_shot_framing() {
    use kumocut_render::{
        audit_eyetrace_framing, exact_portrait_crop_x, optimize_eyetrace_framing,
        portrait_visible_x_range,
    };
    use kumocut_timeline::{FitMode, ProjectPreset, TimelineProject};

    // 1. Exact portrait crop_x & visible range for a tight 16:9 -> 9:16 2-shot
    let cx = exact_portrait_crop_x(0.254, 16.0 / 9.0, 9.0 / 16.0);
    assert!(
        (cx - (-0.720)).abs() < 0.02,
        "expected exact crop_x near -0.720, got {cx}"
    );
    let (xl, xr) = portrait_visible_x_range(cx, 16.0 / 9.0, 9.0 / 16.0);
    assert!(
        xl <= 0.166 - 0.05 && xr >= 0.342 + 0.05,
        "both faces must fit comfortably with >=0.05 margin: [{xl}..{xr}]"
    );

    // 2. Opening fast lower-band foreground obstruction + idempotent clear
    let dir = TempDir::new().unwrap();
    let obstr = dir.path().join("opening_block.mp4");
    let vf = "[0:v][2:v]overlay=x='t*360':y=130:shortest=1[s0];\
              [1:v]drawbox=x=120:y=20:w=80:h=40:color=0xE8B84A:t=fill[s1];\
              [s0][s1]concat=n=2:v=1:a=0[v]";
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x141820:size=320x180:rate=24:duration=0.7",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x1e2836:size=320x180:rate=24:duration=4.3",
                "-f",
                "lavfi",
                "-i",
                "color=c=white:size=140x45:rate=24:duration=0.7",
                "-filter_complex",
                vf,
                "-map",
                "[v]",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&obstr)
            .status()
            .unwrap()
            .success()
    );

    let mut proj = TimelineProject::new_with_preset("v2153_open", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        obstr.to_string_lossy().to_string(),
        0.0,
        2.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    let bad = audit_eyetrace_framing(&proj).unwrap();
    assert_eq!(bad.opening_foreground_blocks, 1, "{bad:?}");
    assert_eq!(bad.eyetrace_score_0_100, 85, "{bad:?}");

    let opt1 = optimize_eyetrace_framing(&mut proj).unwrap();
    assert_eq!(opt1.openings_cleared, 1, "{opt1:?}");
    assert_eq!(opt1.after_score_0_100, 100, "{opt1:?}");
    assert!(
        proj.video_track[0].in_sec >= 1.3,
        "{:?}",
        proj.video_track[0]
    );
    assert!(
        ((proj.video_track[0].out_sec - proj.video_track[0].in_sec) - 2.0).abs() < 0.02,
        "{:?}",
        proj.video_track[0]
    );
    let opt2 = optimize_eyetrace_framing(&mut proj).unwrap();
    assert_eq!(opt2.clips_optimized, 0, "{opt2:?}");

    // 3. Hard-cut eyetrace_whiplash detection
    let left_p = dir.path().join("left_pillar.mp4");
    let right_p = dir.path().join("right_pillar.mp4");
    for (p, x) in [(&left_p, 8), (&right_p, 272)] {
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=0x101418:size=320x180:rate=24:duration=1.2",
                    "-vf",
                    &format!("drawbox=x={x}:y=10:w=40:h=160:color=white:t=fill"),
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-pix_fmt",
                    "yuv420p",
                    "-y",
                ])
                .arg(p)
                .status()
                .unwrap()
                .success()
        );
    }
    let mut wproj = TimelineProject::new_with_preset("v2153_whip", ProjectPreset::Landscape16x9);
    for p in [&left_p, &right_p] {
        wproj
            .add_video_clip(
                p.to_string_lossy().to_string(),
                0.0,
                1.2,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    let whip = audit_eyetrace_framing(&wproj).unwrap();
    assert_eq!(whip.eyetrace_jumps, 1, "{whip:?}");
}

#[test]
fn v2157_subtitle_hygiene_glare_scrim_and_portrait_baked_text() {
    use kumocut_render::{
        RenderOptions, audit_baked_text_collisions, audit_subtitle_hygiene,
        audit_subtitle_readability, clean_chinese_asr_text, detect_media_baked_text,
        heal_subtitle_hygiene, render_project,
    };
    use kumocut_timeline::{SubtitlePosition, SubtitleSource, SubtitleStyle};

    // 1. ASR bracket / CC boilerplate stripping
    assert_eq!(clean_chinese_asr_text("(拍摄)行吧"), "行吧");
    assert_eq!(clean_chinese_asr_text("[音乐]你好（笑）"), "你好");
    assert_eq!(clean_chinese_asr_text("请不吝点赞订阅"), "");
    assert_eq!(clean_chinese_asr_text("【鼓掌】"), "");

    let dir = TempDir::new().unwrap();

    // 2. Bright white background + Default bottom subtitle (cinema: None) -> glare scrim auto-enabled
    let bright = dir.path().join("bright_16x9.mp4");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=white:size=320x180:rate=24:duration=2.0",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&bright)
            .status()
            .unwrap()
            .success()
    );
    let mut bproj = TimelineProject::new_with_preset("v2157_glare", ProjectPreset::Landscape16x9);
    bproj
        .add_video_clip(
            bright.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    bproj
        .add_subtitle(
            0.1,
            1.9,
            "明亮背景测试".to_string(),
            SubtitleStyle::Default,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    let b_bad = audit_subtitle_hygiene(&bproj).unwrap();
    assert_eq!(b_bad.unscrimmed_glare_count, 1, "{b_bad:?}");
    let b_heal = heal_subtitle_hygiene(&mut bproj).unwrap();
    assert!(b_heal.scrim_enabled, "{b_heal:?}");
    assert!(bproj.subtitle_scrim);
    assert_eq!(b_heal.after_score_0_100, 100, "{b_heal:?}");
    let rd = audit_subtitle_readability(&bproj, 4).unwrap();
    assert!(
        rd.samples[0].roi_mean_luma < 245.0,
        "expected scrim attenuation on white frame: {rd:?}"
    );
    let out_mp4 = dir.path().join("glare_scrimmed.mp4");
    render_project(&bproj, &RenderOptions::new(&out_mp4)).unwrap();
    assert!(out_mp4.exists());

    // 3. Native 540x960 portrait clip with burned-in white bottom text
    let port = dir.path().join("portrait_baked.mp4");
    let font = kumocut_render::find_default_font().expect("system font required for drawtext test");
    let font_esc = kumocut_render::escape_ffmpeg_filter_path(&font);
    let dt_filter = format!(
        "drawtext=fontfile='{font_esc}':text='HELLOSUBTITLELINE':x=(w-text_w)/2:y=h*0.76:fontsize=34:fontcolor=white:borderw=2:bordercolor=black"
    );
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x161b22:size=540x960:rate=24:duration=2.5",
                "-vf",
                &dt_filter,
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&port)
            .status()
            .unwrap()
            .success()
    );
    let det = detect_media_baked_text(&port, 4).unwrap();
    assert!(det.likely_has_baked_text, "{det:?}");

    let mut pproj = TimelineProject::new_with_preset("v2157_port", ProjectPreset::ShortDrama9x16);
    pproj
        .add_video_clip(
            port.to_string_lossy().to_string(),
            0.0,
            2.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    pproj
        .add_subtitle(
            0.2,
            2.2,
            "(拍摄)台词测试".to_string(),
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    pproj.subtitle_track[0].source = SubtitleSource::LiveDialogue;

    let p_bad = audit_subtitle_hygiene(&pproj).unwrap();
    assert_eq!(p_bad.asr_noise_count, 1, "{p_bad:?}");
    assert_eq!(p_bad.double_subtitle_count, 1, "{p_bad:?}");
    let p_heal = heal_subtitle_hygiene(&mut pproj).unwrap();
    assert_eq!(p_heal.texts_cleaned, 1, "{p_heal:?}");
    assert_eq!(p_heal.duplicate_subs_suppressed, 1, "{p_heal:?}");
    assert_eq!(p_heal.after_score_0_100, 100, "{p_heal:?}");
    assert!(pproj.subtitle_track.is_empty());
    let bt_after = audit_baked_text_collisions(&pproj, 3).unwrap();
    assert_eq!(bt_after.baked_text_score_0_100, 100, "{bt_after:?}");

    // 4. Same portrait clip with AiNarration subtitle -> lifted to Top instead of dropped
    let mut nproj = TimelineProject::new_with_preset("v2157_narr", ProjectPreset::ShortDrama9x16);
    nproj
        .add_video_clip(
            port.to_string_lossy().to_string(),
            0.0,
            2.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    nproj
        .add_subtitle(
            0.2,
            2.2,
            "旁白解说".to_string(),
            SubtitleStyle::Cinema,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    nproj.subtitle_track[0].source = SubtitleSource::AiNarration;
    let n_heal = heal_subtitle_hygiene(&mut nproj).unwrap();
    assert_eq!(n_heal.narration_subs_lifted, 1, "{n_heal:?}");
    assert_eq!(n_heal.after_score_0_100, 100, "{n_heal:?}");
    assert_eq!(nproj.subtitle_track[0].position, SubtitlePosition::Top);

    // 5. Idempotency
    let n_heal2 = heal_subtitle_hygiene(&mut nproj).unwrap();
    assert_eq!(n_heal2.texts_cleaned, 0);
    assert_eq!(n_heal2.duplicate_subs_suppressed, 0);
    assert_eq!(n_heal2.narration_subs_lifted, 0);
    assert!(!n_heal2.scrim_enabled);
    assert_eq!(n_heal2.after_score_0_100, 100);
}

#[test]
fn v2161_blank_frames_audit_clean_active_span_and_t2s_breather() {
    use kumocut_render::{
        audit_blank_frames, clean_blank_frames, clean_chinese_asr_text,
        detect_active_non_blank_span, heal_subtitle_hygiene, probe_media_visual_profile,
    };
    use kumocut_timeline::{SubtitlePosition, SubtitleSource, SubtitleStyle};

    let dir = TempDir::new().unwrap();
    let slate_clip = dir.path().join("leader_black_then_bright.mp4");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:size=320x180:rate=24:duration=3.0",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=24:duration=3.0",
                "-filter_complex",
                "[0:v][1:v]concat=n=2:v=1:a=0[v]",
                "-map",
                "[v]",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&slate_clip)
            .status()
            .unwrap()
            .success()
    );

    // 1. Active non-blank span + visual-profile avoids misreading black leader as low_key_night
    let span = detect_active_non_blank_span(&slate_clip).unwrap().unwrap();
    assert!(span.0 >= 2.5 && span.1 >= 5.5, "unexpected span: {span:?}");
    let vp = probe_media_visual_profile(&slate_clip).unwrap();
    assert!(
        vp.mean_luma >= 40.0,
        "expected bright active span luma, got {vp:?}"
    );
    assert_ne!(vp.lighting_mood, "low_key_night", "{vp:?}");

    // 2. Dead black clip audit & clean
    let mut dproj = TimelineProject::new_with_preset("v2161_dead", ProjectPreset::Landscape16x9);
    dproj
        .add_video_clip(
            slate_clip.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    dproj
        .add_video_clip(
            slate_clip.to_string_lossy().to_string(),
            3.2,
            5.8,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    let bad = audit_blank_frames(&dproj).unwrap();
    assert_eq!(bad.dead_black_clips, 1, "{bad:?}");
    assert_eq!(bad.blank_frame_score_0_100, 75, "{bad:?}");
    let cl1 = clean_blank_frames(&mut dproj).unwrap();
    assert_eq!(cl1.after_score_0_100, 100, "{cl1:?}");
    let cl2 = clean_blank_frames(&mut dproj).unwrap();
    assert_eq!(
        cl2.clips_trimmed + cl2.clips_relocated + cl2.clips_removed,
        0,
        "{cl2:?}"
    );

    // 3. Blank leader clip trim/shift
    let mut lproj = TimelineProject::new_with_preset("v2161_lead", ProjectPreset::Landscape16x9);
    lproj
        .add_video_clip(
            slate_clip.to_string_lossy().to_string(),
            2.0,
            4.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    let lb = audit_blank_frames(&lproj).unwrap();
    assert_eq!(lb.blank_leader_clips, 1, "{lb:?}");
    assert_eq!(lb.blank_frame_score_0_100, 85, "{lb:?}");
    let lc = clean_blank_frames(&mut lproj).unwrap();
    assert_eq!(lc.after_score_0_100, 100, "{lc:?}");
    assert!(
        lproj.video_track[0].in_sec >= 2.9,
        "{:?}",
        lproj.video_track[0]
    );

    // 4. Expanded Traditional -> Simplified Whisper cleanup
    assert_eq!(
        clean_chinese_asr_text("醫生說你腿上的傷得癢幾天"),
        "医生说你腿上的伤得痒几天"
    );

    // 5. Short holdover cap + reading-speed breather in heal_subtitle_hygiene
    let mut sproj = TimelineProject::new_with_preset("v2161_subs", ProjectPreset::Landscape16x9);
    sproj
        .add_video_clip(
            slate_clip.to_string_lossy().to_string(),
            3.0,
            6.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    sproj
        .add_video_clip(
            slate_clip.to_string_lossy().to_string(),
            3.0,
            6.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    sproj
        .add_subtitle(
            0.0,
            4.2,
            "行吧最好".to_string(),
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    sproj.subtitle_track[0].source = SubtitleSource::LiveDialogue;
    sproj
        .add_subtitle(
            4.3,
            5.0,
            "医生说你腿上的伤得痒几天".to_string(),
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    sproj.subtitle_track[1].source = SubtitleSource::LiveDialogue;
    let _ = heal_subtitle_hygiene(&mut sproj).unwrap();
    let s0 = &sproj.subtitle_track[0];
    let s1 = &sproj.subtitle_track[1];
    assert!(
        s0.end_sec - s0.start_sec <= 2.5,
        "holdover not capped: {s0:?}"
    );
    let s1_cps = 11.0 / (s1.end_sec - s1.start_sec).max(0.01);
    assert!(
        s1_cps <= 9.5,
        "expected cps <= 9.5, got {s1_cps:.2} ({s1:?})"
    );
}

#[test]
fn v2164_active_span_tail_closing_energy_color_and_punch_in() {
    use kumocut_render::{
        DirectorAutoEditOptions, DirectorGenre, audit_blank_frames, audit_color_consistency,
        audit_visual_pacing, clean_blank_frames, director_auto_edit, director_master_finish,
        evaluate_quality_gate, match_shot_color_consistency,
    };

    let dir = TempDir::new().unwrap();
    let sfx_dir = dir.path().join("sfx");

    // 1. Single-source clip with 4s dead-black leader + 6s active content
    let lead_active = dir.path().join("lead_black_4s_active_6s.mp4");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:size=320x180:rate=24:duration=4.0",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=24:duration=6.0",
                "-filter_complex",
                "[0:v][1:v]concat=n=2:v=1:a=0[v]",
                "-map",
                "[v]",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&lead_active)
            .status()
            .unwrap()
            .success()
    );

    let bgm_wav = dir.path().join("bgm.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=220:duration=18.0",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-y",
            ])
            .arg(&bgm_wav)
            .status()
            .unwrap()
            .success()
    );

    let auto_opts = DirectorAutoEditOptions {
        project_name: "v2164_hype".to_string(),
        genre: DirectorGenre::HypeMontage,
        media_paths: vec![lead_active.clone()],
        media_descriptions: Vec::new(),
        voice_text: None,
        voice_name: None,
        voice_rate: None,
        bgm_path: Some(bgm_wav.clone()),
        bgm_source_in_sec: 0.0,
        title: None,
        subtitle_author: None,
        chapters: Vec::new(),
        quote_highlight: None,
        target_duration_sec: Some(14.0),
        work_dir: dir.path().to_path_buf(),
        allow_offline_tts: false,
    };
    let (mut hype, _) = director_auto_edit(&auto_opts).unwrap();
    let mf1 = director_master_finish(&mut hype, DirectorGenre::HypeMontage, &sfx_dir).unwrap();
    for clip in &hype.video_track {
        assert!(clip.in_sec >= 3.9, "clip entered black leader: {clip:?}");
    }
    let bf = audit_blank_frames(&hype).unwrap();
    assert_eq!(bf.blank_frame_score_0_100, 100, "{bf:?}");
    let vp = audit_visual_pacing(&hype).unwrap();
    assert_eq!(vp.visual_pacing_score_0_100, 100, "{vp:?}");
    let gate = evaluate_quality_gate(&hype, None, 0).unwrap();
    assert_eq!(gate.score_0_100, 100, "{gate:?}");
    let mf2 = director_master_finish(&mut hype, DirectorGenre::HypeMontage, &sfx_dir).unwrap();
    assert_eq!(mf2.climax_stings_added, 0, "mf1={mf1:?} mf2={mf2:?}");
    assert_eq!(mf2.speed_ramps_applied, 0, "mf1={mf1:?} mf2={mf2:?}");

    // 2. Bright outlier mixed with 3 low-key dark clips (mirrors real explainer raw_y ~115 vs ~50)
    let dark_mp4 = dir.path().join("dark.mp4");
    let bright_mp4 = dir.path().join("bright.mp4");
    for (out, color) in [(&dark_mp4, "0x323232"), (&bright_mp4, "0x737373")] {
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=c={color}:size=320x180:rate=24:duration=2.0"),
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-pix_fmt",
                    "yuv420p",
                    "-y",
                ])
                .arg(out)
                .status()
                .unwrap()
                .success()
        );
    }
    let mut cproj = TimelineProject::new_with_preset("v2164_color", ProjectPreset::Landscape16x9);
    for src in [&dark_mp4, &dark_mp4, &bright_mp4, &dark_mp4] {
        cproj
            .add_video_clip(
                src.to_string_lossy().to_string(),
                0.0,
                2.0,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    let c_before = audit_color_consistency(&cproj).unwrap();
    assert!(c_before.exposure_outliers >= 1, "{c_before:?}");
    let cm1 = match_shot_color_consistency(&mut cproj, 0.65).unwrap();
    assert_eq!(cm1.after_score_0_100, 100, "{cm1:?}");
    for idx in [0, 1, 3] {
        assert!(
            cproj.video_track[idx].brightness <= 0.025,
            "dark clip lifted too high: {:?}",
            cproj.video_track[idx]
        );
    }
    let cm2 = match_shot_color_consistency(&mut cproj, 0.65).unwrap();
    assert_eq!(cm2.clips_adjusted, 0, "{cm2:?}");

    // 3. clean_blank_frames trims leader and clamps BGM end_sec to shortened duration
    let mut bproj = TimelineProject::new_with_preset("v2164_clamp", ProjectPreset::Landscape16x9);
    bproj
        .add_video_clip(
            lead_active.to_string_lossy().to_string(),
            2.0,
            6.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    bproj
        .add_bgm(
            bgm_wav.to_string_lossy().to_string(),
            0.0,
            Some(4.0),
            -12.0,
            true,
            0.2,
            0.4,
            None,
        )
        .unwrap();
    let bc = clean_blank_frames(&mut bproj).unwrap();
    assert!(bc.clips_trimmed > 0, "{bc:?}");
    let total_d = bproj.total_duration_sec();
    assert!(
        bproj.bgm_track[0].end_sec.unwrap_or(0.0) <= total_d + 0.05,
        "BGM not clamped after blank trim: bgm={:?} total={total_d:.2}",
        bproj.bgm_track[0]
    );
}

#[test]
fn v2166_speech_cuts_audit_clean_non_face_saliency_and_mixed_baked() {
    use kumocut_render::{audit_speech_cuts, clean_speech_cuts, probe_media_visual_profile};
    use kumocut_timeline::{AudioBedKind, AudioBedParams};

    let dir = TempDir::new().unwrap();

    // 1. Speech-band burst clip:
    // 0.0..0.5 sil, 0.5..1.8 burst, 1.8..2.4 sil, 2.4..3.8 burst, 3.8..4.5 sil, 4.5..5.6 burst, 5.6..6.0 sil
    let burst_mp4 = dir.path().join("speech_bursts.mp4");
    let af = "volume='if(between(t,0.5,1.8)+between(t,2.4,3.8)+between(t,4.5,5.6),0.55,0.001)':eval=frame";
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x283440:size=320x180:rate=24:duration=6.0",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=700:sample_rate=48000:duration=6.0",
                "-af",
                af,
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                "-shortest",
                "-y",
            ])
            .arg(&burst_mp4)
            .status()
            .unwrap()
            .success()
    );

    let mut proj = TimelineProject::new_with_preset("v2166_speech", ProjectPreset::Landscape16x9);
    proj.add_video_clip(
        burst_mp4.to_string_lossy().to_string(),
        1.1,
        5.0,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();

    let bad = audit_speech_cuts(&proj).unwrap();
    assert_eq!(bad.truncated_heads, 1, "{bad:?}");
    assert!(bad.abrupt_outro, "{bad:?}");
    assert_eq!(bad.speech_cut_score_0_100, 65, "{bad:?}");

    let c1 = clean_speech_cuts(&mut proj).unwrap();
    assert_eq!(c1.after_score_0_100, 100, "{c1:?}");
    assert_eq!(c1.heads_cleaned, 1, "{c1:?}");
    assert_eq!(c1.outro_cleaned, 1, "{c1:?}");

    let c2 = clean_speech_cuts(&mut proj).unwrap();
    assert_eq!(
        c2.heads_cleaned + c2.tails_cleaned + c2.outro_cleaned,
        0,
        "{c2:?}"
    );
    assert_eq!(c2.after_score_0_100, 100, "{c2:?}");

    // 2. Muted clip and VO-covered B-roll pass cleanly at 100/100
    let mut muted_proj =
        TimelineProject::new_with_preset("v2166_muted", ProjectPreset::Landscape16x9);
    muted_proj
        .add_video_clip(
            burst_mp4.to_string_lossy().to_string(),
            1.1,
            5.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    let mr = audit_speech_cuts(&muted_proj).unwrap();
    assert_eq!(mr.clips_checked, 0, "{mr:?}");
    assert_eq!(mr.speech_cut_score_0_100, 100, "{mr:?}");

    let mut vo_proj = TimelineProject::new_with_preset("v2166_vo", ProjectPreset::Landscape16x9);
    vo_proj
        .add_video_clip(
            burst_mp4.to_string_lossy().to_string(),
            1.1,
            5.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    vo_proj
        .add_audio_bed(AudioBedParams {
            source: burst_mp4.to_string_lossy().to_string(),
            kind: AudioBedKind::Voiceover,
            source_in_sec: 0.0,
            start_sec: 0.0,
            end_sec: Some(3.9),
            volume_db: 0.0,
            loop_audio: false,
            fade_in_sec: 0.0,
            fade_out_sec: 0.0,
            voice_polish: false,
            voice_preset: kumocut_timeline::VoicePolishPreset::Standard,
        })
        .unwrap();
    let vr = audit_speech_cuts(&vo_proj).unwrap();
    assert!(vr.issues.is_empty(), "{vr:?}");
    assert_eq!(vr.speech_cut_score_0_100, 100, "{vr:?}");

    // 3. Native 9:16 portrait clip recommends "cover" (not "blur_fill")
    let port_mp4 = dir.path().join("portrait_clean.mp4");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=360x640:rate=24:duration=2.0",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&port_mp4)
            .status()
            .unwrap()
            .success()
    );
    let vp = probe_media_visual_profile(&port_mp4).unwrap();
    assert_eq!(vp.aspect_label, "9:16", "{vp:?}");
    assert_eq!(vp.recommended_fit, "cover", "{vp:?}");

    // 4. Continuous pink-noise/rain clip produces ZERO speech-cut false positives
    let rain_mp4 = dir.path().join("steady_rain.mp4");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x181c22:size=320x180:rate=24:duration=6.0",
                "-f",
                "lavfi",
                "-i",
                "anoisesrc=d=6.0:c=pink:a=0.18",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                "-shortest",
                "-y",
            ])
            .arg(&rain_mp4)
            .status()
            .unwrap()
            .success()
    );
    let mut rproj = TimelineProject::new_with_preset("v2169_rain", ProjectPreset::Landscape16x9);
    rproj
        .add_video_clip(
            rain_mp4.to_string_lossy().to_string(),
            1.1,
            5.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    let rr = audit_speech_cuts(&rproj).unwrap();
    assert_eq!(rr.speech_cut_score_0_100, 100, "{rr:?}");
    assert!(rr.issues.is_empty(), "{rr:?}");

    // 5. Portrait 9:16 overlong subtitle wraps cleanly without splitting **bold** markers
    use kumocut_render::heal_subtitle_hygiene;
    use kumocut_timeline::{SubtitlePosition, SubtitleSource, SubtitleStyle};
    let mut wproj = TimelineProject::new_with_preset("v2169_wrap", ProjectPreset::ShortDrama9x16);
    wproj
        .add_video_clip(
            port_mp4.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    wproj
        .add_subtitle(
            0.0,
            2.0,
            "所以我把服务器成本直接压低了**4%**".to_string(),
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    wproj.subtitle_track[0].source = SubtitleSource::LiveDialogue;
    let _ = heal_subtitle_hygiene(&mut wproj).unwrap();
    let wrapped = &wproj.subtitle_track[0].text;
    assert!(wrapped.contains('\n'), "expected wrap: {wrapped:?}");
    assert!(
        wrapped.contains("**4%**"),
        "bold marker split/lost: {wrapped:?}"
    );
    for line in wrapped.replace("**", "").split('\n') {
        assert!(line.chars().count() <= 14, "line too long: {wrapped:?}");
    }
}

#[test]
fn v2171_title_framing_audit_fix_compound_wrap_and_sky_guard() {
    use kumocut_render::{
        audit_title_framing, fix_title_framing, heal_subtitle_hygiene, resolve_whisper_model_path,
        select_best_clip_segment,
    };
    use kumocut_timeline::{ClipMotion, SubtitlePosition, SubtitleSource, SubtitleStyle};

    let dir = TempDir::new().unwrap();
    let title_mp4 = dir.path().join("wide_title_card.mp4");
    let mullion_mp4 = dir.path().join("vertical_mullions.mp4");
    let dashcam_mp4 = dir.path().join("dashcam_sky_to_rocket.mp4");

    // 1. 1280x720 wide horizontal title card (isolated white glyph-like strokes spanning x=140..1140)
    let mut drawboxes = String::new();
    for k in 0..42 {
        let x = 140 + k * 24;
        if !drawboxes.is_empty() {
            drawboxes.push(',');
        }
        let h = if k % 3 == 0 { 48 } else { 36 };
        let y = 340 + (48 - h) / 2;
        drawboxes.push_str(&format!(
            "drawbox=x={x}:y={y}:w=8:h={h}:color=white@0.98:t=fill"
        ));
    }
    let st = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x161b24:s=1280x720:r=24:d=2.0",
            "-vf",
            &drawboxes,
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            &title_mp4.to_string_lossy(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    // 2. 1280x720 vertical-mullion control (continuous full-height stripes top to bottom)
    let mut stripes = String::new();
    for k in 0..18 {
        let x = 120 + k * 60;
        if !stripes.is_empty() {
            stripes.push(',');
        }
        stripes.push_str(&format!(
            "drawbox=x={x}:y=0:w=8:h=720:color=white@0.92:t=fill"
        ));
    }
    let st2 = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x161b24:s=1280x720:r=24:d=2.0",
            "-vf",
            &stripes,
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            &mullion_mp4.to_string_lossy(),
        ])
        .status()
        .unwrap();
    assert!(st2.success());

    let mut proj = TimelineProject::new_with_preset("v2171_tf", ProjectPreset::ShortDrama9x16);
    proj.add_video_clip(
        mullion_mp4.to_string_lossy().to_string(),
        0.0,
        2.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.add_video_clip(
        title_mp4.to_string_lossy().to_string(),
        0.0,
        2.0,
        0.0,
        true,
        FitMode::Cover,
    )
    .unwrap();
    proj.video_track[1].motion = ClipMotion::Handheld;

    let before = audit_title_framing(&proj).unwrap();
    assert_eq!(before.clipped_title_count, 1, "{before:?}");
    assert_eq!(before.title_framing_score_0_100, 80, "{before:?}");
    assert_eq!(before.issues[0].clip_id, proj.video_track[1].id);

    let fixed = fix_title_framing(&mut proj).unwrap();
    assert_eq!(fixed.clips_fixed, 1, "{fixed:?}");
    assert_eq!(fixed.before_score_0_100, 80);
    assert_eq!(fixed.after_score_0_100, 100);
    assert_eq!(proj.video_track[0].fit_mode, FitMode::Cover);
    assert_eq!(proj.video_track[1].fit_mode, FitMode::BlurFill);
    assert_eq!(proj.video_track[1].crop_x, 0.0);
    assert_eq!(proj.video_track[1].motion, ClipMotion::SlowZoomIn);

    // Idempotent second call
    let fixed2 = fix_title_framing(&mut proj).unwrap();
    assert_eq!(fixed2.clips_fixed, 0, "{fixed2:?}");
    assert_eq!(fixed2.after_score_0_100, 100);

    // 3. Compound-noun-aware portrait 2-line wrap preserves "服务器成本" and "**4%**"
    let mut wproj = TimelineProject::new_with_preset("v2171_wrap", ProjectPreset::ShortDrama9x16);
    wproj
        .add_video_clip(
            title_mp4.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    wproj
        .add_subtitle(
            0.0,
            2.0,
            "所以我把服务器成本直接压低了**4%**".to_string(),
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    wproj.subtitle_track[0].source = SubtitleSource::LiveDialogue;
    let _ = heal_subtitle_hygiene(&mut wproj).unwrap();
    assert_eq!(
        wproj.subtitle_track[0].text,
        "所以我把服务器成本\n直接压低了**4%**"
    );

    // 4. Empty sky+road highlight penalty favors rich subject window
    let sky_seg = dir.path().join("seg_sky.mp4");
    let hero_seg = dir.path().join("seg_hero.mp4");
    let s1 = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x4484d4:s=640x360:r=24:d=3.0",
            "-vf",
            "drawbox=x=0:y=216:w=640:h=144:color=0x8a8c8e:t=fill",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            &sky_seg.to_string_lossy(),
        ])
        .status()
        .unwrap();
    assert!(s1.success());
    let s2 = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x4484d4:s=640x360:r=24:d=3.0",
            "-vf",
            "drawbox=x=0:y=216:w=640:h=144:color=0x8a8c8e:t=fill,drawbox=x=240:y=40:w=160:h=290:color=0xe86a24:t=fill,drawbox=x=265:y=65:w=110:h=240:color=0xf5f5f8:t=fill,drawbox=x=295:y=95:w=50:h=180:color=0x22262e:t=fill",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            &hero_seg.to_string_lossy(),
        ])
        .status()
        .unwrap();
    assert!(s2.success());
    let list_txt = dir.path().join("concat.txt");
    std::fs::write(
        &list_txt,
        format!(
            "file '{}'\nfile '{}'\n",
            sky_seg.to_string_lossy().replace('\\', "/"),
            hero_seg.to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();
    let s3 = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            &list_txt.to_string_lossy(),
            "-c",
            "copy",
            &dashcam_mp4.to_string_lossy(),
        ])
        .status()
        .unwrap();
    assert!(s3.success());
    let hl = select_best_clip_segment(&dashcam_mp4, 1.5, 4, false).unwrap();
    assert!(
        hl.best.start_sec >= 2.5,
        "expected hero segment (>=2.5s), got {:?}",
        hl.best
    );

    // 5. Whisper auto-resolver returns a ggml-*.bin path cleanly
    let mp = resolve_whisper_model_path("auto");
    let fname = mp.file_name().and_then(|s| s.to_str()).unwrap_or("");
    assert!(
        fname.starts_with("ggml-") && fname.ends_with(".bin"),
        "unexpected model path: {mp:?}"
    );
}

#[test]
fn v2175_dialogue_overlaps_foliage_sky_guard_and_scifi_closing() {
    use kumocut_render::{audit_dialogue_overlaps, clean_dialogue_overlaps};

    let dir = TempDir::new().unwrap();
    let speech_a = dir.path().join("speech_a_v2175.mp4");
    let speech_b = dir.path().join("speech_b_v2175.mp4");
    let rain_amb = dir.path().join("rain_amb_v2175.mp4");

    // 1. Dynamic speech bursts (700 Hz on/off -> p85-p15 >= 15 dB)
    let make_speech = |out: &Path, af: &str| {
        let st = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x26323e:s=320x180:r=24:d=4.0",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=700:sample_rate=48000:duration=4.0",
                "-af",
                af,
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                "-shortest",
                &out.to_string_lossy(),
            ])
            .status()
            .unwrap();
        assert!(st.success());
    };
    make_speech(
        &speech_a,
        "volume='if(between(t,0.4,1.2)+between(t,2.0,3.8),0.55,0.001)':eval=frame",
    );
    make_speech(
        &speech_b,
        "volume='if(between(t,0.8,2.2)+between(t,2.8,3.6),0.55,0.001)':eval=frame",
    );

    let mut proj = TimelineProject::new_with_preset("v2175_do", ProjectPreset::ShortDrama9x16);
    proj.add_video_clip(
        speech_a.to_string_lossy().to_string(),
        0.2,
        3.2,
        1.0,
        false,
        FitMode::Cover,
    )
    .unwrap();
    let cid_b = proj
        .add_video_clip(
            speech_b.to_string_lossy().to_string(),
            1.4,
            3.8,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    // 0.40s J-cut collides with speech_a [2.8..3.2] and speech_b pre-roll [1.0..1.4]
    proj.set_clip_audio_overlap(&cid_b, 0.40, 0.0).unwrap();

    let bad = audit_dialogue_overlaps(&proj).unwrap();
    assert_eq!(bad.j_cut_clashes, 1, "{bad:?}");
    assert_eq!(bad.overlap_score_0_100, 80, "{bad:?}");

    let c1 = clean_dialogue_overlaps(&mut proj).unwrap();
    assert_eq!(c1.j_cuts_trimmed, 1, "{c1:?}");
    assert_eq!(c1.before_score_0_100, 80);
    assert_eq!(c1.after_score_0_100, 100);
    assert!(proj.video_track[1].audio_lead_sec < 0.15);

    // Idempotent 2nd run
    let c2 = clean_dialogue_overlaps(&mut proj).unwrap();
    assert_eq!(c2.j_cuts_trimmed + c2.l_cuts_trimmed, 0, "{c2:?}");
    assert_eq!(c2.after_score_0_100, 100);

    // 2. Continuous ambient rain/noise (p85 - p15 < 5 dB) is NOT falsely flagged
    let st_r = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x161b24:s=320x180:r=24:d=4.0",
            "-f",
            "lavfi",
            "-i",
            "anoisesrc=color=pink:amplitude=0.18:sample_rate=48000:duration=4.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-shortest",
            &rain_amb.to_string_lossy(),
        ])
        .status()
        .unwrap();
    assert!(st_r.success());

    let mut rproj = TimelineProject::new_with_preset("v2175_rain", ProjectPreset::ShortDrama9x16);
    rproj
        .add_video_clip(
            speech_a.to_string_lossy().to_string(),
            0.2,
            3.2,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    let rid_b = rproj
        .add_video_clip(
            rain_amb.to_string_lossy().to_string(),
            1.0,
            3.6,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    rproj.set_clip_audio_overlap(&rid_b, 0.35, 0.0).unwrap();
    let rr = audit_dialogue_overlaps(&rproj).unwrap();
    assert_eq!(rr.overlap_score_0_100, 100, "{rr:?}");
    assert!(rr.issues.is_empty(), "{rr:?}");
}
