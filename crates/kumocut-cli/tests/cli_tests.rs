use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;
use std::process::{Command, Output};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::thread;

use hound::{SampleFormat, WavSpec, WavWriter};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tiny_http::{Header, Response, Server, StatusCode};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use kumocut_assets::synthesize_starter_sfx;
use kumocut_render::probe_media;
use kumocut_timeline::{load_preview_state, save_preview_state};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_kumocut")
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(bin())
        .args(args)
        .output()
        .expect("failed to execute kumocut binary")
}

fn run_cli_json(args: &[&str]) -> Value {
    let mut full = Vec::with_capacity(args.len() + 1);
    full.push("--json");
    full.extend_from_slice(args);
    let out = run_cli(&full);
    assert!(
        out.status.success(),
        "kumocut {:?} failed (code {:?}):\nstdout: {}\nstderr: {}",
        full,
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("invalid JSON from kumocut {full:?}: {e}\nstdout:\n{stdout}");
    })
}

fn synth_mp4_with_tone(out_mp4: &Path, color: &str, size: &str, duration: f64, freq: u32) {
    let dur_s = format!("{duration:.2}");
    let v_src = format!("color=c={color}:s={size}:r=30:d={dur_s}");
    let a_src = format!("sine=frequency={freq}:sample_rate=48000:duration={dur_s}");
    let out = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            &v_src,
            "-f",
            "lavfi",
            "-i",
            &a_src,
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
            &out_mp4.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg must run");
    assert!(
        out.status.success(),
        "ffmpeg synth_mp4_with_tone failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn synth_two_scene_video_with_silence(out_mp4: &Path) {
    let out = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x240:r=30:d=1.3",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=320x240:r=30:d=1.3",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=0.8",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo:d=1.0",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=660:sample_rate=48000:duration=0.8",
            "-filter_complex",
            "[0:v][1:v]concat=n=2:v=1:a=0[v];[2:a]aformat=channel_layouts=stereo:sample_rates=48000[a0];[4:a]aformat=channel_layouts=stereo:sample_rates=48000[a2];[a0][3:a][a2]concat=n=3:v=0:a=1[a]",
            "-map",
            "[v]",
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
            &out_mp4.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg must run");
    assert!(
        out.status.success(),
        "ffmpeg synth_two_scene_video_with_silence failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write_pcm16_wav(path: &Path, sample_rate: u32, samples: &[i16]) {
    let spec = WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut w = WavWriter::create(path, spec).unwrap();
    for &s in samples {
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
}

fn build_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        for &(name, data) in entries {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let digest = h.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn cli_short_drama_full_workflow_and_render() {
    let dir = TempDir::new().unwrap();
    let proj_path = dir.path().join("drama.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();

    let clip1 = dir.path().join("clip1.mp4");
    let clip2 = dir.path().join("clip2.mp4");
    let green_ov = dir.path().join("green.mp4");
    let leak_ov = dir.path().join("leak.mp4");
    let scratch_ov = dir.path().join("scratch.mp4");
    let pip_ov = dir.path().join("pip.mp4");
    let out_mp4 = dir.path().join("final_short_drama.mp4");

    synth_mp4_with_tone(&clip1, "0x203050", "360x640", 2.0, 440);
    synth_mp4_with_tone(&clip2, "0x502030", "360x640", 2.0, 520);
    synth_mp4_with_tone(&green_ov, "0x00FF00", "320x240", 1.2, 0);
    synth_mp4_with_tone(&leak_ov, "0xFFAA33", "320x240", 1.2, 0);
    synth_mp4_with_tone(&scratch_ov, "0xDDDDDD", "320x240", 1.2, 0);
    synth_mp4_with_tone(&pip_ov, "0x22CCEE", "320x240", 1.2, 0);

    let sfx_dir = dir.path().join("sfx");
    let starter = synthesize_starter_sfx(&sfx_dir).unwrap();
    let slap_sfx = starter[1].to_string_lossy().to_string();
    let boom_bgm = starter[2].to_string_lossy().to_string();

    // init
    let init_res = run_cli_json(&[
        "init",
        &proj,
        "--name",
        "ep01",
        "--preset",
        "short-drama-9x16",
    ]);
    assert_eq!(init_res["name"], "ep01");
    assert_eq!(init_res["width"], 1080);
    assert_eq!(init_res["height"], 1920);

    // Override canvas size to 360x640 for fast CI render while keeping 9:16 aspect
    let mut raw: Value = serde_json::from_str(&fs::read_to_string(&proj_path).unwrap()).unwrap();
    raw["canvas"]["width"] = serde_json::json!(360);
    raw["canvas"]["height"] = serde_json::json!(640);
    fs::write(&proj_path, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

    // add-clip x2
    let c1 = run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &clip1.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "2.0",
    ]);
    assert_eq!(c1["added_id"], "v1");

    let c2 = run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &clip2.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "2.0",
    ]);
    assert_eq!(c2["added_id"], "v2");

    // add-transition
    let tr = run_cli_json(&[
        "timeline",
        "add-transition",
        &proj,
        "--after-index",
        "0",
        "--kind",
        "glitch-slice",
        "--duration",
        "0.4",
    ]);
    assert_eq!(tr["added_id"], "tr1");

    // add-overlay (pip, light-leak, film-scratch, chroma-key)
    let ov1 = run_cli_json(&[
        "timeline",
        "add-overlay",
        &proj,
        "--source",
        &pip_ov.to_string_lossy(),
        "--kind",
        "pip",
        "--in",
        "0.0",
        "--out",
        "1.0",
        "--at",
        "0.2",
        "--x",
        "0.6",
        "--y",
        "0.1",
        "--width",
        "0.3",
        "--height",
        "0.25",
        "--opacity",
        "0.9",
        "--mute",
    ]);
    assert_eq!(ov1["added_id"], "ov1");

    let ov2 = run_cli_json(&[
        "timeline",
        "add-overlay",
        &proj,
        "--source",
        &leak_ov.to_string_lossy(),
        "--kind",
        "light-leak",
        "--in",
        "0.0",
        "--out",
        "1.0",
        "--at",
        "0.5",
        "--opacity",
        "0.45",
        "--blend",
        "screen",
        "--mute",
    ]);
    assert_eq!(ov2["added_id"], "ov2");

    let ov3 = run_cli_json(&[
        "timeline",
        "add-overlay",
        &proj,
        "--source",
        &scratch_ov.to_string_lossy(),
        "--kind",
        "film-scratch",
        "--in",
        "0.0",
        "--out",
        "1.0",
        "--at",
        "1.0",
        "--opacity",
        "0.35",
        "--blend",
        "multiply",
        "--mute",
    ]);
    assert_eq!(ov3["added_id"], "ov3");

    let ov4 = run_cli_json(&[
        "timeline",
        "add-overlay",
        &proj,
        "--source",
        &green_ov.to_string_lossy(),
        "--kind",
        "chroma-key",
        "--in",
        "0.0",
        "--out",
        "1.0",
        "--at",
        "1.4",
        "--chroma-color",
        "#00FF00",
        "--chroma-similarity",
        "0.30",
        "--chroma-blend",
        "0.10",
        "--mute",
    ]);
    assert_eq!(ov4["added_id"], "ov4");

    // add-keyframe on overlay & clip
    run_cli_json(&[
        "timeline",
        "add-keyframe",
        &proj,
        "--id",
        "ov1",
        "--time",
        "0.0",
        "--property",
        "opacity",
        "--value",
        "0.3",
        "--easing",
        "ease-in",
    ]);
    run_cli_json(&[
        "timeline",
        "add-keyframe",
        &proj,
        "--id",
        "ov1",
        "--time",
        "0.8",
        "--property",
        "opacity",
        "--value",
        "0.95",
        "--easing",
        "ease-out",
    ]);
    run_cli_json(&[
        "timeline",
        "add-keyframe",
        &proj,
        "--id",
        "v1",
        "--time",
        "0.0",
        "--property",
        "scale",
        "--value",
        "1.0",
    ]);

    // add-bgm + add-ducking
    let bgm = run_cli_json(&[
        "timeline",
        "add-bgm",
        &proj,
        "--source",
        &boom_bgm,
        "--start",
        "0.0",
        "--end",
        "3.6",
        "--volume-db",
        "-14",
    ]);
    assert_eq!(bgm["added_id"], "bgm1");

    let duck = run_cli_json(&[
        "timeline",
        "add-ducking",
        &proj,
        "--target-bgm-id",
        "bgm1",
        "--sidechain",
        "main",
        "--threshold-db",
        "-28",
        "--ratio",
        "6",
        "--attack-ms",
        "20",
        "--release-ms",
        "250",
        "--depth-db",
        "-12",
    ]);
    assert_eq!(duck["added_id"], "duck1");

    // macro drama.slap_combo + atomic undo/redo verification
    let slap = run_cli_json(&[
        "timeline",
        "macro",
        &proj,
        "--name",
        "drama.slap_combo",
        "--at",
        "1.2",
        "--sfx",
        &slap_sfx,
        "--hit-point",
        "0.05",
        "--text",
        "How **dare** you!",
    ]);
    assert_eq!(slap["macro_name"], "drama.slap_combo");
    assert_eq!(slap["created_ids"].as_array().unwrap().len(), 5);
    assert_eq!(slap["timeline"]["effect_count"], 3);

    // Single undo reverts entire slap_combo atomically
    let undone = run_cli_json(&["timeline", "undo", &proj]);
    assert_eq!(undone["effect_count"], 0);
    // Redo restores all 5 items
    let redone = run_cli_json(&["timeline", "redo", &proj]);
    assert_eq!(redone["effect_count"], 3);

    // macro drama.flashback
    let flashback = run_cli_json(&[
        "timeline",
        "macro",
        &proj,
        "--name",
        "drama.flashback",
        "--start",
        "2.2",
        "--end",
        "3.4",
    ]);
    assert_eq!(flashback["macro_name"], "drama.flashback");
    assert_eq!(flashback["created_ids"].as_array().unwrap().len(), 3);

    // Extended add-fx variants
    run_cli_json(&[
        "timeline",
        "add-fx",
        &proj,
        "--kind",
        "flash-red",
        "--start",
        "0.4",
        "--duration",
        "0.15",
        "--opacity",
        "0.7",
    ]);
    run_cli_json(&[
        "timeline",
        "add-fx",
        &proj,
        "--kind",
        "chromatic-aberration",
        "--start",
        "0.8",
        "--duration",
        "0.25",
        "--intensity",
        "6",
    ]);
    run_cli_json(&[
        "timeline",
        "add-fx",
        &proj,
        "--kind",
        "blur",
        "--start",
        "2.0",
        "--duration",
        "0.2",
        "--radius",
        "4",
    ]);

    // add-vector (all 3 kinds)
    run_cli_json(&[
        "timeline",
        "add-vector",
        &proj,
        "--kind",
        "wechat-popup",
        "--start",
        "0.1",
        "--end",
        "1.2",
        "--sender",
        "Boss",
        "--message",
        "Meet me now.",
        "--theme",
        "dark",
        "--unread",
        "3",
    ]);
    run_cli_json(&[
        "timeline",
        "add-vector",
        &proj,
        "--kind",
        "character-nameplate",
        "--start",
        "0.5",
        "--end",
        "1.8",
        "--character",
        "Lin Mo",
        "--role",
        "CEO",
        "--align",
        "left",
    ]);
    run_cli_json(&[
        "timeline",
        "add-vector",
        &proj,
        "--kind",
        "fancy-caption",
        "--start",
        "1.8",
        "--end",
        "3.2",
        "--text",
        "SHOCKING **TRUTH**",
        "--preset",
        "gold-impact",
        "--font-size",
        "48",
        "--position",
        "bottom",
    ]);

    let insp = run_cli_json(&["inspect", &proj]);
    assert_eq!(insp["video_clip_count"], 2);
    assert_eq!(insp["overlay_count"], 4);
    assert_eq!(insp["transition_count"], 1);
    assert_eq!(insp["ducking_count"], 1);
    assert_eq!(insp["vector_overlay_count"], 3);

    // render + ffprobe verification
    let rendered = run_cli_json(&[
        "render",
        &proj,
        "--out",
        &out_mp4.to_string_lossy(),
        "--crf",
        "28",
        "--preset",
        "ultrafast",
        "--backend",
        "auto",
    ]);
    assert!(out_mp4.is_file());
    assert_eq!(rendered["overlays_rendered"], 4);
    assert_eq!(rendered["transitions_rendered"], 1);
    assert_eq!(rendered["vector_overlays_rendered"], 3);

    let probed = probe_media(&out_mp4).unwrap();
    assert_eq!(probed.width, Some(360));
    assert_eq!(probed.height, Some(640));
    assert!(probed.has_audio);
    assert!(
        (probed.duration_sec - 3.6).abs() < 0.35,
        "expected ~3.6s duration with 0.4s transition overlap, got {}",
        probed.duration_sec
    );

    // Also verify `--backend gpu` works end-to-end via CLI
    let out_gpu_mp4 = dir.path().join("final_gpu.mp4");
    let rendered_gpu = run_cli_json(&[
        "render",
        &proj,
        "--out",
        &out_gpu_mp4.to_string_lossy(),
        "--crf",
        "28",
        "--preset",
        "ultrafast",
        "--backend",
        "gpu",
    ]);
    assert!(out_gpu_mp4.is_file());
    assert_eq!(rendered_gpu["backend_used"], "gpu");
    let probed_gpu = probe_media(&out_gpu_mp4).unwrap();
    assert_eq!(probed_gpu.width, Some(360));
    assert_eq!(probed_gpu.height, Some(640));
    assert!(probed_gpu.has_audio);
}

#[test]
fn cli_asr_and_autocut_silence_and_scenes() {
    let dir = TempDir::new().unwrap();
    let media = dir.path().join("two_scenes.mp4");
    synth_two_scene_video_with_silence(&media);

    let proj_path = dir.path().join("autocut.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    let asr_out = dir.path().join("transcript.json");

    run_cli_json(&["init", &proj, "--name", "autocut"]);

    let asr = run_cli_json(&[
        "asr",
        "transcribe",
        &media.to_string_lossy(),
        "--backend",
        "mock",
        "--out",
        &asr_out.to_string_lossy(),
        "--apply-to",
        &proj,
        "--style",
        "punch",
        "--position",
        "bottom",
    ]);
    assert_eq!(asr["backend"], "mock");
    assert!(asr_out.is_file());
    assert!(!asr["applied_subtitle_ids"].as_array().unwrap().is_empty());

    let srt_path = dir.path().join("subs.srt");
    fs::write(
        &srt_path,
        "1\n00:00:00,100 --> 00:00:00,900\nImported line one\n",
    )
    .unwrap();
    let imported = run_cli_json(&[
        "asr",
        "transcribe",
        &media.to_string_lossy(),
        "--backend",
        "import",
        "--transcript",
        &srt_path.to_string_lossy(),
    ]);
    assert_eq!(imported["backend"], "import");
    assert_eq!(imported["segments"][0]["text"], "Imported line one");

    let sil = run_cli_json(&[
        "auto-cut",
        "silence",
        &media.to_string_lossy(),
        "--noise-db",
        "-35",
        "--min-silence",
        "0.35",
        "--padding",
        "0.05",
    ]);
    assert!(sil["speech_segments"].as_array().unwrap().len() >= 2);

    let scenes = run_cli_json(&[
        "auto-cut",
        "scenes",
        &media.to_string_lossy(),
        "--threshold",
        "0.25",
        "--apply-to",
        &proj,
    ]);
    assert!(!scenes["cuts_sec"].as_array().unwrap().is_empty());
    assert!(scenes["added_ids"].as_array().unwrap().len() >= 2);
    assert!(scenes["timeline"]["video_clip_count"].as_u64().unwrap() >= 2);
}

#[test]
fn cli_asset_split_variations_lufs_and_hit_point() {
    let dir = TempDir::new().unwrap();
    let sr = 48_000_u32;
    let mut samples = Vec::new();
    let gap = vec![0_i16; (sr as f64 * 0.4) as usize];
    for freq in [220.0_f64, 440.0, 660.0] {
        samples.extend_from_slice(&gap);
        let hit_len = (sr as f64 * 0.5) as usize;
        for i in 0..hit_len {
            let t = i as f64 / sr as f64;
            let env = (1.0 - (i as f64 / hit_len as f64)).max(0.1);
            samples.push(
                ((2.0 * std::f64::consts::PI * freq * t).sin() * 0.35 * env * 32767.0) as i16,
            );
        }
    }
    samples.extend_from_slice(&gap);
    let multi_wav = dir.path().join("multi.wav");
    write_pcm16_wav(&multi_wav, sr, &samples);

    let out_dir = dir.path().join("splits");
    let res = run_cli_json(&[
        "asset",
        "split-variations",
        &multi_wav.to_string_lossy(),
        "--out-dir",
        &out_dir.to_string_lossy(),
        "--prefix",
        "slap",
        "--target-lufs",
        "-14.0",
        "--silence-db",
        "-38.0",
        "--min-silence",
        "0.25",
        "--min-hit-dur",
        "0.05",
    ]);

    let vars = res["variations"].as_array().unwrap();
    assert_eq!(vars.len(), 3, "expected 3 variations: {res}");
    for v in vars {
        let lufs = v["lufs_integrated"].as_f64().unwrap();
        assert!(
            (-15.5..=-12.5).contains(&lufs),
            "expected -14 +/- 1.5 LUFS, got {lufs}"
        );
        let hit = v["hit_point_sec"].as_f64().unwrap();
        assert!(hit > 0.0, "expected valid hit_point_sec > 0, got {hit}");
    }

    // Verify non-WAV (.flac) input decodes via ffmpeg before splitting
    let multi_flac = dir.path().join("multi.flac");
    let conv = Command::new("ffmpeg")
        .args([
            "-y",
            "-i",
            &multi_wav.to_string_lossy(),
            &multi_flac.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg must run");
    assert!(conv.status.success());

    let flac_out_dir = dir.path().join("splits_flac");
    let flac_res = run_cli_json(&[
        "asset",
        "split-variations",
        &multi_flac.to_string_lossy(),
        "--out-dir",
        &flac_out_dir.to_string_lossy(),
        "--prefix",
        "flac_hit",
    ]);
    assert_eq!(flac_res["variations"].as_array().unwrap().len(), 3);
}

#[test]
fn cli_pack_install_http_cc0_accepts_and_non_redistributable_rejects() {
    let dir = TempDir::new().unwrap();

    // Build CC0 zip pack in memory
    let wav_path = dir.path().join("tmp.wav");
    write_pcm16_wav(&wav_path, 48_000, &vec![2500_i16; 2400]);
    let wav_buf = fs::read(&wav_path).unwrap();
    let cc0_pack_toml = r#"
id = "cli-cc0-pack"
name = "CLI CC0 Pack"
version = "0.1.0"
license = "cc0"
author = "KumoPixel"
"#;
    let cc0_zip = build_zip_bytes(&[
        ("pack.toml", cc0_pack_toml.as_bytes()),
        ("sfx_ping.wav", &wav_buf),
    ]);
    let cc0_sha = sha256_hex(&cc0_zip);
    let cc0_manifest = format!(
        r#"
id = "cli-cc0-pack"
name = "CLI CC0 Pack"
version = "0.1.0"
license = "cc0"
author = "KumoPixel"
archive_url = "/packs/cli-cc0-pack.zip"
sha256 = "{cc0_sha}"
"#
    );

    let bad_manifest = r#"
id = "blocked-commercial-pack"
name = "Blocked Commercial Pack"
version = "0.1.0"
license = "proprietary-no-ai-train"
redistribute_allowed = false
archive_url = "/packs/cli-cc0-pack.zip"
"#;

    let server = Server::http("127.0.0.1:0").unwrap();
    let addr = server.server_addr().to_ip().unwrap();
    let base_url = format!("http://{addr}");

    let handle = thread::spawn(move || {
        for _ in 0..3 {
            let req = match server.recv_timeout(std::time::Duration::from_secs(5)) {
                Ok(Some(r)) => r,
                _ => break,
            };
            match req.url() {
                "/packs/cc0.toml" => {
                    let resp = Response::from_string(cc0_manifest.clone())
                        .with_status_code(StatusCode(200));
                    let _ = req.respond(resp);
                }
                "/packs/cli-cc0-pack.zip" => {
                    let resp =
                        Response::from_data(cc0_zip.clone()).with_status_code(StatusCode(200));
                    let _ = req.respond(resp);
                }
                "/packs/bad.toml" => {
                    let resp =
                        Response::from_string(bad_manifest).with_status_code(StatusCode(200));
                    let _ = req.respond(resp);
                }
                _ => {
                    let _ = req.respond(
                        Response::from_string("not found").with_status_code(StatusCode(404)),
                    );
                }
            }
        }
    });

    let dest = dir.path().join("packs_dest");
    let catalog = dir.path().join("catalog.json");

    // CC0 install succeeds
    let cc0_url = format!("{base_url}/packs/cc0.toml");
    let installed = run_cli_json(&[
        "pack",
        "install",
        &cc0_url,
        "--dest",
        &dest.to_string_lossy(),
        "--catalog",
        &catalog.to_string_lossy(),
        "--tier",
        "core",
    ]);
    assert_eq!(installed["pack_id"], "cli-cc0-pack");
    assert_eq!(installed["imported_count"], 1);
    assert!(dest.join("cli-cc0-pack").join("pack.toml").is_file());
    assert!(catalog.is_file());

    // Non-redistributable pack is rejected with non-zero exit & zero files written
    let bad_url = format!("{base_url}/packs/bad.toml");
    let bad_out = run_cli(&[
        "--json",
        "pack",
        "install",
        &bad_url,
        "--dest",
        &dest.to_string_lossy(),
    ]);
    assert!(
        !bad_out.status.success(),
        "expected non-redistributable pack to fail"
    );
    assert!(!dest.join("blocked-commercial-pack").exists());

    handle.join().unwrap();
}

#[test]
fn cli_preview_state_seek_marker_and_ui_notify_roundtrip() {
    let dir = TempDir::new().unwrap();
    let proj_path = dir.path().join("collab.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();

    run_cli_json(&["init", &proj, "--name", "collab"]);

    // Spin up lightweight tiny_http server pretending to be the Tauri UI control bridge
    let server = Server::http("127.0.0.1:0").unwrap();
    let addr = server.server_addr().to_ip().unwrap();
    let control_url = format!("http://{addr}");

    let mut pv = kumocut_timeline::load_or_init_preview_state(&proj_path, 30.0).unwrap();
    pv.ui_control_url = Some(control_url);
    save_preview_state(&proj_path, &pv).unwrap();

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&hits);
    let handle = thread::spawn(move || {
        for _ in 0..2 {
            if let Ok(Some(req)) = server.recv_timeout(std::time::Duration::from_secs(5)) {
                if req.url() == "/notify" {
                    hits_clone.fetch_add(1, Ordering::SeqCst);
                }
                let hdr = Header::from_bytes("Content-Type", "application/json").unwrap();
                let _ = req.respond(Response::from_string(r#"{"ok":true}"#).with_header(hdr));
            }
        }
    });

    // 1. Add marker via CLI -> bumps revision & notifies UI
    let marker = run_cli_json(&[
        "timeline",
        "add-marker",
        &proj,
        "--at",
        "1.5",
        "--label",
        "Slap impact beat",
        "--author",
        "ai",
        "--color",
        "#FF4444",
        "--note",
        "Peak frame",
    ]);
    assert_eq!(marker["added_id"], "m1");

    // 2. Seek via CLI -> updates playhead, sets actor = "cli", & notifies UI
    let seek = run_cli_json(&["preview", "seek", &proj, "--frame", "45"]);
    assert_eq!(seek["playhead_frame"], 45);
    assert!((seek["playhead_sec"].as_f64().unwrap() - 1.5).abs() < 1e-6);
    assert_eq!(seek["last_updated_by"], "cli");
    assert_eq!(seek["revision"], 2);

    handle.join().unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    // 3. Read preview state via CLI
    let state = run_cli_json(&["preview", "state", &proj]);
    assert_eq!(state["revision"], 2);
    assert_eq!(state["playhead_frame"], 45);
    let markers = state["markers"].as_array().unwrap();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0]["label"], "Slap impact beat");
    assert_eq!(markers[0]["author"], "ai");

    let persisted = load_preview_state(&proj_path).unwrap().unwrap();
    assert_eq!(persisted.revision, 2);
}

#[test]
fn cli_concurrent_add_marker_and_seek_preserves_all_markers() {
    let dir = TempDir::new().unwrap();
    let proj_path = dir.path().join("concurrent.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();

    run_cli_json(&["init", &proj, "--name", "concurrent"]);

    const WORKER_COUNT: usize = 6;
    let barrier = Arc::new(std::sync::Barrier::new(WORKER_COUNT + 2));

    let mut handles = Vec::with_capacity(WORKER_COUNT + 2);
    for i in 0..WORKER_COUNT {
        let proj_clone = proj.clone();
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            b.wait();
            let at = format!("{:.2}", 0.5 + (i as f64) * 0.25);
            let label = format!("marker-{i}");
            let res = run_cli_json(&[
                "timeline",
                "add-marker",
                &proj_clone,
                "--at",
                &at,
                "--label",
                &label,
            ]);
            assert!(res["added_id"].as_str().unwrap().starts_with('m'));
        }));
    }

    for j in 0..2 {
        let proj_clone = proj.clone();
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            b.wait();
            let frame = format!("{}", 15 * (j + 1));
            let res = run_cli_json(&["preview", "seek", &proj_clone, "--frame", &frame]);
            assert_eq!(res["last_updated_by"], "cli");
        }));
    }

    for h in handles {
        h.join().unwrap();
    }

    let insp = run_cli_json(&["inspect", &proj]);
    assert_eq!(
        insp["marker_count"], WORKER_COUNT,
        "expected all {WORKER_COUNT} concurrent markers without lost updates: {insp}"
    );
    let markers = insp["markers"].as_array().unwrap();
    for i in 0..WORKER_COUNT {
        let expected = format!("marker-{i}");
        assert!(
            markers.iter().any(|m| m["label"] == expected),
            "missing concurrent marker {expected} in {markers:?}"
        );
    }

    let pv = load_preview_state(&proj_path).unwrap().unwrap();
    assert_eq!(pv.revision, (WORKER_COUNT + 2) as u64);
}

#[test]
fn v2074_cli_cold_open_hook_and_audit_mix() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src12.mp4");
    let bgm = dir.path().join("bgm.wav");
    synth_mp4_with_tone(&clip, "0x1d2633", "320x180", 12.0, 440);
    write_pcm16_wav(&bgm, 16000, &vec![3000_i16; 16000 * 6]);

    let proj_path = dir.path().join("v2074_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2074_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &clip.to_string_lossy(),
        "--in",
        "0",
        "--out",
        "6",
        "--volume",
        "1.0",
    ]);
    run_cli_json(&[
        "timeline",
        "add-bgm",
        &proj,
        "--source",
        &bgm.to_string_lossy(),
        "--volume-db",
        "-8.0",
    ]);

    let hook = run_cli_json(&[
        "timeline",
        "cold-open-hook",
        &proj,
        "--hook-sec",
        "2.0",
        "--teaser-text",
        "HOOK",
    ]);
    assert_eq!(hook["applied"], true, "{hook}");
    let hook2 = run_cli_json(&["timeline", "cold-open-hook", &proj, "--hook-sec", "2.0"]);
    assert_eq!(hook2["already_has_hook"], true, "{hook2}");

    let mix = run_cli_json(&["audit", "mix", &proj, "--genre", "explainer"]);
    assert!(
        mix["mix_score_0_100"].as_u64().unwrap() < 90,
        "expected unducked BGM warning: {mix}"
    );
    assert_eq!(mix["bgm_ducked"], false, "{mix}");
}

#[test]
fn v2078_cli_auto_mix_and_apply_j_cuts() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src12.mp4");
    let bgm = dir.path().join("bgm.wav");
    synth_mp4_with_tone(&clip, "0x1d2633", "320x180", 12.0, 440);
    write_pcm16_wav(&bgm, 16000, &vec![3000_i16; 16000 * 6]);

    let proj_path = dir.path().join("v2078_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2078_cli",
        "--preset",
        "short-drama-9x16",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &clip.to_string_lossy(),
        "--in",
        "0",
        "--out",
        "4",
        "--volume",
        "1.0",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &clip.to_string_lossy(),
        "--in",
        "1.5",
        "--out",
        "5.5",
        "--volume",
        "1.0",
    ]);
    run_cli_json(&[
        "timeline",
        "add-bgm",
        &proj,
        "--source",
        &bgm.to_string_lossy(),
        "--volume-db",
        "-6.0",
    ]);

    let am = run_cli_json(&["timeline", "auto-mix", &proj, "--genre", "short-drama"]);
    assert_eq!(am["after_score"], 100, "{am}");
    let jc = run_cli_json(&["timeline", "apply-j-cuts", &proj, "--genre", "short-drama"]);
    assert_eq!(jc["j_cuts_applied"], 1, "{jc}");
}

#[test]
fn v2082_cli_snap_dialogue_cuts_and_music_breath() {
    let dir = TempDir::new().unwrap();
    let talk = dir.path().join("talk_bursts.mp4");
    let st = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x222831:size=320x180:r=24:d=10.0",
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
            &talk.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg synth");
    assert!(st.status.success());

    let bgm = dir.path().join("bgm.wav");
    write_pcm16_wav(&bgm, 16000, &vec![3000_i16; 16000 * 8]);

    let proj_path = dir.path().join("v2082_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2082_cli",
        "--preset",
        "short-drama-9x16",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &talk.to_string_lossy(),
        "--in",
        "2.7",
        "--out",
        "5.1",
        "--volume",
        "1.0",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &talk.to_string_lossy(),
        "--in",
        "5.6",
        "--out",
        "8.2",
        "--volume",
        "1.0",
    ]);
    run_cli_json(&[
        "timeline",
        "add-bgm",
        &proj,
        "--source",
        &bgm.to_string_lossy(),
        "--volume-db",
        "-12.0",
    ]);

    let snap1 = run_cli_json(&[
        "timeline",
        "snap-dialogue-cuts",
        &proj,
        "--noise-db",
        "-34.0",
        "--min-silence-sec",
        "0.18",
        "--max-shift-sec",
        "0.90",
    ]);
    assert!(snap1["clips_snapped"].as_u64().unwrap() >= 1, "{snap1}");
    let snap2 = run_cli_json(&["timeline", "snap-dialogue-cuts", &proj]);
    assert_eq!(snap2["clips_snapped"], 0, "{snap2}");

    let mb1 = run_cli_json(&[
        "timeline",
        "music-breath",
        &proj,
        "--breath-sec",
        "0.45",
        "--drop-db",
        "-26.0",
        "--max-drops",
        "2",
    ]);
    assert!(mb1["dropouts_added"].as_u64().unwrap() >= 1, "{mb1}");
    let mb2 = run_cli_json(&["timeline", "music-breath", &proj]);
    assert_eq!(mb2["dropouts_added"], 0, "{mb2}");
}

#[test]
fn v2086_cli_emphasize_subtitles_and_riser_impacts() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src8.mp4");
    synth_mp4_with_tone(&clip, "0x1d2633", "320x180", 8.0, 440);
    let sfx_dir = dir.path().join("riser_sfx");
    let proj_path = dir.path().join("v2086_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();

    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2086_cli",
        "--preset",
        "short-drama-9x16",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &clip.to_string_lossy(),
        "--in",
        "0",
        "--out",
        "4",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &clip.to_string_lossy(),
        "--in",
        "4",
        "--out",
        "8",
    ]);
    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "0.2",
        "--end",
        "2.2",
        "--text",
        "把判断力留给创作者",
        "--style",
        "punch",
    ]);
    let em1 = run_cli_json(&[
        "timeline",
        "emphasize-subtitles",
        &proj,
        "--genre",
        "podcast-clip",
    ]);
    assert_eq!(em1["emphasized_count"], 1, "{em1}");
    let em2 = run_cli_json(&[
        "timeline",
        "emphasize-subtitles",
        &proj,
        "--genre",
        "podcast-clip",
    ]);
    assert_eq!(em2["emphasized_count"], 0, "{em2}");

    let ri1 = run_cli_json(&[
        "timeline",
        "riser-impacts",
        &proj,
        "--sfx-dir",
        &sfx_dir.to_string_lossy(),
        "--genre",
        "short-drama",
        "--max-combos",
        "2",
    ]);
    assert_eq!(ri1["combos_added"], 1, "{ri1}");
    let ri2 = run_cli_json(&[
        "timeline",
        "riser-impacts",
        &proj,
        "--sfx-dir",
        &sfx_dir.to_string_lossy(),
        "--genre",
        "short-drama",
    ]);
    assert_eq!(ri2["combos_added"], 0, "{ri2}");
}

#[test]
fn v2090_cli_climax_stings_and_speed_ramps() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src16.mp4");
    synth_mp4_with_tone(&clip, "0x1d2633", "320x180", 16.0, 440);
    let bgm = dir.path().join("bgm.wav");
    write_pcm16_wav(&bgm, 16000, &vec![3000_i16; 16000 * 16]);
    let sfx_dir = dir.path().join("sting_sfx");
    let proj_path = dir.path().join("v2090_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();

    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2090_cli",
        "--preset",
        "landscape-16x9",
    ]);
    for i in 0..4 {
        let s = (i * 4).to_string();
        let e = ((i + 1) * 4).to_string();
        run_cli_json(&[
            "timeline",
            "add-clip",
            &proj,
            "--source",
            &clip.to_string_lossy(),
            "--in",
            &s,
            "--out",
            &e,
            "--mute",
        ]);
    }
    run_cli_json(&[
        "timeline",
        "add-bgm",
        &proj,
        "--source",
        &bgm.to_string_lossy(),
        "--start",
        "0",
        "--volume-db",
        "-12",
    ]);

    let st1 = run_cli_json(&[
        "timeline",
        "climax-stings",
        &proj,
        "--sfx-dir",
        &sfx_dir.to_string_lossy(),
        "--genre",
        "hype-montage",
        "--max-stings",
        "2",
    ]);
    assert!(st1["stings_added"].as_u64().unwrap() >= 1, "{st1}");
    assert_eq!(st1["breath_dropouts_added"], st1["stings_added"], "{st1}");
    assert_eq!(st1["sfx_combos_added"], st1["stings_added"], "{st1}");
    assert_eq!(st1["visual_fx_added"], st1["stings_added"], "{st1}");

    let st2 = run_cli_json(&[
        "timeline",
        "climax-stings",
        &proj,
        "--sfx-dir",
        &sfx_dir.to_string_lossy(),
        "--genre",
        "hype-montage",
        "--max-stings",
        "2",
    ]);
    assert_eq!(st2["stings_added"], 0, "{st2}");
    assert!(st2["skipped_existing"].as_u64().unwrap() >= 1, "{st2}");

    let sr1 = run_cli_json(&[
        "timeline",
        "speed-ramps",
        &proj,
        "--genre",
        "hype-montage",
        "--max-ramps",
        "3",
    ]);
    assert!(sr1["ramps_applied"].as_u64().unwrap() >= 2, "{sr1}");

    let sr2 = run_cli_json(&[
        "timeline",
        "speed-ramps",
        &proj,
        "--genre",
        "hype-montage",
        "--max-ramps",
        "3",
    ]);
    assert_eq!(sr2["ramps_applied"], 0, "{sr2}");
    assert_eq!(sr2["skipped_existing"], 3, "{sr2}");
}

#[test]
fn v2094_cli_vector_sfx_and_pacing_curve() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src16.mp4");
    synth_mp4_with_tone(&clip, "0x1d2633", "320x180", 16.0, 440);
    let sfx_dir = dir.path().join("vsfx");
    let proj_path = dir.path().join("v2094_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();

    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2094_cli",
        "--preset",
        "landscape-16x9",
    ]);
    for i in 0..4 {
        let s = (i * 4).to_string();
        let e = ((i + 1) * 4).to_string();
        run_cli_json(&[
            "timeline",
            "add-clip",
            &proj,
            "--source",
            &clip.to_string_lossy(),
            "--in",
            &s,
            "--out",
            &e,
            "--mute",
        ]);
    }
    run_cli_json(&[
        "timeline",
        "add-location-stamp",
        &proj,
        "--start",
        "0.5",
        "--end",
        "3.5",
        "--location",
        "Tokyo",
    ]);
    run_cli_json(&[
        "timeline",
        "add-progress-tracker",
        &proj,
        "--start",
        "0.0",
        "--end",
        "16.0",
        "--total-duration",
        "16.0",
    ]);

    let vs1 = run_cli_json(&[
        "timeline",
        "spot-vector-sfx",
        &proj,
        "--sfx-dir",
        &sfx_dir.to_string_lossy(),
        "--min-spacing",
        "0.8",
    ]);
    assert_eq!(vs1["sfx_added"], 1, "{vs1}");
    assert_eq!(vs1["skipped_non_tactile"], 1, "{vs1}");

    let vs2 = run_cli_json(&[
        "timeline",
        "spot-vector-sfx",
        &proj,
        "--sfx-dir",
        &sfx_dir.to_string_lossy(),
    ]);
    assert_eq!(vs2["sfx_added"], 0, "{vs2}");

    let pc1 = run_cli_json(&["timeline", "pacing-curve", &proj, "--curve", "accelerando"]);
    assert_eq!(pc1["already_applied"], false, "{pc1}");
    assert!(pc1["clips_adjusted"].as_u64().unwrap() >= 2, "{pc1}");

    let pc2 = run_cli_json(&["timeline", "pacing-curve", &proj, "--curve", "accelerando"]);
    assert_eq!(pc2["already_applied"], true, "{pc2}");
    assert_eq!(pc2["clips_adjusted"], 0, "{pc2}");
}

#[test]
fn v2098_cli_master_finish_and_publish_ready() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src16.mp4");
    synth_mp4_with_tone(&clip, "0x1d2633", "320x180", 16.0, 440);
    let sfx_dir = dir.path().join("msfx");
    let proj_path = dir.path().join("v2098_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();

    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2098_cli",
        "--preset",
        "landscape-16x9",
    ]);
    for i in 0..4 {
        let s = (i * 4).to_string();
        let e = ((i + 1) * 4).to_string();
        run_cli_json(&[
            "timeline",
            "add-clip",
            &proj,
            "--source",
            &clip.to_string_lossy(),
            "--in",
            &s,
            "--out",
            &e,
            "--mute",
        ]);
    }
    run_cli_json(&[
        "timeline",
        "add-location-stamp",
        &proj,
        "--start",
        "0.5",
        "--end",
        "3.5",
        "--location",
        "Tokyo",
    ]);

    let mf1 = run_cli_json(&[
        "director",
        "master-finish",
        &proj,
        "--sfx-dir",
        &sfx_dir.to_string_lossy(),
        "--genre",
        "hype_montage",
    ]);
    assert_eq!(mf1["genre"], "hype_montage", "{mf1}");
    assert_eq!(mf1["after_gate_score"], 100, "{mf1}");
    assert_eq!(mf1["after_mix_score"], 100, "{mf1}");
    assert!(mf1["vector_sfx_added"].as_u64().unwrap() >= 1, "{mf1}");
    assert!(mf1["target_lufs"].as_f64().is_some(), "{mf1}");

    let mf2 = run_cli_json(&[
        "director",
        "master-finish",
        &proj,
        "--sfx-dir",
        &sfx_dir.to_string_lossy(),
        "--genre",
        "hype_montage",
    ]);
    assert_eq!(mf2["vector_sfx_added"], 0, "{mf2}");
    assert_eq!(mf2["climax_stings_added"], 0, "{mf2}");

    let pr = run_cli_json(&["audit", "publish-ready", &proj, "--genre", "hype_montage"]);
    assert_eq!(pr["grade"], "S", "{pr}");
    assert_eq!(pr["publish_ready"], true, "{pr}");
    assert_eq!(pr["overall_score_0_100"], 100, "{pr}");
}

#[test]
fn v2102_cli_snap_overlays_and_polish_subtitles() {
    let dir = TempDir::new().unwrap();
    let clip0 = dir.path().join("c0.mp4");
    let clip1 = dir.path().join("c1.mp4");
    synth_mp4_with_tone(&clip0, "0x1d2633", "320x180", 5.0, 330);
    synth_mp4_with_tone(&clip1, "0x33221d", "320x180", 5.0, 440);
    let proj_path = dir.path().join("v2102_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    let glossary_path = dir.path().join("glossary.txt");
    fs::write(&glossary_path, "# comment\n这口关=这口棺\n扶起来=娘子\n").unwrap();

    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2102_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &clip0.to_string_lossy(),
        "--in",
        "0",
        "--out",
        "4",
        "--mute",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &clip1.to_string_lossy(),
        "--in",
        "0",
        "--out",
        "4",
        "--mute",
    ]);
    run_cli_json(&[
        "timeline",
        "add-vector",
        &proj,
        "--kind",
        "info-card",
        "--start",
        "1.0",
        "--end",
        "5.2",
        "--x",
        "0.25",
        "--y",
        "0.25",
        "--heading",
        "Key",
        "--body",
        "Trim across cut",
    ]);
    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "0.5",
        "--end",
        "2.5",
        "--text",
        "這口關",
    ]);

    let sn1 = run_cli_json(&["timeline", "snap-overlays", &proj, "--max-snap", "2.6"]);
    assert_eq!(sn1["overlays_snapped"], 1, "{sn1}");
    let sn2 = run_cli_json(&["timeline", "snap-overlays", &proj]);
    assert_eq!(sn2["overlays_snapped"], 0, "{sn2}");

    let ps = run_cli_json(&[
        "timeline",
        "polish-subtitles",
        &proj,
        "--glossary-file",
        &glossary_path.to_string_lossy(),
        "--align-speech",
        "false",
    ]);
    assert_eq!(ps["text_cleaned"], 1, "{ps}");
    assert_eq!(ps["glossary_replacements"], 1, "{ps}");
    assert_eq!(ps["items"][0]["new_text"], "这口棺", "{ps}");
}

#[test]
fn v2106_cli_smooth_seams_and_delivery_pack() {
    let dir = TempDir::new().unwrap();
    let bright = dir.path().join("bright.mp4");
    let dark = dir.path().join("dark.mp4");
    synth_mp4_with_tone(&bright, "0xE8EEF5", "320x180", 5.0, 330);
    synth_mp4_with_tone(&dark, "0x0A1018", "320x180", 5.0, 440);
    let proj_path = dir.path().join("v2106_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    let pack_dir = dir.path().join("pack");

    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2106_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &bright.to_string_lossy(),
        "--in",
        "0.5",
        "--out",
        "3.5",
        "--mute",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &dark.to_string_lossy(),
        "--in",
        "0.5",
        "--out",
        "3.5",
        "--mute",
    ]);

    let sm1 = run_cli_json(&[
        "timeline",
        "smooth-seams",
        &proj,
        "--genre",
        "documentary",
        "--min-delta-y",
        "45",
    ]);
    assert_eq!(sm1["transitions_added"], 1, "{sm1}");
    let sm2 = run_cli_json(&["timeline", "smooth-seams", &proj, "--genre", "documentary"]);
    assert_eq!(sm2["transitions_added"], 0, "{sm2}");

    let dp = run_cli_json(&[
        "director",
        "delivery-pack",
        &proj,
        "--out-dir",
        &pack_dir.to_string_lossy(),
        "--genre",
        "documentary",
    ]);
    assert!(pack_dir.join("delivery_manifest.json").exists(), "{dp}");
    assert!(pack_dir.join("metadata_cn_en.md").exists(), "{dp}");
    assert!(pack_dir.join("thumbnail_poster.png").exists(), "{dp}");
}

#[test]
fn v2110_cli_sync_broll_and_chapter_cards() {
    let dir = TempDir::new().unwrap();
    let train = dir.path().join("tokyo_yamanote.mp4");
    let ocean = dir.path().join("ocean_waves.mp4");
    let crowd = dir.path().join("carnival_crowd.mp4");
    synth_mp4_with_tone(&train, "0x336699", "320x180", 4.0, 330);
    synth_mp4_with_tone(&ocean, "0x114466", "320x180", 4.0, 440);
    synth_mp4_with_tone(&crowd, "0x993333", "320x180", 4.0, 550);

    let proj_path = dir.path().join("v2110_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2110_cli",
        "--preset",
        "landscape-16x9",
    ]);
    for p in [&ocean, &crowd, &train] {
        run_cli_json(&[
            "timeline",
            "add-clip",
            &proj,
            "--source",
            &p.to_string_lossy(),
            "--in",
            "0.0",
            "--out",
            "3.0",
            "--mute",
        ]);
    }
    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "0.0",
        "--end",
        "3.0",
        "--text",
        "清晨抵达东京山手线",
    ]);
    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "3.0",
        "--end",
        "6.0",
        "--text",
        "午后听着海岸线涨潮",
    ]);
    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "6.0",
        "--end",
        "9.0",
        "--text",
        "最后在人群与鼓点里收尾",
    ]);

    let sb1 = run_cli_json(&["timeline", "sync-broll", &proj]);
    assert_eq!(sb1["clauses_analyzed"], 3, "{sb1}");
    assert!(sb1["clips_realigned"].as_u64().unwrap() >= 2, "{sb1}");
    let sb2 = run_cli_json(&["timeline", "sync-broll", &proj]);
    assert_eq!(sb2["clips_realigned"], 0, "{sb2}");

    let cc = run_cli_json(&[
        "timeline",
        "chapter-cards",
        &proj,
        "--chapters",
        "抵达东京\n海岸停留；狂欢落幕",
    ]);
    assert_eq!(cc["chapter_bars_written"], 3, "{cc}");
    assert_eq!(cc["markers_synced"], 3, "{cc}");
    assert_eq!(cc["progress_bar_added"], true, "{cc}");
}

#[test]
fn v2114_cli_story_coherence_and_end_card() {
    let dir = TempDir::new().unwrap();
    let train = dir.path().join("tokyo_yamanote.mp4");
    let ocean = dir.path().join("ocean_waves.mp4");
    synth_mp4_with_tone(&train, "0x336699", "320x180", 4.0, 330);
    synth_mp4_with_tone(&ocean, "0x114466", "320x180", 4.0, 440);
    let proj_path = dir.path().join("v2114_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();

    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2114_cli",
        "--preset",
        "landscape-16x9",
    ]);
    for p in [&ocean, &train] {
        run_cli_json(&[
            "timeline",
            "add-clip",
            &proj,
            "--source",
            &p.to_string_lossy(),
            "--in",
            "0.0",
            "--out",
            "3.0",
            "--mute",
        ]);
    }
    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "0.0",
        "--end",
        "3.0",
        "--text",
        "清晨抵达东京山手线",
    ]);
    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "3.0",
        "--end",
        "6.0",
        "--text",
        "午后听着海岸线涨潮",
    ]);

    let st_bad = run_cli_json(&["audit", "story", &proj]);
    assert_eq!(
        st_bad["mismatches"].as_array().unwrap().len(),
        2,
        "{st_bad}"
    );
    run_cli_json(&["timeline", "sync-broll", &proj]);
    let st_ok = run_cli_json(&["audit", "story", &proj]);
    assert_eq!(st_ok["story_score_0_100"], 100, "{st_ok}");

    let ec1 = run_cli_json(&[
        "timeline",
        "end-card",
        &proj,
        "--headline",
        "记录每一次出发",
        "--duration",
        "2.2",
    ]);
    assert_eq!(ec1["fade_out_added"], true, "{ec1}");
    assert_eq!(ec1["replaced_existing"], false, "{ec1}");
    let ec2 = run_cli_json(&[
        "timeline",
        "end-card",
        &proj,
        "--headline",
        "再出发",
        "--duration",
        "2.0",
    ]);
    assert_eq!(ec2["replaced_existing"], true, "{ec2}");
}

#[test]
fn v2118_cli_balance_ambience_and_audit_overlays() {
    let dir = TempDir::new().unwrap();
    let train = dir.path().join("tokyo_yamanote.mp4");
    let crowd = dir.path().join("carnival_crowd.mp4");
    let vo_wav = dir.path().join("vo.wav");
    for (p, col, amp, dur) in [
        (&train, "0x1e293b", 0.45_f64, 3.0_f64),
        (&crowd, "0x7c2d12", 3.20_f64, 3.2_f64),
    ] {
        let st = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={col}:size=320x180:r=24:d={dur:.2}"),
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency=440:sample_rate=48000:d={dur:.2}"),
                "-af",
                &format!("volume={amp:.2}"),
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
                &p.to_string_lossy(),
            ])
            .output()
            .expect("ffmpeg synth");
        assert!(st.status.success());
    }
    let vo_st = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=520:sample_rate=48000:d=5.8",
            "-af",
            "volume=0.25",
            "-c:a",
            "pcm_s16le",
            &vo_wav.to_string_lossy(),
        ])
        .output()
        .expect("vo synth");
    assert!(vo_st.status.success());

    let proj_path = dir.path().join("v2118_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2118_cli",
        "--preset",
        "landscape-16x9",
    ]);
    for (p, d) in [(&train, "3.0"), (&crowd, "3.2")] {
        run_cli_json(&[
            "timeline",
            "add-clip",
            &proj,
            "--source",
            &p.to_string_lossy(),
            "--in",
            "0.0",
            "--out",
            d,
            "--volume",
            "1.0",
        ]);
    }
    run_cli_json(&[
        "timeline",
        "add-audio-bed",
        &proj,
        "--source",
        &vo_wav.to_string_lossy(),
        "--kind",
        "voiceover",
        "--start",
        "0.0",
        "--end",
        "5.8",
    ]);

    let bal1 = run_cli_json(&[
        "timeline",
        "balance-ambience",
        &proj,
        "--target-db",
        "-24.0",
    ]);
    assert_eq!(bal1["clips_analyzed"], 2, "{bal1}");
    assert!(bal1["clips_leveled"].as_u64().unwrap() >= 1, "{bal1}");
    assert!(
        bal1["recommended_original_duck_db"].as_f64().unwrap() <= -13.5,
        "{bal1}"
    );
    let bal2 = run_cli_json(&[
        "timeline",
        "balance-ambience",
        &proj,
        "--target-db",
        "-24.0",
    ]);
    assert_eq!(bal2["clips_leveled"], 0, "{bal2}");

    run_cli_json(&[
        "timeline",
        "add-location-stamp",
        &proj,
        "--start",
        "1.0",
        "--end",
        "5.5",
        "--location",
        "Tokyo",
    ]);
    let ov_bad = run_cli_json(&["audit", "overlays", &proj]);
    assert_eq!(ov_bad["cross_cut_cards"], 1, "{ov_bad}");
    assert!(
        ov_bad["overlay_score_0_100"].as_u64().unwrap() < 100,
        "{ov_bad}"
    );

    run_cli_json(&["timeline", "snap-overlays", &proj]);
    let ov_ok = run_cli_json(&["audit", "overlays", &proj]);
    assert_eq!(ov_ok["cross_cut_cards"], 0, "{ov_ok}");
    assert_eq!(ov_ok["overlay_score_0_100"], 100, "{ov_ok}");
}

#[test]
fn v2122_cli_dodge_subjects_and_fix_phrasing() {
    let dir = TempDir::new().unwrap();
    let busy_mp4 = dir.path().join("center_busy.mp4");
    let st = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x0d1520:size=640x360:r=24:d=3.0",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=220x160:r=24:d=3.0",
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
            &busy_mp4.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg synth");
    assert!(st.status.success());

    let proj_path = dir.path().join("v2122_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2122_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &busy_mp4.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "2.8",
        "--mute",
    ]);
    run_cli_json(&[
        "timeline",
        "add-location-stamp",
        &proj,
        "--start",
        "0.2",
        "--end",
        "2.2",
        "--x",
        "0.5",
        "--y",
        "0.5",
        "--location",
        "Tokyo",
    ]);
    let dg1 = run_cli_json(&["timeline", "dodge-subjects", &proj]);
    assert_eq!(dg1["overlays_moved"], 1, "{dg1}");
    let dg2 = run_cli_json(&["timeline", "dodge-subjects", &proj]);
    assert_eq!(dg2["overlays_moved"], 0, "{dg2}");

    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "0.0",
        "--end",
        "1.2",
        "--text",
        "把巨大的火箭推向",
    ]);
    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "1.25",
        "--end",
        "2.4",
        "--text",
        "发射台 用克制与耐心",
    ]);
    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "2.45",
        "--end",
        "2.8",
        "--text",
        "出发",
    ]);
    let ph1 = run_cli_json(&["timeline", "fix-phrasing", &proj]);
    assert!(ph1["dangling_splits_fixed"].as_u64().unwrap() >= 1, "{ph1}");
    assert!(ph1["orphan_cues_merged"].as_u64().unwrap() >= 1, "{ph1}");
    assert_eq!(ph1["phrasing_score_0_100"], 100, "{ph1}");
    let ph2 = run_cli_json(&["timeline", "fix-phrasing", &proj]);
    assert_eq!(ph2["cues_rebalanced"], 0, "{ph2}");
}

#[test]
fn v2126_cli_focal_ken_burns_and_audio_continuity() {
    let dir = TempDir::new().unwrap();
    let right_mp4 = dir.path().join("right_subject.mp4");
    let bgm_wav = dir.path().join("bgm.wav");
    let st = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x0d1520:size=640x360:r=24:d=3.0",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x160:r=24:d=3.0",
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
            &right_mp4.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg synth");
    assert!(st.status.success());
    let bst = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:sample_rate=48000:d=7.0",
            "-c:a",
            "pcm_s16le",
            &bgm_wav.to_string_lossy(),
        ])
        .output()
        .expect("bgm synth");
    assert!(bst.status.success());

    let proj_path = dir.path().join("v2126_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2126_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &right_mp4.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "3.0",
        "--volume",
        "0.2",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &right_mp4.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "3.0",
        "--volume",
        "1.0",
    ]);
    run_cli_json(&[
        "timeline",
        "add-bgm",
        &proj,
        "--source",
        &bgm_wav.to_string_lossy(),
        "--fade-in",
        "0.0",
        "--fade-out",
        "0.0",
    ]);

    let kb1 = run_cli_json(&["timeline", "focal-ken-burns", &proj, "--max-scale", "1.08"]);
    assert_eq!(kb1["clips_animated"], 2, "{kb1}");
    assert!(kb1["items"][0]["focal_x"].as_f64().unwrap() > 0.58, "{kb1}");
    let kb2 = run_cli_json(&["timeline", "focal-ken-burns", &proj, "--max-scale", "1.08"]);
    assert_eq!(kb2["clips_animated"], 0, "{kb2}");

    let ac = run_cli_json(&["audit", "audio-continuity", &proj]);
    assert!(ac["clip_gain_jumps"].as_u64().unwrap() >= 1, "{ac}");
    assert!(ac["bgm_fade_issues"].as_u64().unwrap() >= 1, "{ac}");
    assert!(ac["continuity_score_0_100"].as_u64().unwrap() < 90, "{ac}");
}

#[test]
fn cli_v2130_audit_framing_and_closing_hero() {
    let dir = TempDir::new().expect("tempdir");
    let hero_mp4 = dir.path().join("hero.mp4");
    let weak_mp4 = dir.path().join("weak.mp4");

    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=640x360:rate=24:duration=7.0",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&hero_mp4)
            .status()
            .expect("hero ffmpeg")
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
                "color=c=0x707070:size=640x360:rate=24:duration=3.0",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&weak_mp4)
            .status()
            .expect("weak ffmpeg")
            .success()
    );

    let proj_path = dir.path().join("v2130_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2130_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &hero_mp4.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "2.5",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &weak_mp4.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "2.5",
    ]);

    let fr_before = run_cli_json(&["audit", "framing", &proj]);
    assert_eq!(fr_before["weak_closing_shot"], true, "{fr_before}");
    assert!(fr_before["framing_score_0_100"].as_u64().unwrap() < 100);

    let ch1 = run_cli_json(&["timeline", "closing-hero", &proj, "--min-hold-sec", "1.8"]);
    assert_eq!(ch1["upgraded"], true, "{ch1}");
    let ch2 = run_cli_json(&["timeline", "closing-hero", &proj, "--min-hold-sec", "1.8"]);
    assert_eq!(ch2["upgraded"], false, "{ch2}");
    assert_eq!(ch2["reason"], "already_optimized", "{ch2}");

    let fr_after = run_cli_json(&["audit", "framing", &proj]);
    assert_eq!(fr_after["weak_closing_shot"], false, "{fr_after}");
    assert_eq!(fr_after["framing_score_0_100"], 100, "{fr_after}");
}

#[test]
fn cli_v2134_audit_transitions_and_rebalance() {
    let dir = TempDir::new().expect("tempdir");
    let warm_mp4 = dir.path().join("warm.mp4");
    let sky_mp4 = dir.path().join("sky.mp4");
    for (p, color) in [(&warm_mp4, "0x553018"), (&sky_mp4, "0x1055D8")] {
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=c={color}:size=640x360:rate=24:duration=4.0"),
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
                .expect("ffmpeg")
                .success()
        );
    }

    let proj_path = dir.path().join("v2134_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2134_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &warm_mp4.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "3.5",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &sky_mp4.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "3.5",
    ]);
    run_cli_json(&[
        "timeline",
        "add-transition",
        &proj,
        "--after-index",
        "0",
        "--kind",
        "crossfade",
        "--duration",
        "0.45",
    ]);

    let t_bad = run_cli_json(&["audit", "transitions", &proj]);
    assert!(t_bad["color_clash_count"].as_u64().unwrap() >= 1, "{t_bad}");
    assert!(
        t_bad["harmony_score_0_100"].as_u64().unwrap() < 90,
        "{t_bad}"
    );

    let rb1 = run_cli_json(&[
        "timeline",
        "rebalance-transitions",
        &proj,
        "--genre",
        "documentary",
    ]);
    assert!(
        rb1["upgraded_to_burn_black"].as_u64().unwrap() >= 1,
        "{rb1}"
    );
    assert_eq!(rb1["after_score_0_100"], 100, "{rb1}");

    let rb2 = run_cli_json(&[
        "timeline",
        "rebalance-transitions",
        &proj,
        "--genre",
        "documentary",
    ]);
    assert_eq!(rb2["upgraded_to_burn_black"], 0, "{rb2}");
    let t_good = run_cli_json(&["audit", "transitions", &proj]);
    assert_eq!(t_good["harmony_score_0_100"], 100, "{t_good}");
}

#[test]
fn cli_v2138_visual_pacing_and_outro_hold() {
    let dir = TempDir::new().expect("tempdir");
    let blue_mp4 = dir.path().join("blue.mp4");
    let warm_mp4 = dir.path().join("warm.mp4");
    let vo_wav = dir.path().join("vo.wav");
    for (p, color) in [(&blue_mp4, "0x1055D8"), (&warm_mp4, "0x7A421A")] {
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=c={color}:size=640x360:rate=24:duration=6.0"),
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
                .expect("ffmpeg")
                .success()
        );
    }
    assert!(
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:d=6.0",
                "-c:a",
                "pcm_s16le",
                "-y",
            ])
            .arg(&vo_wav)
            .status()
            .expect("vo ffmpeg")
            .success()
    );

    let proj_path = dir.path().join("v2138_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2138_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &blue_mp4.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "3.5",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &warm_mp4.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "3.5",
    ]);
    run_cli_json(&[
        "timeline",
        "add-audio-bed",
        &proj,
        "--source",
        &vo_wav.to_string_lossy(),
        "--kind",
        "voiceover",
        "--start",
        "0.2",
        "--end",
        "6.0",
    ]);

    let vp_bad = run_cli_json(&["audit", "visual-pacing", &proj]);
    assert_eq!(vp_bad["abrupt_outro"], true, "{vp_bad}");
    assert!(
        vp_bad["visual_pacing_score_0_100"].as_u64().unwrap() < 100,
        "{vp_bad}"
    );

    let h1 = run_cli_json(&[
        "timeline",
        "outro-hold",
        &proj,
        "--extra-hold-sec",
        "0.6",
        "--fade-sec",
        "1.1",
    ]);
    assert_eq!(h1["applied"], true, "{h1}");
    let h2 = run_cli_json(&["timeline", "outro-hold", &proj]);
    assert_eq!(h2["applied"], false, "{h2}");

    let vp_good = run_cli_json(&["audit", "visual-pacing", &proj]);
    assert_eq!(vp_good["abrupt_outro"], false, "{vp_good}");
    assert_eq!(vp_good["visual_pacing_score_0_100"], 100, "{vp_good}");
}

#[test]
fn cli_v2142_audit_shot_boundaries_and_clean_boundaries() {
    let dir = TempDir::new().unwrap();
    let part_a = dir.path().join("a.mp4");
    let part_b = dir.path().join("b.mp4");
    let split = dir.path().join("split.mp4");
    let list_txt = dir.path().join("list.txt");
    for (p, color, dur) in [(&part_a, "0x1055D8", "1.5"), (&part_b, "0x121418", "4.5")] {
        assert!(
            std::process::Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=c={color}:size=320x180:rate=24:duration={dur}"),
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
                .expect("ffmpeg")
                .success()
        );
    }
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
        std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "concat", "-safe", "0", "-i"])
            .arg(&list_txt)
            .args(["-c", "copy", "-y"])
            .arg(&split)
            .status()
            .expect("concat")
            .success()
    );

    let proj_path = dir.path().join("v2142_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2142_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &split.to_string_lossy(),
        "--in",
        "0.7",
        "--out",
        "3.2",
    ]);

    let b1 = run_cli_json(&["audit", "shot-boundaries", &proj, "--threshold", "0.24"]);
    assert_eq!(b1["flash_head_count"], 1, "{b1}");
    assert_eq!(b1["boundary_score_0_100"], 85, "{b1}");

    let c1 = run_cli_json(&["timeline", "clean-boundaries", &proj, "--threshold", "0.24"]);
    assert_eq!(c1["clips_slipped"], 1, "{c1}");
    assert_eq!(c1["after_score_0_100"], 100, "{c1}");

    let c2 = run_cli_json(&["timeline", "clean-boundaries", &proj, "--threshold", "0.24"]);
    assert_eq!(c2["clips_slipped"], 0, "{c2}");

    let b2 = run_cli_json(&["audit", "shot-boundaries", &proj, "--threshold", "0.24"]);
    assert_eq!(b2["boundary_score_0_100"], 100, "{b2}");
}

#[test]
fn cli_v2146_audit_color_and_match_color() {
    let dir = TempDir::new().unwrap();
    let muted = dir.path().join("muted.mp4");
    let cyan = dir.path().join("cyan.mp4");
    let noir = dir.path().join("noir.mp4");
    for (p, color) in [
        (&muted, "0x5A626C"),
        (&cyan, "0x689EC0"),
        (&noir, "0x181A20"),
    ] {
        assert!(
            std::process::Command::new("ffmpeg")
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
                .expect("ffmpeg")
                .success()
        );
    }

    let proj_path = dir.path().join("v2146_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2146_cli",
        "--preset",
        "landscape-16x9",
    ]);
    for p in [&muted, &cyan, &noir] {
        run_cli_json(&[
            "timeline",
            "add-clip",
            &proj,
            "--source",
            &p.to_string_lossy(),
            "--in",
            "0.0",
            "--out",
            "2.0",
        ]);
    }

    let c_bad = run_cli_json(&["audit", "color", &proj]);
    assert!(c_bad["color_score_0_100"].as_u64().unwrap() < 80, "{c_bad}");
    let m1 = run_cli_json(&["timeline", "match-color", &proj, "--strength", "0.65"]);
    assert!(m1["clips_adjusted"].as_u64().unwrap() >= 1, "{m1}");
    assert_eq!(m1["after_score_0_100"], 100, "{m1}");
    let m2 = run_cli_json(&["timeline", "match-color", &proj]);
    assert_eq!(m2["clips_adjusted"], 0, "{m2}");
}

#[test]
fn v2150_baked_text_audit_and_clean_cli() {
    let dir = TempDir::new().unwrap();
    let baked = dir.path().join("baked_intro.mp4");
    let font = kumocut_render::find_default_font().expect("system font required");
    let font_esc = kumocut_render::escape_ffmpeg_filter_path(&font);
    let vf = format!(
        "[0:v]drawtext=fontfile='{font_esc}':text='2026 TOTAL SOLAR ECLIPSE LIVE':fontsize=24:fontcolor=white:x=24:y=h-62[s0];\
         [1:v]drawbox=x=100:y=40:w=120:h=80:color=0xE8B84A:t=fill[s1];\
         [s0][s1]concat=n=2:v=1:a=0[v]"
    );
    assert!(
        std::process::Command::new("ffmpeg")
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
            .status()
            .expect("ffmpeg")
            .success()
    );

    let proj_path = dir.path().join("v2150_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2150_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &baked.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "2.2",
    ]);

    let b_bad = run_cli_json(&["audit", "baked-text", &proj, "--samples", "3"]);
    assert_eq!(b_bad["baked_text_clips"], 1, "{b_bad}");
    assert_eq!(b_bad["baked_text_score_0_100"], 85, "{b_bad}");

    let c1 = run_cli_json(&["timeline", "clean-baked-text", &proj, "--samples", "3"]);
    assert_eq!(c1["clips_cleaned"], 1, "{c1}");
    assert_eq!(c1["after_score_0_100"], 100, "{c1}");

    let c2 = run_cli_json(&["timeline", "clean-baked-text", &proj, "--samples", "3"]);
    assert_eq!(c2["clips_cleaned"], 0, "{c2}");
}

#[test]
fn v2154_eyetrace_audit_and_optimize_cli() {
    let dir = TempDir::new().unwrap();
    let obstr = dir.path().join("opening_block.mp4");
    let vf = "[0:v][2:v]overlay=x='t*360':y=130:shortest=1[s0];\
              [1:v]drawbox=x=120:y=20:w=80:h=40:color=0xE8B84A:t=fill[s1];\
              [s0][s1]concat=n=2:v=1:a=0[v]";
    assert!(
        std::process::Command::new("ffmpeg")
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
            .expect("ffmpeg")
            .success()
    );

    let proj_path = dir.path().join("v2154_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2154_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &obstr.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "2.0",
    ]);

    let bad = run_cli_json(&["audit", "eyetrace", &proj]);
    assert_eq!(bad["opening_foreground_blocks"], 1, "{bad}");
    assert_eq!(bad["eyetrace_score_0_100"], 85, "{bad}");

    let o1 = run_cli_json(&["timeline", "optimize-eyetrace", &proj]);
    assert_eq!(o1["openings_cleared"], 1, "{o1}");
    assert_eq!(o1["after_score_0_100"], 100, "{o1}");

    let o2 = run_cli_json(&["timeline", "optimize-eyetrace", &proj]);
    assert_eq!(o2["clips_optimized"], 0, "{o2}");
}

#[test]
fn cli_v2158_subtitle_hygiene_audit_and_heal() {
    let dir = TempDir::new().unwrap();
    let bright = dir.path().join("bright_v2158.mp4");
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
            .expect("ffmpeg")
            .success()
    );

    let proj_path = dir.path().join("v2158_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2158_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &bright.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "2.0",
    ]);
    run_cli_json(&[
        "timeline",
        "add-subtitle",
        &proj,
        "--start",
        "0.1",
        "--end",
        "1.9",
        "--text",
        "(拍摄)明亮测试",
        "--style",
        "default",
        "--position",
        "bottom",
    ]);

    let bad = run_cli_json(&["audit", "subtitle-hygiene", &proj]);
    assert_eq!(bad["asr_noise_count"], 1, "{bad}");
    assert_eq!(bad["unscrimmed_glare_count"], 1, "{bad}");
    assert_eq!(bad["hygiene_score_0_100"], 70, "{bad}");

    let h1 = run_cli_json(&["timeline", "heal-subtitles", &proj]);
    assert_eq!(h1["texts_cleaned"], 1, "{h1}");
    assert_eq!(h1["scrim_enabled"], true, "{h1}");
    assert_eq!(h1["after_score_0_100"], 100, "{h1}");

    let h2 = run_cli_json(&["timeline", "heal-subtitles", &proj]);
    assert_eq!(h2["texts_cleaned"], 0, "{h2}");
    assert_eq!(h2["scrim_enabled"], false, "{h2}");
}

#[test]
fn cli_v2162_blank_frames_audit_and_clean() {
    let dir = TempDir::new().unwrap();
    let slate = dir.path().join("slate_v2162.mp4");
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
            .arg(&slate)
            .status()
            .expect("ffmpeg")
            .success()
    );

    let proj_path = dir.path().join("v2162_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2162_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &slate.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "2.0",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &slate.to_string_lossy(),
        "--in",
        "3.2",
        "--out",
        "5.8",
    ]);

    let bad = run_cli_json(&["audit", "blank-frames", &proj]);
    assert_eq!(bad["dead_black_clips"], 1, "{bad}");
    assert_eq!(bad["blank_frame_score_0_100"], 75, "{bad}");

    let c1 = run_cli_json(&["timeline", "clean-blanks", &proj]);
    assert_eq!(c1["after_score_0_100"], 100, "{c1}");

    let c2 = run_cli_json(&["timeline", "clean-blanks", &proj]);
    assert_eq!(
        c2["clips_trimmed"].as_u64().unwrap()
            + c2["clips_relocated"].as_u64().unwrap()
            + c2["clips_removed"].as_u64().unwrap(),
        0,
        "{c2}"
    );
}

#[test]
fn v2167_cli_audit_and_clean_speech_cuts() {
    let dir = TempDir::new().unwrap();
    let burst_mp4 = dir.path().join("burst_cli_v2167.mp4");
    let af = "volume='if(between(t,0.5,1.8)+between(t,2.4,3.8)+between(t,4.5,5.6),0.55,0.001)':eval=frame";
    assert!(
        std::process::Command::new("ffmpeg")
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
            .expect("ffmpeg")
            .success()
    );

    let proj_path = dir.path().join("v2167_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2167_cli",
        "--preset",
        "landscape-16x9",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &burst_mp4.to_string_lossy(),
        "--in",
        "1.1",
        "--out",
        "5.0",
    ]);

    let bad = run_cli_json(&["audit", "speech-cuts", &proj]);
    assert_eq!(bad["truncated_heads"], 1, "{bad}");
    assert_eq!(bad["abrupt_outro"], true, "{bad}");
    assert_eq!(bad["speech_cut_score_0_100"], 65, "{bad}");

    let c1 = run_cli_json(&["timeline", "clean-speech-cuts", &proj]);
    assert_eq!(c1["after_score_0_100"], 100, "{c1}");

    let c2 = run_cli_json(&["timeline", "clean-speech-cuts", &proj]);
    assert_eq!(
        c2["heads_cleaned"].as_u64().unwrap()
            + c2["tails_cleaned"].as_u64().unwrap()
            + c2["outro_cleaned"].as_u64().unwrap(),
        0,
        "{c2}"
    );
}

#[test]
fn v2172_cli_audit_and_fix_title_framing() {
    let dir = TempDir::new().unwrap();
    let title_mp4 = dir.path().join("wide_title_cli_v2172.mp4");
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
    assert!(
        std::process::Command::new("ffmpeg")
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
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&title_mp4)
            .status()
            .expect("ffmpeg")
            .success()
    );

    let proj_path = dir.path().join("v2172_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2172_cli",
        "--preset",
        "short-drama-9x16",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &title_mp4.to_string_lossy(),
        "--in",
        "0.0",
        "--out",
        "2.0",
        "--fit-mode",
        "cover",
    ]);

    let bad = run_cli_json(&["audit", "title-framing", &proj]);
    assert_eq!(bad["clipped_title_count"], 1, "{bad}");
    assert_eq!(bad["title_framing_score_0_100"], 80, "{bad}");

    let f1 = run_cli_json(&["timeline", "fix-title-framing", &proj]);
    assert_eq!(f1["clips_fixed"], 1, "{f1}");
    assert_eq!(f1["after_score_0_100"], 100, "{f1}");

    let f2 = run_cli_json(&["timeline", "fix-title-framing", &proj]);
    assert_eq!(f2["clips_fixed"], 0, "{f2}");
    assert_eq!(f2["after_score_0_100"], 100, "{f2}");
}

#[test]
fn v2176_cli_audit_and_clean_dialogue_overlaps() {
    let dir = TempDir::new().unwrap();
    let speech_a = dir.path().join("speech_a_cli_v2176.mp4");
    let speech_b = dir.path().join("speech_b_cli_v2176.mp4");
    let make_speech = |out: &std::path::Path, af: &str| {
        assert!(
            std::process::Command::new("ffmpeg")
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
                ])
                .arg(out)
                .status()
                .expect("ffmpeg")
                .success()
        );
    };
    make_speech(
        &speech_a,
        "volume='if(between(t,0.4,1.2)+between(t,2.0,3.8),0.55,0.001)':eval=frame",
    );
    make_speech(
        &speech_b,
        "volume='if(between(t,0.8,2.2)+between(t,2.8,3.6),0.55,0.001)':eval=frame",
    );

    let proj_path = dir.path().join("v2176_cli.timeline.json");
    let proj = proj_path.to_string_lossy().to_string();
    run_cli_json(&[
        "init",
        &proj,
        "--name",
        "v2176_cli",
        "--preset",
        "short-drama-9x16",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &speech_a.to_string_lossy(),
        "--in",
        "0.2",
        "--out",
        "3.2",
    ]);
    run_cli_json(&[
        "timeline",
        "add-clip",
        &proj,
        "--source",
        &speech_b.to_string_lossy(),
        "--in",
        "1.4",
        "--out",
        "3.8",
    ]);
    let mut raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&proj_path).unwrap()).unwrap();
    raw["video_track"][1]["audio_lead_sec"] = serde_json::json!(0.40);
    std::fs::write(&proj_path, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

    let bad = run_cli_json(&["audit", "dialogue-overlaps", &proj]);
    assert_eq!(bad["j_cut_clashes"], 1, "{bad}");
    assert_eq!(bad["overlap_score_0_100"], 80, "{bad}");

    let c1 = run_cli_json(&["timeline", "clean-dialogue-overlaps", &proj]);
    assert_eq!(c1["j_cuts_trimmed"], 1, "{c1}");
    assert_eq!(c1["after_score_0_100"], 100, "{c1}");

    let c2 = run_cli_json(&["timeline", "clean-dialogue-overlaps", &proj]);
    assert_eq!(
        c2["j_cuts_trimmed"].as_u64().unwrap() + c2["l_cuts_trimmed"].as_u64().unwrap(),
        0,
        "{c2}"
    );
}
