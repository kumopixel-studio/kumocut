use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use serde_json::{Value, json};
use tempfile::TempDir;

use kumocut_timeline::{
    FitMode, ProjectPreset, SubtitlePosition, SubtitleStyle, TimelineProject, load_preview_state,
    load_project, push_undo_snapshot, save_project, touch_preview_state, update_project_locked,
};
use kumocut_ui::{SharedPreviewSession, ensure_project_exists};

fn create_synthetic_video(path: &Path) {
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=360x640:rate=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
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
        .arg(path)
        .status()
        .expect("ffmpeg must be available in PATH for kumocut-ui tests");
    assert!(status.success(), "ffmpeg synthetic video generation failed");
}

fn http_request(base_url: &str, method: &str, path: &str, body: Option<&str>) -> (u16, Value) {
    let addr = base_url.strip_prefix("http://").expect("http:// URL");
    let mut stream = TcpStream::connect(addr).expect("connect to ui_control_url");
    let payload = body.unwrap_or("");
    let req = if body.is_some() {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        )
    } else {
        format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
    };
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();

    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    let (head, resp_body) = raw.split_once("\r\n\r\n").expect("valid HTTP response");
    let status_line = head.lines().next().unwrap_or("");
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let json_val: Value = serde_json::from_str(resp_body.trim()).unwrap_or(Value::Null);
    (code, json_val)
}

#[test]
fn headless_human_ai_collaborative_sync_roundtrip() {
    let dir = TempDir::new().unwrap();
    let video_path = dir.path().join("scene_cc0.mp4");
    let project_path = dir.path().join("drama.timeline.json");

    create_synthetic_video(&video_path);

    let project = TimelineProject::new_with_preset("ep01_collab", ProjectPreset::ShortDrama9x16);
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let update_count = Arc::new(AtomicUsize::new(0));
    let update_count_cb = Arc::clone(&update_count);
    session.set_on_update(move |_snap| {
        update_count_cb.fetch_add(1, Ordering::SeqCst);
    });

    let control_url = session
        .ui_control_url()
        .expect("ui_control_url should be bound");
    let persisted_ps = load_preview_state(&project_path)
        .unwrap()
        .expect(".preview.json should exist");
    assert_eq!(
        persisted_ps.ui_control_url.as_deref(),
        Some(control_url.as_str())
    );

    let initial_png = session.preview_png_bytes();
    assert!(
        initial_png.starts_with(&[0x89, b'P', b'N', b'G']),
        "initial preview should be a valid PNG"
    );
    let rev_before_ai = session.snapshot().preview_state.revision;

    // 1. Simulate AI editing via shared timeline persistence + touch_preview_state("mcp")
    let mut ai_proj = load_project(&project_path).unwrap();
    let before = ai_proj.clone();
    ai_proj
        .add_video_clip(
            video_path.to_string_lossy().to_string(),
            0.0,
            2.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    ai_proj
        .add_subtitle(
            0.2,
            1.6,
            "Who sent this message?!",
            SubtitleStyle::Default,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    push_undo_snapshot(&project_path, &before).unwrap();
    save_project(&project_path, &ai_proj).unwrap();

    let touched = touch_preview_state(&project_path, "mcp").unwrap();
    assert!(touched.revision > rev_before_ai);

    // Notify UI over tiny_http bridge
    let (status, notify_body) = http_request(&control_url, "POST", "/notify", Some("{}"));
    assert_eq!(status, 200);
    assert_eq!(notify_body["ok"], true);

    let snap_after_ai = session.snapshot();
    assert_eq!(snap_after_ai.inspection.video_clip_count, 1);
    assert_eq!(snap_after_ai.inspection.subtitle_count, 1);
    assert!(snap_after_ai.preview_state.revision > rev_before_ai);
    assert!(snap_after_ai.has_rendered_frame);
    assert_eq!(snap_after_ai.last_render_error, None);
    assert!(!snap_after_ai.preview_state.render_dirty);
    assert!(update_count.load(Ordering::SeqCst) >= 1);

    let rendered_png = session.preview_png_bytes();
    assert!(rendered_png.starts_with(&[0x89, b'P', b'N', b'G']));
    assert_ne!(
        rendered_png, initial_png,
        "rendered video frame PNG should differ from empty initial canvas"
    );
    assert!(!session.preview_png_base64().is_empty());

    // Also verify GET /state endpoint
    let (state_status, state_json) = http_request(&control_url, "GET", "/state", None);
    assert_eq!(state_status, 200);
    assert_eq!(state_json["inspection"]["video_clip_count"], 1);

    // 2. Simulate Human actions (seek frame + add marker + toggle play)
    let seek_snap = session.seek_frame(15).unwrap();
    assert_eq!(seek_snap.preview_state.playhead_frame, 15);
    assert!((seek_snap.preview_state.playhead_sec - 0.5).abs() < 1e-4);
    assert_eq!(seek_snap.preview_state.last_updated_by, "ui");

    let ps_after_seek = load_preview_state(&project_path).unwrap().unwrap();
    assert_eq!(ps_after_seek.playhead_frame, 15);
    assert_eq!(ps_after_seek.last_updated_by, "ui");

    let marker_id = session
        .add_marker(
            0.5,
            "Human fix lip sync",
            Some("#f59e0b".to_string()),
            Some("Tighten reaction cut".to_string()),
        )
        .unwrap();
    assert!(marker_id.starts_with('m'));

    // 3. Verify AI reading shared project file immediately observes the human marker
    let reloaded = load_project(&project_path).unwrap();
    let inspected = reloaded.inspect();
    assert_eq!(inspected.marker_count, 1);
    assert_eq!(inspected.markers[0].id, marker_id);
    assert_eq!(inspected.markers[0].label, "Human fix lip sync");
    assert_eq!(inspected.markers[0].author, "human");
    assert!((inspected.markers[0].time_sec - 0.5).abs() < 1e-6);

    // Test HTTP POST /seek and POST /marker endpoints as well
    let (seek_http_status, seek_http_json) = http_request(
        &control_url,
        "POST",
        "/seek",
        Some(&json!({ "frame": 30 }).to_string()),
    );
    assert_eq!(seek_http_status, 200);
    assert_eq!(seek_http_json["preview_state"]["playhead_frame"], 30);

    let (marker_http_status, marker_http_json) = http_request(
        &control_url,
        "POST",
        "/marker",
        Some(&json!({ "time_sec": 1.0, "label": "HTTP marker" }).to_string()),
    );
    assert_eq!(marker_http_status, 200);
    assert_eq!(marker_http_json["ok"], true);
    let http_marker_id = marker_http_json["added_id"].as_str().unwrap().to_string();

    // Toggle play and remove markers roundtrip
    let play_snap = session.toggle_play().unwrap();
    assert!(play_snap.preview_state.is_playing);
    assert!(session.remove_marker(&marker_id).unwrap());
    assert!(session.remove_marker(&http_marker_id).unwrap());

    let inspected_after_remove = load_project(&project_path).unwrap().inspect();
    assert_eq!(inspected_after_remove.marker_count, 0);

    // Drop session and verify ui_control_url cleanup
    drop(session);
    let ps_after_drop = load_preview_state(&project_path).unwrap().unwrap();
    assert_eq!(ps_after_drop.ui_control_url, None);
}

#[test]
fn concurrent_human_markers_and_ai_edits_lose_no_updates() {
    let dir = TempDir::new().unwrap();
    let video_path = dir.path().join("scene_cc0.mp4");
    let project_path = dir.path().join("concurrent.timeline.json");

    create_synthetic_video(&video_path);

    let mut project =
        TimelineProject::new_with_preset("ep02_concurrent", ProjectPreset::ShortDrama9x16);
    project
        .add_video_clip(
            video_path.to_string_lossy().to_string(),
            0.0,
            2.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = Arc::new(SharedPreviewSession::open(&project_path).unwrap());
    let expected_url = session.ui_control_url().unwrap();

    let iterations = 10usize;
    let session_ui = Arc::clone(&session);
    let ui_handle = thread::spawn(move || {
        for i in 0..iterations {
            session_ui
                .add_marker(
                    0.1 * (i as f64),
                    format!("human_m_{i}"),
                    Some("#10b981".to_string()),
                    None,
                )
                .unwrap();
            if i % 3 == 0 {
                session_ui.seek_frame((i as u64) * 2).unwrap();
            }
        }
    });

    let ai_project_path = project_path.clone();
    let ai_handle = thread::spawn(move || {
        for i in 0..iterations {
            let t0 = 0.1 * (i as f64);
            update_project_locked(&ai_project_path, "mcp", |p| {
                p.add_subtitle(
                    t0,
                    t0 + 0.08,
                    format!("ai_sub_{i}"),
                    SubtitleStyle::Default,
                    SubtitlePosition::Bottom,
                )?;
                Ok(())
            })
            .unwrap();
        }
    });

    ui_handle.join().unwrap();
    ai_handle.join().unwrap();

    let _ = session.poll_external_changes().unwrap();

    let final_project = load_project(&project_path).unwrap();
    assert_eq!(
        final_project.markers.len(),
        iterations,
        "all human markers must survive concurrent AI edits"
    );
    assert_eq!(
        final_project.subtitle_track.len(),
        iterations,
        "all AI subtitles must survive concurrent human markers"
    );
    for i in 0..iterations {
        let m_label = format!("human_m_{i}");
        assert!(
            final_project
                .markers
                .iter()
                .any(|m| m.label == m_label && m.author == "human"),
            "missing marker {m_label}"
        );
        let sub_text = format!("ai_sub_{i}");
        assert!(
            final_project
                .subtitle_track
                .iter()
                .any(|s| s.text == sub_text),
            "missing subtitle {sub_text}"
        );
    }

    let final_ps = load_preview_state(&project_path).unwrap().unwrap();
    assert_eq!(
        final_ps.ui_control_url.as_deref(),
        Some(expected_url.as_str()),
        "ui_control_url must never be clobbered by concurrent updates"
    );
}

#[test]
fn ensure_project_exists_creates_missing_project_and_preserves_existing() {
    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("my_drama.timeline.json");

    let created = ensure_project_exists(&project_path).unwrap();
    assert!(created);
    assert!(project_path.exists());

    let project = load_project(&project_path).unwrap();
    assert_eq!(project.name, "my_drama");
    assert_eq!(project.canvas.width, 1080);
    assert_eq!(project.canvas.height, 1920);

    // Must open cleanly in SharedPreviewSession right away
    let session = SharedPreviewSession::open(&project_path).unwrap();
    assert_eq!(session.snapshot().project.name, "my_drama");
    drop(session);

    // Mutate project, then ensure_project_exists must NOT overwrite it
    let mut modified = load_project(&project_path).unwrap();
    modified.name = "custom_existing_name".to_string();
    save_project(&project_path, &modified).unwrap();

    let created_again = ensure_project_exists(&project_path).unwrap();
    assert!(!created_again);
    let reloaded = load_project(&project_path).unwrap();
    assert_eq!(reloaded.name, "custom_existing_name");
}

#[test]
fn import_media_paths_and_undo_redo_and_empty_play_guard() {
    use kumocut_assets::synthesize_starter_sfx;

    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("import_demo.timeline.json");
    ensure_project_exists(&project_path).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();

    // Empty timeline must refuse to start playback (prevents infinite frame-0 loop)
    let play_err = session.toggle_play();
    assert!(play_err.is_err(), "toggle_play on empty timeline must fail");
    assert!(!session.snapshot().preview_state.is_playing);

    // Prepare synthetic MP4, procedural WAV SFX, and starter LUT
    let video_path = dir.path().join("scene_cc0.mp4");
    create_synthetic_video(&video_path);
    let sfx_files = synthesize_starter_sfx(&dir.path().join("sfx")).unwrap();
    let slap_wav = sfx_files[1].clone();
    let lut_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packs/starter-cc0/luts/warm_memory.cube")
        .canonicalize()
        .unwrap();

    let report = session
        .import_media_paths(&[video_path, slap_wav, lut_path], None, false)
        .unwrap();
    assert!(report.errors.is_empty(), "errors: {:?}", report.errors);
    assert_eq!(report.imported.len(), 3);
    assert_eq!(report.snapshot.inspection.video_clip_count, 1);
    assert_eq!(report.snapshot.inspection.sfx_count, 1);
    assert!(report.snapshot.project.lut.is_some());

    // Now playback toggle succeeds on non-empty timeline
    let playing = session.toggle_play().unwrap();
    assert!(playing.preview_state.is_playing);
    let paused = session.toggle_play().unwrap();
    assert!(!paused.preview_state.is_playing);

    // Remove the imported video clip, verify undo/redo restore and clear it
    let vid_id = report.snapshot.inspection.video_clips[0].id.clone();
    let after_rm = session.remove_item(&vid_id).unwrap();
    assert_eq!(after_rm.inspection.video_clip_count, 0);

    let after_undo = session.undo().unwrap();
    assert_eq!(after_undo.inspection.video_clip_count, 1);

    let after_redo = session.redo().unwrap();
    assert_eq!(after_redo.inspection.video_clip_count, 0);

    // One-click demo clip populates video, SFX, and punch subtitle
    let demo_report = session.add_demo_clip().unwrap();
    assert!(demo_report.errors.is_empty());
    assert!(demo_report.snapshot.inspection.video_clip_count >= 1);
    assert!(demo_report.snapshot.inspection.subtitle_count >= 1);
    assert!(
        session
            .preview_png_bytes()
            .starts_with(&[0x89, b'P', b'N', b'G'])
    );
}

#[test]
fn streaming_media_range_waveform_thumb_and_nle_ops() {
    let dir = TempDir::new().unwrap();
    let video_path = dir.path().join("微信测试.mp4");
    let project_path = dir.path().join("nle_stream.timeline.json");
    create_synthetic_video(&video_path);
    ensure_project_exists(&project_path).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let url = session.ui_control_url().unwrap();
    session
        .import_media_paths(std::slice::from_ref(&video_path), None, false)
        .unwrap();

    // Helper for raw percent encoding in HTTP requests
    let enc = |s: &str| -> String {
        let mut out = String::new();
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    };
    let vid_q = enc(&video_path.to_string_lossy());
    let addr = url.strip_prefix("http://").unwrap();

    // 1. HTTP 206 Range request on Chinese filename
    let mut s = TcpStream::connect(addr).unwrap();
    let req = format!(
        "GET /media?path={vid_q} HTTP/1.1\r\nHost: {addr}\r\nRange: bytes=0-1023\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    let split_pos = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let header_str = String::from_utf8_lossy(&buf[..split_pos]);
    let body = &buf[split_pos + 4..];
    assert!(
        header_str.contains("206 Partial Content"),
        "expected 206, got:\n{header_str}"
    );
    assert!(header_str.contains("bytes 0-1023/"));
    assert_eq!(body.len(), 1024);

    // 2. Waveform peaks JSON
    let (wf_code, wf_json) = http_request(
        &url,
        "GET",
        &format!("/waveform?path={vid_q}&bars=64"),
        None,
    );
    assert_eq!(wf_code, 200);
    let bars = wf_json["bars"].as_array().unwrap();
    assert_eq!(bars.len(), 64);
    assert!(bars.iter().all(|v| {
        let f = v.as_f64().unwrap();
        (0.0..=1.0).contains(&f)
    }));

    // 3. Thumbnail JPEG
    let mut st = TcpStream::connect(addr).unwrap();
    st.write_all(
        format!(
            "GET /thumb?path={vid_q}&t=0.5&w=96 HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .unwrap();
    let mut tbuf = Vec::new();
    st.read_to_end(&mut tbuf).unwrap();
    let tsplit = tbuf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let tbody = &tbuf[tsplit + 4..];
    assert!(
        tbody.len() > 2 && tbody[0] == 0xFF && tbody[1] == 0xD8,
        "expected JPEG SOI marker, got len={}",
        tbody.len()
    );

    // 4. NLE ops: split_at_playhead, trim_clip, add/update/move subtitle, lightweight sync
    session.sync_playhead_lightweight(1.0, false).unwrap();
    let after_split = session.split_at_playhead().unwrap();
    assert_eq!(after_split.inspection.video_clip_count, 2);

    let v1_id = after_split.inspection.video_clips[0].id.clone();
    let after_trim = session.trim_clip(&v1_id, 0.2, 0.9).unwrap();
    assert!((after_trim.inspection.video_clips[0].duration_sec - 0.7).abs() < 1e-4);

    let after_sub = session
        .add_quick_subtitle(0.1, 1.1, "初始字幕".into(), Some("punch".into()), None)
        .unwrap();
    let sub_id = after_sub.inspection.subtitle_track[0].id.clone();
    session
        .update_subtitle(&sub_id, Some("改后**爆点**".into()), None, None, None, None)
        .unwrap();
    session.move_item_time(&sub_id, 0.5).unwrap();

    let reloaded = load_project(&project_path).unwrap();
    assert_eq!(reloaded.video_track.len(), 2);
    assert_eq!(reloaded.subtitle_track[0].text, "改后**爆点**");
    assert!((reloaded.subtitle_track[0].start_sec - 0.5).abs() < 1e-4);
}

#[test]
fn v15_web_studio_static_audit_and_director_http_routes() {
    let dir = TempDir::new().unwrap();
    let video_path = dir.path().join("studio_clip.mp4");
    let project_path = dir.path().join("studio.timeline.json");
    create_synthetic_video(&video_path);

    let mut project = TimelineProject::new_with_preset("v15_studio", ProjectPreset::ShortDrama9x16);
    let cid = project
        .add_video_clip(
            video_path.to_string_lossy().as_ref(),
            0.0,
            2.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    // 1. Static AI Studio assets served directly over HTTP
    for route in ["/", "/app.js", "/styles.css"] {
        let addr = base.strip_prefix("http://").unwrap();
        let mut s = TcpStream::connect(addr).unwrap();
        write!(
            s,
            "GET {route} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut raw_bytes = Vec::new();
        s.read_to_end(&mut raw_bytes).unwrap();
        // Split headers from body so HTTP/1.1 chunked framing (0x2000-byte chunks) cannot split
        // multi-byte UTF-8 sequences during raw TCP inspection.
        let hdr_end = raw_bytes
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .unwrap_or(raw_bytes.len());
        let headers = String::from_utf8_lossy(&raw_bytes[..hdr_end]);
        assert!(
            headers.starts_with("HTTP/1.1 200") || headers.starts_with("HTTP/1.0 200"),
            "expected 200 on {route}, got: {}",
            headers.lines().next().unwrap_or("")
        );
        assert!(
            raw_bytes.len() > hdr_end + 4,
            "expected non-empty body on {route}"
        );
    }

    // 2. /audit/cut
    let (code, audit) = http_request(&base, "GET", "/audit/cut", None);
    assert_eq!(code, 200, "audit failed: {audit}");
    assert!(audit.get("warning_count").is_some());

    // 3. /director/auto-reframe, /director/auto-grade, /director/polish
    let (rc, refr) = http_request(
        &base,
        "POST",
        "/director/auto-reframe",
        Some(r#"{"sample_fps":2,"dynamic":true}"#),
    );
    assert_eq!(rc, 200, "reframe failed: {refr}");
    let (gc, gr) = http_request(
        &base,
        "POST",
        "/director/auto-grade",
        Some(r#"{"soften_seams":true}"#),
    );
    assert_eq!(gc, 200, "grade failed: {gr}");
    let (pc, pol) = http_request(
        &base,
        "POST",
        "/director/polish",
        Some(r#"{"snap_beats":false,"auto_reframe":false,"auto_grade":true}"#),
    );
    assert_eq!(pc, 200, "polish failed: {pol}");

    // 4. /clip/update persists crop/motion/speed/color
    let body = json!({
        "id": cid,
        "crop_x": 0.25,
        "motion": "handheld",
        "speed": 1.25,
        "brightness": 0.04,
        "saturation": 1.15
    })
    .to_string();
    let (uc, upd) = http_request(&base, "POST", "/clip/update", Some(&body));
    assert_eq!(uc, 200, "clip update failed: {upd}");
    let p_after = load_project(&project_path).unwrap();
    assert!((p_after.video_track[0].crop_x - 0.25).abs() < 1e-4);
    assert!((p_after.video_track[0].speed - 1.25).abs() < 1e-4);

    // 5. /subtitle/add supports karaoke_pop
    let (sc, sub_resp) = http_request(
        &base,
        "POST",
        "/subtitle/add",
        Some(
            r#"{"start_sec":0.2,"end_sec":1.5,"text":"你好**世界**","style":"punch","position":"bottom","animation":"karaoke_pop"}"#,
        ),
    );
    assert_eq!(sc, 200, "subtitle add failed: {sub_resp}");
}

#[test]
fn v205_transcript_and_studio_audio_http_routes() {
    use kumocut_timeline::TimedWord;

    let dir = TempDir::new().unwrap();
    let video_path = dir.path().join("talk_clip.mp4");
    let project_path = dir.path().join("v205.timeline.json");
    create_synthetic_video(&video_path);

    let bgm_wav = dir.path().join("bgm_long.wav");
    let bgm_status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:duration=6:sample_rate=48000",
            "-ac",
            "2",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&bgm_wav)
        .status()
        .expect("ffmpeg bgm synth");
    assert!(bgm_status.success());

    let mut project = TimelineProject::new_with_preset("v205_ui", ProjectPreset::Landscape16x9);
    project
        .add_video_clip(
            video_path.to_string_lossy().as_ref(),
            0.0,
            2.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_subtitle_with_words(
            0.1,
            1.6,
            "嗯 你好世界",
            SubtitleStyle::Default,
            SubtitlePosition::Bottom,
            kumocut_timeline::SubtitleAnimation::KaraokePop,
            vec![
                TimedWord {
                    text: "嗯".to_string(),
                    start_sec: 0.1,
                    end_sec: 0.4,
                    confidence: None,
                    is_filler: true,
                },
                TimedWord {
                    text: "你好世界".to_string(),
                    start_sec: 0.9,
                    end_sec: 1.6,
                    confidence: None,
                    is_filler: false,
                },
            ],
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (tc, tr) = http_request(&base, "GET", "/transcript?min_pause_sec=0.35", None);
    assert_eq!(tc, 200, "GET /transcript failed: {tr}");
    assert_eq!(tr["filler_count"], 1);
    assert!(!tr["tokens"].as_array().unwrap().is_empty());

    let (trc, trim_res) = http_request(
        &base,
        "POST",
        "/transcript/trim-fillers",
        Some(r#"{"min_pause_sec":0.35,"max_pause_sec":0.40,"breath_pad_sec":0.14}"#),
    );
    assert_eq!(trc, 200, "POST /transcript/trim-fillers failed: {trim_res}");
    assert_eq!(trim_res["report"]["fillers_removed"], 1);

    let (rc, remix) = http_request(
        &base,
        "POST",
        "/director/remix-bgm",
        Some(
            &json!({ "bgm_path": bgm_wav.to_string_lossy(), "target_duration_sec": 3.0 })
                .to_string(),
        ),
    );
    assert_eq!(rc, 200, "POST /director/remix-bgm failed: {remix}");
    assert!(remix["report"]["output_duration_sec"].as_f64().unwrap() > 2.0);

    let (ec, enh) = http_request(
        &base,
        "POST",
        "/director/enhance-speech",
        Some(r#"{"preset":"broadcast-warm"}"#),
    );
    assert_eq!(ec, 200, "POST /director/enhance-speech failed: {enh}");
    assert_eq!(enh["report"]["preset"], "broadcast_warm");
}

#[test]
fn v208_docustudio_http_routes_and_providers() {
    use kumocut_timeline::{DocuEditMode, SubtitleSource};

    let dir = TempDir::new().unwrap();
    let video_path = dir.path().join("docu_clip.mp4");
    let project_path = dir.path().join("v208.timeline.json");
    create_synthetic_video(&video_path);

    let mut project =
        TimelineProject::new_with_preset("v208_docu_ui", ProjectPreset::Landscape16x9);
    project.canvas.width = 320;
    project.canvas.height = 180;
    project.docu_mode = DocuEditMode::PreserveOriginal;
    project.original_duck_db = Some(-11.0);
    project
        .add_video_clip(
            video_path.to_string_lossy().as_ref(),
            0.0,
            2.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_subtitle_with_source(
            0.2,
            0.9,
            "现场原声。",
            SubtitleStyle::Cinema,
            SubtitlePosition::Bottom,
            SubtitleSource::LiveDialogue,
        )
        .unwrap();
    let seg_id = project
        .add_narration_segment(
            1.1,
            1.9,
            "夜色安静下来。",
            None,
            None,
            Some("实拍记录".into()),
            true,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (pc, prov) = http_request(&base, "GET", "/providers", None);
    assert_eq!(pc, 200, "GET /providers failed: {prov}");
    assert!(prov["total_count"].as_u64().unwrap() >= 7);

    let (sc, st) = http_request(&base, "GET", "/docu/state", None);
    assert_eq!(sc, 200, "GET /docu/state failed: {st}");
    assert_eq!(st["narration_segments"].as_array().unwrap().len(), 1);

    let (gc, gp) = http_request(
        &base,
        "POST",
        "/docu/plan-gaps",
        Some(r#"{"min_gap_sec":0.5,"speech_pad_sec":0.1,"reserve_ambient_ratio":0.28}"#),
    );
    assert_eq!(gc, 200, "POST /docu/plan-gaps failed: {gp}");
    assert_eq!(gp["report"]["seeded_zones_added"], 1);

    let (uc, upd) = http_request(
        &base,
        "POST",
        "/docu/narration/update",
        Some(&json!({ "id": seg_id, "text": "城市慢慢归于平静。" }).to_string()),
    );
    assert_eq!(uc, 200, "POST /docu/narration/update failed: {upd}");
    assert_eq!(upd["state"]["narration_segments"][0]["version"], 2);

    let (lc, lk) = http_request(
        &base,
        "POST",
        "/docu/narration/lock",
        Some(&json!({ "seg_id": seg_id, "locked": true }).to_string()),
    );
    assert_eq!(lc, 200, "POST /docu/narration/lock failed: {lk}");
    assert_eq!(lk["state"]["narration_segments"][0]["locked"], true);

    let (ac, aud) = http_request(&base, "GET", "/docu/audit", None);
    assert_eq!(ac, 200, "GET /docu/audit failed: {aud}");
    assert!(aud.get("breathing_room_ratio").is_some());

    let bundle_dir = dir.path().join("ui_bundle");
    let (bc, brep) = http_request(
        &base,
        "POST",
        "/docu/export-bundle",
        Some(
            &json!({ "out_dir": bundle_dir.to_string_lossy(), "crf": 28, "preset": "ultrafast" })
                .to_string(),
        ),
    );
    assert_eq!(bc, 200, "POST /docu/export-bundle failed: {brep}");
    for key in [
        "video_path",
        "dialogue_srt",
        "narration_srt",
        "combined_srt",
        "script_txt",
        "narration_stem_wav",
    ] {
        let p = brep[key].as_str().unwrap();
        assert!(Path::new(p).is_file(), "missing bundle file {key}: {p}");
    }
}

#[test]
fn v209_http_bridge_concurrent_thumb_does_not_block_state_or_providers() {
    let dir = TempDir::new().unwrap();
    let video_path = dir.path().join("concurrent.mp4");
    let project_path = dir.path().join("concurrent.timeline.json");
    create_synthetic_video(&video_path);

    let mut project = TimelineProject::new_with_preset("v209_http", ProjectPreset::Landscape16x9);
    project
        .add_video_clip(
            video_path.to_string_lossy().as_ref(),
            0.0,
            2.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");
    let addr = base.strip_prefix("http://").unwrap().to_string();

    let enc = |s: &str| -> String {
        let mut out = String::new();
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    };
    let vid_q = enc(&video_path.to_string_lossy());

    // Fire 8 concurrent cold-start /thumb requests (exceeding MAX_MEDIA_WORKERS=4)
    let mut handles = Vec::new();
    for i in 0..8 {
        let addr_c = addr.clone();
        let vid_c = vid_q.clone();
        handles.push(thread::spawn(move || {
            let t = (i as f64) * 0.25;
            let mut s = TcpStream::connect(&addr_c).unwrap();
            let req = format!(
                "GET /thumb?path={vid_c}&t={t:.2}&w=96 HTTP/1.1\r\nHost: {addr_c}\r\nConnection: close\r\n\r\n"
            );
            s.write_all(req.as_bytes()).unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).unwrap();
            let split = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let hdr = String::from_utf8_lossy(&buf[..split]).to_string();
            let body = &buf[split + 4..];
            assert!(hdr.contains("200 OK"), "thumb {i} failed: {hdr}");
            assert!(body.len() > 2 && body[0] == 0xFF && body[1] == 0xD8);
        }));
    }

    // While /thumb workers are executing, /state and /providers must stay responsive with 200 OK.
    let (sc, st) = http_request(&base, "GET", "/state", None);
    assert_eq!(sc, 200, "GET /state blocked or failed: {st}");
    let (pc, prov) = http_request(&base, "GET", "/providers", None);
    assert_eq!(pc, 200, "GET /providers blocked or failed: {prov}");
    assert!(prov["total_count"].as_u64().unwrap() >= 7);

    for h in handles {
        h.join().unwrap();
    }
}

#[test]
fn v2015_ui_nle_export_batch_thumbnail_and_optical_flow_routes() {
    let dir = TempDir::new().unwrap();
    let video_path = dir.path().join("delivery_clip.mp4");
    let project_path = dir.path().join("delivery.timeline.json");
    create_synthetic_video(&video_path);

    let mut project = TimelineProject::new_with_preset("v2015_ui", ProjectPreset::Landscape16x9);
    let cid = project
        .add_video_clip(
            video_path.to_string_lossy().as_ref(),
            0.0,
            1.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    // 1. /clip/update persists optical_flow = true
    let (cc, cupd) = http_request(
        &base,
        "POST",
        "/clip/update",
        Some(&json!({ "id": cid, "optical_flow": true }).to_string()),
    );
    assert_eq!(cc, 200, "POST /clip/update optical_flow failed: {cupd}");
    let reloaded = load_project(&project_path).unwrap();
    assert!(reloaded.video_track[0].optical_flow);

    // 2. POST /export/nle (FCPXML 1.10 & CMX 3600 EDL)
    let fcpxml_path = dir.path().join("out.fcpxml");
    let (xc, xrep) = http_request(
        &base,
        "POST",
        "/export/nle",
        Some(&json!({ "format": "fcpxml", "out_path": fcpxml_path.to_string_lossy() }).to_string()),
    );
    assert_eq!(xc, 200, "POST /export/nle fcpxml failed: {xrep}");
    assert!(fcpxml_path.is_file());
    assert!(
        std::fs::read_to_string(&fcpxml_path)
            .unwrap()
            .contains(r#"<fcpxml version="1.10">"#)
    );

    let edl_path = dir.path().join("out.edl");
    let (ec, erep) = http_request(
        &base,
        "POST",
        "/export/nle",
        Some(&json!({ "format": "edl", "out_path": edl_path.to_string_lossy() }).to_string()),
    );
    assert_eq!(ec, 200, "POST /export/nle edl failed: {erep}");
    assert!(edl_path.is_file());
    assert!(
        std::fs::read_to_string(&edl_path)
            .unwrap()
            .contains("FCM: NON-DROP FRAME")
    );

    // 3. POST /media/thumbnail (clean raw-frame gradient poster)
    let thumb_path = dir.path().join("ui_poster.png");
    let (tc, trep) = http_request(
        &base,
        "POST",
        "/media/thumbnail",
        Some(
            &json!({
                "headline": "城市与**远方**",
                "subheadline": "UI 测试封面",
                "badge": "HD",
                "out_path": thumb_path.to_string_lossy(),
                "samples": 3
            })
            .to_string(),
        ),
    );
    assert_eq!(tc, 200, "POST /media/thumbnail failed: {trep}");
    assert!(thumb_path.is_file());
    assert!(
        trep["preview_url"]
            .as_str()
            .unwrap()
            .contains("/media?path=")
    );

    // 4. POST /export/batch (16x9 + 9x16)
    let batch_dir = dir.path().join("ui_batch");
    let (bc, brep) = http_request(
        &base,
        "POST",
        "/export/batch",
        Some(
            &json!({
                "out_dir": batch_dir.to_string_lossy(),
                "presets": ["16x9", "9x16"],
                "crf": 32,
                "preset": "ultrafast"
            })
            .to_string(),
        ),
    );
    assert_eq!(bc, 200, "POST /export/batch failed: {brep}");
    assert_eq!(brep["exports"].as_array().unwrap().len(), 2);
}

#[test]
fn v2019_ui_library_dedup_publish_and_hw_routes() {
    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("lib_pub.timeline.json");
    let mut project = TimelineProject::new_with_preset("v2019_ui", ProjectPreset::Landscape16x9);
    project
        .add_subtitle(
            0.2,
            2.4,
            "清晨出发",
            SubtitleStyle::Cinema,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    project.subtitle_track[0].secondary_text = Some("Setting off at dawn".into());
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    // 1. Register the same Douyin URL twice -> deduped cleanly
    let url = "https://www.douyin.com/video/7706331588564503843";
    let (c1, r1) = http_request(
        &base,
        "POST",
        "/library/register",
        Some(&json!({ "url": url, "title": "孤独城市" }).to_string()),
    );
    assert_eq!(c1, 200, "first register failed: {r1}");
    assert_eq!(r1["report"]["deduped"], false);
    assert_eq!(
        r1["report"]["canonical_work_id"],
        "douyin:7706331588564503843"
    );

    let (c2, r2) = http_request(
        &base,
        "POST",
        "/library/register",
        Some(&json!({ "url": url, "title": "孤独城市重复" }).to_string()),
    );
    assert_eq!(c2, 200, "second register failed: {r2}");
    assert_eq!(r2["report"]["deduped"], true);
    assert_eq!(r2["entries"].as_array().unwrap().len(), 1);

    let (lc, lrep) = http_request(&base, "GET", "/library", None);
    assert_eq!(lc, 200, "GET /library failed: {lrep}");
    assert_eq!(lrep["entries"].as_array().unwrap().len(), 1);

    // 2. POST /export/publish emits SRT, VTT, and chapters
    let pub_dir = dir.path().join("pub");
    let (pc, prep) = http_request(
        &base,
        "POST",
        "/export/publish",
        Some(&json!({ "out_dir": pub_dir.to_string_lossy() }).to_string()),
    );
    assert_eq!(pc, 200, "POST /export/publish failed: {prep}");
    assert!(Path::new(prep["srt_path"].as_str().unwrap()).is_file());
    assert!(Path::new(prep["vtt_path"].as_str().unwrap()).is_file());
    assert!(Path::new(prep["chapters_path"].as_str().unwrap()).is_file());
    assert!(prep["chapters_text"].as_str().unwrap().contains("00:00"));

    // 3. GET /system/hw always reports libx264 software fallback
    let (hc, hrep) = http_request(&base, "GET", "/system/hw", None);
    assert_eq!(hc, 200, "GET /system/hw failed: {hrep}");
    let encs = hrep["encoders"].as_array().unwrap();
    assert!(
        encs.iter()
            .any(|e| e["codec_name"] == "libx264" && e["available"] == true)
    );
}

#[test]
fn v2023_ui_hw_export_shorts_and_thumb_layout_routes() {
    let dir = TempDir::new().unwrap();
    let vid = dir.path().join("sample_hw_shorts.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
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
            vid.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let project_path = dir.path().join("v2023.timeline.json");
    let mut project = TimelineProject::new_with_preset("v2023_ui", ProjectPreset::Landscape16x9);
    project
        .add_video_clip(
            vid.to_string_lossy().to_string(),
            0.0,
            6.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    // 1. POST /director/extract-shorts defaults to first project clip
    let (sc, srep) = http_request(
        &base,
        "POST",
        "/director/extract-shorts",
        Some(&json!({ "min_dur_sec": 2.5, "max_dur_sec": 4.0, "max_clips": 2 }).to_string()),
    );
    assert_eq!(sc, 200, "POST /director/extract-shorts failed: {srep}");
    assert!(!srep["report"]["candidates"].as_array().unwrap().is_empty());

    // 2. POST /media/thumbnail accepts layout = "bottom_left"
    let thumb_out = dir.path().join("thumb_bl.png");
    let (tc, trep) = http_request(
        &base,
        "POST",
        "/media/thumbnail",
        Some(
            &json!({
                "headline": "左下**标题**",
                "subheadline": "UI v2.0.23",
                "badge": "4K",
                "layout": "bottom_left",
                "out_path": thumb_out.to_string_lossy()
            })
            .to_string(),
        ),
    );
    assert_eq!(tc, 200, "POST /media/thumbnail bottom_left failed: {trep}");
    assert!(thumb_out.is_file());

    // 3. POST /export accepts hw_accel: true (uses HW or cleanly falls back to libx264)
    let out_mp4 = dir.path().join("hw_out.mp4");
    let (ec, erep) = http_request(
        &base,
        "POST",
        "/export",
        Some(
            &json!({
                "output_path": out_mp4.to_string_lossy(),
                "target_lufs": -16.0,
                "hw_accel": true
            })
            .to_string(),
        ),
    );
    assert_eq!(ec, 200, "POST /export hw_accel failed: {erep}");
    assert!(out_mp4.is_file());
    assert!(erep["backend_used"].as_str().unwrap().starts_with("ffmpeg"));
}

#[test]
fn v2027_ui_proxies_and_auto_punch_in_routes() {
    let dir = TempDir::new().unwrap();
    let vid = dir.path().join("talk_ui.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=6.0:size=1280x720:rate=24",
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
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let project_path = dir.path().join("v2027.timeline.json");
    let mut project = TimelineProject::new_with_preset("v2027_ui", ProjectPreset::Landscape16x9);
    project
        .add_video_clip(
            vid.to_string_lossy().to_string(),
            0.0,
            2.2,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            vid.to_string_lossy().to_string(),
            2.6,
            4.8,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    // 1. POST /director/auto-punch-in applies 1 punch-in and 1 J-cut on the jump cut
    let (pc, prep) = http_request(
        &base,
        "POST",
        "/director/auto-punch-in",
        Some(&json!({ "scale": 1.12, "j_cut_lead_sec": 0.10 }).to_string()),
    );
    assert_eq!(pc, 200, "POST /director/auto-punch-in failed: {prep}");
    assert_eq!(prep["report"]["punch_ins_applied"], 1);
    assert_eq!(prep["report"]["j_cuts_applied"], 1);

    // 2. POST /media/make-proxies generates 640p proxy, then second call hits cache
    let proxy_dir = dir.path().join("proxies_ui");
    let (xc1, xrep1) = http_request(
        &base,
        "POST",
        "/media/make-proxies",
        Some(&json!({ "out_dir": proxy_dir.to_string_lossy(), "max_width": 640 }).to_string()),
    );
    assert_eq!(xc1, 200, "first POST /media/make-proxies failed: {xrep1}");
    assert!(!xrep1["report"]["items"].as_array().unwrap().is_empty());

    let (xc2, xrep2) = http_request(
        &base,
        "POST",
        "/media/make-proxies",
        Some(&json!({ "out_dir": proxy_dir.to_string_lossy(), "max_width": 640 }).to_string()),
    );
    assert_eq!(xc2, 200, "second POST /media/make-proxies failed: {xrep2}");
    assert_eq!(xrep2["report"]["items"][0]["cache_hit"], true);
}

#[test]
fn v2031_ui_quality_gate_and_cinema_look_routes() {
    let dir = TempDir::new().unwrap();
    let vid = dir.path().join("gate_ui.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=5.0:size=1280x720:rate=24",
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
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let project_path = dir.path().join("v2031.timeline.json");
    let mut project = TimelineProject::new_with_preset("v2031_ui", ProjectPreset::Landscape16x9);
    project
        .add_video_clip(
            vid.to_string_lossy().to_string(),
            0.0,
            2.2,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            vid.to_string_lossy().to_string(),
            2.2,
            4.4,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (gc, grep) = http_request(&base, "GET", "/audit/gate", None);
    assert_eq!(gc, 200, "GET /audit/gate failed: {grep}");
    let score = grep["report"]["score_0_100"].as_u64().expect("score_0_100");
    assert!(score <= 100);
    assert_eq!(grep["report"]["error_count"], 0);

    let (lc, lrep) = http_request(
        &base,
        "POST",
        "/director/apply-look",
        Some(&json!({ "genre": "short-drama" }).to_string()),
    );
    assert_eq!(lc, 200, "POST /director/apply-look failed: {lrep}");
    assert_eq!(lrep["report"]["look"], "cool_night");
    assert_eq!(lrep["report"]["genre"], "short_drama");

    let saved = load_project(&project_path).unwrap();
    assert!(saved.cinema.is_some());
}

#[test]
fn v2035_ui_audit_fix_heals_subtitle_overlap_to_100() {
    let dir = TempDir::new().unwrap();
    let vid = dir.path().join("fix_ui.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=5.0:size=1280x720:rate=24",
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
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let project_path = dir.path().join("v2035.timeline.json");
    let mut project = TimelineProject::new_with_preset("v2035_ui", ProjectPreset::Landscape16x9);
    project
        .add_video_clip(
            vid.to_string_lossy().to_string(),
            0.0,
            2.4,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            vid.to_string_lossy().to_string(),
            2.4,
            4.8,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_subtitle(
            0.5,
            2.55,
            "第一句",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    project
        .add_subtitle(
            2.50,
            4.4,
            "第二句",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (gc1, grep1) = http_request(&base, "GET", "/audit/gate", None);
    assert_eq!(gc1, 200, "initial GET /audit/gate failed: {grep1}");
    assert_eq!(
        grep1["report"]["score_0_100"], 93,
        "expected exact 93/100 without double-penalty, got {grep1}"
    );
    assert_eq!(grep1["report"]["passed"], false);

    let (fc, frep) = http_request(
        &base,
        "POST",
        "/audit/fix",
        Some(&json!({ "apply_grade": false }).to_string()),
    );
    assert_eq!(fc, 200, "POST /audit/fix failed: {frep}");
    assert_eq!(frep["report"]["after_score"], 100);
    assert_eq!(frep["report"]["passed_after"], true);

    let (gc2, grep2) = http_request(&base, "GET", "/audit/gate", None);
    assert_eq!(gc2, 200, "post-fix GET /audit/gate failed: {grep2}");
    assert_eq!(grep2["report"]["score_0_100"], 100);
    assert_eq!(grep2["report"]["passed"], true);
}

#[test]
fn v2039_ui_brand_kit_and_social_gif_routes() {
    let dir = TempDir::new().unwrap();
    let vid = dir.path().join("brand_ui.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=4.0:size=640x360:rate=24",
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
            vid.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let project_path = dir.path().join("v2039.timeline.json");
    let mut project = TimelineProject::new_with_preset("v2039_ui", ProjectPreset::Landscape16x9);
    project
        .add_video_clip(
            vid.to_string_lossy().to_string(),
            0.0,
            3.5,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (bc, brep) = http_request(
        &base,
        "POST",
        "/director/brand-kit",
        Some(&json!({ "genre": "explore-vlog", "brand_name": "KumoCut Lab" }).to_string()),
    );
    assert_eq!(bc, 200, "POST /director/brand-kit failed: {brep}");
    assert_eq!(brep["report"]["badge_added"], true);
    assert_eq!(brep["report"]["look"], "filmic");

    let (gc, grep) = http_request(
        &base,
        "POST",
        "/media/export-gif",
        Some(&json!({ "duration_sec": 1.5, "width": 320, "fps": 10 }).to_string()),
    );
    assert_eq!(gc, 200, "POST /media/export-gif failed: {grep}");
    assert_eq!(grep["report"]["format"], "gif");
    assert!(grep["report"]["size_bytes"].as_u64().unwrap() > 500);
    let preview_url = grep["preview_url"].as_str().unwrap();
    let path_and_query = preview_url.strip_prefix(&base).unwrap_or(preview_url);
    let addr = base.strip_prefix("http://").unwrap();
    let mut s = TcpStream::connect(addr).unwrap();
    write!(
        s,
        "GET {path_and_query} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let hdr_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(raw.len());
    let hdr = String::from_utf8_lossy(&raw[..hdr_end]);
    assert!(hdr.starts_with("HTTP/1.1 200") || hdr.starts_with("HTTP/1.0 200"));
    assert!(hdr.to_ascii_lowercase().contains("image/gif"));
}

#[test]
fn v2043_ui_detect_bars_and_edge_safe_reframe_routes() {
    let dir = TempDir::new().unwrap();
    let pb_vid = dir.path().join("pb_ui.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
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
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let project_path = dir.path().join("v2043.timeline.json");
    let mut project = TimelineProject::new_with_preset("v2043_ui", ProjectPreset::ShortDrama9x16);
    project
        .add_video_clip(
            pb_vid.to_string_lossy().to_string(),
            0.0,
            2.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project.video_track[0].crop_x = -0.95;
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (bc, brep) = http_request(
        &base,
        "POST",
        "/media/detect-bars",
        Some(&json!({ "sample_sec": 1.5 }).to_string()),
    );
    assert_eq!(bc, 200, "POST /media/detect-bars failed: {brep}");
    assert_eq!(brep["flagged_count"], 1);
    assert_eq!(brep["items"][0]["has_pillarbox"], true);

    let (ec, erep) = http_request(
        &base,
        "POST",
        "/director/edge-safe-reframe",
        Some(&json!({ "threshold": 0.85 }).to_string()),
    );
    assert_eq!(ec, 200, "POST /director/edge-safe-reframe failed: {erep}");
    assert_eq!(erep["upgraded_clips"], 1);

    let saved = load_project(&project_path).unwrap();
    assert_eq!(saved.video_track[0].fit_mode, FitMode::BlurFill);
}

#[test]
fn v2047_ui_auto_sfx_route_adds_idempotent_transition_sfx() {
    let dir = TempDir::new().unwrap();
    let vid_a = dir.path().join("a.mp4");
    let vid_b = dir.path().join("b.mp4");
    for (col, p) in [("0x223344", &vid_a), ("0x443322", &vid_b)] {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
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
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }

    let project_path = dir.path().join("v2047.timeline.json");
    let mut project = TimelineProject::new_with_preset("v2047_ui", ProjectPreset::Landscape16x9);
    for p in [&vid_a, &vid_b] {
        project
            .add_video_clip(
                p.to_string_lossy().to_string(),
                0.0,
                4.2,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (c1, r1) = http_request(
        &base,
        "POST",
        "/director/auto-sfx",
        Some(&json!({ "genre": "hype-montage", "max_hits": 4 }).to_string()),
    );
    assert_eq!(c1, 200, "POST /director/auto-sfx failed: {r1}");
    assert_eq!(r1["report"]["added_count"], 1);

    let (c2, r2) = http_request(
        &base,
        "POST",
        "/director/auto-sfx",
        Some(&json!({ "genre": "hype-montage", "max_hits": 4 }).to_string()),
    );
    assert_eq!(c2, 200, "POST /director/auto-sfx #2 failed: {r2}");
    assert_eq!(r2["report"]["added_count"], 0);
    assert_eq!(r2["report"]["skipped_existing"], 1);

    let saved = load_project(&project_path).unwrap();
    assert_eq!(saved.sfx_track.len(), 1);
}

#[test]
fn v2051_ui_smart_transitions_and_storyboard_routes() {
    let dir = TempDir::new().unwrap();
    let vid_a = dir.path().join("sa.mp4");
    let vid_b = dir.path().join("sb.mp4");
    for (col, p) in [("0x224466", &vid_a), ("0x664422", &vid_b)] {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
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
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }

    let project_path = dir.path().join("v2051.timeline.json");
    let mut project = TimelineProject::new_with_preset("v2051_ui", ProjectPreset::Landscape16x9);
    for p in [&vid_a, &vid_b] {
        project
            .add_video_clip(
                p.to_string_lossy().to_string(),
                0.0,
                4.8,
                0.8,
                false,
                FitMode::Cover,
            )
            .unwrap();
    }
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (tc, trep) = http_request(
        &base,
        "POST",
        "/director/smart-transitions",
        Some(&json!({ "genre": "explore-vlog", "max_transitions": 4, "l_cuts": true }).to_string()),
    );
    assert_eq!(tc, 200, "POST /director/smart-transitions failed: {trep}");
    assert_eq!(trep["report"]["transitions_added"], 1);
    assert_eq!(trep["report"]["l_cuts_applied"], 1);

    let (sc, srep) = http_request(
        &base,
        "POST",
        "/export/storyboard",
        Some(&json!({ "cols": 2, "tile_width": 240 }).to_string()),
    );
    assert_eq!(sc, 200, "POST /export/storyboard failed: {srep}");
    assert_eq!(srep["report"]["shot_count"], 2);
    let preview_url = srep["preview_url"].as_str().unwrap();
    let path_and_query = preview_url.strip_prefix(&base).unwrap_or(preview_url);
    let addr = base.strip_prefix("http://").unwrap();
    let mut s = TcpStream::connect(addr).unwrap();
    write!(
        s,
        "GET {path_and_query} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let hdr_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(raw.len());
    let hdr = String::from_utf8_lossy(&raw[..hdr_end]);
    assert!(hdr.starts_with("HTTP/1.1 200") || hdr.starts_with("HTTP/1.0 200"));
    assert!(hdr.to_ascii_lowercase().contains("image/png"));
}

#[test]
fn v2055_ui_auto_chapters_and_post_brand_transitions_100() {
    let dir = TempDir::new().unwrap();
    let vid_a = dir.path().join("ch_a.mp4");
    let vid_b = dir.path().join("ch_b.mp4");
    for (col, p) in [("0x223344", &vid_a), ("0x283B4E", &vid_b)] {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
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
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }

    let project_path = dir.path().join("v2055.timeline.json");
    let mut project = TimelineProject::new_with_preset("v2055_ui", ProjectPreset::Landscape16x9);
    for p in [&vid_a, &vid_b] {
        project
            .add_video_clip(
                p.to_string_lossy().to_string(),
                0.0,
                4.8,
                0.8,
                false,
                FitMode::Cover,
            )
            .unwrap();
    }
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (bc, brep) = http_request(
        &base,
        "POST",
        "/director/brand-kit",
        Some(&json!({ "genre": "explore-vlog", "brand_name": "KumoCut QA" }).to_string()),
    );
    assert_eq!(bc, 200, "brand-kit failed: {brep}");

    let (tc, trep) = http_request(
        &base,
        "POST",
        "/director/smart-transitions",
        Some(&json!({ "genre": "explore-vlog", "max_transitions": 4, "l_cuts": true }).to_string()),
    );
    assert_eq!(tc, 200, "smart-transitions failed: {trep}");
    assert_eq!(trep["report"]["transitions_added"], 1);

    let (cc, crep) = http_request(
        &base,
        "POST",
        "/director/auto-chapters",
        Some(&json!({ "chapter_bar": true, "max_chapters": 4 }).to_string()),
    );
    assert_eq!(cc, 200, "auto-chapters failed: {crep}");
    assert_eq!(crep["report"]["chapters_added"], 2);
    assert!(
        crep["report"]["chapters_text"]
            .as_str()
            .unwrap()
            .starts_with("00:00")
    );

    let (gc, grep) = http_request(&base, "GET", "/audit/gate", None);
    assert_eq!(gc, 200, "audit gate failed: {grep}");
    assert_eq!(
        grep["report"]["score_0_100"], 100,
        "expected 100/100 after Brand Kit -> Smart Transitions -> Auto Chapters: {grep}"
    );
}

#[test]
fn v2059_ui_resolve_overlays_and_duck_ambience() {
    let tmp = TempDir::new().unwrap();
    let clip_path = tmp.path().join("scene_amb.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1e293b:size=480x270:rate=24:duration=6.5",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=6.5",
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
            clip_path.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());
    let project_path = tmp.path().join("qa_v2059.timeline.json");

    let mut project = TimelineProject::new_with_preset(
        "qa_v2059",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            clip_path.to_string_lossy().to_string(),
            0.0,
            6.0,
            0.45,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_subtitle(
            0.8,
            3.2,
            "Voiceover line",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    project
        .add_vector_overlay(
            0.15,
            5.6,
            0.50,
            0.06,
            kumocut_timeline::VectorOverlayKind::ChapterBar {
                chapters: vec!["Act 1".into(), "Act 2".into()],
                active_index: 0,
                accent_color: "#D6A35D".into(),
                theme: kumocut_timeline::WeChatTheme::Dark,
            },
        )
        .unwrap();
    project
        .add_vector_overlay(
            0.5,
            5.5,
            0.84,
            0.08,
            kumocut_timeline::VectorOverlayKind::LocationStamp {
                location: "KumoCut".into(),
                detail: String::new(),
                coords_or_time: None,
                accent_color: "#F59E0B".into(),
            },
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (gc0, grep0) = http_request(&base, "GET", "/audit/gate", None);
    assert_eq!(gc0, 200, "initial gate failed: {grep0}");
    assert!(
        grep0["report"]["score_0_100"].as_u64().unwrap() < 100,
        "expected collision penalty before fix: {grep0}"
    );

    let (rc, rrep) = http_request(&base, "POST", "/director/resolve-overlays", Some("{}"));
    assert_eq!(rc, 200, "resolve-overlays failed: {rrep}");
    assert_eq!(rrep["report"]["collisions_after"], 0, "{rrep}");

    let (dc, drep) = http_request(
        &base,
        "POST",
        "/director/duck-ambience",
        Some(&json!({ "duck_db": -7.5, "min_breath_sec": 0.85 }).to_string()),
    );
    assert_eq!(dc, 200, "duck-ambience failed: {drep}");
    assert_eq!(drep["report"]["clips_updated"], 1, "{drep}");
    assert!(
        drep["report"]["keyframes_written"].as_u64().unwrap() >= 4,
        "{drep}"
    );

    let (gc1, grep1) = http_request(&base, "GET", "/audit/gate", None);
    assert_eq!(gc1, 200, "post-fix gate failed: {grep1}");
    assert_eq!(grep1["report"]["score_0_100"], 100, "{grep1}");
}

#[test]
fn v2063_ui_align_cuts_and_detect_text() {
    let tmp = TempDir::new().unwrap();
    let c1 = tmp.path().join("cut_a.mp4");
    let c2 = tmp.path().join("cut_b.mp4");
    for (p, col) in [(&c1, "0x1d2633"), (&c2, "0x243140")] {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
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
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }
    let project_path = tmp.path().join("qa_v2063.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "qa_v2063",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            c1.to_string_lossy().to_string(),
            0.0,
            3.6,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            c2.to_string_lossy().to_string(),
            1.5,
            6.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_subtitle(
            0.3,
            4.2,
            "First complete sentence.",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (ac, arep) = http_request(
        &base,
        "POST",
        "/director/align-cuts",
        Some(&json!({ "max_shift_sec": 1.4 }).to_string()),
    );
    assert_eq!(ac, 200, "align-cuts failed: {arep}");
    assert_eq!(arep["report"]["aligned_count"], 1, "{arep}");

    let (gc, grep) = http_request(&base, "GET", "/audit/gate", None);
    assert_eq!(gc, 200, "gate failed: {grep}");
    assert_eq!(grep["report"]["score_0_100"], 100, "{grep}");

    let (tc, trep) = http_request(
        &base,
        "POST",
        "/media/detect-text",
        Some(&json!({ "samples": 3 }).to_string()),
    );
    assert_eq!(tc, 200, "detect-text failed: {trep}");
    assert_eq!(trep["items"].as_array().unwrap().len(), 2, "{trep}");
}

#[test]
fn v2067_ui_lcut_config_readability_audit_and_safe_zone_fix() {
    let tmp = TempDir::new().unwrap();
    let c1 = tmp.path().join("bright_v.mp4");
    let c2 = tmp.path().join("dark_v.mp4");
    for (p, col) in [(&c1, "0xf0f0f0"), (&c2, "0x18202c")] {
        let st = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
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
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }
    let project_path = tmp.path().join("qa_v2067.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "qa_v2067",
        kumocut_timeline::ProjectPreset::ShortDrama9x16,
    );
    project
        .add_video_clip(
            c1.to_string_lossy().to_string(),
            0.5,
            4.5,
            0.5,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            c2.to_string_lossy().to_string(),
            0.5,
            4.5,
            0.5,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_subtitle(
            0.2,
            3.2,
            "高光竖屏字幕对比度",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    project
        .add_vector_overlay(
            0.2,
            4.0,
            0.92,
            0.90,
            kumocut_timeline::VectorOverlayKind::StatCallout {
                value: "SAFE".into(),
                label: "ZONE".into(),
                accent_color: "#F59E0B".into(),
            },
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (sc, srep) = http_request(
        &base,
        "POST",
        "/director/smart-transitions",
        Some(
            &json!({
                "genre": "podcast-clip",
                "max_transitions": 4,
                "l_cuts": true,
                "l_cut_sec": 0.45
            })
            .to_string(),
        ),
    );
    assert_eq!(sc, 200, "smart-transitions failed: {srep}");
    assert_eq!(srep["report"]["l_cuts_applied"], 1, "{srep}");
    assert!(
        (srep["report"]["l_cut_sec"].as_f64().unwrap() - 0.45).abs() < 1e-3,
        "{srep}"
    );

    let (rc1, rrep1) = http_request(
        &base,
        "POST",
        "/audit/readability",
        Some(&json!({ "max_samples": 4 }).to_string()),
    );
    assert_eq!(rc1, 200, "readability failed: {rrep1}");
    assert!(
        rrep1["report"]["bright_count"].as_u64().unwrap() >= 1,
        "{rrep1}"
    );
    assert!(
        !rrep1["report"]["vertical_safe_zone_warnings"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{rrep1}"
    );

    let (fc, frep) = http_request(&base, "POST", "/director/fix-safe-zones", Some("{}"));
    assert_eq!(fc, 200, "fix-safe-zones failed: {frep}");
    assert!(
        frep["report"]["safe_zone_moved"].as_u64().unwrap() >= 1,
        "{frep}"
    );

    let (rc2, rrep2) = http_request(
        &base,
        "POST",
        "/audit/readability",
        Some(&json!({ "max_samples": 4 }).to_string()),
    );
    assert_eq!(rc2, 200, "readability after fix failed: {rrep2}");
    assert!(
        rrep2["report"]["vertical_safe_zone_warnings"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{rrep2}"
    );
}

#[test]
fn v2071_ui_retention_pacing_and_pattern_interrupts() {
    let tmp = TempDir::new().unwrap();
    let clip = tmp.path().join("static7_ui.mp4");
    let st = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1e293b:size=480x270:rate=24:duration=8.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            clip.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let project_path = tmp.path().join("qa_v2071.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "qa_v2071",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            clip.to_string_lossy().to_string(),
            0.0,
            7.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (pc1, prep1) = http_request(
        &base,
        "POST",
        "/audit/pacing",
        Some(&json!({ "max_hold_sec": 4.5 }).to_string()),
    );
    assert_eq!(pc1, 200, "pacing failed: {prep1}");
    assert_eq!(
        prep1["report"]["drop_off_risks"].as_array().unwrap().len(),
        1,
        "{prep1}"
    );

    let (ic, irep) = http_request(
        &base,
        "POST",
        "/director/pattern-interrupts",
        Some(&json!({ "genre": "explainer" }).to_string()),
    );
    assert_eq!(ic, 200, "pattern-interrupts failed: {irep}");
    assert_eq!(irep["report"]["interrupts_added"], 1, "{irep}");

    let (pc2, prep2) = http_request(
        &base,
        "POST",
        "/audit/pacing",
        Some(&json!({ "max_hold_sec": 4.5 }).to_string()),
    );
    assert_eq!(pc2, 200, "pacing after fix failed: {prep2}");
    assert!(
        prep2["report"]["drop_off_risks"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{prep2}"
    );
    assert!(
        prep2["report"]["retention_score_0_100"].as_u64().unwrap()
            > prep1["report"]["retention_score_0_100"].as_u64().unwrap(),
        "before={prep1} after={prep2}"
    );
}

#[test]
fn v2075_ui_cold_open_hook_and_audio_mix_balance() {
    let tmp = TempDir::new().unwrap();
    let clip = tmp.path().join("hook_ui.mp4");
    let bgm = tmp.path().join("bgm_ui.wav");
    let st = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1e293b:size=480x270:rate=24:duration=12.0",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=12.0",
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
        ])
        .status()
        .unwrap();
    assert!(st.success());
    let bgm_st = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:sample_rate=48000:duration=6.0",
            "-y",
            bgm.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(bgm_st.success());

    let project_path = tmp.path().join("qa_v2075.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "qa_v2075",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            clip.to_string_lossy().to_string(),
            0.0,
            6.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_bgm(
            bgm.to_string_lossy().as_ref(),
            1.0,
            Some(6.0),
            -10.0,
            true,
            0.2,
            0.3,
            None,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (mc, mrep) = http_request(
        &base,
        "POST",
        "/audit/mix",
        Some(&json!({ "genre": "explainer" }).to_string()),
    );
    assert_eq!(mc, 200, "audit/mix failed: {mrep}");
    assert!(
        mrep["report"]["mix_score_0_100"].as_u64().unwrap() < 90,
        "{mrep}"
    );
    assert_eq!(mrep["report"]["bgm_ducked"], false, "{mrep}");

    let (pc1, prep1) = http_request(
        &base,
        "POST",
        "/audit/pacing",
        Some(&json!({ "max_hold_sec": 4.5 }).to_string()),
    );
    assert_eq!(pc1, 200, "pacing before failed: {prep1}");
    assert_eq!(prep1["report"]["hook_ready"], false, "{prep1}");

    let (hc1, hrep1) = http_request(
        &base,
        "POST",
        "/director/cold-open-hook",
        Some(&json!({ "hook_sec": 2.0 }).to_string()),
    );
    assert_eq!(hc1, 200, "cold-open-hook failed: {hrep1}");
    assert_eq!(hrep1["report"]["applied"], true, "{hrep1}");

    let (hc2, hrep2) = http_request(
        &base,
        "POST",
        "/director/cold-open-hook",
        Some(&json!({ "hook_sec": 2.0 }).to_string()),
    );
    assert_eq!(hc2, 200, "cold-open-hook 2nd failed: {hrep2}");
    assert_eq!(hrep2["report"]["already_has_hook"], true, "{hrep2}");

    let (pc2, prep2) = http_request(
        &base,
        "POST",
        "/audit/pacing",
        Some(&json!({ "max_hold_sec": 4.5 }).to_string()),
    );
    assert_eq!(pc2, 200, "pacing after failed: {prep2}");
    assert_eq!(prep2["report"]["hook_ready"], true, "{prep2}");
}

#[test]
fn v2079_ui_auto_mix_and_dialogue_j_cuts() {
    let tmp = TempDir::new().unwrap();
    let clip = tmp.path().join("dlg_ui.mp4");
    let bgm = tmp.path().join("bgm_ui.wav");
    let st = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1e293b:size=480x270:rate=24:duration=10.0",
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
        ])
        .status()
        .unwrap();
    assert!(st.success());
    let bgm_st = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:sample_rate=48000:duration=8.0",
            "-y",
            bgm.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(bgm_st.success());

    let project_path = tmp.path().join("qa_v2079.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "qa_v2079",
        kumocut_timeline::ProjectPreset::ShortDrama9x16,
    );
    project
        .add_video_clip(
            clip.to_string_lossy().to_string(),
            0.0,
            4.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            clip.to_string_lossy().to_string(),
            1.5,
            5.5,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_bgm(
            bgm.to_string_lossy().as_ref(),
            0.0,
            Some(8.0),
            -6.0,
            true,
            0.2,
            0.3,
            None,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (mc1, mrep1) = http_request(
        &base,
        "POST",
        "/audit/mix",
        Some(&json!({ "genre": "short-drama" }).to_string()),
    );
    assert_eq!(mc1, 200);
    assert!(mrep1["report"]["mix_score_0_100"].as_u64().unwrap() < 80);

    let (ac, arep) = http_request(
        &base,
        "POST",
        "/director/auto-mix",
        Some(&json!({ "genre": "short-drama" }).to_string()),
    );
    assert_eq!(ac, 200, "auto-mix failed: {arep}");
    assert_eq!(arep["report"]["after_score"], 100, "{arep}");

    let (jc, jrep) = http_request(
        &base,
        "POST",
        "/director/apply-j-cuts",
        Some(&json!({ "genre": "short-drama" }).to_string()),
    );
    assert_eq!(jc, 200, "apply-j-cuts failed: {jrep}");
    assert_eq!(jrep["report"]["j_cuts_applied"], 1, "{jrep}");

    let (pc, prep) = http_request(&base, "POST", "/audit/pacing", Some("{}"));
    assert_eq!(pc, 200);
    assert!(
        prep["report"]["jl_cut_ratio"].as_f64().unwrap() > 0.0,
        "{prep}"
    );
}

#[test]
fn v2083_http_snap_dialogue_cuts_and_music_breath() {
    let tmp = TempDir::new().unwrap();
    let talk = tmp.path().join("talk_bursts.mp4");
    let bgm = tmp.path().join("bgm.wav");
    let talk_st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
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
            "-y",
            talk.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(talk_st.success());
    let bgm_st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:sample_rate=48000:duration=8.0",
            "-y",
            bgm.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(bgm_st.success());

    let project_path = tmp.path().join("qa_v2083.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "qa_v2083",
        kumocut_timeline::ProjectPreset::ShortDrama9x16,
    );
    project
        .add_video_clip(
            talk.to_string_lossy().to_string(),
            2.7,
            5.1,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            talk.to_string_lossy().to_string(),
            5.6,
            8.2,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_bgm(
            bgm.to_string_lossy().as_ref(),
            0.0,
            Some(8.0),
            -12.0,
            true,
            0.2,
            0.3,
            None,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (sc1, srep1) = http_request(
        &base,
        "POST",
        "/director/snap-dialogue-cuts",
        Some(
            &json!({ "noise_db": -34.0, "min_silence_sec": 0.18, "max_shift_sec": 0.90 })
                .to_string(),
        ),
    );
    assert_eq!(sc1, 200, "snap-dialogue-cuts failed: {srep1}");
    assert!(
        srep1["report"]["clips_snapped"].as_u64().unwrap() >= 1,
        "{srep1}"
    );

    let (sc2, srep2) = http_request(&base, "POST", "/director/snap-dialogue-cuts", Some("{}"));
    assert_eq!(sc2, 200);
    assert_eq!(srep2["report"]["clips_snapped"], 0, "{srep2}");

    let (mc1, mrep1) = http_request(
        &base,
        "POST",
        "/director/music-breath",
        Some(&json!({ "breath_sec": 0.45, "drop_db": -26.0, "max_drops": 2 }).to_string()),
    );
    assert_eq!(mc1, 200, "music-breath failed: {mrep1}");
    assert!(
        mrep1["report"]["dropouts_added"].as_u64().unwrap() >= 1,
        "{mrep1}"
    );

    let (mc2, mrep2) = http_request(&base, "POST", "/director/music-breath", Some("{}"));
    assert_eq!(mc2, 200);
    assert_eq!(mrep2["report"]["dropouts_added"], 0, "{mrep2}");
}

#[test]
fn v2087_http_emphasize_subtitles_and_riser_impacts() {
    let tmp = TempDir::new().unwrap();
    let clip = tmp.path().join("src8.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1d2633:size=320x180:r=24:d=8.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            clip.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let project_path = tmp.path().join("qa_v2087.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "qa_v2087",
        kumocut_timeline::ProjectPreset::ShortDrama9x16,
    );
    project
        .add_video_clip(
            clip.to_string_lossy().to_string(),
            0.0,
            4.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            clip.to_string_lossy().to_string(),
            4.0,
            8.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_subtitle(
            0.2,
            2.2,
            "把判断力留给创作者",
            SubtitleStyle::Punch,
            SubtitlePosition::Bottom,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (ec1, erep1) = http_request(
        &base,
        "POST",
        "/director/emphasize-subtitles",
        Some(&json!({ "genre": "podcast-clip" }).to_string()),
    );
    assert_eq!(ec1, 200, "emphasize-subtitles failed: {erep1}");
    assert_eq!(erep1["report"]["emphasized_count"], 1, "{erep1}");

    let (ec2, erep2) = http_request(
        &base,
        "POST",
        "/director/emphasize-subtitles",
        Some(&json!({ "genre": "podcast-clip" }).to_string()),
    );
    assert_eq!(ec2, 200);
    assert_eq!(erep2["report"]["emphasized_count"], 0, "{erep2}");

    let (rc1, rrep1) = http_request(
        &base,
        "POST",
        "/director/riser-impacts",
        Some(&json!({ "genre": "short-drama", "max_combos": 2 }).to_string()),
    );
    assert_eq!(rc1, 200, "riser-impacts failed: {rrep1}");
    assert_eq!(rrep1["report"]["combos_added"], 1, "{rrep1}");

    let (rc2, rrep2) = http_request(&base, "POST", "/director/riser-impacts", Some("{}"));
    assert_eq!(rc2, 200);
    assert_eq!(rrep2["report"]["combos_added"], 0, "{rrep2}");
}

#[test]
fn v2091_http_climax_stings_and_speed_ramps() {
    let tmp = TempDir::new().unwrap();
    let clip = tmp.path().join("src16.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1d2633:size=320x180:r=24:d=16.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            clip.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let bgm = tmp.path().join("bgm.wav");
    let bst = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=110:duration=16.0",
            "-ar",
            "44100",
            "-ac",
            "2",
            "-y",
            bgm.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(bst.success());

    let project_path = tmp.path().join("qa_v2091.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "qa_v2091",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    for i in 0..4 {
        project
            .add_video_clip(
                clip.to_string_lossy().to_string(),
                (i * 4) as f64,
                ((i + 1) * 4) as f64,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    project
        .add_bgm(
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
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (sc1, srep1) = http_request(
        &base,
        "POST",
        "/director/climax-stings",
        Some(
            &json!({ "genre": "hype-montage", "max_stings": 2, "include_visual_fx": true })
                .to_string(),
        ),
    );
    assert_eq!(sc1, 200, "climax-stings failed: {srep1}");
    assert!(
        srep1["report"]["stings_added"].as_u64().unwrap() >= 1,
        "{srep1}"
    );

    let (sc2, srep2) = http_request(&base, "POST", "/director/climax-stings", Some("{}"));
    assert_eq!(sc2, 200);
    assert_eq!(srep2["report"]["stings_added"], 0, "{srep2}");

    let (rc1, rrep1) = http_request(
        &base,
        "POST",
        "/director/speed-ramps",
        Some(&json!({ "genre": "hype-montage", "max_ramps": 3 }).to_string()),
    );
    assert_eq!(rc1, 200, "speed-ramps failed: {rrep1}");
    assert!(
        rrep1["report"]["ramps_applied"].as_u64().unwrap() >= 2,
        "{rrep1}"
    );

    let (rc2, rrep2) = http_request(&base, "POST", "/director/speed-ramps", Some("{}"));
    assert_eq!(rc2, 200);
    assert_eq!(rrep2["report"]["ramps_applied"], 0, "{rrep2}");
}

#[test]
fn v2095_http_vector_sfx_and_pacing_curve() {
    let tmp = TempDir::new().unwrap();
    let clip = tmp.path().join("src16.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1d2633:size=320x180:r=24:d=16.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            clip.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let project_path = tmp.path().join("qa_v2095.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "qa_v2095",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    for i in 0..4 {
        project
            .add_video_clip(
                clip.to_string_lossy().to_string(),
                (i * 4) as f64,
                ((i + 1) * 4) as f64,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    project
        .add_vector_overlay(
            0.5,
            3.5,
            0.2,
            0.2,
            kumocut_timeline::VectorOverlayKind::LocationStamp {
                location: "Tokyo".to_string(),
                detail: "Act 1".to_string(),
                coords_or_time: None,
                accent_color: "#F59E0B".to_string(),
            },
        )
        .unwrap();
    project
        .add_vector_overlay(
            4.5,
            8.0,
            0.25,
            0.25,
            kumocut_timeline::VectorOverlayKind::InfoCard {
                heading: "Key".to_string(),
                body: "Detail".to_string(),
                badge: Some("INFO".to_string()),
                accent_color: "#38BDF8".to_string(),
            },
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (vc1, vrep1) = http_request(
        &base,
        "POST",
        "/director/spot-vector-sfx",
        Some(&json!({ "min_spacing_sec": 0.8 }).to_string()),
    );
    assert_eq!(vc1, 200, "spot-vector-sfx failed: {vrep1}");
    assert_eq!(vrep1["report"]["sfx_added"], 2, "{vrep1}");

    let (vc2, vrep2) = http_request(&base, "POST", "/director/spot-vector-sfx", Some("{}"));
    assert_eq!(vc2, 200);
    assert_eq!(vrep2["report"]["sfx_added"], 0, "{vrep2}");

    let (pc1, prep1) = http_request(
        &base,
        "POST",
        "/director/pacing-curve",
        Some(&json!({ "curve": "accelerando" }).to_string()),
    );
    assert_eq!(pc1, 200, "pacing-curve failed: {prep1}");
    assert_eq!(prep1["report"]["already_applied"], false, "{prep1}");
    assert!(
        prep1["report"]["clips_adjusted"].as_u64().unwrap() >= 2,
        "{prep1}"
    );

    let (pc2, prep2) = http_request(&base, "POST", "/director/pacing-curve", Some("{}"));
    assert_eq!(pc2, 200);
    assert_eq!(prep2["report"]["already_applied"], true, "{prep2}");
}

#[test]
fn v2099_http_master_finish_and_publish_ready() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src16.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x243447:size=320x180:r=24:d=16.0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-y",
            clip.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());
    let project_path = dir.path().join("v2099_ui.timeline.json");

    let mut project = TimelineProject::new_with_preset(
        "v2099_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    for i in 0..4 {
        project
            .add_video_clip(
                clip.to_string_lossy().to_string(),
                (i * 4) as f64,
                ((i + 1) * 4) as f64,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    project
        .add_vector_overlay(
            0.5,
            3.5,
            0.2,
            0.2,
            kumocut_timeline::VectorOverlayKind::LocationStamp {
                location: "Tokyo".to_string(),
                detail: "Act 1".to_string(),
                coords_or_time: None,
                accent_color: "#F59E0B".to_string(),
            },
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (mc1, mrep1) = http_request(
        &base,
        "POST",
        "/director/master-finish",
        Some(&json!({ "genre": "hype_montage" }).to_string()),
    );
    assert_eq!(mc1, 200, "master-finish failed: {mrep1}");
    assert_eq!(mrep1["report"]["after_gate_score"], 100, "{mrep1}");
    assert_eq!(mrep1["report"]["after_mix_score"], 100, "{mrep1}");
    assert!(
        mrep1["report"]["vector_sfx_added"].as_u64().unwrap() >= 1,
        "{mrep1}"
    );

    let (mc2, mrep2) = http_request(
        &base,
        "POST",
        "/director/master-finish",
        Some(&json!({ "genre": "hype_montage" }).to_string()),
    );
    assert_eq!(mc2, 200);
    assert_eq!(mrep2["report"]["vector_sfx_added"], 0, "{mrep2}");
    assert_eq!(mrep2["report"]["climax_stings_added"], 0, "{mrep2}");

    let (pc, prep) = http_request(
        &base,
        "POST",
        "/audit/publish-ready",
        Some(&json!({ "genre": "hype_montage" }).to_string()),
    );
    assert_eq!(pc, 200, "publish-ready failed: {prep}");
    assert_eq!(prep["report"]["grade"], "S", "{prep}");
    assert_eq!(prep["report"]["publish_ready"], true, "{prep}");
    assert_eq!(prep["report"]["overall_score_0_100"], 100, "{prep}");
}

#[test]
fn v2103_http_snap_overlays_and_polish_subtitles() {
    let dir = TempDir::new().unwrap();
    let clip0 = dir.path().join("c0.mp4");
    let clip1 = dir.path().join("c1.mp4");
    for (p, col) in [(&clip0, "0x243447"), (&clip1, "0x472424")] {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={col}:size=320x180:r=24:d=5.0"),
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
                p.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }
    let project_path = dir.path().join("v2103_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2103_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            clip0.to_string_lossy().to_string(),
            0.0,
            4.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            clip1.to_string_lossy().to_string(),
            0.0,
            4.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_vector_overlay(
            1.0,
            5.2,
            0.25,
            0.25,
            kumocut_timeline::VectorOverlayKind::InfoCard {
                heading: "Key".to_string(),
                body: "Trim across cut".to_string(),
                badge: None,
                accent_color: "#F59E0B".to_string(),
            },
        )
        .unwrap();
    project
        .add_subtitle(
            0.5,
            2.5,
            "這口關",
            kumocut_timeline::SubtitleStyle::Default,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (sc1, srep1) = http_request(
        &base,
        "POST",
        "/director/snap-overlays",
        Some(&json!({ "max_snap_sec": 2.6 }).to_string()),
    );
    assert_eq!(sc1, 200, "snap-overlays failed: {srep1}");
    assert_eq!(srep1["report"]["overlays_snapped"], 1, "{srep1}");
    let (sc2, srep2) = http_request(&base, "POST", "/director/snap-overlays", Some("{}"));
    assert_eq!(sc2, 200);
    assert_eq!(srep2["report"]["overlays_snapped"], 0, "{srep2}");

    let (pc, prep) = http_request(
        &base,
        "POST",
        "/director/polish-subtitles",
        Some(&json!({ "replacements": ["这口关=这口棺"], "align_to_speech": false }).to_string()),
    );
    assert_eq!(pc, 200, "polish-subtitles failed: {prep}");
    assert_eq!(prep["report"]["text_cleaned"], 1, "{prep}");
    assert_eq!(prep["report"]["glossary_replacements"], 1, "{prep}");
    assert_eq!(prep["report"]["items"][0]["new_text"], "这口棺", "{prep}");
}

#[test]
fn v2107_http_smooth_seams_and_delivery_pack() {
    let dir = TempDir::new().unwrap();
    let bright = dir.path().join("bright.mp4");
    let dark = dir.path().join("dark.mp4");
    for (p, col) in [(&bright, "0xE8EEF5"), (&dark, "0x0A1018")] {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={col}:size=320x180:r=24:d=5.0"),
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
                p.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }
    let project_path = dir.path().join("v2107_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2107_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            bright.to_string_lossy().to_string(),
            0.5,
            3.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            dark.to_string_lossy().to_string(),
            0.5,
            3.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (sc1, srep1) = http_request(
        &base,
        "POST",
        "/director/smooth-seams",
        Some(&json!({ "genre": "documentary", "min_delta_y": 45.0 }).to_string()),
    );
    assert_eq!(sc1, 200, "smooth-seams failed: {srep1}");
    assert_eq!(srep1["report"]["transitions_added"], 1, "{srep1}");
    let (sc2, srep2) = http_request(
        &base,
        "POST",
        "/director/smooth-seams",
        Some(&json!({ "genre": "documentary" }).to_string()),
    );
    assert_eq!(sc2, 200);
    assert_eq!(srep2["report"]["transitions_added"], 0, "{srep2}");

    let (dc, drep) = http_request(
        &base,
        "POST",
        "/director/delivery-pack",
        Some(&json!({ "genre": "documentary" }).to_string()),
    );
    assert_eq!(dc, 200, "delivery-pack failed: {drep}");
    assert!(
        dir.path()
            .join("delivery_pack")
            .join("delivery_manifest.json")
            .exists(),
        "{drep}"
    );
    assert!(
        dir.path()
            .join("delivery_pack")
            .join("thumbnail_poster.png")
            .exists(),
        "{drep}"
    );
}

#[test]
fn v2111_http_sync_broll_and_chapter_cards() {
    let dir = TempDir::new().unwrap();
    let train = dir.path().join("tokyo_yamanote.mp4");
    let ocean = dir.path().join("ocean_waves.mp4");
    let crowd = dir.path().join("carnival_crowd.mp4");
    for (p, col) in [
        (&train, "0x336699"),
        (&ocean, "0x114466"),
        (&crowd, "0x993333"),
    ] {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={col}:size=320x180:r=24:d=4.0"),
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
                p.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }
    let project_path = dir.path().join("v2111_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2111_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    for p in [&ocean, &crowd, &train] {
        project
            .add_video_clip(
                p.to_string_lossy().to_string(),
                0.0,
                3.0,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    project
        .add_subtitle(
            0.0,
            3.0,
            "清晨抵达东京山手线",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    project
        .add_subtitle(
            3.0,
            6.0,
            "午后听着海岸线涨潮",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    project
        .add_subtitle(
            6.0,
            9.0,
            "最后在人群与鼓点里收尾",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (bc1, brep1) = http_request(&base, "POST", "/director/sync-broll", Some("{}"));
    assert_eq!(bc1, 200, "sync-broll failed: {brep1}");
    assert!(
        brep1["report"]["clips_realigned"].as_u64().unwrap() >= 2,
        "{brep1}"
    );
    let (bc2, brep2) = http_request(&base, "POST", "/director/sync-broll", Some("{}"));
    assert_eq!(bc2, 200);
    assert_eq!(brep2["report"]["clips_realigned"], 0, "{brep2}");

    let (cc, crep) = http_request(
        &base,
        "POST",
        "/director/chapter-cards",
        Some(
            &json!({ "chapters": "抵达东京\n海岸停留；狂欢落幕", "progress_bar": true })
                .to_string(),
        ),
    );
    assert_eq!(cc, 200, "chapter-cards failed: {crep}");
    assert_eq!(crep["report"]["chapter_bars_written"], 3, "{crep}");
    assert_eq!(crep["report"]["progress_bar_added"], true, "{crep}");
}

#[test]
fn v2115_http_story_coherence_and_end_card() {
    let dir = TempDir::new().unwrap();
    let train = dir.path().join("tokyo_yamanote.mp4");
    let ocean = dir.path().join("ocean_waves.mp4");
    for (p, col) in [(&train, "0x336699"), (&ocean, "0x114466")] {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={col}:size=320x180:r=24:d=4.0"),
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-y",
                p.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }
    let project_path = dir.path().join("v2115_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2115_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    for p in [&ocean, &train] {
        project
            .add_video_clip(
                p.to_string_lossy().to_string(),
                0.0,
                3.0,
                0.0,
                true,
                FitMode::Cover,
            )
            .unwrap();
    }
    project
        .add_subtitle(
            0.0,
            3.0,
            "清晨抵达东京山手线",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    project
        .add_subtitle(
            3.0,
            6.0,
            "午后听着海岸线涨潮",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (sc1, srep1) = http_request(&base, "POST", "/audit/story", Some("{}"));
    assert_eq!(sc1, 200, "{srep1}");
    assert_eq!(srep1["report"]["mismatches"].as_array().unwrap().len(), 2);
    http_request(&base, "POST", "/director/sync-broll", Some("{}"));
    let (sc2, srep2) = http_request(&base, "POST", "/audit/story", Some("{}"));
    assert_eq!(sc2, 200);
    assert_eq!(srep2["report"]["story_score_0_100"], 100, "{srep2}");

    let (ec1, erep1) = http_request(
        &base,
        "POST",
        "/director/end-card",
        Some(&json!({ "headline": "记录每一次出发", "duration_sec": 2.2 }).to_string()),
    );
    assert_eq!(ec1, 200, "{erep1}");
    assert_eq!(erep1["report"]["fade_out_added"], true, "{erep1}");
    let (ec2, erep2) = http_request(
        &base,
        "POST",
        "/director/end-card",
        Some(&json!({ "headline": "再出发", "duration_sec": 2.0 }).to_string()),
    );
    assert_eq!(ec2, 200);
    assert_eq!(erep2["report"]["replaced_existing"], true, "{erep2}");
}

#[test]
fn v2119_ui_balance_ambience_and_audit_overlays_endpoints() {
    let dir = TempDir::new().unwrap();
    let train = dir.path().join("tokyo_yamanote.mp4");
    let crowd = dir.path().join("carnival_crowd.mp4");
    let vo_wav = dir.path().join("vo.wav");
    for (p, col, amp, dur) in [
        (&train, "0x1e293b", 0.45_f64, 3.0_f64),
        (&crowd, "0x7c2d12", 3.20_f64, 3.2_f64),
    ] {
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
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
                p.to_str().unwrap(),
            ])
            .status()
            .unwrap();
        assert!(st.success());
    }
    let vo_st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=520:sample_rate=48000:d=5.8",
            "-af",
            "volume=0.25",
            "-c:a",
            "pcm_s16le",
            vo_wav.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(vo_st.success());

    let project_path = dir.path().join("v2119_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2119_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            train.to_string_lossy().to_string(),
            0.0,
            3.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            crowd.to_string_lossy().to_string(),
            0.0,
            3.2,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_audio_bed(kumocut_timeline::AudioBedParams {
            source: vo_wav.to_string_lossy().to_string(),
            kind: kumocut_timeline::AudioBedKind::Voiceover,
            start_sec: 0.0,
            end_sec: Some(5.8),
            volume_db: 0.0,
            voice_polish: true,
            ..kumocut_timeline::AudioBedParams::default()
        })
        .unwrap();
    project
        .add_vector_overlay(
            1.0,
            5.5,
            0.5,
            0.5,
            kumocut_timeline::VectorOverlayKind::QuoteCard {
                quote: "克制留白".to_string(),
                author: "KumoCut".to_string(),
                badge: None,
                accent_color: "#D6A35D".to_string(),
                theme: kumocut_timeline::WeChatTheme::Dark,
            },
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (oc1, orep1) = http_request(&base, "POST", "/audit/overlays", Some("{}"));
    assert_eq!(oc1, 200, "{orep1}");
    assert_eq!(orep1["report"]["cross_cut_cards"], 1, "{orep1}");
    assert!(
        orep1["report"]["overlay_score_0_100"].as_u64().unwrap() < 100,
        "{orep1}"
    );

    let (sc, _) = http_request(
        &base,
        "POST",
        "/director/snap-overlays",
        Some(&json!({ "max_snap_sec": 3.2 }).to_string()),
    );
    assert_eq!(sc, 200);
    let (oc2, orep2) = http_request(&base, "POST", "/audit/overlays", Some("{}"));
    assert_eq!(oc2, 200, "{orep2}");
    assert_eq!(orep2["report"]["cross_cut_cards"], 0, "{orep2}");
    assert_eq!(orep2["report"]["overlay_score_0_100"], 100, "{orep2}");

    let (bc1, brep1) = http_request(
        &base,
        "POST",
        "/director/balance-ambience",
        Some(&json!({ "target_ambience_db": -24.0 }).to_string()),
    );
    assert_eq!(bc1, 200, "{brep1}");
    assert_eq!(brep1["report"]["clips_analyzed"], 2, "{brep1}");
    assert!(
        brep1["report"]["clips_leveled"].as_u64().unwrap() >= 1,
        "{brep1}"
    );
    assert!(
        brep1["report"]["recommended_original_duck_db"]
            .as_f64()
            .unwrap()
            <= -13.5,
        "{brep1}"
    );
    let (bc2, brep2) = http_request(
        &base,
        "POST",
        "/director/balance-ambience",
        Some(&json!({ "target_ambience_db": -24.0 }).to_string()),
    );
    assert_eq!(bc2, 200, "{brep2}");
    assert_eq!(brep2["report"]["clips_leveled"], 0, "{brep2}");
}

#[test]
fn v2123_ui_dodge_subjects_and_fix_phrasing_endpoints() {
    let dir = TempDir::new().unwrap();
    let busy_mp4 = dir.path().join("center_busy.mp4");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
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
            busy_mp4.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());

    let project_path = dir.path().join("v2123_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2123_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            busy_mp4.to_string_lossy().to_string(),
            0.0,
            2.8,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_vector_overlay(
            0.2,
            2.2,
            0.5,
            0.5,
            kumocut_timeline::VectorOverlayKind::QuoteCard {
                quote: "克制留白".to_string(),
                author: "KumoCut".to_string(),
                badge: None,
                accent_color: "#D6A35D".to_string(),
                theme: kumocut_timeline::WeChatTheme::Dark,
            },
        )
        .unwrap();
    project
        .add_subtitle(
            0.0,
            1.2,
            "把巨大的火箭推向",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    project
        .add_subtitle(
            1.25,
            2.4,
            "发射台 用克制与耐心",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    project
        .add_subtitle(
            2.45,
            2.8,
            "出发",
            kumocut_timeline::SubtitleStyle::Cinema,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (dc1, drep1) = http_request(&base, "POST", "/director/dodge-subjects", Some("{}"));
    assert_eq!(dc1, 200, "{drep1}");
    assert_eq!(drep1["report"]["overlays_moved"], 1, "{drep1}");
    let (dc2, drep2) = http_request(&base, "POST", "/director/dodge-subjects", Some("{}"));
    assert_eq!(dc2, 200, "{drep2}");
    assert_eq!(drep2["report"]["overlays_moved"], 0, "{drep2}");

    let (pc1, prep1) = http_request(&base, "POST", "/director/fix-phrasing", Some("{}"));
    assert_eq!(pc1, 200, "{prep1}");
    assert!(
        prep1["report"]["dangling_splits_fixed"].as_u64().unwrap() >= 1,
        "{prep1}"
    );
    assert!(
        prep1["report"]["orphan_cues_merged"].as_u64().unwrap() >= 1,
        "{prep1}"
    );
    assert_eq!(prep1["report"]["phrasing_score_0_100"], 100, "{prep1}");
    let (pc2, prep2) = http_request(&base, "POST", "/director/fix-phrasing", Some("{}"));
    assert_eq!(pc2, 200, "{prep2}");
    assert_eq!(prep2["report"]["cues_rebalanced"], 0, "{prep2}");
}

#[test]
fn v2127_ui_focal_ken_burns_and_audio_continuity_endpoints() {
    let dir = TempDir::new().unwrap();
    let right_mp4 = dir.path().join("right_subject.mp4");
    let bgm_wav = dir.path().join("bgm.wav");
    let st = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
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
            right_mp4.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());
    let bst = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:sample_rate=48000:d=7.0",
            "-c:a",
            "pcm_s16le",
            bgm_wav.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(bst.success());

    let project_path = dir.path().join("v2127_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2127_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            right_mp4.to_string_lossy().to_string(),
            0.0,
            3.0,
            0.2,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            right_mp4.to_string_lossy().to_string(),
            0.0,
            3.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_bgm(
            bgm_wav.to_string_lossy().to_string(),
            0.0,
            Some(6.0),
            -16.0,
            false,
            0.0,
            0.0,
            None,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let (kc1, krep1) = http_request(
        &base,
        "POST",
        "/director/focal-ken-burns",
        Some(&json!({ "max_zoom_scale": 1.08 }).to_string()),
    );
    assert_eq!(kc1, 200, "{krep1}");
    assert_eq!(krep1["report"]["clips_animated"], 2, "{krep1}");
    let (kc2, krep2) = http_request(&base, "POST", "/director/focal-ken-burns", Some("{}"));
    assert_eq!(kc2, 200, "{krep2}");
    assert_eq!(krep2["report"]["clips_animated"], 0, "{krep2}");

    let (ac, arep) = http_request(&base, "POST", "/audit/audio-continuity", Some("{}"));
    assert_eq!(ac, 200, "{arep}");
    assert!(
        arep["report"]["clip_gain_jumps"].as_u64().unwrap() >= 1,
        "{arep}"
    );
    assert!(
        arep["report"]["bgm_fade_issues"].as_u64().unwrap() >= 1,
        "{arep}"
    );
    assert!(
        arep["report"]["continuity_score_0_100"].as_u64().unwrap() < 90,
        "{arep}"
    );
}

#[test]
fn ui_v2131_framing_audit_and_closing_hero_routes() {
    let dir = TempDir::new().unwrap();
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
            .unwrap()
            .success()
    );

    let project_path = dir.path().join("v2131_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2131_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            hero_mp4.to_string_lossy().to_string(),
            0.0,
            2.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            weak_mp4.to_string_lossy().to_string(),
            0.0,
            2.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-framing"));
    assert!(html.contains("btn-closing-hero"));

    let (fc1, frep1) = http_request(&base, "POST", "/audit/framing", Some("{}"));
    assert_eq!(fc1, 200, "{frep1}");
    assert_eq!(frep1["report"]["weak_closing_shot"], true, "{frep1}");

    let (cc1, crep1) = http_request(
        &base,
        "POST",
        "/director/closing-hero",
        Some(&json!({ "min_hold_sec": 1.8 }).to_string()),
    );
    assert_eq!(cc1, 200, "{crep1}");
    assert_eq!(crep1["report"]["upgraded"], true, "{crep1}");

    let (cc2, crep2) = http_request(&base, "POST", "/director/closing-hero", Some("{}"));
    assert_eq!(cc2, 200, "{crep2}");
    assert_eq!(crep2["report"]["upgraded"], false, "{crep2}");

    let (fc2, frep2) = http_request(&base, "POST", "/audit/framing", Some("{}"));
    assert_eq!(fc2, 200, "{frep2}");
    assert_eq!(frep2["report"]["weak_closing_shot"], false, "{frep2}");
    assert_eq!(frep2["report"]["framing_score_0_100"], 100, "{frep2}");
}

#[test]
fn ui_v2135_transition_harmony_and_rebalance_routes() {
    let dir = TempDir::new().unwrap();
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
                .unwrap()
                .success()
        );
    }

    let project_path = dir.path().join("v2135_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2135_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            warm_mp4.to_string_lossy().to_string(),
            0.0,
            3.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            sky_mp4.to_string_lossy().to_string(),
            0.0,
            3.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_transition(0, kumocut_timeline::TransitionKind::Crossfade, 0.45)
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-transitions"));
    assert!(html.contains("btn-rebalance-transitions"));

    let (tc1, trep1) = http_request(&base, "POST", "/audit/transitions", Some("{}"));
    assert_eq!(tc1, 200, "{trep1}");
    assert!(
        trep1["report"]["color_clash_count"].as_u64().unwrap() >= 1,
        "{trep1}"
    );

    let (rc1, rrep1) = http_request(
        &base,
        "POST",
        "/director/rebalance-transitions",
        Some(&json!({ "genre": "documentary" }).to_string()),
    );
    assert_eq!(rc1, 200, "{rrep1}");
    assert!(
        rrep1["report"]["upgraded_to_burn_black"].as_u64().unwrap() >= 1,
        "{rrep1}"
    );
    assert_eq!(rrep1["report"]["after_score_0_100"], 100, "{rrep1}");

    let (rc2, rrep2) = http_request(&base, "POST", "/director/rebalance-transitions", Some("{}"));
    assert_eq!(rc2, 200, "{rrep2}");
    assert_eq!(rrep2["report"]["upgraded_to_burn_black"], 0, "{rrep2}");

    let (tc2, trep2) = http_request(&base, "POST", "/audit/transitions", Some("{}"));
    assert_eq!(tc2, 200, "{trep2}");
    assert_eq!(trep2["report"]["harmony_score_0_100"], 100, "{trep2}");
}

#[test]
fn ui_v2139_visual_pacing_and_outro_hold_routes() {
    let dir = TempDir::new().unwrap();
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
                .unwrap()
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
            .unwrap()
            .success()
    );

    let project_path = dir.path().join("v2139_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2139_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            blue_mp4.to_string_lossy().to_string(),
            0.0,
            3.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            warm_mp4.to_string_lossy().to_string(),
            0.0,
            3.5,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_audio_bed(kumocut_timeline::AudioBedParams {
            source: vo_wav.to_string_lossy().to_string(),
            kind: kumocut_timeline::AudioBedKind::Voiceover,
            start_sec: 0.2,
            end_sec: Some(6.0),
            ..kumocut_timeline::AudioBedParams::default()
        })
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-visual-pacing"));
    assert!(html.contains("btn-outro-hold"));

    let (vc1, vrep1) = http_request(&base, "POST", "/audit/visual-pacing", Some("{}"));
    assert_eq!(vc1, 200, "{vrep1}");
    assert_eq!(vrep1["report"]["abrupt_outro"], true, "{vrep1}");

    let (hc1, hrep1) = http_request(
        &base,
        "POST",
        "/director/outro-hold",
        Some(&json!({ "extra_hold_sec": 0.6, "fade_sec": 1.1 }).to_string()),
    );
    assert_eq!(hc1, 200, "{hrep1}");
    assert_eq!(hrep1["report"]["applied"], true, "{hrep1}");

    let (hc2, hrep2) = http_request(&base, "POST", "/director/outro-hold", Some("{}"));
    assert_eq!(hc2, 200, "{hrep2}");
    assert_eq!(hrep2["report"]["applied"], false, "{hrep2}");

    let (vc2, vrep2) = http_request(&base, "POST", "/audit/visual-pacing", Some("{}"));
    assert_eq!(vc2, 200, "{vrep2}");
    assert_eq!(vrep2["report"]["abrupt_outro"], false, "{vrep2}");
    assert_eq!(vrep2["report"]["visual_pacing_score_0_100"], 100, "{vrep2}");
}

#[test]
fn ui_v2143_shot_boundaries_and_clean_routes() {
    let dir = TempDir::new().unwrap();
    let part_a = dir.path().join("a.mp4");
    let part_b = dir.path().join("b.mp4");
    let split = dir.path().join("split.mp4");
    let list_txt = dir.path().join("list.txt");
    for (p, color, dur) in [(&part_a, "0x1055D8", "1.5"), (&part_b, "0x121418", "4.5")] {
        assert!(
            Command::new("ffmpeg")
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
                .unwrap()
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
        Command::new("ffmpeg")
            .args(["-v", "error", "-f", "concat", "-safe", "0", "-i"])
            .arg(&list_txt)
            .args(["-c", "copy", "-y"])
            .arg(&split)
            .status()
            .unwrap()
            .success()
    );

    let project_path = dir.path().join("v2143_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2143_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            split.to_string_lossy().to_string(),
            0.7,
            3.2,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-shot-boundaries"));
    assert!(html.contains("btn-clean-boundaries"));
    assert!(html.contains("视觉跳切节奏体检"));

    let (bc1, brep1) = http_request(
        &base,
        "POST",
        "/audit/shot-boundaries",
        Some(&json!({ "threshold": 0.24 }).to_string()),
    );
    assert_eq!(bc1, 200, "{brep1}");
    assert_eq!(brep1["report"]["flash_head_count"], 1, "{brep1}");
    assert_eq!(brep1["report"]["boundary_score_0_100"], 85, "{brep1}");

    let (cc1, crep1) = http_request(
        &base,
        "POST",
        "/director/clean-boundaries",
        Some(&json!({ "threshold": 0.24 }).to_string()),
    );
    assert_eq!(cc1, 200, "{crep1}");
    assert_eq!(crep1["report"]["clips_slipped"], 1, "{crep1}");
    assert_eq!(crep1["report"]["after_score_0_100"], 100, "{crep1}");

    let (cc2, crep2) = http_request(
        &base,
        "POST",
        "/director/clean-boundaries",
        Some(&json!({ "threshold": 0.24 }).to_string()),
    );
    assert_eq!(cc2, 200, "{crep2}");
    assert_eq!(crep2["report"]["clips_slipped"], 0, "{crep2}");

    let (bc2, brep2) = http_request(
        &base,
        "POST",
        "/audit/shot-boundaries",
        Some(&json!({ "threshold": 0.24 }).to_string()),
    );
    assert_eq!(bc2, 200, "{brep2}");
    assert_eq!(brep2["report"]["boundary_score_0_100"], 100, "{brep2}");
}

#[test]
fn ui_v2147_color_consistency_and_match_routes() {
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

    let project_path = dir.path().join("v2147_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2147_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    for p in [&muted, &cyan, &noir] {
        project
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
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-color"));
    assert!(html.contains("btn-match-color"));

    let (ac1, arep1) = http_request(&base, "POST", "/audit/color", Some("{}"));
    assert_eq!(ac1, 200, "{arep1}");
    assert!(
        arep1["report"]["color_score_0_100"].as_u64().unwrap() < 80,
        "{arep1}"
    );

    let (mc1, mrep1) = http_request(
        &base,
        "POST",
        "/director/match-color",
        Some(&json!({ "strength": 0.65 }).to_string()),
    );
    assert_eq!(mc1, 200, "{mrep1}");
    assert!(
        mrep1["report"]["clips_adjusted"].as_u64().unwrap() >= 1,
        "{mrep1}"
    );
    assert_eq!(mrep1["report"]["after_score_0_100"], 100, "{mrep1}");

    let (mc2, mrep2) = http_request(&base, "POST", "/director/match-color", Some("{}"));
    assert_eq!(mc2, 200, "{mrep2}");
    assert_eq!(mrep2["report"]["clips_adjusted"], 0, "{mrep2}");

    let (ac2, arep2) = http_request(&base, "POST", "/audit/color", Some("{}"));
    assert_eq!(ac2, 200, "{arep2}");
    assert_eq!(arep2["report"]["color_score_0_100"], 100, "{arep2}");
}

#[test]
fn ui_v2151_baked_text_audit_and_clean() {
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

    let project_path = dir.path().join("v2151_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2151_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            baked.to_string_lossy().to_string(),
            0.0,
            2.2,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_vector_overlay(
            0.1,
            2.1,
            0.22,
            0.74,
            kumocut_timeline::VectorOverlayKind::LowerThird {
                title: "光影瞬变之间".to_string(),
                subtitle: String::new(),
                accent_color: "#F59E0B".to_string(),
                align: kumocut_timeline::NameplateAlign::Left,
            },
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-baked-text"));
    assert!(html.contains("btn-clean-baked-text"));

    let (ac1, arep1) = http_request(
        &base,
        "POST",
        "/audit/baked-text",
        Some(&json!({ "samples_per_clip": 3 }).to_string()),
    );
    assert_eq!(ac1, 200, "{arep1}");
    assert_eq!(arep1["report"]["baked_text_clips"], 1, "{arep1}");
    assert_eq!(arep1["report"]["overlay_collisions"], 1, "{arep1}");
    assert_eq!(arep1["report"]["baked_text_score_0_100"], 75, "{arep1}");

    let (cc1, crep1) = http_request(
        &base,
        "POST",
        "/director/clean-baked-text",
        Some(&json!({ "samples_per_clip": 3 }).to_string()),
    );
    assert_eq!(cc1, 200, "{crep1}");
    assert_eq!(crep1["report"]["clips_cleaned"], 1, "{crep1}");
    assert_eq!(crep1["report"]["after_score_0_100"], 100, "{crep1}");

    let (cc2, crep2) = http_request(
        &base,
        "POST",
        "/director/clean-baked-text",
        Some(&json!({ "samples_per_clip": 3 }).to_string()),
    );
    assert_eq!(cc2, 200, "{crep2}");
    assert_eq!(crep2["report"]["clips_cleaned"], 0, "{crep2}");

    let (ac2, arep2) = http_request(
        &base,
        "POST",
        "/audit/baked-text",
        Some(&json!({ "samples_per_clip": 3 }).to_string()),
    );
    assert_eq!(ac2, 200, "{arep2}");
    assert_eq!(arep2["report"]["baked_text_score_0_100"], 100, "{arep2}");
}

#[test]
fn ui_v2155_eyetrace_audit_and_optimize() {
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

    let project_path = dir.path().join("v2155_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2155_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            obstr.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-eyetrace"));
    assert!(html.contains("btn-optimize-eyetrace"));

    let (ac1, arep1) = http_request(&base, "POST", "/audit/eyetrace", Some("{}"));
    assert_eq!(ac1, 200, "{arep1}");
    assert_eq!(arep1["report"]["opening_foreground_blocks"], 1, "{arep1}");
    assert_eq!(arep1["report"]["eyetrace_score_0_100"], 85, "{arep1}");

    let (oc1, orep1) = http_request(&base, "POST", "/director/optimize-eyetrace", Some("{}"));
    assert_eq!(oc1, 200, "{orep1}");
    assert_eq!(orep1["report"]["openings_cleared"], 1, "{orep1}");
    assert_eq!(orep1["report"]["after_score_0_100"], 100, "{orep1}");

    let (oc2, orep2) = http_request(&base, "POST", "/director/optimize-eyetrace", Some("{}"));
    assert_eq!(oc2, 200, "{orep2}");
    assert_eq!(orep2["report"]["clips_optimized"], 0, "{orep2}");

    let (ac2, arep2) = http_request(&base, "POST", "/audit/eyetrace", Some("{}"));
    assert_eq!(ac2, 200, "{arep2}");
    assert_eq!(arep2["report"]["eyetrace_score_0_100"], 100, "{arep2}");
}

#[test]
fn ui_v2159_subtitle_hygiene_routes_and_buttons() {
    let dir = TempDir::new().unwrap();
    let bright = dir.path().join("bright_v2159.mp4");
    assert!(
        std::process::Command::new("ffmpeg")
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

    let project_path = dir.path().join("v2159_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2159_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            bright.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_subtitle(
            0.1,
            1.9,
            "(拍摄)明亮测试".to_string(),
            kumocut_timeline::SubtitleStyle::Default,
            kumocut_timeline::SubtitlePosition::Bottom,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-subtitle-hygiene"));
    assert!(html.contains("btn-heal-subtitles"));

    let (ac1, arep1) = http_request(&base, "POST", "/audit/subtitle-hygiene", Some("{}"));
    assert_eq!(ac1, 200, "{arep1}");
    assert_eq!(arep1["report"]["asr_noise_count"], 1, "{arep1}");
    assert_eq!(arep1["report"]["unscrimmed_glare_count"], 1, "{arep1}");
    assert_eq!(arep1["report"]["hygiene_score_0_100"], 70, "{arep1}");

    let (hc1, hrep1) = http_request(&base, "POST", "/director/heal-subtitles", Some("{}"));
    assert_eq!(hc1, 200, "{hrep1}");
    assert_eq!(hrep1["report"]["texts_cleaned"], 1, "{hrep1}");
    assert_eq!(hrep1["report"]["scrim_enabled"], true, "{hrep1}");
    assert_eq!(hrep1["report"]["after_score_0_100"], 100, "{hrep1}");

    let (hc2, hrep2) = http_request(&base, "POST", "/director/heal-subtitles", Some("{}"));
    assert_eq!(hc2, 200, "{hrep2}");
    assert_eq!(hrep2["report"]["texts_cleaned"], 0, "{hrep2}");
    assert_eq!(hrep2["report"]["scrim_enabled"], false, "{hrep2}");

    let (ac2, arep2) = http_request(&base, "POST", "/audit/subtitle-hygiene", Some("{}"));
    assert_eq!(ac2, 200, "{arep2}");
    assert_eq!(arep2["report"]["hygiene_score_0_100"], 100, "{arep2}");
}

#[test]
fn ui_v2163_blank_frames_routes_and_buttons() {
    let dir = TempDir::new().unwrap();
    let slate = dir.path().join("slate_v2163.mp4");
    assert!(
        std::process::Command::new("ffmpeg")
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

    let project_path = dir.path().join("v2163_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2163_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            slate.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    project
        .add_video_clip(
            slate.to_string_lossy().to_string(),
            3.2,
            5.8,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-blank-frames"));
    assert!(html.contains("btn-clean-blanks"));

    let (ac1, arep1) = http_request(&base, "POST", "/audit/blank-frames", Some("{}"));
    assert_eq!(ac1, 200, "{arep1}");
    assert_eq!(arep1["report"]["dead_black_clips"], 1, "{arep1}");
    assert_eq!(arep1["report"]["blank_frame_score_0_100"], 75, "{arep1}");

    let (cc1, crep1) = http_request(&base, "POST", "/director/clean-blanks", Some("{}"));
    assert_eq!(cc1, 200, "{crep1}");
    assert_eq!(crep1["report"]["after_score_0_100"], 100, "{crep1}");

    let (cc2, crep2) = http_request(&base, "POST", "/director/clean-blanks", Some("{}"));
    assert_eq!(cc2, 200, "{crep2}");
    assert_eq!(
        crep2["report"]["clips_trimmed"].as_u64().unwrap()
            + crep2["report"]["clips_relocated"].as_u64().unwrap()
            + crep2["report"]["clips_removed"].as_u64().unwrap(),
        0,
        "{crep2}"
    );
}

#[test]
fn ui_v2168_speech_cuts_routes_and_buttons() {
    let dir = TempDir::new().unwrap();
    let burst_mp4 = dir.path().join("burst_ui_v2168.mp4");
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

    let project_path = dir.path().join("v2168_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2168_ui",
        kumocut_timeline::ProjectPreset::Landscape16x9,
    );
    project
        .add_video_clip(
            burst_mp4.to_string_lossy().to_string(),
            1.1,
            5.0,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-speech-cuts"));
    assert!(html.contains("btn-clean-speech-cuts"));

    let (ac1, arep1) = http_request(&base, "POST", "/audit/speech-cuts", Some("{}"));
    assert_eq!(ac1, 200, "{arep1}");
    assert_eq!(arep1["report"]["truncated_heads"], 1, "{arep1}");
    assert_eq!(arep1["report"]["abrupt_outro"], true, "{arep1}");
    assert_eq!(arep1["report"]["speech_cut_score_0_100"], 65, "{arep1}");

    let (cc1, crep1) = http_request(&base, "POST", "/director/clean-speech-cuts", Some("{}"));
    assert_eq!(cc1, 200, "{crep1}");
    assert_eq!(crep1["report"]["after_score_0_100"], 100, "{crep1}");

    let (cc2, crep2) = http_request(&base, "POST", "/director/clean-speech-cuts", Some("{}"));
    assert_eq!(cc2, 200, "{crep2}");
    assert_eq!(
        crep2["report"]["heads_cleaned"].as_u64().unwrap()
            + crep2["report"]["tails_cleaned"].as_u64().unwrap()
            + crep2["report"]["outro_cleaned"].as_u64().unwrap(),
        0,
        "{crep2}"
    );
}

#[test]
fn ui_v2173_title_framing_routes_and_buttons() {
    let dir = TempDir::new().unwrap();
    let title_mp4 = dir.path().join("wide_title_ui_v2173.mp4");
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

    let project_path = dir.path().join("v2173_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2173_ui",
        kumocut_timeline::ProjectPreset::ShortDrama9x16,
    );
    project
        .add_video_clip(
            title_mp4.to_string_lossy().to_string(),
            0.0,
            2.0,
            0.0,
            true,
            FitMode::Cover,
        )
        .unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-title-framing"));
    assert!(html.contains("btn-fix-title-framing"));

    let (ac1, arep1) = http_request(&base, "POST", "/audit/title-framing", Some("{}"));
    assert_eq!(ac1, 200, "{arep1}");
    assert_eq!(arep1["report"]["clipped_title_count"], 1, "{arep1}");
    assert_eq!(arep1["report"]["title_framing_score_0_100"], 80, "{arep1}");

    let (fc1, frep1) = http_request(&base, "POST", "/director/fix-title-framing", Some("{}"));
    assert_eq!(fc1, 200, "{frep1}");
    assert_eq!(frep1["report"]["clips_fixed"], 1, "{frep1}");
    assert_eq!(frep1["report"]["after_score_0_100"], 100, "{frep1}");

    let reloaded = load_project(&project_path).unwrap();
    assert_eq!(reloaded.video_track[0].fit_mode, FitMode::BlurFill);

    let (fc2, frep2) = http_request(&base, "POST", "/director/fix-title-framing", Some("{}"));
    assert_eq!(fc2, 200, "{frep2}");
    assert_eq!(frep2["report"]["clips_fixed"], 0, "{frep2}");
    assert_eq!(frep2["report"]["after_score_0_100"], 100, "{frep2}");
}

#[test]
fn ui_v2177_dialogue_overlaps_and_web_gpu_frame() {
    let dir = TempDir::new().unwrap();
    let speech_a = dir.path().join("speech_a_ui_v2177.mp4");
    let speech_b = dir.path().join("speech_b_ui_v2177.mp4");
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

    let project_path = dir.path().join("v2177_ui.timeline.json");
    let mut project = TimelineProject::new_with_preset(
        "v2177_ui",
        kumocut_timeline::ProjectPreset::ShortDrama9x16,
    );
    project
        .add_video_clip(
            speech_a.to_string_lossy().to_string(),
            0.2,
            3.2,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    let cid_b = project
        .add_video_clip(
            speech_b.to_string_lossy().to_string(),
            1.4,
            3.8,
            1.0,
            false,
            FitMode::Cover,
        )
        .unwrap();
    project.set_clip_audio_overlap(&cid_b, 0.40, 0.0).unwrap();
    save_project(&project_path, &project).unwrap();

    let session = SharedPreviewSession::open(&project_path).unwrap();
    let base = session.ui_control_url().expect("control URL");

    let html = std::process::Command::new("curl")
        .args(["-s", &format!("{base}/")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    assert!(html.contains("btn-audit-dialogue-overlaps"));
    assert!(html.contains("btn-clean-dialogue-overlaps"));
    assert!(html.contains("live-video-bg"));

    // Verify GET /frame returns valid PNG bytes in --web mode
    let frame_out = std::process::Command::new("curl")
        .args(["-sf", &format!("{base}/frame?t=0.5")])
        .output()
        .expect("curl /frame");
    assert!(frame_out.status.success(), "GET /frame failed");
    assert!(
        frame_out.stdout.len() > 16
            && frame_out.stdout[0] == 0x89
            && frame_out.stdout[1] == b'P'
            && frame_out.stdout[2] == b'N'
            && frame_out.stdout[3] == b'G',
        "expected PNG header from GET /frame, got {} bytes",
        frame_out.stdout.len()
    );

    let (ac1, arep1) = http_request(&base, "POST", "/audit/dialogue-overlaps", Some("{}"));
    assert_eq!(ac1, 200, "{arep1}");
    assert_eq!(arep1["report"]["j_cut_clashes"], 1, "{arep1}");
    assert_eq!(arep1["report"]["overlap_score_0_100"], 80, "{arep1}");

    let (cc1, crep1) = http_request(
        &base,
        "POST",
        "/director/clean-dialogue-overlaps",
        Some("{}"),
    );
    assert_eq!(cc1, 200, "{crep1}");
    assert_eq!(crep1["report"]["j_cuts_trimmed"], 1, "{crep1}");
    assert_eq!(crep1["report"]["after_score_0_100"], 100, "{crep1}");

    let (cc2, crep2) = http_request(
        &base,
        "POST",
        "/director/clean-dialogue-overlaps",
        Some("{}"),
    );
    assert_eq!(cc2, 200, "{crep2}");
    assert_eq!(
        crep2["report"]["j_cuts_trimmed"].as_u64().unwrap()
            + crep2["report"]["l_cuts_trimmed"].as_u64().unwrap(),
        0,
        "{crep2}"
    );
}
