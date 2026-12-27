use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::thread;

use serde_json::{Value, json};
use tempfile::TempDir;

use kumocut_mcp::serve;
use kumocut_timeline::{
    load_or_init_preview_state, load_preview_state, load_project, save_preview_state, save_project,
};

fn call_mcp(requests: &[Value]) -> Vec<Value> {
    let mut input = String::new();
    for r in requests {
        input.push_str(&serde_json::to_string(r).unwrap());
        input.push('\n');
    }
    let mut output = Vec::new();
    serve(Cursor::new(input.as_bytes()), &mut output).unwrap();
    let text = String::from_utf8(output).unwrap();
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn parse_tool_payload(resp: &Value) -> Value {
    assert_eq!(
        resp["result"]["isError"], false,
        "unexpected tool error: {resp}"
    );
    let text = resp["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}

fn write_pcm16_wav(path: &Path, sample_rate: u32, samples: &[i16]) {
    let data_len = (samples.len() * 2) as u32;
    let riff_len = 36 + data_len;
    let mut f = File::create(path).unwrap();
    f.write_all(b"RIFF").unwrap();
    f.write_all(&riff_len.to_le_bytes()).unwrap();
    f.write_all(b"WAVE").unwrap();
    f.write_all(b"fmt ").unwrap();
    f.write_all(&16_u32.to_le_bytes()).unwrap(); // PCM chunk size
    f.write_all(&1_u16.to_le_bytes()).unwrap(); // PCM format
    f.write_all(&1_u16.to_le_bytes()).unwrap(); // mono
    f.write_all(&sample_rate.to_le_bytes()).unwrap();
    f.write_all(&(sample_rate * 2).to_le_bytes()).unwrap();
    f.write_all(&2_u16.to_le_bytes()).unwrap(); // block align
    f.write_all(&16_u16.to_le_bytes()).unwrap(); // bits per sample
    f.write_all(b"data").unwrap();
    f.write_all(&data_len.to_le_bytes()).unwrap();
    for &s in samples {
        f.write_all(&s.to_le_bytes()).unwrap();
    }
    f.flush().unwrap();
}

fn synth_two_scene_video_with_silence_gaps(out_mp4: &Path) {
    // 2.6s video: red (0..1.3s) + blue (1.3..2.6s) with 440Hz tone in [0.0..0.8] and [1.8..2.6]
    // and silence in [0.8..1.8] (1.0s silent gap).
    let status = Command::new("ffmpeg")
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
        status.status.success(),
        "ffmpeg synth failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );
}

#[test]
fn mcp_initialize_list_and_tool_roundtrip() {
    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("mcp_demo.timeline.json");

    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({
            "jsonrpc":"2.0",
            "id":3,
            "method":"tools/call",
            "params":{
                "name":"project_init",
                "arguments":{
                    "project": project_path.to_string_lossy(),
                    "name": "mcp_ep01",
                    "preset": "short-drama-9x16"
                }
            }
        }),
        json!({
            "jsonrpc":"2.0",
            "id":4,
            "method":"tools/call",
            "params":{
                "name":"timeline_inspect",
                "arguments":{
                    "project": project_path.to_string_lossy()
                }
            }
        }),
    ];

    let lines = call_mcp(&requests);

    // Notification produces no reply -> 4 responses total
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "kumocut");
    let tools = lines[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 166);

    let tool_names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(tool_names.contains(&"audit_dialogue_overlaps"));
    assert!(tool_names.contains(&"timeline_clean_dialogue_overlaps"));
    assert!(tool_names.contains(&"audit_title_framing"));
    assert!(tool_names.contains(&"timeline_fix_title_framing"));
    assert!(tool_names.contains(&"audit_speech_cuts"));
    assert!(tool_names.contains(&"timeline_clean_speech_cuts"));
    assert!(tool_names.contains(&"audit_blank_frames"));
    assert!(tool_names.contains(&"timeline_clean_blank_frames"));
    assert!(tool_names.contains(&"audit_subtitle_hygiene"));
    assert!(tool_names.contains(&"timeline_heal_subtitles"));
    assert!(tool_names.contains(&"audit_visual_pacing"));
    assert!(tool_names.contains(&"timeline_apply_outro_hold"));
    assert!(tool_names.contains(&"audit_transition_harmony"));
    assert!(tool_names.contains(&"timeline_rebalance_transitions"));
    assert!(tool_names.contains(&"audit_clip_framing"));
    assert!(tool_names.contains(&"timeline_upgrade_closing_hero"));
    assert!(tool_names.contains(&"timeline_apply_focal_ken_burns"));
    assert!(tool_names.contains(&"audit_audio_continuity"));
    assert!(tool_names.contains(&"timeline_reposition_overlays_for_subject"));
    assert!(tool_names.contains(&"timeline_rebalance_subtitle_phrasing"));
    assert!(tool_names.contains(&"timeline_balance_live_ambience"));
    assert!(tool_names.contains(&"audit_visual_overlays"));
    assert!(tool_names.contains(&"timeline_smooth_cut_seams"));
    assert!(tool_names.contains(&"director_build_delivery_pack"));
    assert!(tool_names.contains(&"timeline_snap_overlays_to_cuts"));
    assert!(tool_names.contains(&"timeline_polish_subtitles"));
    assert!(tool_names.contains(&"director_master_finish"));
    assert!(tool_names.contains(&"audit_publish_readiness"));
    assert!(tool_names.contains(&"timeline_spot_vector_sfx"));
    assert!(tool_names.contains(&"timeline_shape_pacing_curve"));
    assert!(tool_names.contains(&"timeline_inject_climax_stings"));
    assert!(tool_names.contains(&"timeline_apply_speed_ramps"));
    assert!(tool_names.contains(&"media_probe_hw"));
    assert!(tool_names.contains(&"media_make_proxies"));
    assert!(tool_names.contains(&"media_export_gif"));
    assert!(tool_names.contains(&"audit_subtitle_readability"));
    assert!(tool_names.contains(&"timeline_fix_safe_zones"));
    assert!(tool_names.contains(&"audit_retention_pacing"));
    assert!(tool_names.contains(&"timeline_pattern_interrupts"));
    assert!(tool_names.contains(&"timeline_build_cold_open_hook"));
    assert!(tool_names.contains(&"audit_audio_mix_balance"));
    assert!(tool_names.contains(&"timeline_auto_balance_mix"));
    assert!(tool_names.contains(&"timeline_apply_j_cuts"));
    assert!(tool_names.contains(&"media_detect_framing_bars"));
    assert!(tool_names.contains(&"media_compare_shots"));
    assert!(tool_names.contains(&"media_probe_visual_profile"));
    assert!(tool_names.contains(&"timeline_import_bilingual"));
    assert!(tool_names.contains(&"timeline_auto_punch_in"));
    assert!(tool_names.contains(&"audit_quality_gate"));
    assert!(tool_names.contains(&"audit_auto_fix"));
    assert!(tool_names.contains(&"timeline_apply_look"));
    assert!(tool_names.contains(&"timeline_apply_brand_kit"));
    assert!(tool_names.contains(&"timeline_edge_safe_reframe"));
    assert!(tool_names.contains(&"timeline_auto_sfx"));
    assert!(tool_names.contains(&"timeline_smart_transitions"));
    assert!(tool_names.contains(&"timeline_export_storyboard"));
    assert!(tool_names.contains(&"timeline_auto_chapters"));
    assert!(tool_names.contains(&"timeline_resolve_overlays"));
    assert!(tool_names.contains(&"timeline_duck_ambience"));
    assert!(tool_names.contains(&"timeline_align_cuts_to_speech"));
    assert!(tool_names.contains(&"media_detect_baked_text"));
    assert!(tool_names.contains(&"timeline_normalize_subtitles"));
    assert!(tool_names.contains(&"director_extract_shorts"));
    assert!(tool_names.contains(&"timeline_export_subtitles"));
    assert!(tool_names.contains(&"timeline_export_chapters"));
    assert!(tool_names.contains(&"media_select_highlight"));
    assert!(tool_names.contains(&"media_generate_thumbnail"));
    assert!(tool_names.contains(&"director_match_broll"));
    assert!(tool_names.contains(&"render_multi_aspect"));
    assert!(tool_names.contains(&"timeline_export_fcpxml"));
    assert!(tool_names.contains(&"timeline_export_edl"));
    assert!(tool_names.contains(&"library_register_link"));
    assert!(tool_names.contains(&"library_list"));
    assert!(tool_names.contains(&"provider_list"));
    assert!(tool_names.contains(&"provider_probe"));
    assert!(tool_names.contains(&"docu_plan_gaps"));
    assert!(tool_names.contains(&"docu_add_narration"));
    assert!(tool_names.contains(&"docu_synth_segment"));
    assert!(tool_names.contains(&"docu_audit"));
    assert!(tool_names.contains(&"docu_export_bundle"));
    assert!(tool_names.contains(&"timeline_add_callout"));
    assert!(tool_names.contains(&"timeline_add_highlight_box"));
    assert!(tool_names.contains(&"asset_synth_luts"));
    assert!(tool_names.contains(&"audio_remix_bgm"));
    assert!(tool_names.contains(&"audio_enhance_speech"));
    assert!(tool_names.contains(&"media_download_face_model"));
    assert!(tool_names.contains(&"media_detect_faces"));
    assert!(tool_names.contains(&"transcript_inspect"));
    assert!(tool_names.contains(&"transcript_trim_fillers"));
    assert!(tool_names.contains(&"transcript_apply_edits"));
    assert!(tool_names.contains(&"timeline_add_audio_bed"));
    assert!(tool_names.contains(&"voice_synth"));
    assert!(tool_names.contains(&"media_probe_color"));
    assert!(tool_names.contains(&"audit_cut"));
    assert!(tool_names.contains(&"timeline_snap_beats"));
    assert!(tool_names.contains(&"media_track_subject"));
    assert!(tool_names.contains(&"timeline_auto_reframe"));
    assert!(tool_names.contains(&"timeline_auto_grade"));
    let expected_original_18 = [
        "project_init",
        "timeline_inspect",
        "timeline_add_clip",
        "timeline_split_clip",
        "timeline_add_sfx",
        "timeline_add_bgm",
        "timeline_add_subtitle",
        "timeline_add_effect",
        "timeline_set_lut",
        "timeline_remove",
        "timeline_undo",
        "timeline_redo",
        "media_probe",
        "asset_search",
        "asset_analyze",
        "preview_contact_sheet",
        "audit_audio",
        "render_video",
    ];
    for name in expected_original_18 {
        assert!(
            tool_names.contains(&name),
            "missing original tool '{name}' in tools/list"
        );
    }

    let expected_new_15 = [
        "timeline_add_overlay",
        "timeline_add_keyframe",
        "timeline_add_transition",
        "timeline_add_ducking",
        "timeline_apply_macro",
        "timeline_add_vector",
        "timeline_add_marker",
        "asr_transcribe",
        "media_detect_silence",
        "media_detect_scenes",
        "timeline_auto_cut",
        "timeline_set_audio_overlap",
        "timeline_update_clip",
        "timeline_update_bgm",
        "timeline_update_subtitle",
        "timeline_batch",
        "timeline_set_cinema",
        "asset_synth_cinema",
        "media_ingest",
        "audit_beats",
        "asset_split_variations",
        "pack_install",
        "preview_state_get",
        "preview_seek",
    ];
    for name in expected_new_15 {
        assert!(
            tool_names.contains(&name),
            "missing new tool '{name}' in tools/list"
        );
    }

    assert_eq!(lines[2]["result"]["isError"], false);
    assert_eq!(lines[3]["result"]["isError"], false);

    let inspected: Value =
        serde_json::from_str(lines[3]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(inspected["name"], "mcp_ep01");
    assert_eq!(inspected["width"], 1080);
    assert_eq!(inspected["height"], 1920);
}

#[test]
fn mcp_timeline_editing_macros_effects_and_atomic_undo() {
    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("drama.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let sfx_dir = dir.path().join("sfx");
    let sfx_files = kumocut_assets::synthesize_starter_sfx(&sfx_dir).unwrap();
    let slap_wav = sfx_files[0].to_string_lossy().to_string();

    // Initialize + add 2 clips + overlay + keyframe + transition + ducking + vector + marker + all 10 effects
    let setup_reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"short_drama"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":"clip_a.mp4","in_sec":0.0,"out_sec":3.0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":"clip_b.mp4","in_sec":0.0,"out_sec":3.0}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_bgm","arguments":{"project":proj,"source":"bgm.wav","start_sec":0.0,"volume_db":-16.0}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_add_overlay","arguments":{"project":proj,"source":"leak.mp4","kind":"light_leak","in_sec":0.0,"out_sec":2.0,"timeline_start_sec":0.5,"blend_mode":"screen","opacity":0.8}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_add_keyframe","arguments":{"project":proj,"id":"ov1","time_sec":0.0,"property":"opacity","value":0.2,"easing":"ease_in"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_add_transition","arguments":{"project":proj,"after_clip_index":0,"kind":"glitch_slice","duration_sec":0.5}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"timeline_add_ducking","arguments":{"project":proj,"target_bgm_id":"bgm1","threshold_db":-26.0,"ratio":6.0,"duck_depth_db":-12.0}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"timeline_add_vector","arguments":{"project":proj,"kind":"WeChatPopup","start_sec":0.5,"end_sec":2.5,"sender":"CEO Lin","message":"Sign the contract now!","theme":"dark","unread_count":3}}}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"timeline_add_vector","arguments":{"project":proj,"kind":"CharacterNameplate","start_sec":2.5,"end_sec":4.5,"character_name":"Su Wan","role_title":"Heiress","align":"left"}}}),
        json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"timeline_add_vector","arguments":{"project":proj,"kind":"FancyCaption","start_sec":4.5,"end_sec":5.5,"text":"**SHOCKING** TRUTH","preset":"gold_impact","font_size":72.0}}}),
        json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"timeline_add_marker","arguments":{"project":proj,"time_sec":1.5,"label":"Climax beat","color":"#FF0055","author":"ai","note":"Sync slap"}}}),
        json!({"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"timeline_add_effect","arguments":{"project":proj,"kind":"flash_white","start_sec":0.1,"duration_sec":0.15}}}),
        json!({"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"timeline_add_effect","arguments":{"project":proj,"kind":"flash_red","start_sec":0.2,"duration_sec":0.15}}}),
        json!({"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"timeline_add_effect","arguments":{"project":proj,"kind":"shake","start_sec":0.3,"duration_sec":0.2}}}),
        json!({"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"timeline_add_effect","arguments":{"project":proj,"kind":"fade_in","start_sec":0.0,"duration_sec":0.3}}}),
        json!({"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"timeline_add_effect","arguments":{"project":proj,"kind":"fade_out","start_sec":5.0,"duration_sec":0.4}}}),
        json!({"jsonrpc":"2.0","id":18,"method":"tools/call","params":{"name":"timeline_add_effect","arguments":{"project":proj,"kind":"zoom_punch","start_sec":1.0,"duration_sec":0.2,"scale":1.2}}}),
        json!({"jsonrpc":"2.0","id":19,"method":"tools/call","params":{"name":"timeline_add_effect","arguments":{"project":proj,"kind":"vignette","start_sec":1.2,"duration_sec":0.5}}}),
        json!({"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"timeline_add_effect","arguments":{"project":proj,"kind":"chromatic_aberration","start_sec":1.5,"duration_sec":0.2}}}),
        json!({"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"timeline_add_effect","arguments":{"project":proj,"kind":"grayscale","start_sec":2.0,"duration_sec":0.5}}}),
        json!({"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"timeline_add_effect","arguments":{"project":proj,"kind":"blur","start_sec":2.5,"duration_sec":0.4,"radius":8.0}}}),
        json!({"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"timeline_set_audio_overlap","arguments":{"project":proj,"id":"v2","audio_lead_sec":0.25,"audio_lag_sec":0.1}}}),
        json!({"jsonrpc":"2.0","id":24,"method":"tools/call","params":{"name":"timeline_update_clip","arguments":{"project":proj,"id":"v2","speed":0.5,"volume":0.8}}}),
        json!({"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"timeline_batch","arguments":{"project":proj,"ops":[{"op":"add_marker","time_sec":2.0,"label":"batch_mk"}]}}}),
        json!({"jsonrpc":"2.0","id":26,"method":"tools/call","params":{"name":"audit_beats","arguments":{"media":slap_wav,"window_sec":0.2,"top_peaks":3}}}),
    ];

    let resps = call_mcp(&setup_reqs);
    for r in &resps {
        assert_eq!(r["result"]["isError"], false, "failed response: {r}");
    }

    let before_macro = parse_tool_payload(&resps[24])["timeline"].clone();
    assert_eq!(before_macro["video_clips"][1]["audio_lead_sec"], 0.25);
    assert_eq!(before_macro["video_clips"][1]["audio_lag_sec"], 0.1);
    assert_eq!(before_macro["video_clips"][1]["speed"], 0.5);
    assert_eq!(before_macro["marker_count"], 2);
    let beats = parse_tool_payload(&resps[25]);
    assert!(beats["climax_sec"].as_f64().is_some());
    assert_eq!(before_macro["overlay_count"], 1);
    assert_eq!(before_macro["transition_count"], 1);
    assert_eq!(before_macro["ducking_count"], 1);
    assert_eq!(before_macro["vector_overlay_count"], 3);
    assert_eq!(before_macro["effect_count"], 10);
    assert_eq!(before_macro["sfx_count"], 0);
    assert_eq!(before_macro["subtitle_count"], 0);

    // Apply drama.slap_combo macro (creates 3 effects + 1 sfx + 1 subtitle = 5 items)
    let macro_reqs = [
        json!({
            "jsonrpc":"2.0",
            "id":30,
            "method":"tools/call",
            "params":{
                "name":"timeline_apply_macro",
                "arguments":{
                    "project":proj,
                    "macro_name":"drama.slap_combo",
                    "at_sec":1.5,
                    "sfx_source":slap_wav,
                    "hit_point_sec":0.05,
                    "text":"HOW DARE YOU!"
                }
            }
        }),
        json!({
            "jsonrpc":"2.0",
            "id":31,
            "method":"tools/call",
            "params":{"name":"timeline_undo","arguments":{"project":proj}}
        }),
    ];

    let macro_resps = call_mcp(&macro_reqs);
    let macro_payload = parse_tool_payload(&macro_resps[0]);
    assert_eq!(macro_payload["macro_name"], "drama.slap_combo");
    assert_eq!(macro_payload["created_ids"].as_array().unwrap().len(), 5);
    assert_eq!(macro_payload["timeline"]["effect_count"], 13);
    assert_eq!(macro_payload["timeline"]["sfx_count"], 1);
    assert_eq!(macro_payload["timeline"]["subtitle_count"], 1);

    // Single timeline_undo must revert all 5 macro items atomically!
    let undone = parse_tool_payload(&macro_resps[1]);
    assert_eq!(undone["effect_count"], 10);
    assert_eq!(undone["sfx_count"], 0);
    assert_eq!(undone["subtitle_count"], 0);
}

#[test]
fn mcp_preview_sync_hook_and_human_collaboration_roundtrip() {
    let dir = TempDir::new().unwrap();
    let project_path = dir.path().join("collab.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    // Spin up a mock tiny TCP HTTP server representing kumocut-ui's control endpoint
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let notify_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&notify_hits);

    let handle = thread::spawn(move || {
        for mut s in listener.incoming().take(3).flatten() {
            let mut buf = [0_u8; 512];
            let n = s.read(&mut buf).unwrap_or(0);
            let req_str = String::from_utf8_lossy(&buf[..n]);
            if req_str.starts_with("POST /notify") {
                hits_clone.fetch_add(1, Ordering::SeqCst);
            }
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            let _ = s.flush();
        }
    });

    // Init project first
    let init_resp = call_mcp(&[json!({
        "jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"project_init","arguments":{"project":proj,"name":"collab_ep"}}
    })]);
    assert_eq!(init_resp[0]["result"]["isError"], false);

    // Register UI control URL in PreviewState
    let mut state = load_or_init_preview_state(&project_path, 30.0).unwrap();
    state.ui_control_url = Some(format!("http://127.0.0.1:{port}"));
    save_preview_state(&project_path, &state).unwrap();
    assert_eq!(state.revision, 0);

    // Call mutating MCP tools + preview_seek -> each should bump revision & POST /notify
    let resps = call_mcp(&[
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":"a.mp4","in_sec":0.0,"out_sec":4.0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_marker","arguments":{"project":proj,"time_sec":1.0,"label":"AI hook"}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"preview_seek","arguments":{"project":proj,"frame":45}}}),
    ]);

    for r in &resps {
        assert_eq!(r["result"]["isError"], false, "unexpected error: {r}");
    }

    handle.join().unwrap();
    assert_eq!(notify_hits.load(Ordering::SeqCst), 3);

    let after_mcp = load_preview_state(&project_path).unwrap().unwrap();
    assert_eq!(after_mcp.revision, 3);
    assert_eq!(after_mcp.last_updated_by, "mcp");
    assert_eq!(after_mcp.playhead_frame, 45);
    assert!((after_mcp.playhead_sec - 1.5).abs() < 1e-6);

    // Simulate human user scrubbing in Tauri UI and adding a human marker
    let mut human_proj = load_project(&project_path).unwrap();
    human_proj
        .add_marker(
            2.5,
            "Human trim note",
            Some("#00CC88".to_string()),
            "human",
            Some("Tighten cut here".to_string()),
        )
        .unwrap();
    save_project(&project_path, &human_proj).unwrap();

    let mut human_state = load_preview_state(&project_path).unwrap().unwrap();
    human_state.revision += 1;
    human_state.playhead_frame = 75;
    human_state.playhead_sec = 2.5;
    human_state.last_updated_by = "ui".to_string();
    save_preview_state(&project_path, &human_state).unwrap();

    // MCP immediately observes human playhead & marker via preview_state_get and timeline_inspect
    let check_resps = call_mcp(&[
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"preview_state_get","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_inspect","arguments":{"project":proj}}}),
    ]);
    let pv = parse_tool_payload(&check_resps[0]);
    assert_eq!(pv["revision"], 4);
    assert_eq!(pv["playhead_frame"], 75);
    assert_eq!(pv["last_updated_by"], "ui");
    let markers = pv["markers"].as_array().unwrap();
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[1]["author"], "human");
    assert_eq!(markers[1]["label"], "Human trim note");

    let insp = parse_tool_payload(&check_resps[1]);
    assert_eq!(insp["marker_count"], 2);
    assert_eq!(insp["markers"][1]["author"], "human");
}

#[test]
fn mcp_asr_autocut_split_variations_and_pack_install() {
    let dir = TempDir::new().unwrap();

    // 1. Synthesize multi-take WAV (3 distinct hits separated by 0.4s silence)
    let sr = 48_000_u32;
    let mut multi_samples = Vec::new();
    let silence_gap = vec![0_i16; (sr as f64 * 0.4) as usize];
    for freq in [220.0_f64, 440.0, 660.0] {
        multi_samples.extend_from_slice(&silence_gap);
        let hit_len = (sr as f64 * 0.5) as usize;
        for i in 0..hit_len {
            let t = i as f64 / sr as f64;
            let env = (1.0 - (i as f64 / hit_len as f64)).max(0.1);
            let s = ((2.0 * std::f64::consts::PI * freq * t).sin() * 0.35 * env * 32767.0) as i16;
            multi_samples.push(s);
        }
    }
    multi_samples.extend_from_slice(&silence_gap);
    let multi_wav = dir.path().join("multi_hits.wav");
    write_pcm16_wav(&multi_wav, sr, &multi_samples);

    let split_out = dir.path().join("split_out");

    // 2. Synthesize 2-scene video with silence gap for ASR + silence/scene detection + auto-cut
    let demo_mp4 = dir.path().join("two_scenes.mp4");
    synth_two_scene_video_with_silence_gaps(&demo_mp4);

    let project_path = dir.path().join("autocut.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    // 3. Prepare local CC0 pack & disallowed proprietary pack
    let cc0_pack_src = dir.path().join("cc0_pack_src");
    fs::create_dir_all(&cc0_pack_src).unwrap();
    fs::write(
        cc0_pack_src.join("pack.toml"),
        r#"
id = "mcp-cc0-test"
name = "MCP CC0 Test Pack"
version = "0.1.0"
license = "cc0"
author = "KumoPixel"
"#,
    )
    .unwrap();
    write_pcm16_wav(&cc0_pack_src.join("sfx_hit.wav"), 48_000, &vec![2000; 2400]);

    let prop_pack_src = dir.path().join("prop_pack_src");
    fs::create_dir_all(&prop_pack_src).unwrap();
    fs::write(
        prop_pack_src.join("pack.toml"),
        r#"
id = "prop-blocked"
name = "Blocked Pack"
version = "0.1.0"
license = "proprietary-no-ai-train"
redistribute_allowed = false
"#,
    )
    .unwrap();

    let packs_dest = dir.path().join("installed_packs");
    let catalog_path = dir.path().join("catalog.json");

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"autocut_demo"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"asr_transcribe","arguments":{"media":demo_mp4.to_string_lossy(),"backend":"mock","apply_to_project":proj}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"media_detect_silence","arguments":{"media":demo_mp4.to_string_lossy(),"noise_db":-35.0,"min_silence_sec":0.35,"keep_padding_sec":0.05}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"media_detect_scenes","arguments":{"media":demo_mp4.to_string_lossy(),"threshold":0.25}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_auto_cut","arguments":{"project":proj,"media":demo_mp4.to_string_lossy(),"mode":"scenes","scene_threshold":0.25}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"asset_split_variations","arguments":{"path":multi_wav.to_string_lossy(),"out_dir":split_out.to_string_lossy(),"prefix":"slap"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"pack_install","arguments":{"source":cc0_pack_src.to_string_lossy(),"dest_dir":packs_dest.to_string_lossy(),"catalog":catalog_path.to_string_lossy(),"tier":"core"}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"pack_install","arguments":{"source":prop_pack_src.to_string_lossy(),"dest_dir":packs_dest.to_string_lossy()}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"preview_state_get","arguments":{"project":proj}}}),
    ];

    let resps = call_mcp(&reqs);

    // asr_transcribe (mock + apply_to_project)
    let asr = parse_tool_payload(&resps[1]);
    assert_eq!(asr["backend"], "mock");
    assert!(!asr["segments"].as_array().unwrap().is_empty());
    assert!(!asr["applied_subtitle_ids"].as_array().unwrap().is_empty());

    // media_detect_silence
    let sil = parse_tool_payload(&resps[2]);
    assert!(
        sil["speech_segments"].as_array().unwrap().len() >= 2,
        "expected >=2 speech segments: {sil}"
    );

    // media_detect_scenes
    let scenes = parse_tool_payload(&resps[3]);
    assert!(
        !scenes["cuts_sec"].as_array().unwrap().is_empty(),
        "expected scene cut between red and blue: {scenes}"
    );
    assert!(scenes["segments"].as_array().unwrap().len() >= 2);

    // timeline_auto_cut
    let autocut = parse_tool_payload(&resps[4]);
    assert_eq!(autocut["mode"], "scenes");
    assert!(autocut["added_ids"].as_array().unwrap().len() >= 2);
    assert!(autocut["timeline"]["video_clip_count"].as_u64().unwrap() >= 2);

    // asset_split_variations
    let split = parse_tool_payload(&resps[5]);
    let vars = split["variations"].as_array().unwrap();
    assert_eq!(vars.len(), 3, "expected 3 split variations: {split}");
    for v in vars {
        let lufs = v["lufs_integrated"].as_f64().unwrap();
        assert!(
            (-15.5..=-12.5).contains(&lufs),
            "expected -14 +/- 1.5 LUFS, got {lufs}"
        );
        assert!(v["hit_point_sec"].as_f64().unwrap() > 0.0);
    }

    // pack_install CC0 succeeds
    let installed = parse_tool_payload(&resps[6]);
    assert_eq!(installed["pack_id"], "mcp-cc0-test");
    assert_eq!(installed["imported_count"], 1);
    assert!(packs_dest.join("mcp-cc0-test").join("pack.toml").is_file());

    // pack_install proprietary is rejected
    assert_eq!(resps[7]["result"]["isError"], true);
    assert!(!packs_dest.join("prop-blocked").exists());

    // preview_state_get reflects mutations from asr apply_to_project + timeline_auto_cut (revision == 2)
    let pv = parse_tool_payload(&resps[8]);
    assert_eq!(pv["revision"], 2);
}

#[test]
fn v2066_lcut_readability_and_safe_zone_roundtrip() {
    let dir = TempDir::new().unwrap();
    let c1 = dir.path().join("c1.mp4");
    let c2 = dir.path().join("c2.mp4");
    for (p, col) in [(&c1, "0xf0f0f0"), (&c2, "0x18202c")] {
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={col}:size=360x640:r=24:d=5.0"),
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:d=5.0",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                &p.to_string_lossy(),
            ])
            .output()
            .expect("ffmpeg synth");
        assert!(status.status.success());
    }
    let project_path = dir.path().join("v2066_pod.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2066_pod","preset":"short-drama-9x16"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":c1.to_string_lossy(),"in_sec":0.5,"out_sec":4.0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":c2.to_string_lossy(),"in_sec":0.5,"out_sec":4.0}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":0.2,"end_sec":3.0,"text":"高光背景测试"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_add_vector","arguments":{"project":proj,"start_sec":0.2,"end_sec":4.0,"x":0.92,"y":0.90,"kind":"stat_callout","value":"SAFE","label":"ZONE"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_smart_transitions","arguments":{"project":proj,"genre":"podcast-clip","max_transitions":4,"l_cuts":true,"l_cut_sec":0.45}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"audit_subtitle_readability","arguments":{"project":proj,"max_samples":4}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"timeline_fix_safe_zones","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"audit_subtitle_readability","arguments":{"project":proj,"max_samples":4}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(5) {
        parse_tool_payload(r);
    }
    let tr = parse_tool_payload(&resps[5]);
    assert_eq!(tr["transitions_added"], 1, "{tr}");
    assert_eq!(tr["l_cuts_applied"], 1, "{tr}");
    assert!(
        (tr["l_cut_sec"].as_f64().unwrap() - 0.45).abs() < 1e-3,
        "{tr}"
    );

    let rd_before = parse_tool_payload(&resps[6]);
    assert!(
        rd_before["bright_count"].as_u64().unwrap() >= 1,
        "{rd_before}"
    );
    assert!(
        !rd_before["vertical_safe_zone_warnings"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{rd_before}"
    );

    let fix = parse_tool_payload(&resps[7]);
    assert!(fix["safe_zone_moved"].as_u64().unwrap() >= 1, "{fix}");

    let rd_after = parse_tool_payload(&resps[8]);
    assert!(
        rd_after["vertical_safe_zone_warnings"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{rd_after}"
    );
}

#[test]
fn v2070_retention_pacing_and_pattern_interrupts_roundtrip() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("static7.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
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
            &clip.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg synth");
    assert!(status.status.success());

    let project_path = dir.path().join("v2070_pace.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2070_pace","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":0.0,"out_sec":7.0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"audit_retention_pacing","arguments":{"project":proj,"max_hold_sec":4.5}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_pattern_interrupts","arguments":{"project":proj,"genre":"explainer"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"audit_retention_pacing","arguments":{"project":proj,"max_hold_sec":4.5}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(2) {
        parse_tool_payload(r);
    }
    let before = parse_tool_payload(&resps[2]);
    assert!(
        !before["drop_off_risks"].as_array().unwrap().is_empty(),
        "{before}"
    );
    let inj = parse_tool_payload(&resps[3]);
    assert_eq!(inj["interrupts_added"], 1, "{inj}");
    let after = parse_tool_payload(&resps[4]);
    assert!(
        after["drop_off_risks"].as_array().unwrap().is_empty(),
        "{after}"
    );
    assert!(
        after["retention_score_0_100"].as_u64().unwrap()
            > before["retention_score_0_100"].as_u64().unwrap(),
        "before={before} after={after}"
    );
}

#[test]
fn v2074_cold_open_hook_and_audio_mix_balance_roundtrip() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src12.mp4");
    let bgm = dir.path().join("bgm.wav");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1d2633:size=320x180:r=24:d=12.0",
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
            &clip.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg synth");
    assert!(status.status.success());
    write_pcm16_wav(&bgm, 16000, &vec![4000_i16; 16000 * 6]);

    let project_path = dir.path().join("v2074.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2074","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":0.0,"out_sec":6.0,"volume":1.0,"mute":false}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"audit_retention_pacing","arguments":{"project":proj,"max_hold_sec":4.5}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_build_cold_open_hook","arguments":{"project":proj,"hook_sec":2.0,"teaser_text":"HOOK"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"audit_retention_pacing","arguments":{"project":proj,"max_hold_sec":4.5}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_add_bgm","arguments":{"project":proj,"source":bgm.to_string_lossy(),"start_sec":0.0,"volume_db":-8.0}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"audit_audio_mix_balance","arguments":{"project":proj,"genre":"explainer"}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"timeline_add_ducking","arguments":{"project":proj,"target_bgm_id":"bgm1","threshold_db":-26.0,"ratio":4.5,"duck_depth_db":-16.0}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"audit_audio_mix_balance","arguments":{"project":proj,"genre":"explainer"}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(2) {
        parse_tool_payload(r);
    }
    let pace_before = parse_tool_payload(&resps[2]);
    assert_eq!(pace_before["hook_ready"], false, "{pace_before}");
    let hook = parse_tool_payload(&resps[3]);
    assert_eq!(hook["applied"], true, "{hook}");
    let pace_after = parse_tool_payload(&resps[4]);
    assert_eq!(pace_after["hook_ready"], true, "{pace_after}");
    parse_tool_payload(&resps[5]);
    let mix_before = parse_tool_payload(&resps[6]);
    assert!(
        mix_before["mix_score_0_100"].as_u64().unwrap() < 90,
        "{mix_before}"
    );
    parse_tool_payload(&resps[7]);
    let mix_after = parse_tool_payload(&resps[8]);
    assert_eq!(mix_after["mix_score_0_100"], 100, "{mix_after}");
}

#[test]
fn v2078_auto_balance_mix_and_dialogue_j_cuts_roundtrip() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src12.mp4");
    let bgm = dir.path().join("bgm.wav");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x1d2633:size=320x180:r=24:d=12.0",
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
            &clip.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg synth");
    assert!(status.status.success());
    write_pcm16_wav(&bgm, 16000, &vec![4000_i16; 16000 * 6]);

    let project_path = dir.path().join("v2078.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2078","preset":"short-drama-9x16"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":0.0,"out_sec":4.0,"volume":1.0,"mute":false}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":1.5,"out_sec":5.5,"volume":1.0,"mute":false}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_bgm","arguments":{"project":proj,"source":bgm.to_string_lossy(),"start_sec":0.0,"volume_db":-6.0}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_auto_balance_mix","arguments":{"project":proj,"genre":"short-drama"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_apply_j_cuts","arguments":{"project":proj,"genre":"short-drama"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"audit_retention_pacing","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(4) {
        parse_tool_payload(r);
    }
    let mix = parse_tool_payload(&resps[4]);
    assert_eq!(mix["after_score"], 100, "{mix}");
    assert!(mix["before_score"].as_u64().unwrap() < 90, "{mix}");
    let jc = parse_tool_payload(&resps[5]);
    assert_eq!(jc["j_cuts_applied"], 1, "{jc}");
    let pace = parse_tool_payload(&resps[6]);
    assert!(pace["jl_cut_ratio"].as_f64().unwrap() > 0.0, "{pace}");
}

#[test]
fn v2082_mcp_snap_dialogue_cuts_and_music_breath() {
    let dir = TempDir::new().unwrap();
    let talk = dir.path().join("talk_bursts.mp4");
    let status = Command::new("ffmpeg")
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
    assert!(status.status.success());

    let bgm = dir.path().join("bgm.wav");
    write_pcm16_wav(&bgm, 16000, &vec![3000_i16; 16000 * 8]);

    let project_path = dir.path().join("v2082.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2082","preset":"short-drama-9x16"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":talk.to_string_lossy(),"in_sec":2.7,"out_sec":5.1,"volume":1.0,"mute":false}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":talk.to_string_lossy(),"in_sec":5.6,"out_sec":8.2,"volume":1.0,"mute":false}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_bgm","arguments":{"project":proj,"source":bgm.to_string_lossy(),"start_sec":0.0,"volume_db":-12.0}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_snap_dialogue_cuts","arguments":{"project":proj,"noise_db":-34.0,"min_silence_sec":0.18,"max_shift_sec":0.90}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_snap_dialogue_cuts","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_inject_music_breath","arguments":{"project":proj,"breath_sec":0.45,"drop_db":-26.0,"max_drops":2}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"timeline_inject_music_breath","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(4) {
        parse_tool_payload(r);
    }
    let s1 = parse_tool_payload(&resps[4]);
    assert!(s1["clips_snapped"].as_u64().unwrap() >= 1, "{s1}");
    let s2 = parse_tool_payload(&resps[5]);
    assert_eq!(s2["clips_snapped"], 0, "{s2}");
    let m1 = parse_tool_payload(&resps[6]);
    assert!(m1["dropouts_added"].as_u64().unwrap() >= 1, "{m1}");
    let m2 = parse_tool_payload(&resps[7]);
    assert_eq!(m2["dropouts_added"], 0, "{m2}");
}

#[test]
fn v2086_mcp_emphasize_subtitles_and_riser_impacts() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src8.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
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
            &clip.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg synth");
    assert!(status.status.success());
    let sfx_dir = dir.path().join("riser_sfx");
    let project_path = dir.path().join("v2086.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2086","preset":"short-drama-9x16"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":0.0,"out_sec":4.0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":4.0,"out_sec":8.0}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":0.2,"end_sec":2.2,"text":"把判断力留给创作者","style":"punch"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_emphasize_subtitles","arguments":{"project":proj,"genre":"podcast-clip"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_emphasize_subtitles","arguments":{"project":proj,"genre":"podcast-clip"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_inject_riser_impacts","arguments":{"project":proj,"sfx_dir":sfx_dir.to_string_lossy(),"genre":"short-drama","max_combos":2}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"timeline_inject_riser_impacts","arguments":{"project":proj,"sfx_dir":sfx_dir.to_string_lossy(),"genre":"short-drama"}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(4) {
        parse_tool_payload(r);
    }
    let e1 = parse_tool_payload(&resps[4]);
    assert_eq!(e1["emphasized_count"], 1, "{e1}");
    let e2 = parse_tool_payload(&resps[5]);
    assert_eq!(e2["emphasized_count"], 0, "{e2}");
    let r1 = parse_tool_payload(&resps[6]);
    assert_eq!(r1["combos_added"], 1, "{r1}");
    let r2 = parse_tool_payload(&resps[7]);
    assert_eq!(r2["combos_added"], 0, "{r2}");
}

#[test]
fn v2090_mcp_climax_stings_and_speed_ramps() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src16.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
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
            &clip.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg synth");
    assert!(status.status.success());
    let bgm = dir.path().join("bgm.wav");
    write_pcm16_wav(&bgm, 16000, &vec![3000_i16; 16000 * 16]);
    let sfx_dir = dir.path().join("sting_sfx");
    let project_path = dir.path().join("v2090.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2090","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":0.0,"out_sec":4.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":4.0,"out_sec":8.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":8.0,"out_sec":12.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":12.0,"out_sec":16.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_add_bgm","arguments":{"project":proj,"source":bgm.to_string_lossy(),"start_sec":0.0,"volume_db":-12.0}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_inject_climax_stings","arguments":{"project":proj,"sfx_dir":sfx_dir.to_string_lossy(),"genre":"hype-montage","max_stings":2,"include_visual_fx":true}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"timeline_inject_climax_stings","arguments":{"project":proj,"sfx_dir":sfx_dir.to_string_lossy(),"genre":"hype-montage"}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"timeline_apply_speed_ramps","arguments":{"project":proj,"genre":"hype-montage","max_ramps":3}}}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"timeline_apply_speed_ramps","arguments":{"project":proj,"genre":"hype-montage"}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(6) {
        parse_tool_payload(r);
    }
    let s1 = parse_tool_payload(&resps[6]);
    assert!(s1["stings_added"].as_u64().unwrap() >= 1, "{s1}");
    let s2 = parse_tool_payload(&resps[7]);
    assert_eq!(s2["stings_added"], 0, "{s2}");
    let r1 = parse_tool_payload(&resps[8]);
    assert!(r1["ramps_applied"].as_u64().unwrap() >= 2, "{r1}");
    let r2 = parse_tool_payload(&resps[9]);
    assert_eq!(r2["ramps_applied"], 0, "{r2}");
}

#[test]
fn v2094_mcp_vector_sfx_and_pacing_curve() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src16.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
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
            &clip.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg synth");
    assert!(status.status.success());
    let sfx_dir = dir.path().join("vsfx");
    let project_path = dir.path().join("v2094.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2094","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":0.0,"out_sec":4.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":4.0,"out_sec":8.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":8.0,"out_sec":12.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":12.0,"out_sec":16.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_add_vector","arguments":{"project":proj,"kind":"lower_third","start_sec":0.5,"end_sec":3.5,"x":0.2,"y":0.2,"title":"Tokyo","subtitle":"Act 1","accent_color":"#F59E0B"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_spot_vector_sfx","arguments":{"project":proj,"sfx_dir":sfx_dir.to_string_lossy(),"min_spacing_sec":0.8}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"timeline_spot_vector_sfx","arguments":{"project":proj,"sfx_dir":sfx_dir.to_string_lossy()}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"timeline_shape_pacing_curve","arguments":{"project":proj,"curve":"wave"}}}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"timeline_shape_pacing_curve","arguments":{"project":proj,"curve":"wave"}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(6) {
        parse_tool_payload(r);
    }
    let v1 = parse_tool_payload(&resps[6]);
    assert_eq!(v1["sfx_added"], 1, "{v1}");
    let v2 = parse_tool_payload(&resps[7]);
    assert_eq!(v2["sfx_added"], 0, "{v2}");
    let p1 = parse_tool_payload(&resps[8]);
    assert_eq!(p1["already_applied"], false, "{p1}");
    assert!(p1["clips_adjusted"].as_u64().unwrap() >= 2, "{p1}");
    let p2 = parse_tool_payload(&resps[9]);
    assert_eq!(p2["already_applied"], true, "{p2}");
    assert_eq!(p2["clips_adjusted"], 0, "{p2}");
}

#[test]
fn v2098_mcp_master_finish_and_publish_ready() {
    let dir = TempDir::new().unwrap();
    let clip = dir.path().join("src16.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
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
            &clip.to_string_lossy(),
        ])
        .output()
        .expect("ffmpeg synth");
    assert!(status.status.success());
    let sfx_dir = dir.path().join("msfx");
    let project_path = dir.path().join("v2098.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2098","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":0.0,"out_sec":4.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":4.0,"out_sec":8.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":8.0,"out_sec":12.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip.to_string_lossy(),"in_sec":12.0,"out_sec":16.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_add_vector","arguments":{"project":proj,"kind":"lower_third","start_sec":0.5,"end_sec":3.5,"x":0.2,"y":0.2,"title":"Tokyo","subtitle":"Act 1","accent_color":"#F59E0B"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"director_master_finish","arguments":{"project":proj,"sfx_dir":sfx_dir.to_string_lossy(),"genre":"hype_montage"}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"director_master_finish","arguments":{"project":proj,"sfx_dir":sfx_dir.to_string_lossy(),"genre":"hype_montage"}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"audit_publish_readiness","arguments":{"project":proj,"genre":"hype_montage"}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(6) {
        parse_tool_payload(r);
    }
    let m1 = parse_tool_payload(&resps[6]);
    assert_eq!(m1["after_gate_score"], 100, "{m1}");
    assert_eq!(m1["after_mix_score"], 100, "{m1}");
    assert!(m1["vector_sfx_added"].as_u64().unwrap() >= 1, "{m1}");
    let m2 = parse_tool_payload(&resps[7]);
    assert_eq!(m2["vector_sfx_added"], 0, "{m2}");
    assert_eq!(m2["climax_stings_added"], 0, "{m2}");
    let pr = parse_tool_payload(&resps[8]);
    assert_eq!(pr["grade"], "S", "{pr}");
    assert_eq!(pr["publish_ready"], true, "{pr}");
    assert_eq!(pr["overall_score_0_100"], 100, "{pr}");
}

#[test]
fn v2102_mcp_snap_overlays_and_polish_subtitles() {
    let dir = TempDir::new().unwrap();
    let clip0 = dir.path().join("c0.mp4");
    let clip1 = dir.path().join("c1.mp4");
    for (p, col) in [(&clip0, "0x1d2633"), (&clip1, "0x33221d")] {
        let status = Command::new("ffmpeg")
            .args([
                "-y",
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
                &p.to_string_lossy(),
            ])
            .output()
            .expect("ffmpeg synth");
        assert!(status.status.success());
    }
    let project_path = dir.path().join("v2102.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2102","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip0.to_string_lossy(),"in_sec":0.0,"out_sec":4.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":clip1.to_string_lossy(),"in_sec":0.0,"out_sec":4.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_vector","arguments":{"project":proj,"kind":"info_card","start_sec":1.0,"end_sec":5.2,"x":0.25,"y":0.25,"heading":"Key","body":"Trim"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":0.5,"end_sec":2.5,"text":"這口關"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_snap_overlays_to_cuts","arguments":{"project":proj,"max_snap_sec":2.6}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_snap_overlays_to_cuts","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"timeline_polish_subtitles","arguments":{"project":proj,"replacements":["这口关=这口棺"],"align_to_speech":false}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(5) {
        parse_tool_payload(r);
    }
    let sn1 = parse_tool_payload(&resps[5]);
    assert_eq!(sn1["overlays_snapped"], 1, "{sn1}");
    let sn2 = parse_tool_payload(&resps[6]);
    assert_eq!(sn2["overlays_snapped"], 0, "{sn2}");
    let ps = parse_tool_payload(&resps[7]);
    assert_eq!(ps["text_cleaned"], 1, "{ps}");
    assert_eq!(ps["glossary_replacements"], 1, "{ps}");
    assert_eq!(ps["items"][0]["new_text"], "这口棺", "{ps}");
}

#[test]
fn v2106_mcp_smooth_seams_and_delivery_pack() {
    let dir = TempDir::new().unwrap();
    let bright = dir.path().join("bright.mp4");
    let dark = dir.path().join("dark.mp4");
    for (p, col) in [(&bright, "0xE8EEF5"), (&dark, "0x0A1018")] {
        let status = Command::new("ffmpeg")
            .args([
                "-y",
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
                &p.to_string_lossy(),
            ])
            .output()
            .expect("ffmpeg synth");
        assert!(status.status.success());
    }
    let project_path = dir.path().join("v2106.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let pack_dir = dir.path().join("pack");

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2106","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":bright.to_string_lossy(),"in_sec":0.5,"out_sec":3.5,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":dark.to_string_lossy(),"in_sec":0.5,"out_sec":3.5,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_smooth_cut_seams","arguments":{"project":proj,"genre":"documentary","min_delta_y":45.0}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_smooth_cut_seams","arguments":{"project":proj,"genre":"documentary"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"director_build_delivery_pack","arguments":{"project":proj,"out_dir":pack_dir.to_string_lossy(),"genre":"documentary"}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(3) {
        parse_tool_payload(r);
    }
    let sm1 = parse_tool_payload(&resps[3]);
    assert_eq!(sm1["transitions_added"], 1, "{sm1}");
    let sm2 = parse_tool_payload(&resps[4]);
    assert_eq!(sm2["transitions_added"], 0, "{sm2}");
    let dp = parse_tool_payload(&resps[5]);
    assert!(pack_dir.join("delivery_manifest.json").exists(), "{dp}");
    assert!(pack_dir.join("thumbnail_poster.png").exists(), "{dp}");
}

#[test]
fn v2110_mcp_sync_broll_and_chapter_cards() {
    let dir = TempDir::new().unwrap();
    let train = dir.path().join("tokyo_yamanote.mp4");
    let ocean = dir.path().join("ocean_waves.mp4");
    let crowd = dir.path().join("carnival_crowd.mp4");
    for (p, col) in [
        (&train, "0x336699"),
        (&ocean, "0x114466"),
        (&crowd, "0x993333"),
    ] {
        let status = Command::new("ffmpeg")
            .args([
                "-y",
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
                &p.to_string_lossy(),
            ])
            .output()
            .expect("ffmpeg synth");
        assert!(status.status.success());
    }
    let project_path = dir.path().join("v2110.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2110","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":ocean.to_string_lossy(),"in_sec":0.0,"out_sec":3.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":crowd.to_string_lossy(),"in_sec":0.0,"out_sec":3.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":train.to_string_lossy(),"in_sec":0.0,"out_sec":3.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":0.0,"end_sec":3.0,"text":"清晨抵达东京山手线"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":3.0,"end_sec":6.0,"text":"午后听着海岸线涨潮"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":6.0,"end_sec":9.0,"text":"最后在人群与鼓点里收尾"}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"timeline_sync_broll_to_vo","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"timeline_sync_broll_to_vo","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"timeline_build_chapter_cards","arguments":{"project":proj,"chapters":"抵达东京\n海岸停留；狂欢落幕","progress_bar":true}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(7) {
        parse_tool_payload(r);
    }
    let sb1 = parse_tool_payload(&resps[7]);
    assert_eq!(sb1["clauses_analyzed"], 3, "{sb1}");
    assert!(sb1["clips_realigned"].as_u64().unwrap() >= 2, "{sb1}");
    let sb2 = parse_tool_payload(&resps[8]);
    assert_eq!(sb2["clips_realigned"], 0, "{sb2}");
    let cc = parse_tool_payload(&resps[9]);
    assert_eq!(cc["chapter_bars_written"], 3, "{cc}");
    assert_eq!(cc["progress_bar_added"], true, "{cc}");
}

#[test]
fn v2114_mcp_story_coherence_and_end_card() {
    let dir = TempDir::new().unwrap();
    let train = dir.path().join("tokyo_yamanote.mp4");
    let ocean = dir.path().join("ocean_waves.mp4");
    for (p, col) in [(&train, "0x336699"), (&ocean, "0x114466")] {
        let status = Command::new("ffmpeg")
            .args([
                "-y",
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
                &p.to_string_lossy(),
            ])
            .output()
            .expect("ffmpeg synth");
        assert!(status.status.success());
    }
    let project_path = dir.path().join("v2114.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2114","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":ocean.to_string_lossy(),"in_sec":0.0,"out_sec":3.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":train.to_string_lossy(),"in_sec":0.0,"out_sec":3.0,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":0.0,"end_sec":3.0,"text":"清晨抵达东京山手线"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":3.0,"end_sec":6.0,"text":"午后听着海岸线涨潮"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"audit_story_coherence","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_sync_broll_to_vo","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"audit_story_coherence","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"timeline_apply_end_card","arguments":{"project":proj,"headline":"记录每一次出发","duration_sec":2.2}}}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"timeline_apply_end_card","arguments":{"project":proj,"headline":"再出发","duration_sec":2.0}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(5) {
        parse_tool_payload(r);
    }
    let bad = parse_tool_payload(&resps[5]);
    assert_eq!(bad["mismatches"].as_array().unwrap().len(), 2, "{bad}");
    parse_tool_payload(&resps[6]);
    let good = parse_tool_payload(&resps[7]);
    assert_eq!(good["story_score_0_100"], 100, "{good}");
    let ec1 = parse_tool_payload(&resps[8]);
    assert_eq!(ec1["fade_out_added"], true, "{ec1}");
    let ec2 = parse_tool_payload(&resps[9]);
    assert_eq!(ec2["replaced_existing"], true, "{ec2}");
}

#[test]
fn v2118_mcp_balance_ambience_and_visual_overlay_audit() {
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

    let project_path = dir.path().join("v2118.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2118","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":train.to_string_lossy(),"in_sec":0.0,"out_sec":3.0,"volume":1.0,"mute":false}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":crowd.to_string_lossy(),"in_sec":0.0,"out_sec":3.2,"volume":1.0,"mute":false}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_audio_bed","arguments":{"project":proj,"source":vo_wav.to_string_lossy(),"kind":"voiceover","start_sec":0.0,"end_sec":5.8}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_balance_live_ambience","arguments":{"project":proj,"target_ambience_db":-24.0}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_balance_live_ambience","arguments":{"project":proj,"target_ambience_db":-24.0}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_add_vector","arguments":{"project":proj,"kind":"quote_card","start_sec":1.0,"end_sec":5.5,"x":0.5,"y":0.5,"quote":"克制留白","author":"KumoCut"}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"audit_visual_overlays","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"timeline_snap_overlays_to_cuts","arguments":{"project":proj,"max_snap_sec":3.2}}}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"audit_visual_overlays","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(4) {
        parse_tool_payload(r);
    }
    let bal1 = parse_tool_payload(&resps[4]);
    assert_eq!(bal1["clips_analyzed"], 2, "{bal1}");
    assert!(bal1["clips_leveled"].as_u64().unwrap() >= 1, "{bal1}");
    assert!(
        bal1["recommended_original_duck_db"].as_f64().unwrap() <= -13.5,
        "{bal1}"
    );
    let bal2 = parse_tool_payload(&resps[5]);
    assert_eq!(bal2["clips_leveled"], 0, "{bal2}");
    parse_tool_payload(&resps[6]);
    let ov_bad = parse_tool_payload(&resps[7]);
    assert_eq!(ov_bad["cross_cut_cards"], 1, "{ov_bad}");
    assert!(
        ov_bad["overlay_score_0_100"].as_u64().unwrap() < 100,
        "{ov_bad}"
    );
    parse_tool_payload(&resps[8]);
    let ov_ok = parse_tool_payload(&resps[9]);
    assert_eq!(ov_ok["cross_cut_cards"], 0, "{ov_ok}");
    assert_eq!(ov_ok["overlay_score_0_100"], 100, "{ov_ok}");
}

#[test]
fn v2122_mcp_subject_dodge_and_subtitle_phrasing() {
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

    let project_path = dir.path().join("v2122.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2122","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":busy_mp4.to_string_lossy(),"in_sec":0.0,"out_sec":2.8,"mute":true}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_vector","arguments":{"project":proj,"kind":"quote_card","start_sec":0.2,"end_sec":2.2,"x":0.5,"y":0.5,"quote":"克制留白","author":"KumoCut"}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_reposition_overlays_for_subject","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_reposition_overlays_for_subject","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":0.0,"end_sec":1.2,"text":"把巨大的火箭推向"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":1.25,"end_sec":2.4,"text":"发射台 用克制与耐心"}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":2.45,"end_sec":2.8,"text":"出发"}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"timeline_rebalance_subtitle_phrasing","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"timeline_rebalance_subtitle_phrasing","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    for idx in [0, 1, 2, 5, 6, 7] {
        parse_tool_payload(&resps[idx]);
    }
    let dg1 = parse_tool_payload(&resps[3]);
    assert_eq!(dg1["overlays_moved"], 1, "{dg1}");
    let dg2 = parse_tool_payload(&resps[4]);
    assert_eq!(dg2["overlays_moved"], 0, "{dg2}");
    let ph1 = parse_tool_payload(&resps[8]);
    assert!(ph1["dangling_splits_fixed"].as_u64().unwrap() >= 1, "{ph1}");
    assert!(ph1["orphan_cues_merged"].as_u64().unwrap() >= 1, "{ph1}");
    assert_eq!(ph1["phrasing_score_0_100"], 100, "{ph1}");
    let ph2 = parse_tool_payload(&resps[9]);
    assert_eq!(ph2["cues_rebalanced"], 0, "{ph2}");
}

#[test]
fn v2126_mcp_focal_ken_burns_and_audio_continuity() {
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

    let project_path = dir.path().join("v2126.timeline.json");
    let proj = project_path.to_string_lossy().to_string();

    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2126","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":right_mp4.to_string_lossy(),"in_sec":0.0,"out_sec":3.0,"volume":0.2,"mute":false}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":right_mp4.to_string_lossy(),"in_sec":0.0,"out_sec":3.0,"volume":1.0,"mute":false}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_bgm","arguments":{"project":proj,"source":bgm_wav.to_string_lossy(),"fade_in_sec":0.0,"fade_out_sec":0.0}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_apply_focal_ken_burns","arguments":{"project":proj,"max_zoom_scale":1.08}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_apply_focal_ken_burns","arguments":{"project":proj,"max_zoom_scale":1.08}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"audit_audio_continuity","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(4) {
        parse_tool_payload(r);
    }
    let kb1 = parse_tool_payload(&resps[4]);
    assert_eq!(kb1["clips_animated"], 2, "{kb1}");
    assert!(kb1["items"][0]["focal_x"].as_f64().unwrap() > 0.58, "{kb1}");
    let kb2 = parse_tool_payload(&resps[5]);
    assert_eq!(kb2["clips_animated"], 0, "{kb2}");
    let ac = parse_tool_payload(&resps[6]);
    assert!(ac["clip_gain_jumps"].as_u64().unwrap() >= 1, "{ac}");
    assert!(ac["bgm_fade_issues"].as_u64().unwrap() >= 1, "{ac}");
    assert!(ac["continuity_score_0_100"].as_u64().unwrap() < 90, "{ac}");
}

#[test]
fn mcp_v2130_framing_audit_and_closing_hero() {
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

    let project_path = dir.path().join("v2130.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2130","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":hero_mp4.to_string_lossy(),"in_sec":0.0,"out_sec":2.5}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":weak_mp4.to_string_lossy(),"in_sec":0.0,"out_sec":2.5}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"audit_clip_framing","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_upgrade_closing_hero","arguments":{"project":proj,"min_hold_sec":1.8}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_upgrade_closing_hero","arguments":{"project":proj,"min_hold_sec":1.8}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"audit_clip_framing","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(3) {
        parse_tool_payload(r);
    }
    let fr_before = parse_tool_payload(&resps[3]);
    assert_eq!(fr_before["weak_closing_shot"], true, "{fr_before}");
    let ch1 = parse_tool_payload(&resps[4]);
    assert_eq!(ch1["upgraded"], true, "{ch1}");
    let ch2 = parse_tool_payload(&resps[5]);
    assert_eq!(ch2["upgraded"], false, "{ch2}");
    let fr_after = parse_tool_payload(&resps[6]);
    assert_eq!(fr_after["weak_closing_shot"], false, "{fr_after}");
    assert_eq!(fr_after["framing_score_0_100"], 100, "{fr_after}");
}

#[test]
fn mcp_v2134_transition_harmony_and_rebalance() {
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

    let project_path = dir.path().join("v2134.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2134","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":warm_mp4.to_string_lossy(),"in_sec":0.0,"out_sec":3.5}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":sky_mp4.to_string_lossy(),"in_sec":0.0,"out_sec":3.5}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_transition","arguments":{"project":proj,"after_clip_index":0,"kind":"crossfade","duration_sec":0.45}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"audit_transition_harmony","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_rebalance_transitions","arguments":{"project":proj,"genre":"documentary"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_rebalance_transitions","arguments":{"project":proj,"genre":"documentary"}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"audit_transition_harmony","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(4) {
        parse_tool_payload(r);
    }
    let t_bad = parse_tool_payload(&resps[4]);
    assert!(t_bad["color_clash_count"].as_u64().unwrap() >= 1, "{t_bad}");
    let rb1 = parse_tool_payload(&resps[5]);
    assert!(
        rb1["upgraded_to_burn_black"].as_u64().unwrap() >= 1,
        "{rb1}"
    );
    assert_eq!(rb1["after_score_0_100"], 100, "{rb1}");
    let rb2 = parse_tool_payload(&resps[6]);
    assert_eq!(rb2["upgraded_to_burn_black"], 0, "{rb2}");
    let t_good = parse_tool_payload(&resps[7]);
    assert_eq!(t_good["harmony_score_0_100"], 100, "{t_good}");
}

#[test]
fn mcp_v2138_visual_pacing_and_outro_hold() {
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

    let project_path = dir.path().join("v2138.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2138","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":blue_mp4.to_string_lossy(),"in_sec":0.0,"out_sec":3.5}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":warm_mp4.to_string_lossy(),"in_sec":0.0,"out_sec":3.5}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_audio_bed","arguments":{"project":proj,"source":vo_wav.to_string_lossy(),"kind":"voiceover","start_sec":0.2,"end_sec":6.0}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"audit_visual_pacing","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_apply_outro_hold","arguments":{"project":proj,"extra_hold_sec":0.6,"fade_sec":1.1}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_apply_outro_hold","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"audit_visual_pacing","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(4) {
        parse_tool_payload(r);
    }
    let vp_bad = parse_tool_payload(&resps[4]);
    assert_eq!(vp_bad["abrupt_outro"], true, "{vp_bad}");
    let h1 = parse_tool_payload(&resps[5]);
    assert_eq!(h1["applied"], true, "{h1}");
    let h2 = parse_tool_payload(&resps[6]);
    assert_eq!(h2["applied"], false, "{h2}");
    let vp_good = parse_tool_payload(&resps[7]);
    assert_eq!(vp_good["abrupt_outro"], false, "{vp_good}");
    assert_eq!(vp_good["visual_pacing_score_0_100"], 100, "{vp_good}");
}

#[test]
fn mcp_v2142_audit_shot_boundaries_and_clean_boundaries() {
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

    let project_path = dir.path().join("v2142.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2142","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":split.to_string_lossy(),"in_sec":0.7,"out_sec":3.2}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"audit_shot_boundaries","arguments":{"project":proj,"threshold":0.24}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_clean_shot_boundaries","arguments":{"project":proj,"threshold":0.24}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_clean_shot_boundaries","arguments":{"project":proj,"threshold":0.24}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"audit_shot_boundaries","arguments":{"project":proj,"threshold":0.24}}}),
    ];
    let resps = call_mcp(&reqs);
    parse_tool_payload(&resps[0]);
    parse_tool_payload(&resps[1]);
    let b1 = parse_tool_payload(&resps[2]);
    assert_eq!(b1["flash_head_count"], 1, "{b1}");
    assert_eq!(b1["boundary_score_0_100"], 85, "{b1}");
    let c1 = parse_tool_payload(&resps[3]);
    assert_eq!(c1["clips_slipped"], 1, "{c1}");
    assert_eq!(c1["after_score_0_100"], 100, "{c1}");
    let c2 = parse_tool_payload(&resps[4]);
    assert_eq!(c2["clips_slipped"], 0, "{c2}");
    let b2 = parse_tool_payload(&resps[5]);
    assert_eq!(b2["boundary_score_0_100"], 100, "{b2}");
}

#[test]
fn mcp_v2146_audit_color_and_match_color() {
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

    let project_path = dir.path().join("v2146.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2146","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":muted.to_string_lossy(),"in_sec":0.0,"out_sec":2.0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":cyan.to_string_lossy(),"in_sec":0.0,"out_sec":2.0}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":noir.to_string_lossy(),"in_sec":0.0,"out_sec":2.0}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"audit_color_consistency","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_match_shot_color","arguments":{"project":proj,"strength":0.65}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"timeline_match_shot_color","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    for r in resps.iter().take(4) {
        parse_tool_payload(r);
    }
    let bad = parse_tool_payload(&resps[4]);
    assert!(bad["color_score_0_100"].as_u64().unwrap() < 80, "{bad}");
    let m1 = parse_tool_payload(&resps[5]);
    assert!(m1["clips_adjusted"].as_u64().unwrap() >= 1, "{m1}");
    assert_eq!(m1["after_score_0_100"], 100, "{m1}");
    let m2 = parse_tool_payload(&resps[6]);
    assert_eq!(m2["clips_adjusted"], 0, "{m2}");
}

#[test]
fn v2150_baked_text_audit_and_clean_mcp() {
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

    let project_path = dir.path().join("v2150.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2150","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":baked.to_string_lossy(),"in_sec":0.0,"out_sec":2.2}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"audit_baked_text_collisions","arguments":{"project":proj,"samples_per_clip":3}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_clean_baked_text","arguments":{"project":proj,"samples_per_clip":3}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_clean_baked_text","arguments":{"project":proj,"samples_per_clip":3}}}),
    ];
    let resps = call_mcp(&reqs);
    parse_tool_payload(&resps[0]);
    parse_tool_payload(&resps[1]);
    let bad = parse_tool_payload(&resps[2]);
    assert_eq!(bad["baked_text_clips"], 1, "{bad}");
    assert_eq!(bad["baked_text_score_0_100"], 85, "{bad}");
    let c1 = parse_tool_payload(&resps[3]);
    assert_eq!(c1["clips_cleaned"], 1, "{c1}");
    assert_eq!(c1["after_score_0_100"], 100, "{c1}");
    let c2 = parse_tool_payload(&resps[4]);
    assert_eq!(c2["clips_cleaned"], 0, "{c2}");
}

#[test]
fn v2154_eyetrace_audit_and_optimize_mcp() {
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

    let project_path = dir.path().join("v2154.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2154","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":obstr.to_string_lossy(),"in_sec":0.0,"out_sec":2.0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"audit_eyetrace_framing","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_optimize_eyetrace","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_optimize_eyetrace","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    parse_tool_payload(&resps[0]);
    parse_tool_payload(&resps[1]);
    let bad = parse_tool_payload(&resps[2]);
    assert_eq!(bad["opening_foreground_blocks"], 1, "{bad}");
    assert_eq!(bad["eyetrace_score_0_100"], 85, "{bad}");
    let o1 = parse_tool_payload(&resps[3]);
    assert_eq!(o1["openings_cleared"], 1, "{o1}");
    assert_eq!(o1["after_score_0_100"], 100, "{o1}");
    let o2 = parse_tool_payload(&resps[4]);
    assert_eq!(o2["clips_optimized"], 0, "{o2}");
}

#[test]
fn mcp_v2158_subtitle_hygiene_tools() {
    let dir = TempDir::new().unwrap();
    let bright = dir.path().join("bright_mcp_v2158.mp4");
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

    let project_path = dir.path().join("v2158.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2158","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":bright.to_string_lossy(),"in_sec":0.0,"out_sec":2.0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_subtitle","arguments":{"project":proj,"start_sec":0.1,"end_sec":1.9,"text":"(拍摄)明亮测试","style":"default","position":"bottom"}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"audit_subtitle_hygiene","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_heal_subtitles","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_heal_subtitles","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    parse_tool_payload(&resps[0]);
    parse_tool_payload(&resps[1]);
    parse_tool_payload(&resps[2]);
    let bad = parse_tool_payload(&resps[3]);
    assert_eq!(bad["asr_noise_count"], 1, "{bad}");
    assert_eq!(bad["unscrimmed_glare_count"], 1, "{bad}");
    assert_eq!(bad["hygiene_score_0_100"], 70, "{bad}");
    let h1 = parse_tool_payload(&resps[4]);
    assert_eq!(h1["texts_cleaned"], 1, "{h1}");
    assert_eq!(h1["scrim_enabled"], true, "{h1}");
    assert_eq!(h1["after_score_0_100"], 100, "{h1}");
    let h2 = parse_tool_payload(&resps[5]);
    assert_eq!(h2["texts_cleaned"], 0, "{h2}");
    assert_eq!(h2["scrim_enabled"], false, "{h2}");
}

#[test]
fn mcp_v2162_blank_frames_tools() {
    let dir = TempDir::new().unwrap();
    let slate = dir.path().join("slate_mcp_v2162.mp4");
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

    let project_path = dir.path().join("v2162.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2162","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":slate.to_string_lossy(),"in_sec":0.0,"out_sec":2.0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":slate.to_string_lossy(),"in_sec":3.2,"out_sec":5.8}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"audit_blank_frames","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_clean_blank_frames","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_clean_blank_frames","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    parse_tool_payload(&resps[0]);
    parse_tool_payload(&resps[1]);
    parse_tool_payload(&resps[2]);
    let bad = parse_tool_payload(&resps[3]);
    assert_eq!(bad["dead_black_clips"], 1, "{bad}");
    assert_eq!(bad["blank_frame_score_0_100"], 75, "{bad}");
    let c1 = parse_tool_payload(&resps[4]);
    assert_eq!(c1["after_score_0_100"], 100, "{c1}");
    let c2 = parse_tool_payload(&resps[5]);
    assert_eq!(
        c2["clips_trimmed"].as_u64().unwrap()
            + c2["clips_relocated"].as_u64().unwrap()
            + c2["clips_removed"].as_u64().unwrap(),
        0,
        "{c2}"
    );
}

#[test]
fn v2167_mcp_audit_and_clean_speech_cuts() {
    let dir = TempDir::new().unwrap();
    let burst_mp4 = dir.path().join("burst_mcp_v2167.mp4");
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

    let project_path = dir.path().join("v2167.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2167","preset":"landscape-16x9"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":burst_mp4.to_string_lossy(),"in_sec":1.1,"out_sec":5.0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"audit_speech_cuts","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_clean_speech_cuts","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_clean_speech_cuts","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    parse_tool_payload(&resps[0]);
    parse_tool_payload(&resps[1]);
    let bad = parse_tool_payload(&resps[2]);
    assert_eq!(bad["truncated_heads"], 1, "{bad}");
    assert_eq!(bad["abrupt_outro"], true, "{bad}");
    assert_eq!(bad["speech_cut_score_0_100"], 65, "{bad}");
    let c1 = parse_tool_payload(&resps[3]);
    assert_eq!(c1["after_score_0_100"], 100, "{c1}");
    let c2 = parse_tool_payload(&resps[4]);
    assert_eq!(
        c2["heads_cleaned"].as_u64().unwrap()
            + c2["tails_cleaned"].as_u64().unwrap()
            + c2["outro_cleaned"].as_u64().unwrap(),
        0,
        "{c2}"
    );
}

#[test]
fn v2172_mcp_audit_and_fix_title_framing() {
    let dir = TempDir::new().unwrap();
    let title_mp4 = dir.path().join("wide_title_mcp_v2172.mp4");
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

    let project_path = dir.path().join("v2172.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2172","preset":"short-drama-9x16"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":title_mp4.to_string_lossy(),"in_sec":0.0,"out_sec":2.0,"fit_mode":"cover"}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"audit_title_framing","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"timeline_fix_title_framing","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_fix_title_framing","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    parse_tool_payload(&resps[0]);
    parse_tool_payload(&resps[1]);
    let bad = parse_tool_payload(&resps[2]);
    assert_eq!(bad["clipped_title_count"], 1, "{bad}");
    assert_eq!(bad["title_framing_score_0_100"], 80, "{bad}");
    let f1 = parse_tool_payload(&resps[3]);
    assert_eq!(f1["clips_fixed"], 1, "{f1}");
    assert_eq!(f1["after_score_0_100"], 100, "{f1}");
    let f2 = parse_tool_payload(&resps[4]);
    assert_eq!(f2["clips_fixed"], 0, "{f2}");
    assert_eq!(f2["after_score_0_100"], 100, "{f2}");
}

#[test]
fn v2176_mcp_audit_and_clean_dialogue_overlaps() {
    let dir = TempDir::new().unwrap();
    let speech_a = dir.path().join("speech_a_mcp_v2176.mp4");
    let speech_b = dir.path().join("speech_b_mcp_v2176.mp4");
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

    let project_path = dir.path().join("v2176.timeline.json");
    let proj = project_path.to_string_lossy().to_string();
    let init = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project_init","arguments":{"project":proj,"name":"v2176","preset":"short-drama-9x16"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":speech_a.to_string_lossy(),"in_sec":0.2,"out_sec":3.2}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"timeline_add_clip","arguments":{"project":proj,"source":speech_b.to_string_lossy(),"in_sec":1.4,"out_sec":3.8}}}),
    ];
    let ir = call_mcp(&init);
    for r in &ir {
        parse_tool_payload(r);
    }
    let mut raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).unwrap()).unwrap();
    raw["video_track"][1]["audio_lead_sec"] = serde_json::json!(0.40);
    std::fs::write(&project_path, serde_json::to_string_pretty(&raw).unwrap()).unwrap();

    let reqs = [
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"audit_dialogue_overlaps","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"timeline_clean_dialogue_overlaps","arguments":{"project":proj}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"timeline_clean_dialogue_overlaps","arguments":{"project":proj}}}),
    ];
    let resps = call_mcp(&reqs);
    let bad = parse_tool_payload(&resps[0]);
    assert_eq!(bad["j_cut_clashes"], 1, "{bad}");
    assert_eq!(bad["overlap_score_0_100"], 80, "{bad}");
    let c1 = parse_tool_payload(&resps[1]);
    assert_eq!(c1["j_cuts_trimmed"], 1, "{c1}");
    assert_eq!(c1["after_score_0_100"], 100, "{c1}");
    let c2 = parse_tool_payload(&resps[2]);
    assert_eq!(
        c2["j_cuts_trimmed"].as_u64().unwrap() + c2["l_cuts_trimmed"].as_u64().unwrap(),
        0,
        "{c2}"
    );
}
