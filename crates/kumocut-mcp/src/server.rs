use std::io::{self, BufRead, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use tempfile::TempDir;

use kumocut_assets::{
    AssetCatalog, AssetLibrary, AssetLifecycleState, AssetQuery, AssetTier, AssetType,
    PlatformKind, SplitVariationsOptions, analyze_wav, fetch_bigsoundbank_cc0_starter,
    install_pack_from_source, split_audio_variations, synthesize_cinema_luts,
    synthesize_cinema_sfx,
};
use kumocut_render::{
    AnalyzeOptions, AsrBackend, AsrOptions, AsrTranscript, AutoCutMode, BrandKitOptions,
    BrollBeatQuery, BrollCandidate, ContactSheetOptions, DirectorAutoEditOptions, DirectorGenre,
    FfmpegWhisperBackend, GifExportOptions, IngestOptions, MockAsrBackend,
    OpenAiWhisperHttpBackend, ProviderRegistry, RenderBackend, RenderOptions, TextEditOptions,
    ThumbnailLayout, TranscriptImportBackend, VoiceSynthOptions, WhisperCliBackend,
    align_cuts_to_speech, analyze_audio_energy_with_spacing, analyze_media_library, analyze_video,
    apply_brand_kit, apply_breathing_end_card, apply_choreographed_speed_ramps,
    apply_dialogue_j_cuts, apply_edge_safe_blur_fill, apply_focal_ken_burns,
    apply_genre_cinema_look, apply_outro_breathing_hold, apply_smart_transitions_with_l_cut,
    apply_text_edits, apply_transcript_to_project, audit_audio, audit_audio_continuity,
    audit_audio_mix_balance, audit_baked_text_collisions, audit_blank_frames, audit_clip_framing,
    audit_color_consistency, audit_cut_continuity, audit_dialogue_overlaps, audit_documentary,
    audit_eyetrace_framing, audit_publish_readiness, audit_retention_pacing, audit_shot_boundaries,
    audit_speech_cuts, audit_story_coherence, audit_subtitle_hygiene, audit_subtitle_readability,
    audit_title_framing, audit_transition_harmony, audit_visual_overlays, audit_visual_pacing,
    auto_balance_audio_mix, auto_cut_into_project, auto_fix_quality_gate, auto_generate_chapters,
    auto_grade_project, auto_punch_in_project, auto_reframe_project, auto_sfx_project,
    balance_live_ambience, build_chapter_cards, build_cold_open_hook, build_editable_transcript,
    build_editable_transcript_from_subtitles, build_short_project_from_candidate,
    build_social_delivery_pack, clean_baked_text_windows, clean_blank_frames,
    clean_dialogue_overlaps, clean_shot_boundaries, clean_speech_cuts, compare_media_shots,
    detect_available_hw_encoders, detect_faces_in_clip, detect_framing_bars,
    detect_media_baked_text, detect_scene_cuts, detect_silence_gaps, director_auto_edit,
    director_master_finish, director_polish, director_review_pack, download_face_model,
    download_whisper_model, duck_clip_ambience_for_voiceover, emphasize_subtitle_keywords,
    enhance_speech_file, ensure_ffmpeg, evaluate_quality_gate, export_animated_preview,
    export_documentary_bundle, export_multi_aspect, export_project_storyboard,
    extract_viral_shorts, fix_title_framing, fix_vertical_safe_zones, generate_contact_sheet,
    generate_project_proxies, heal_subtitle_hygiene, ingest_media, inject_climax_stings,
    inject_music_breath_dropouts, inject_pattern_interrupts, inject_riser_impact_combos,
    match_broll_to_script, match_shot_color_consistency, optimize_eyetrace_framing,
    parse_chapter_list, plan_documentary_gaps, polish_subtitles, probe_clip_color_stats,
    probe_media, probe_media_visual_profile, probe_provider_account, probe_subject_trajectory,
    rebalance_genre_transitions, rebalance_subtitle_phrasing, remix_bgm_to_duration,
    render_project, render_project_thumbnail_poster_with_layout,
    render_thumbnail_poster_with_layout, reposition_overlays_for_subject,
    resolve_vector_overlay_collisions, select_best_clip_segment, shape_pacing_curve,
    smooth_cut_luminance_seams, snap_dialogue_cuts_to_silence, snap_overlays_to_cuts,
    snap_range_to_cuts, snap_timeline_to_beats, spot_vector_sfx, sync_broll_to_vo,
    synth_narration_segment, synthesize_voiceover, transcribe_media,
    try_auto_transcribe_for_shorts, upgrade_closing_hero_shot, whisper_model_path,
};
use kumocut_timeline::{
    AudioBedKind, AudioBedParams, AudioVisualizerConfig, AudioVisualizerStyle, BarChartItem,
    BlendMode, ChromaKeyConfig, CinemaLook, CinemaStyleConfig, ClipMotion, DuckingParams,
    EasingKind, EffectKind, FancyCaptionPreset, FitMode, Keyframe, KeyframeProperty, LutConfig,
    MacroParams, NameplateAlign, OverlayKind, OverlayLayer, OverlayParams, ProjectPreset,
    SidechainSource, SplitScreenLayout, SubtitleAnimation, SubtitlePosition, SubtitleStyle,
    TimelineBatchOp, TimelineError, TimelineProject, TransitionKind, VectorOverlayKind,
    VoicePolishPreset, WeChatTheme, apply_bilingual_translations, apply_macro,
    export_chapters_text, export_edl, export_fcpxml, export_srt, export_vtt, import_bilingual_srt,
    load_or_init_preview_state, load_project, mutate_preview_state_locked, normalize_subtitles,
    push_undo_snapshot, redo, save_project, touch_preview_state, undo, with_project_lock,
};

pub fn run_stdio_server() -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve(stdin.lock(), stdout.lock())
}

pub fn serve<R: BufRead, W: Write>(reader: R, mut writer: W) -> Result<()> {
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": -32700,
                        "message": format!("parse error: {e}")
                    }
                });
                write_json_line(&mut writer, &err_resp)?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no `id` and expect no reply.
        if id.is_none() || method.starts_with("notifications/") {
            continue;
        }
        let id = id.unwrap();

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "kumocut",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),
            "ping" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": tool_definitions()
                }
            }),
            "tools/call" => {
                let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let arguments = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match call_tool(tool_name, &arguments) {
                    Ok(payload) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": serde_json::to_string_pretty(&payload)?
                            }],
                            "isError": false
                        }
                    }),
                    Err(err) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": format!("{err:#}")
                            }],
                            "isError": true
                        }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("method not found: {method}")
                }
            }),
        };

        write_json_line(&mut writer, &response)?;
    }
    Ok(())
}

fn write_json_line<W: Write>(writer: &mut W, value: &Value) -> Result<()> {
    serde_json::to_writer(&mut *writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

pub fn notify_preview_updated(
    project_path: &Path,
    actor: &str,
) -> Result<kumocut_timeline::PreviewState> {
    let state = touch_preview_state(project_path, actor)?;
    if let Some(ref url) = state.ui_control_url {
        send_ui_notify(url);
    }
    Ok(state)
}

fn send_ui_notify(ui_control_url: &str) {
    let trimmed = ui_control_url.trim();
    if trimmed.is_empty() {
        return;
    }
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let (host_port, path_part) = match without_scheme.find('/') {
        Some(idx) => (&without_scheme[..idx], &without_scheme[idx..]),
        None => (without_scheme, ""),
    };
    if host_port.is_empty() {
        return;
    }
    let notify_path = if path_part.ends_with("/notify") {
        path_part.to_string()
    } else {
        let base = path_part.trim_end_matches('/');
        if base.is_empty() {
            "/notify".to_string()
        } else {
            format!("{base}/notify")
        }
    };

    let timeout = Duration::from_millis(150);
    let Ok(addrs) = host_port.to_socket_addrs() else {
        return;
    };
    for addr in addrs {
        if let Ok(mut stream) = TcpStream::connect_timeout(&addr, timeout) {
            let _ = stream.set_write_timeout(Some(timeout));
            let _ = stream.set_read_timeout(Some(timeout));
            let body = "{}";
            let req = format!(
                "POST {notify_path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            if stream.write_all(req.as_bytes()).is_ok() {
                let _ = stream.flush();
                let mut buf = [0_u8; 64];
                let _ = stream.read(&mut buf);
            }
            break;
        }
    }
}

fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing required string argument '{key}'"))
}

fn req_f64(args: &Value, key: &str) -> Result<f64> {
    args.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| anyhow!("missing required number argument '{key}'"))
}

fn req_usize(args: &Value, key: &str) -> Result<usize> {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .ok_or_else(|| anyhow!("missing required integer argument '{key}'"))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn opt_f64(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

fn opt_u64(args: &Value, key: &str) -> Option<u64> {
    args.get(key).and_then(Value::as_u64)
}

fn opt_bool(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn opt_u32(args: &Value, key: &str, default: u32) -> u32 {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or(default)
}

fn parse_preset(raw: Option<&str>) -> Result<ProjectPreset> {
    match raw.unwrap_or("short-drama-9x16") {
        "short-drama-9x16" | "9x16" => Ok(ProjectPreset::ShortDrama9x16),
        "landscape-16x9" | "16x9" => Ok(ProjectPreset::Landscape16x9),
        "square-1x1" | "1x1" => Ok(ProjectPreset::Square1x1),
        other => Err(anyhow!("unknown preset: {other}")),
    }
}

fn parse_fit_mode(raw: Option<&str>) -> Result<FitMode> {
    match raw.unwrap_or("cover") {
        "cover" => Ok(FitMode::Cover),
        "contain" => Ok(FitMode::Contain),
        "blur_fill" | "blur-fill" => Ok(FitMode::BlurFill),
        other => Err(anyhow!("unknown fit_mode: {other}")),
    }
}

fn parse_audio_bed_kind(raw: Option<&str>) -> Result<AudioBedKind> {
    match raw.unwrap_or("voiceover") {
        "voiceover" => Ok(AudioBedKind::Voiceover),
        "ambience" => Ok(AudioBedKind::Ambience),
        "music_stem" | "music-stem" => Ok(AudioBedKind::MusicStem),
        other => Err(anyhow!("unknown audio bed kind: {other}")),
    }
}

fn parse_subtitle_style(raw: Option<&str>) -> Result<SubtitleStyle> {
    match raw.unwrap_or("default") {
        "default" => Ok(SubtitleStyle::Default),
        "punch" => Ok(SubtitleStyle::Punch),
        "title_card" | "title-card" => Ok(SubtitleStyle::TitleCard),
        "cinema" => Ok(SubtitleStyle::Cinema),
        "quote" => Ok(SubtitleStyle::Quote),
        "corner_meta" | "corner-meta" => Ok(SubtitleStyle::CornerMeta),
        "chapter_title" | "chapter-title" => Ok(SubtitleStyle::ChapterTitle),
        "kinetic_big" | "kinetic-big" => Ok(SubtitleStyle::KineticBig),
        other => Err(anyhow!("unknown subtitle style: {other}")),
    }
}

fn parse_subtitle_animation(raw: Option<&str>) -> Result<SubtitleAnimation> {
    match raw.unwrap_or("none") {
        "none" => Ok(SubtitleAnimation::None),
        "cinema_tracking" | "cinema-tracking" => Ok(SubtitleAnimation::CinemaTracking),
        "glow_reveal" | "glow-reveal" => Ok(SubtitleAnimation::GlowReveal),
        "slide_up" | "slide-up" => Ok(SubtitleAnimation::SlideUp),
        "kinetic_pop" | "kinetic-pop" => Ok(SubtitleAnimation::KineticPop),
        "typewriter" => Ok(SubtitleAnimation::Typewriter),
        "karaoke_pop" | "karaoke-pop" => Ok(SubtitleAnimation::KaraokePop),
        other => Err(anyhow!("unknown subtitle animation: {other}")),
    }
}

fn parse_overlay_layer(raw: Option<&str>) -> Result<OverlayLayer> {
    match raw.unwrap_or("under_cinema") {
        "under_cinema" | "under-cinema" => Ok(OverlayLayer::UnderCinema),
        "over_cinema" | "over-cinema" => Ok(OverlayLayer::OverCinema),
        "over_subtitles" | "over-subtitles" => Ok(OverlayLayer::OverSubtitles),
        other => Err(anyhow!("unknown overlay layer: {other}")),
    }
}

fn parse_subtitle_position(raw: Option<&str>) -> Result<SubtitlePosition> {
    match raw.unwrap_or("bottom") {
        "bottom" => Ok(SubtitlePosition::Bottom),
        "center" => Ok(SubtitlePosition::Center),
        "top" => Ok(SubtitlePosition::Top),
        "bottom_left" | "bottom-left" => Ok(SubtitlePosition::BottomLeft),
        "bottom_right" | "bottom-right" => Ok(SubtitlePosition::BottomRight),
        "top_left" | "top-left" => Ok(SubtitlePosition::TopLeft),
        "top_right" | "top-right" => Ok(SubtitlePosition::TopRight),
        other => Err(anyhow!("unknown subtitle position: {other}")),
    }
}

fn parse_clip_motion(raw: &str) -> Result<ClipMotion> {
    match raw {
        "none" => Ok(ClipMotion::None),
        "slow_zoom_in" | "slow-zoom-in" => Ok(ClipMotion::SlowZoomIn),
        "slow_zoom_out" | "slow-zoom-out" => Ok(ClipMotion::SlowZoomOut),
        "pan_left" | "pan-left" => Ok(ClipMotion::PanLeft),
        "pan_right" | "pan-right" => Ok(ClipMotion::PanRight),
        "handheld" => Ok(ClipMotion::Handheld),
        "zoom_punch_in" | "zoom-punch-in" => Ok(ClipMotion::ZoomPunchIn),
        other => Err(anyhow!("unknown clip motion: {other}")),
    }
}

fn parse_cinema_look(raw: Option<&str>) -> Result<CinemaLook> {
    match raw.unwrap_or("none") {
        "none" => Ok(CinemaLook::None),
        "cinematic_warm" | "cinematic-warm" => Ok(CinemaLook::CinematicWarm),
        "teal_orange" | "teal-orange" => Ok(CinemaLook::TealOrange),
        "filmic" => Ok(CinemaLook::Filmic),
        "nostalgic" => Ok(CinemaLook::Nostalgic),
        "cool_night" | "cool-night" => Ok(CinemaLook::CoolNight),
        other => Err(anyhow!("unknown cinema look: {other}")),
    }
}

fn parse_asset_type(raw: &str) -> Result<AssetType> {
    match raw {
        "sfx" => Ok(AssetType::Sfx),
        "bgm" => Ok(AssetType::Bgm),
        "lut" => Ok(AssetType::Lut),
        "overlay" => Ok(AssetType::Overlay),
        "font" => Ok(AssetType::Font),
        "other" => Ok(AssetType::Other),
        other => Err(anyhow!("unknown asset_type: {other}")),
    }
}

fn parse_asset_tier(raw: &str) -> Result<AssetTier> {
    match raw {
        "core" => Ok(AssetTier::Core),
        "archive" => Ok(AssetTier::Archive),
        other => Err(anyhow!("unknown tier: {other}")),
    }
}

fn parse_overlay_kind(raw: Option<&str>) -> Result<OverlayKind> {
    match raw.unwrap_or("pip") {
        "pip" => Ok(OverlayKind::Pip),
        "light_leak" | "light-leak" => Ok(OverlayKind::LightLeak),
        "film_scratch" | "film-scratch" => Ok(OverlayKind::FilmScratch),
        "chroma_key" | "chroma-key" => Ok(OverlayKind::ChromaKey),
        "video_overlay" | "video-overlay" => Ok(OverlayKind::VideoOverlay),
        other => Err(anyhow!("unknown overlay kind: {other}")),
    }
}

fn parse_blend_mode(raw: Option<&str>) -> Result<BlendMode> {
    match raw.unwrap_or("normal") {
        "normal" => Ok(BlendMode::Normal),
        "screen" => Ok(BlendMode::Screen),
        "add" => Ok(BlendMode::Add),
        "multiply" => Ok(BlendMode::Multiply),
        "overlay" => Ok(BlendMode::Overlay),
        other => Err(anyhow!("unknown blend_mode: {other}")),
    }
}

fn parse_keyframe_property(raw: &str) -> Result<KeyframeProperty> {
    match raw {
        "x" => Ok(KeyframeProperty::X),
        "y" => Ok(KeyframeProperty::Y),
        "scale" => Ok(KeyframeProperty::Scale),
        "opacity" => Ok(KeyframeProperty::Opacity),
        "rotation_deg" | "rotation-deg" => Ok(KeyframeProperty::RotationDeg),
        "volume_db" | "volume-db" => Ok(KeyframeProperty::VolumeDb),
        "crop_x" | "crop-x" => Ok(KeyframeProperty::CropX),
        "crop_y" | "crop-y" => Ok(KeyframeProperty::CropY),
        other => Err(anyhow!("unknown keyframe property: {other}")),
    }
}

fn parse_easing(raw: Option<&str>) -> Result<EasingKind> {
    match raw.unwrap_or("linear") {
        "linear" => Ok(EasingKind::Linear),
        "ease_in" | "ease-in" => Ok(EasingKind::EaseIn),
        "ease_out" | "ease-out" => Ok(EasingKind::EaseOut),
        "ease_in_out" | "ease-in-out" => Ok(EasingKind::EaseInOut),
        other => Err(anyhow!("unknown easing: {other}")),
    }
}

fn parse_transition_kind(raw: &str) -> Result<TransitionKind> {
    match raw {
        "crossfade" => Ok(TransitionKind::Crossfade),
        "wipe_left" | "wipe-left" => Ok(TransitionKind::WipeLeft),
        "wipe_right" | "wipe-right" => Ok(TransitionKind::WipeRight),
        "wipe_up" | "wipe-up" => Ok(TransitionKind::WipeUp),
        "wipe_down" | "wipe-down" => Ok(TransitionKind::WipeDown),
        "slide_left" | "slide-left" => Ok(TransitionKind::SlideLeft),
        "slide_right" | "slide-right" => Ok(TransitionKind::SlideRight),
        "zoom_in" | "zoom-in" => Ok(TransitionKind::ZoomIn),
        "radial_wipe" | "radial-wipe" => Ok(TransitionKind::RadialWipe),
        "circle_open" | "circle-open" => Ok(TransitionKind::CircleOpen),
        "circle_close" | "circle-close" => Ok(TransitionKind::CircleClose),
        "pixelize" => Ok(TransitionKind::Pixelize),
        "directional_blur" | "directional-blur" => Ok(TransitionKind::DirectionalBlur),
        "glitch_slice" | "glitch-slice" => Ok(TransitionKind::GlitchSlice),
        "flash_cut" | "flash-cut" => Ok(TransitionKind::FlashCut),
        "burn_black" | "burn-black" => Ok(TransitionKind::BurnBlack),
        "dreamy_dissolve" | "dreamy-dissolve" => Ok(TransitionKind::DreamyDissolve),
        "spin_swirl" | "spin-swirl" => Ok(TransitionKind::SpinSwirl),
        other => Err(anyhow!("unknown transition kind: {other}")),
    }
}

fn parse_wechat_theme(raw: Option<&str>) -> Result<WeChatTheme> {
    match raw.unwrap_or("light") {
        "light" => Ok(WeChatTheme::Light),
        "dark" => Ok(WeChatTheme::Dark),
        other => Err(anyhow!("unknown wechat theme: {other}")),
    }
}

fn parse_nameplate_align(raw: Option<&str>) -> Result<NameplateAlign> {
    match raw.unwrap_or("left") {
        "left" => Ok(NameplateAlign::Left),
        "right" => Ok(NameplateAlign::Right),
        other => Err(anyhow!("unknown nameplate align: {other}")),
    }
}

fn parse_fancy_caption_preset(raw: Option<&str>) -> Result<FancyCaptionPreset> {
    match raw.unwrap_or("gold_impact") {
        "gold_impact" | "gold-impact" => Ok(FancyCaptionPreset::GoldImpact),
        "neon_shock" | "neon-shock" => Ok(FancyCaptionPreset::NeonShock),
        "sweet_pink" | "sweet-pink" => Ok(FancyCaptionPreset::SweetPink),
        "danger_red" | "danger-red" => Ok(FancyCaptionPreset::DangerRed),
        other => Err(anyhow!("unknown fancy caption preset: {other}")),
    }
}

fn parse_auto_cut_mode(raw: &str) -> Result<AutoCutMode> {
    match raw {
        "silence" => Ok(AutoCutMode::Silence),
        "scenes" => Ok(AutoCutMode::Scenes),
        other => Err(anyhow!("unknown auto-cut mode: {other}")),
    }
}

fn parse_render_backend(raw: Option<&str>) -> Result<RenderBackend> {
    match raw.unwrap_or("auto") {
        "auto" => Ok(RenderBackend::Auto),
        "ffmpeg" => Ok(RenderBackend::Ffmpeg),
        "gpu" => Ok(RenderBackend::Gpu),
        other => Err(anyhow!("unknown render backend: {other}")),
    }
}

fn parse_sidechain_source(args: &Value) -> Result<SidechainSource> {
    if let Some(track_id) = opt_str(args, "sidechain_track_id").filter(|s| !s.trim().is_empty()) {
        return Ok(SidechainSource::TrackId {
            id: track_id.to_string(),
        });
    }
    let Some(val) = args.get("sidechain_source") else {
        return Ok(SidechainSource::MainDialogue);
    };
    if val.is_null() {
        return Ok(SidechainSource::MainDialogue);
    }
    if let Some(s) = val.as_str() {
        return match s {
            "" | "main_dialogue" | "main-dialogue" | "dialogue" => {
                Ok(SidechainSource::MainDialogue)
            }
            _ if s.starts_with("track_id:") => Ok(SidechainSource::TrackId {
                id: s.trim_start_matches("track_id:").to_string(),
            }),
            _ if s.starts_with("track:") => Ok(SidechainSource::TrackId {
                id: s.trim_start_matches("track:").to_string(),
            }),
            other => Ok(SidechainSource::TrackId {
                id: other.to_string(),
            }),
        };
    }
    serde_json::from_value(val.clone()).context("invalid sidechain_source object")
}

fn mutate_project<F, R>(project_path: &Path, f: F) -> Result<(R, Value)>
where
    F: FnOnce(&mut TimelineProject) -> Result<R>,
{
    let mut closure_err: Option<anyhow::Error> = None;
    let locked_res = with_project_lock(project_path, || {
        let mut project = load_project(project_path)?;
        let before = project.clone();
        let result = match f(&mut project) {
            Ok(r) => r,
            Err(e) => {
                closure_err = Some(e);
                return Err(TimelineError::InvalidParam(
                    "inner mutation error".to_string(),
                ));
            }
        };
        push_undo_snapshot(project_path, &before)?;
        save_project(project_path, &project)?;
        let preview = touch_preview_state(project_path, "mcp")?;
        Ok((result, project.inspect(), preview.ui_control_url))
    });
    if let Some(err) = closure_err {
        return Err(err);
    }
    let (result, inspection, ui_control_url) = locked_res
        .with_context(|| format!("failed to mutate project {}", project_path.display()))?;
    if let Some(ref url) = ui_control_url {
        send_ui_notify(url);
    }
    Ok((result, serde_json::to_value(inspection)?))
}

fn convert_audio_to_wav(input: &Path, out_wav: &Path) -> Result<()> {
    ensure_ffmpeg().map_err(|e| anyhow!("{e}"))?;
    let output = Command::new("ffmpeg")
        .args([
            "-y",
            "-i",
            &input.to_string_lossy(),
            "-c:a",
            "pcm_s16le",
            &out_wav.to_string_lossy(),
        ])
        .output()
        .context("failed to execute ffmpeg for audio conversion")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!(
            "ffmpeg conversion to WAV failed for {}: {}",
            input.display(),
            stderr.trim()
        ));
    }
    Ok(())
}

fn call_tool(name: &str, args: &Value) -> Result<Value> {
    match name {
        "project_init" => {
            let project_path = Path::new(req_str(args, "project")?);
            let title = opt_str(args, "name").unwrap_or("untitled");
            let preset = parse_preset(opt_str(args, "preset"))?;
            let project = TimelineProject::new_with_preset(title, preset);
            save_project(project_path, &project)?;
            Ok(serde_json::to_value(project.inspect())?)
        }
        "timeline_inspect" => {
            let project_path = Path::new(req_str(args, "project")?);
            let project = load_project(project_path)?;
            Ok(serde_json::to_value(project.inspect())?)
        }
        "timeline_add_clip" => {
            let project_path = Path::new(req_str(args, "project")?);
            let source = req_str(args, "source")?.to_string();
            let in_sec = req_f64(args, "in_sec")?;
            let out_sec = req_f64(args, "out_sec")?;
            let volume = opt_f64(args, "volume").unwrap_or(1.0) as f32;
            let mute = opt_bool(args, "mute", false);
            let fit_mode = parse_fit_mode(opt_str(args, "fit_mode"))?;
            let audio_lead_sec = opt_f64(args, "audio_lead_sec").unwrap_or(0.0);
            let audio_lag_sec = opt_f64(args, "audio_lag_sec").unwrap_or(0.0);
            let speed = opt_f64(args, "speed").unwrap_or(1.0);
            let speed_end = opt_f64(args, "speed_end");
            let snap_cuts = opt_bool(args, "snap_cuts", false);
            let snap_threshold = opt_f64(args, "snap_threshold").unwrap_or(0.25);
            let snap_tolerance_sec = opt_f64(args, "snap_tolerance_sec").unwrap_or(0.40);
            let (eff_in, eff_out) = if snap_cuts {
                let report = detect_scene_cuts(Path::new(&source), snap_threshold)?;
                snap_range_to_cuts(in_sec, out_sec, &report.cuts_sec, snap_tolerance_sec)
            } else {
                (in_sec, out_sec)
            };
            let crop_x = opt_f64(args, "crop_x").map(|v| v as f32);
            let crop_y = opt_f64(args, "crop_y").map(|v| v as f32);
            let (id, inspection) = mutate_project(project_path, |p| {
                let id = p.add_video_clip(source, eff_in, eff_out, volume, mute, fit_mode)?;
                if (speed - 1.0).abs() > 1e-6 || audio_lead_sec > 0.0 || audio_lag_sec > 0.0 {
                    p.update_video_clip(
                        &id,
                        None,
                        None,
                        None,
                        None,
                        Some(speed),
                        Some(audio_lead_sec),
                        Some(audio_lag_sec),
                    )?;
                }
                if speed_end.is_some() {
                    p.set_clip_speed_end(&id, speed_end)?;
                }
                if crop_x.is_some() || crop_y.is_some() {
                    p.set_clip_crop(&id, crop_x, crop_y)?;
                }
                Ok(id)
            })?;
            Ok(json!({
                "added_id": id,
                "in_sec": eff_in,
                "out_sec": eff_out,
                "speed": speed,
                "snapped": snap_cuts,
                "audio_lead_sec": audio_lead_sec,
                "audio_lag_sec": audio_lag_sec,
                "timeline": inspection
            }))
        }
        "timeline_update_clip" => {
            let project_path = Path::new(req_str(args, "project")?);
            let id = req_str(args, "id")?;
            let in_sec = opt_f64(args, "in_sec");
            let out_sec = opt_f64(args, "out_sec");
            let volume = opt_f64(args, "volume").map(|v| v as f32);
            let mute = args.get("mute").and_then(Value::as_bool);
            let speed = opt_f64(args, "speed");
            let speed_end = opt_f64(args, "speed_end");
            let clear_speed_end = opt_bool(args, "clear_speed_end", false);
            let motion = opt_str(args, "motion").map(parse_clip_motion).transpose()?;
            let brightness = opt_f64(args, "brightness").map(|v| v as f32);
            let contrast = opt_f64(args, "contrast").map(|v| v as f32);
            let saturation = opt_f64(args, "saturation").map(|v| v as f32);
            let audio_lead_sec = opt_f64(args, "audio_lead_sec");
            let audio_lag_sec = opt_f64(args, "audio_lag_sec");
            let crop_x = opt_f64(args, "crop_x").map(|v| v as f32);
            let crop_y = opt_f64(args, "crop_y").map(|v| v as f32);
            let (_, inspection) = mutate_project(project_path, |p| {
                p.update_video_clip(
                    id,
                    in_sec,
                    out_sec,
                    volume,
                    mute,
                    speed,
                    audio_lead_sec,
                    audio_lag_sec,
                )?;
                if clear_speed_end {
                    p.set_clip_speed_end(id, None)?;
                } else if let Some(ve) = speed_end {
                    p.set_clip_speed_end(id, Some(ve))?;
                }
                if motion.is_some()
                    || brightness.is_some()
                    || contrast.is_some()
                    || saturation.is_some()
                {
                    p.update_video_clip_style(id, motion, brightness, contrast, saturation)?;
                }
                if crop_x.is_some() || crop_y.is_some() {
                    p.set_clip_crop(id, crop_x, crop_y)?;
                }
                Ok(())
            })?;
            Ok(json!({ "updated_id": id, "timeline": inspection }))
        }
        "timeline_update_bgm" => {
            let project_path = Path::new(req_str(args, "project")?);
            let id = req_str(args, "id")?;
            let source_in_sec = opt_f64(args, "source_in_sec");
            let start_sec = opt_f64(args, "start_sec");
            let clear_end = opt_bool(args, "clear_end", false);
            let end_sec = if clear_end {
                Some(None)
            } else {
                opt_f64(args, "end_sec").map(Some)
            };
            let volume_db = opt_f64(args, "volume_db").map(|v| v as f32);
            let fade_in_sec = opt_f64(args, "fade_in_sec");
            let fade_out_sec = opt_f64(args, "fade_out_sec");
            let loop_audio = args.get("loop_audio").and_then(Value::as_bool);
            let (_, inspection) = mutate_project(project_path, |p| {
                p.update_bgm(
                    id,
                    start_sec,
                    end_sec,
                    volume_db,
                    fade_in_sec,
                    fade_out_sec,
                    loop_audio,
                )?;
                if let Some(si) = source_in_sec {
                    p.set_bgm_source_in(id, si)?;
                }
                Ok(())
            })?;
            Ok(json!({ "updated_id": id, "timeline": inspection }))
        }
        "timeline_update_subtitle" => {
            let project_path = Path::new(req_str(args, "project")?);
            let id = req_str(args, "id")?;
            let text = opt_str(args, "text").map(ToString::to_string);
            let start_sec = opt_f64(args, "start_sec");
            let end_sec = opt_f64(args, "end_sec");
            let style = match opt_str(args, "style") {
                Some(s) => Some(parse_subtitle_style(Some(s))?),
                None => None,
            };
            let position = match opt_str(args, "position") {
                Some(s) => Some(parse_subtitle_position(Some(s))?),
                None => None,
            };
            let animation = match opt_str(args, "animation") {
                Some(s) => Some(parse_subtitle_animation(Some(s))?),
                None => None,
            };
            let fade_in_ms = args
                .get("fade_in_ms")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
            let fade_out_ms = args
                .get("fade_out_ms")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
            let (_, inspection) = mutate_project(project_path, |p| {
                p.update_subtitle(id, text, start_sec, end_sec, style, position)?;
                if let Some(anim) = animation {
                    p.set_subtitle_animation(id, anim)?;
                }
                if fade_in_ms.is_some() || fade_out_ms.is_some() {
                    p.set_subtitle_fade(id, fade_in_ms, fade_out_ms)?;
                }
                Ok(())
            })?;
            Ok(json!({ "updated_id": id, "timeline": inspection }))
        }
        "timeline_batch" => {
            let project_path = Path::new(req_str(args, "project")?);
            let ops_val = args
                .get("ops")
                .ok_or_else(|| anyhow!("missing required field 'ops'"))?;
            let ops: Vec<TimelineBatchOp> = serde_json::from_value(ops_val.clone())
                .context("failed to parse 'ops' as Vec<TimelineBatchOp>")?;
            let (ids, inspection) = mutate_project(project_path, |p| Ok(p.apply_batch(&ops)?))?;
            Ok(json!({ "applied_count": ops.len(), "ids": ids, "timeline": inspection }))
        }
        "timeline_set_audio_overlap" => {
            let project_path = Path::new(req_str(args, "project")?);
            let id = req_str(args, "id")?;
            let audio_lead_sec = opt_f64(args, "audio_lead_sec").unwrap_or(0.0);
            let audio_lag_sec = opt_f64(args, "audio_lag_sec").unwrap_or(0.0);
            let (_, inspection) = mutate_project(project_path, |p| {
                p.set_clip_audio_overlap(id, audio_lead_sec, audio_lag_sec)?;
                Ok(())
            })?;
            Ok(json!({
                "updated_id": id,
                "audio_lead_sec": audio_lead_sec,
                "audio_lag_sec": audio_lag_sec,
                "timeline": inspection
            }))
        }
        "timeline_split_clip" => {
            let project_path = Path::new(req_str(args, "project")?);
            let id = req_str(args, "id")?;
            let offset = req_f64(args, "offset_sec")?;
            let ((left, right), inspection) =
                mutate_project(project_path, |p| Ok(p.split_video_clip(id, offset)?))?;
            Ok(json!({ "left_id": left, "right_id": right, "timeline": inspection }))
        }
        "timeline_add_sfx" => {
            let project_path = Path::new(req_str(args, "project")?);
            let source = req_str(args, "source")?.to_string();
            let at_sec = req_f64(args, "at_sec")?;
            let hit_point_sec = opt_f64(args, "hit_point_sec").unwrap_or(0.0);
            let trim_start_sec = opt_f64(args, "trim_start_sec").unwrap_or(0.0);
            let duration_sec = opt_f64(args, "duration_sec");
            let volume_db = opt_f64(args, "volume_db").unwrap_or(-6.0) as f32;
            let asset_id = opt_str(args, "asset_id").map(ToString::to_string);
            let (id, inspection) = mutate_project(project_path, |p| {
                Ok(p.add_sfx(
                    source,
                    at_sec,
                    hit_point_sec,
                    trim_start_sec,
                    duration_sec,
                    volume_db,
                    asset_id,
                )?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_bgm" => {
            let project_path = Path::new(req_str(args, "project")?);
            let source = req_str(args, "source")?.to_string();
            let start_sec = opt_f64(args, "start_sec").unwrap_or(0.0);
            let end_sec = opt_f64(args, "end_sec");
            let volume_db = opt_f64(args, "volume_db").unwrap_or(-18.0) as f32;
            let loop_audio = opt_bool(args, "loop_audio", true);
            let fade_in_sec = opt_f64(args, "fade_in_sec").unwrap_or(0.3);
            let fade_out_sec = opt_f64(args, "fade_out_sec").unwrap_or(0.5);
            let asset_id = opt_str(args, "asset_id").map(ToString::to_string);
            let (id, inspection) = mutate_project(project_path, |p| {
                Ok(p.add_bgm(
                    source,
                    start_sec,
                    end_sec,
                    volume_db,
                    loop_audio,
                    fade_in_sec,
                    fade_out_sec,
                    asset_id,
                )?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_subtitle" => {
            let project_path = Path::new(req_str(args, "project")?);
            let start_sec = req_f64(args, "start_sec")?;
            let end_sec = req_f64(args, "end_sec")?;
            let text = req_str(args, "text")?;
            let style = parse_subtitle_style(opt_str(args, "style"))?;
            let position = parse_subtitle_position(opt_str(args, "position"))?;
            let animation = parse_subtitle_animation(opt_str(args, "animation"))?;
            let fade_in_ms = args
                .get("fade_in_ms")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
            let fade_out_ms = args
                .get("fade_out_ms")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
            let (id, inspection) = mutate_project(project_path, |p| {
                let id = p.add_subtitle(start_sec, end_sec, text, style, position)?;
                if animation != SubtitleAnimation::None {
                    p.set_subtitle_animation(&id, animation)?;
                }
                if fade_in_ms.is_some() || fade_out_ms.is_some() {
                    p.set_subtitle_fade(&id, fade_in_ms, fade_out_ms)?;
                }
                Ok(id)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_effect" => {
            let project_path = Path::new(req_str(args, "project")?);
            let kind_str = req_str(args, "kind")?;
            let start_sec = req_f64(args, "start_sec")?;
            let duration_sec = req_f64(args, "duration_sec")?;
            let kind = match kind_str {
                "flash_white" | "flash-white" => EffectKind::FlashWhite {
                    duration_sec,
                    opacity: opt_f64(args, "opacity").unwrap_or(0.85) as f32,
                },
                "flash_red" | "flash-red" => EffectKind::FlashRed {
                    duration_sec,
                    opacity: opt_f64(args, "opacity").unwrap_or(0.85) as f32,
                },
                "shake" => EffectKind::Shake {
                    duration_sec,
                    intensity: opt_f64(args, "intensity").unwrap_or(12.0) as f32,
                },
                "fade_in" | "fade-in" => EffectKind::FadeIn { duration_sec },
                "fade_out" | "fade-out" => EffectKind::FadeOut { duration_sec },
                "zoom_punch" | "zoom-punch" => EffectKind::ZoomPunch {
                    duration_sec,
                    scale: opt_f64(args, "scale").unwrap_or(1.18) as f32,
                },
                "vignette" => EffectKind::Vignette {
                    duration_sec,
                    intensity: opt_f64(args, "intensity").unwrap_or(0.5) as f32,
                },
                "chromatic_aberration" | "chromatic-aberration" => {
                    EffectKind::ChromaticAberration {
                        duration_sec,
                        intensity: opt_f64(args, "intensity").unwrap_or(8.0) as f32,
                    }
                }
                "grayscale" => EffectKind::Grayscale { duration_sec },
                "blur" => EffectKind::Blur {
                    duration_sec,
                    radius: opt_f64(args, "radius").unwrap_or(6.0) as f32,
                },
                "glow_bloom" | "glow-bloom" => EffectKind::GlowBloom {
                    duration_sec,
                    intensity: opt_f64(args, "intensity").unwrap_or(0.45) as f32,
                },
                "whip_blur" | "whip-blur" => EffectKind::WhipBlur {
                    duration_sec,
                    strength: opt_f64(args, "intensity")
                        .or_else(|| opt_f64(args, "strength"))
                        .unwrap_or(22.0) as f32,
                },
                "flash_exposure" | "flash-exposure" => EffectKind::FlashExposure {
                    duration_sec,
                    intensity: opt_f64(args, "intensity")
                        .or_else(|| opt_f64(args, "opacity"))
                        .unwrap_or(0.75) as f32,
                },
                "light_sweep" | "light-sweep" => EffectKind::LightSweep {
                    duration_sec,
                    intensity: opt_f64(args, "intensity").unwrap_or(0.42) as f32,
                    angle_deg: opt_f64(args, "angle_deg").unwrap_or(25.0) as f32,
                },
                "film_halation" | "film-halation" => EffectKind::FilmHalation {
                    duration_sec,
                    intensity: opt_f64(args, "intensity").unwrap_or(0.38) as f32,
                },
                "rgb_glitch" | "rgb-glitch" => EffectKind::RgbGlitch {
                    duration_sec,
                    intensity: opt_f64(args, "intensity").unwrap_or(10.0) as f32,
                },
                "camera_impact" | "camera-impact" => EffectKind::CameraImpact {
                    duration_sec,
                    intensity: opt_f64(args, "intensity").unwrap_or(0.10) as f32,
                },
                "color_pulse" | "color-pulse" => EffectKind::ColorPulse {
                    duration_sec,
                    intensity: opt_f64(args, "intensity").unwrap_or(0.35) as f32,
                },
                other => return Err(anyhow!("unknown effect kind: {other}")),
            };
            let (id, inspection) =
                mutate_project(project_path, |p| Ok(p.add_effect(kind, start_sec)?))?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_set_lut" => {
            let project_path = Path::new(req_str(args, "project")?);
            let lut_path = opt_str(args, "path");
            let intensity = opt_f64(args, "intensity").unwrap_or(1.0) as f32;
            let cfg = lut_path.map(|p| LutConfig {
                path: p.to_string(),
                intensity,
            });
            let (_, inspection) = mutate_project(project_path, |p| Ok(p.set_lut(cfg)?))?;
            Ok(json!({ "timeline": inspection }))
        }
        "timeline_remove" => {
            let project_path = Path::new(req_str(args, "project")?);
            let id = req_str(args, "id")?;
            let (removed, inspection) = mutate_project(project_path, |p| Ok(p.remove_by_id(id)?))?;
            Ok(json!({ "removed": removed, "timeline": inspection }))
        }
        "timeline_undo" => {
            let project_path = Path::new(req_str(args, "project")?);
            let (inspection, ui_control_url) = with_project_lock(project_path, || {
                let project = undo(project_path)?;
                let preview = touch_preview_state(project_path, "mcp")?;
                Ok((project.inspect(), preview.ui_control_url))
            })?;
            if let Some(ref url) = ui_control_url {
                send_ui_notify(url);
            }
            Ok(serde_json::to_value(inspection)?)
        }
        "timeline_redo" => {
            let project_path = Path::new(req_str(args, "project")?);
            let (inspection, ui_control_url) = with_project_lock(project_path, || {
                let project = redo(project_path)?;
                let preview = touch_preview_state(project_path, "mcp")?;
                Ok((project.inspect(), preview.ui_control_url))
            })?;
            if let Some(ref url) = ui_control_url {
                send_ui_notify(url);
            }
            Ok(serde_json::to_value(inspection)?)
        }
        "timeline_add_overlay" => {
            let project_path = Path::new(req_str(args, "project")?);
            let source = req_str(args, "source")?.to_string();
            let kind = parse_overlay_kind(opt_str(args, "kind"))?;
            let layer = parse_overlay_layer(opt_str(args, "layer"))?;
            let in_sec = req_f64(args, "in_sec")?;
            let out_sec = req_f64(args, "out_sec")?;
            let timeline_start_sec = opt_f64(args, "timeline_start_sec")
                .or_else(|| opt_f64(args, "at_sec"))
                .unwrap_or(0.0);
            let x = opt_f64(args, "x").unwrap_or(0.0);
            let y = opt_f64(args, "y").unwrap_or(0.0);
            let width = opt_f64(args, "width").unwrap_or(1.0);
            let height = opt_f64(args, "height").unwrap_or(1.0);
            let fit_mode = opt_str(args, "fit_mode")
                .map(|s| parse_fit_mode(Some(s)))
                .transpose()?;
            let opacity = opt_f64(args, "opacity").unwrap_or(1.0) as f32;
            let fade_in_sec = opt_f64(args, "fade_in_sec").unwrap_or(0.0);
            let fade_out_sec = opt_f64(args, "fade_out_sec").unwrap_or(0.0);
            let blend_mode = parse_blend_mode(opt_str(args, "blend_mode"))?;
            let volume = opt_f64(args, "volume").unwrap_or(1.0) as f32;
            let mute = opt_bool(args, "mute", true);

            let chroma_key = if let Some(ck_val) = args.get("chroma_key").filter(|v| !v.is_null()) {
                Some(serde_json::from_value::<ChromaKeyConfig>(ck_val.clone())?)
            } else if let Some(color) = opt_str(args, "chroma_color") {
                Some(ChromaKeyConfig {
                    color: color.to_string(),
                    similarity: opt_f64(args, "chroma_similarity").unwrap_or(0.25) as f32,
                    blend: opt_f64(args, "chroma_blend").unwrap_or(0.10) as f32,
                })
            } else if kind == OverlayKind::ChromaKey {
                Some(ChromaKeyConfig {
                    color: "#00FF00".to_string(),
                    similarity: opt_f64(args, "chroma_similarity").unwrap_or(0.25) as f32,
                    blend: opt_f64(args, "chroma_blend").unwrap_or(0.10) as f32,
                })
            } else {
                None
            };

            let params = OverlayParams {
                source,
                kind,
                layer,
                in_sec,
                out_sec,
                timeline_start_sec,
                x,
                y,
                width,
                height,
                fit_mode,
                opacity,
                fade_in_sec,
                fade_out_sec,
                blend_mode,
                chroma_key,
                volume,
                mute,
                border_width: opt_u32(args, "border_width", 0),
                border_color: opt_str(args, "border_color").map(ToString::to_string),
            };
            let (id, inspection) = mutate_project(project_path, |p| Ok(p.add_overlay(params)?))?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_keyframe" => {
            let project_path = Path::new(req_str(args, "project")?);
            let target_id = opt_str(args, "id")
                .or_else(|| opt_str(args, "target_id"))
                .ok_or_else(|| anyhow!("missing required string argument 'id'"))?;
            let time_sec = req_f64(args, "time_sec")?;
            let property = parse_keyframe_property(req_str(args, "property")?)?;
            let value = req_f64(args, "value")?;
            let easing = parse_easing(opt_str(args, "easing"))?;
            let kf = Keyframe {
                time_sec,
                property,
                value,
                easing,
            };
            let (_, inspection) = mutate_project(project_path, |p| {
                p.add_keyframe(target_id, kf)?;
                Ok(())
            })?;
            Ok(json!({ "id": target_id, "timeline": inspection }))
        }
        "timeline_add_transition" => {
            let project_path = Path::new(req_str(args, "project")?);
            let after_clip_index = req_usize(args, "after_clip_index")?;
            let kind = parse_transition_kind(req_str(args, "kind")?)?;
            let duration_sec = req_f64(args, "duration_sec")?;
            let (id, inspection) = mutate_project(project_path, |p| {
                Ok(p.add_transition(after_clip_index, kind, duration_sec)?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_ducking" => {
            let project_path = Path::new(req_str(args, "project")?);
            let target_bgm_id = opt_str(args, "target_bgm_id").map(ToString::to_string);
            let sidechain_source = parse_sidechain_source(args)?;
            let threshold_db = opt_f64(args, "threshold_db").unwrap_or(-28.0) as f32;
            let ratio = opt_f64(args, "ratio").unwrap_or(6.0) as f32;
            let attack_ms = opt_f64(args, "attack_ms").unwrap_or(20.0);
            let release_ms = opt_f64(args, "release_ms").unwrap_or(250.0);
            let duck_depth_db = opt_f64(args, "duck_depth_db").unwrap_or(-12.0) as f32;
            let params = DuckingParams {
                target_bgm_id,
                sidechain_source,
                threshold_db,
                ratio,
                attack_ms,
                release_ms,
                duck_depth_db,
            };
            let (id, inspection) = mutate_project(project_path, |p| Ok(p.add_ducking(params)?))?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_apply_macro" => {
            let project_path = Path::new(req_str(args, "project")?);
            let macro_name = opt_str(args, "macro_name")
                .or_else(|| opt_str(args, "name"))
                .ok_or_else(|| anyhow!("missing required string argument 'macro_name'"))?;
            let params: MacroParams = if let Some(nested) = args.get("params") {
                serde_json::from_value(nested.clone()).context("invalid macro params")?
            } else {
                serde_json::from_value(args.clone()).context("invalid macro params")?
            };
            let (res, inspection) =
                mutate_project(project_path, |p| Ok(apply_macro(p, macro_name, &params)?))?;
            Ok(json!({
                "macro_name": res.macro_name,
                "created_ids": res.created_ids,
                "timeline": inspection
            }))
        }
        "timeline_add_vector" => {
            let project_path = Path::new(req_str(args, "project")?);
            let kind_str = req_str(args, "kind")?;
            let start_sec = req_f64(args, "start_sec")?;
            let end_sec = req_f64(args, "end_sec")?;
            let x = opt_f64(args, "x").unwrap_or(0.5);
            let y = opt_f64(args, "y").unwrap_or(0.5);

            let kind = match kind_str {
                "wechat_popup" | "wechat-popup" | "WeChatPopup" => {
                    let sender = req_str(args, "sender")?.to_string();
                    let message = opt_str(args, "message")
                        .or_else(|| opt_str(args, "text"))
                        .ok_or_else(|| anyhow!("missing required string argument 'message'"))?
                        .to_string();
                    VectorOverlayKind::WeChatPopup {
                        sender,
                        message,
                        time_label: opt_str(args, "time_label").map(ToString::to_string),
                        avatar_initials: opt_str(args, "avatar_initials").map(ToString::to_string),
                        theme: parse_wechat_theme(opt_str(args, "theme"))?,
                        unread_count: args
                            .get("unread_count")
                            .and_then(Value::as_u64)
                            .map(|v| v as u32),
                    }
                }
                "character_nameplate" | "character-nameplate" | "CharacterNameplate" => {
                    let character_name = req_str(args, "character_name")?.to_string();
                    let role_title = opt_str(args, "role_title").unwrap_or("").to_string();
                    let accent_color = opt_str(args, "accent_color")
                        .unwrap_or("#F59E0B")
                        .to_string();
                    let align = parse_nameplate_align(opt_str(args, "align"))?;
                    VectorOverlayKind::CharacterNameplate {
                        character_name,
                        role_title,
                        accent_color,
                        align,
                    }
                }
                "fancy_caption" | "fancy-caption" | "FancyCaption" => {
                    let text = req_str(args, "text")?.to_string();
                    let preset = parse_fancy_caption_preset(opt_str(args, "preset"))?;
                    let font_size = opt_f64(args, "font_size").unwrap_or(64.0) as f32;
                    let position = parse_subtitle_position(opt_str(args, "position"))?;
                    VectorOverlayKind::FancyCaption {
                        text,
                        preset,
                        font_size,
                        position,
                    }
                }
                "lower_third" | "lower-third" | "LowerThird" => {
                    let title = req_str(args, "title")?.to_string();
                    let subtitle = opt_str(args, "subtitle").unwrap_or("").to_string();
                    let accent_color = opt_str(args, "accent_color")
                        .unwrap_or("#38BDF8")
                        .to_string();
                    let align = parse_nameplate_align(opt_str(args, "align"))?;
                    VectorOverlayKind::LowerThird {
                        title,
                        subtitle,
                        accent_color,
                        align,
                    }
                }
                "info_card" | "info-card" | "InfoCard" => {
                    let heading = req_str(args, "heading")?.to_string();
                    let body = opt_str(args, "body").unwrap_or("").to_string();
                    let badge = opt_str(args, "badge").map(ToString::to_string);
                    let accent_color = opt_str(args, "accent_color")
                        .unwrap_or("#38BDF8")
                        .to_string();
                    VectorOverlayKind::InfoCard {
                        heading,
                        body,
                        badge,
                        accent_color,
                    }
                }
                "stat_callout" | "stat-callout" | "StatCallout" => {
                    let value = req_str(args, "value")?.to_string();
                    let label = opt_str(args, "label").unwrap_or("").to_string();
                    let accent_color = opt_str(args, "accent_color")
                        .unwrap_or("#FFD468")
                        .to_string();
                    VectorOverlayKind::StatCallout {
                        value,
                        label,
                        accent_color,
                    }
                }
                "chapter_bar" | "chapter-bar" | "ChapterBar" => {
                    let chapters: Vec<String> = args
                        .get("chapters")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(ToString::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let active_index = opt_u32(args, "active_index", 0) as usize;
                    let accent_color = opt_str(args, "accent_color")
                        .unwrap_or("#38BDF8")
                        .to_string();
                    let theme = parse_wechat_theme(opt_str(args, "theme"))?;
                    VectorOverlayKind::ChapterBar {
                        chapters,
                        active_index,
                        accent_color,
                        theme,
                    }
                }
                "compare_label" | "compare-label" | "CompareLabel" => {
                    let left_label = opt_str(args, "left_label").unwrap_or("BEFORE").to_string();
                    let right_label = opt_str(args, "right_label").unwrap_or("AFTER").to_string();
                    let accent_color = opt_str(args, "accent_color")
                        .unwrap_or("#F59E0B")
                        .to_string();
                    let theme = parse_wechat_theme(opt_str(args, "theme"))?;
                    VectorOverlayKind::CompareLabel {
                        left_label,
                        right_label,
                        accent_color,
                        theme,
                    }
                }
                "quote_card" | "quote-card" | "QuoteCard" => {
                    let quote = req_str(args, "quote")?.to_string();
                    let author = opt_str(args, "author").unwrap_or("").to_string();
                    let badge = opt_str(args, "badge").map(ToString::to_string);
                    let accent_color = opt_str(args, "accent_color")
                        .unwrap_or("#38BDF8")
                        .to_string();
                    let theme = parse_wechat_theme(opt_str(args, "theme"))?;
                    VectorOverlayKind::QuoteCard {
                        quote,
                        author,
                        badge,
                        accent_color,
                        theme,
                    }
                }
                other => return Err(anyhow!("unknown vector overlay kind: {other}")),
            };

            let (id, inspection) = mutate_project(project_path, |p| {
                Ok(p.add_vector_overlay(start_sec, end_sec, x, y, kind)?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_audio_bed" => {
            let project_path = Path::new(req_str(args, "project")?);
            let params = AudioBedParams {
                source: req_str(args, "source")?.to_string(),
                kind: parse_audio_bed_kind(opt_str(args, "kind"))?,
                source_in_sec: opt_f64(args, "source_in_sec").unwrap_or(0.0),
                start_sec: opt_f64(args, "start_sec").unwrap_or(0.0),
                end_sec: opt_f64(args, "end_sec"),
                volume_db: opt_f64(args, "volume_db").unwrap_or(0.0) as f32,
                loop_audio: opt_bool(args, "loop_audio", false),
                fade_in_sec: opt_f64(args, "fade_in_sec").unwrap_or(0.05),
                fade_out_sec: opt_f64(args, "fade_out_sec").unwrap_or(0.12),
                voice_polish: opt_bool(args, "voice_polish", true),
                ..Default::default()
            };
            let (id, inspection) = mutate_project(project_path, |p| Ok(p.add_audio_bed(params)?))?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "voice_synth" => {
            let text = req_str(args, "text")?.to_string();
            let out_wav = PathBuf::from(req_str(args, "out_wav")?);
            let res = synthesize_voiceover(&VoiceSynthOptions {
                text,
                voice: opt_str(args, "voice")
                    .unwrap_or("zh-CN-YunjianNeural")
                    .to_string(),
                rate: opt_str(args, "rate").unwrap_or("+0%").to_string(),
                pitch: opt_str(args, "pitch").unwrap_or("+0Hz").to_string(),
                out_wav,
                out_vtt: opt_str(args, "out_vtt").map(PathBuf::from),
                allow_offline_fallback: opt_bool(args, "allow_offline_fallback", true),
            })?;
            Ok(serde_json::to_value(res)?)
        }
        "timeline_add_marker" => {
            let project_path = Path::new(req_str(args, "project")?);
            let time_sec = req_f64(args, "time_sec")?;
            let label = req_str(args, "label")?;
            let color = opt_str(args, "color").map(ToString::to_string);
            let author = opt_str(args, "author").unwrap_or("ai");
            let note = opt_str(args, "note").map(ToString::to_string);
            let (id, inspection) = mutate_project(project_path, |p| {
                Ok(p.add_marker(time_sec, label, color, author, note)?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "asr_transcribe" => {
            let media = Path::new(req_str(args, "media")?);
            let backend_name = req_str(args, "backend")?;
            let opts = AsrOptions {
                language: opt_str(args, "language").map(ToString::to_string),
                model: opt_str(args, "model").map(ToString::to_string),
                prompt: opt_str(args, "prompt").map(ToString::to_string),
                endpoint_url: opt_str(args, "endpoint_url").map(ToString::to_string),
                api_key: opt_str(args, "api_key").map(ToString::to_string),
                cli_bin: opt_str(args, "cli_bin").map(ToString::to_string),
                transcript_path: opt_str(args, "transcript_path").map(PathBuf::from),
                word_timestamps: opt_bool(args, "word_timestamps", true),
                max_len: opt_u64(args, "max_len").map(|v| v as u32),
            };

            let backend: Box<dyn AsrBackend> = match backend_name {
                "mock" => Box::new(MockAsrBackend::new()),
                "openai-http" | "openai_http" => Box::new(OpenAiWhisperHttpBackend::new()),
                "whisper-cli" | "whisper_cli" => Box::new(WhisperCliBackend::new()),
                "ffmpeg-whisper" | "ffmpeg_whisper" => {
                    let model_ref = opts.model.as_deref().unwrap_or("base");
                    let model_path = {
                        let p = PathBuf::from(model_ref);
                        if p.exists() {
                            p
                        } else {
                            whisper_model_path(model_ref)
                        }
                    };
                    Box::new(FfmpegWhisperBackend::new(model_path, true))
                }
                "import" => Box::new(TranscriptImportBackend::new()),
                other => return Err(anyhow!("unknown ASR backend: {other}")),
            };

            let transcript = transcribe_media(media, backend.as_ref(), &opts)?;
            let mut out = serde_json::to_value(&transcript)?;

            if let Some(proj_str) = opt_str(args, "apply_to_project") {
                let project_path = Path::new(proj_str);
                let style = parse_subtitle_style(opt_str(args, "style"))?;
                let position = parse_subtitle_position(opt_str(args, "position"))?;
                let (applied_ids, inspection) = mutate_project(project_path, |p| {
                    Ok(apply_transcript_to_project(
                        p,
                        &transcript,
                        style,
                        position,
                    )?)
                })?;
                if let Some(obj) = out.as_object_mut() {
                    obj.insert(
                        "applied_subtitle_ids".to_string(),
                        serde_json::to_value(applied_ids)?,
                    );
                    obj.insert("timeline".to_string(), inspection);
                }
            }

            Ok(out)
        }
        "media_detect_silence" => {
            let media = Path::new(req_str(args, "media")?);
            let noise_db = opt_f64(args, "noise_db").unwrap_or(-35.0);
            let min_silence_sec = opt_f64(args, "min_silence_sec").unwrap_or(0.35);
            let keep_padding_sec = opt_f64(args, "keep_padding_sec").unwrap_or(0.08);
            Ok(serde_json::to_value(detect_silence_gaps(
                media,
                noise_db,
                min_silence_sec,
                keep_padding_sec,
            )?)?)
        }
        "media_detect_scenes" => {
            let media = Path::new(req_str(args, "media")?);
            let threshold = opt_f64(args, "threshold").unwrap_or(0.30);
            Ok(serde_json::to_value(detect_scene_cuts(media, threshold)?)?)
        }
        "timeline_auto_cut" => {
            let project_path = Path::new(req_str(args, "project")?);
            let media = Path::new(req_str(args, "media")?);
            let mode = parse_auto_cut_mode(req_str(args, "mode")?)?;
            let noise_db = opt_f64(args, "noise_db").unwrap_or(-35.0);
            let min_silence_sec = opt_f64(args, "min_silence_sec").unwrap_or(0.35);
            let keep_padding_sec = opt_f64(args, "keep_padding_sec").unwrap_or(0.08);
            let scene_threshold = opt_f64(args, "scene_threshold")
                .or_else(|| opt_f64(args, "threshold"))
                .unwrap_or(0.30);
            let volume = opt_f64(args, "volume").unwrap_or(1.0) as f32;
            let mute = opt_bool(args, "mute", false);
            let fit_mode = parse_fit_mode(opt_str(args, "fit_mode"))?;

            let (added_ids, inspection) = mutate_project(project_path, |p| {
                Ok(auto_cut_into_project(
                    p,
                    media,
                    mode,
                    noise_db,
                    min_silence_sec,
                    keep_padding_sec,
                    scene_threshold,
                    volume,
                    mute,
                    fit_mode,
                )?)
            })?;
            Ok(json!({
                "mode": mode,
                "added_ids": added_ids,
                "timeline": inspection
            }))
        }
        "asset_split_variations" => {
            let input_str = opt_str(args, "path")
                .or_else(|| opt_str(args, "wav"))
                .or_else(|| opt_str(args, "source"))
                .ok_or_else(|| anyhow!("missing required string argument 'path'"))?;
            let input_path = Path::new(input_str);
            let out_dir = PathBuf::from(req_str(args, "out_dir")?);
            let default_prefix = input_path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("variation");
            let prefix = opt_str(args, "prefix")
                .unwrap_or(default_prefix)
                .to_string();
            let opts = SplitVariationsOptions {
                out_dir,
                prefix,
                target_lufs: opt_f64(args, "target_lufs").unwrap_or(-14.0),
                silence_db: opt_f64(args, "silence_db").unwrap_or(-38.0),
                min_silence_sec: opt_f64(args, "min_silence_sec").unwrap_or(0.25),
                min_hit_dur_sec: opt_f64(args, "min_hit_dur_sec").unwrap_or(0.05),
                pre_pad_sec: opt_f64(args, "pre_pad_sec").unwrap_or(0.015),
                post_pad_sec: opt_f64(args, "post_pad_sec").unwrap_or(0.04),
            };

            let is_wav = input_path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("wav"));

            let mut _temp_dir: Option<TempDir> = None;
            let wav_path = if is_wav {
                input_path.to_path_buf()
            } else {
                let td = TempDir::new()?;
                let converted = td.path().join("converted_input.wav");
                convert_audio_to_wav(input_path, &converted)?;
                _temp_dir = Some(td);
                converted
            };

            let mut result = split_audio_variations(&wav_path, &opts)?;
            result.source_path = input_path.to_path_buf();
            Ok(serde_json::to_value(result)?)
        }
        "pack_install" => {
            let source = req_str(args, "source")?;
            let dest_dir = opt_str(args, "dest_dir")
                .or_else(|| opt_str(args, "dest"))
                .ok_or_else(|| anyhow!("missing required string argument 'dest_dir'"))?;
            let catalog_path = opt_str(args, "catalog").map(PathBuf::from);
            let tier = opt_str(args, "tier")
                .map(parse_asset_tier)
                .transpose()?
                .unwrap_or(AssetTier::Archive);
            let res = install_pack_from_source(
                source,
                Path::new(dest_dir),
                catalog_path.as_deref(),
                tier,
            )?;
            Ok(serde_json::to_value(res)?)
        }
        "preview_state_get" => {
            let project_path = Path::new(req_str(args, "project")?);
            let (project, state) = with_project_lock(project_path, || {
                let project = load_project(project_path)?;
                let state = load_or_init_preview_state(project_path, project.canvas.fps)?;
                Ok((project, state))
            })?;
            let mut val = serde_json::to_value(&state)?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert(
                    "markers".to_string(),
                    serde_json::to_value(&project.markers)?,
                );
                obj.insert(
                    "total_duration_sec".to_string(),
                    json!(project.total_duration_sec()),
                );
            }
            Ok(val)
        }
        "preview_seek" => {
            let project_path = Path::new(req_str(args, "project")?);
            let project = load_project(project_path)?;
            let frame_arg = opt_u64(args, "frame").or_else(|| opt_u64(args, "playhead_frame"));
            let time_arg = opt_f64(args, "time_sec").or_else(|| opt_f64(args, "playhead_sec"));
            if frame_arg.is_none() && time_arg.is_none() {
                return Err(anyhow!(
                    "preview_seek requires 'frame' or 'time_sec' argument"
                ));
            }
            if let Some(t) = time_arg
                && (!t.is_finite() || t < 0.0)
            {
                return Err(anyhow!("time_sec must be finite and non-negative"));
            }
            let is_playing_arg = args.get("is_playing").and_then(Value::as_bool);

            let state = mutate_preview_state_locked(project_path, "mcp", |state| {
                let fps = if state.fps > 0.0 {
                    state.fps
                } else if project.canvas.fps > 0.0 {
                    project.canvas.fps
                } else {
                    30.0
                };
                state.fps = fps;

                if let Some(frame) = frame_arg {
                    state.playhead_frame = frame;
                    state.playhead_sec = (frame as f64) / fps;
                } else if let Some(t) = time_arg {
                    state.playhead_sec = t.max(0.0);
                    state.playhead_frame = (state.playhead_sec * fps).round().max(0.0) as u64;
                }

                if let Some(playing) = is_playing_arg {
                    state.is_playing = playing;
                }
                state.render_dirty = true;
                Ok(())
            })?;

            if let Some(ref url) = state.ui_control_url {
                send_ui_notify(url);
            }
            Ok(serde_json::to_value(state)?)
        }
        "media_probe" => {
            let path = Path::new(req_str(args, "path")?);
            Ok(serde_json::to_value(probe_media(path)?)?)
        }
        "asset_search" => {
            let catalog_path = Path::new(req_str(args, "catalog")?);
            let catalog = AssetCatalog::load(catalog_path)?;
            let query = AssetQuery {
                query: opt_str(args, "query").map(ToString::to_string),
                asset_type: opt_str(args, "asset_type")
                    .map(parse_asset_type)
                    .transpose()?,
                tier: opt_str(args, "tier").map(parse_asset_tier).transpose()?,
                redistribute_only: opt_bool(args, "redistribute_only", false),
                ai_train_only: opt_bool(args, "ai_train_only", false),
                max_duration_sec: opt_f64(args, "max_duration_sec"),
                limit: opt_u32(args, "limit", 25) as usize,
            };
            let matches = catalog.search(&query);
            Ok(serde_json::to_value(matches)?)
        }
        "asset_analyze" => {
            let path = Path::new(req_str(args, "path")?);
            Ok(serde_json::to_value(analyze_wav(path)?)?)
        }
        "preview_contact_sheet" => {
            let media = Path::new(req_str(args, "media")?);
            let out = Path::new(req_str(args, "out")?);
            let opts = ContactSheetOptions {
                start_sec: opt_f64(args, "start_sec").unwrap_or(0.0),
                end_sec: opt_f64(args, "end_sec"),
                cols: opt_u32(args, "cols", 4),
                rows: opt_u32(args, "rows", 3),
                tile_width: opt_u32(args, "tile_width", 320),
                show_timestamps: opt_bool(args, "show_timestamps", true),
            };
            Ok(serde_json::to_value(generate_contact_sheet(
                media, out, &opts,
            )?)?)
        }
        "audit_audio" => {
            let media = Path::new(req_str(args, "media")?);
            let silence_db = opt_f64(args, "silence_threshold_db").unwrap_or(-40.0);
            let min_silence = opt_f64(args, "min_silence_sec").unwrap_or(0.8);
            Ok(serde_json::to_value(audit_audio(
                media,
                silence_db,
                min_silence,
            )?)?)
        }
        "render_video" => {
            let project_path = Path::new(req_str(args, "project")?);
            let out = Path::new(req_str(args, "out")?);
            let project = load_project(project_path)?;
            let mut opts = RenderOptions::new(out);
            if let Some(crf) = args.get("crf").and_then(Value::as_u64) {
                opts.crf = crf.min(51) as u8;
            }
            if let Some(preset) = opt_str(args, "preset") {
                opts.preset = preset.to_string();
            }
            if let Some(font) = opt_str(args, "font_name") {
                opts.font_name = Some(font.to_string());
            }
            if let Some(lufs) = opt_f64(args, "target_lufs") {
                opts.target_lufs = Some(lufs);
            }
            opts.backend = parse_render_backend(opt_str(args, "backend"))?;
            Ok(serde_json::to_value(render_project(&project, &opts)?)?)
        }
        "media_ingest" => {
            let input = Path::new(req_str(args, "input")?);
            let out_dir = Path::new(req_str(args, "out_dir")?);
            let opts = IngestOptions {
                max_width: opt_u32(args, "max_width", 1920),
                fps: opt_f64(args, "fps").or(Some(30.0)),
                crf: opt_u32(args, "crf", 21).min(40) as u8,
                proxy_width: args
                    .get("proxy_width")
                    .and_then(Value::as_u64)
                    .map(|v| v as u32),
                audio_mp3_preview: opt_bool(args, "audio_mp3_preview", false),
            };
            Ok(serde_json::to_value(ingest_media(input, out_dir, &opts)?)?)
        }
        "timeline_set_cinema" => {
            let project_path = Path::new(req_str(args, "project")?);
            let clear = opt_bool(args, "clear", false);
            let cfg = if clear {
                None
            } else {
                Some(CinemaStyleConfig {
                    look: parse_cinema_look(opt_str(args, "look"))?,
                    letterbox_ratio: opt_f64(args, "letterbox_ratio"),
                    vignette_strength: opt_f64(args, "vignette_strength").unwrap_or(0.0) as f32,
                    film_grain: opt_f64(args, "film_grain").unwrap_or(0.0) as f32,
                })
            };
            let (_, inspection) = mutate_project(project_path, |p| {
                p.set_cinema(cfg)?;
                Ok(())
            })?;
            Ok(json!({ "timeline": inspection }))
        }
        "asset_synth_cinema" => {
            let out_dir = Path::new(req_str(args, "dir")?);
            let files = synthesize_cinema_sfx(out_dir)?;
            let paths: Vec<String> = files
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            Ok(json!({ "created": paths }))
        }
        "audit_beats" => {
            let media = Path::new(req_str(args, "media")?);
            let window_sec = opt_f64(args, "window_sec").unwrap_or(0.5);
            let top_peaks = opt_u32(args, "top_peaks", 8) as usize;
            let min_spacing_sec = opt_f64(args, "min_spacing_sec").unwrap_or(2.0);
            Ok(serde_json::to_value(analyze_audio_energy_with_spacing(
                media,
                window_sec,
                top_peaks,
                min_spacing_sec,
            )?)?)
        }
        "media_probe_color" => {
            let media = Path::new(req_str(args, "media")?);
            let in_sec = opt_f64(args, "in_sec").unwrap_or(0.0);
            let out_sec = opt_f64(args, "out_sec").unwrap_or(1.0);
            Ok(serde_json::to_value(probe_clip_color_stats(
                media, in_sec, out_sec,
            )?)?)
        }
        "audit_cut" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            let video = opt_str(args, "video").map(Path::new);
            Ok(serde_json::to_value(audit_cut_continuity(&proj, video)?)?)
        }
        "audit_quality_gate" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            let video = opt_str(args, "video").map(Path::new);
            let max_warnings = opt_u64(args, "max_warnings").unwrap_or(0) as usize;
            Ok(serde_json::to_value(evaluate_quality_gate(
                &proj,
                video,
                max_warnings,
            )?)?)
        }
        "audit_auto_fix" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let apply_grade = opt_bool(args, "apply_grade", true);
            let (report, _) = mutate_project(proj_path, |p| {
                auto_fix_quality_gate(p, apply_grade).map_err(|e| anyhow!(e))
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_normalize_subtitles" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let min_gap = opt_f64(args, "min_gap_sec").unwrap_or(0.02);
            let max_dur = opt_f64(args, "max_duration_sec").unwrap_or(0.0);
            let (report, _) =
                mutate_project(proj_path, |p| Ok(normalize_subtitles(p, min_gap, max_dur)))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_apply_brand_kit" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("explore-vlog")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let subtitle_style = opt_str(args, "subtitle_style")
                .map(|s| parse_subtitle_style(Some(s)))
                .transpose()?;
            let subtitle_animation = opt_str(args, "subtitle_animation")
                .map(|s| parse_subtitle_animation(Some(s)))
                .transpose()?;
            let opts = BrandKitOptions {
                genre,
                brand_name: opt_str(args, "brand_name").map(str::to_string),
                badge_corner: opt_str(args, "badge_corner")
                    .unwrap_or("top-right")
                    .to_string(),
                subtitle_style,
                subtitle_animation,
                lut_dir: opt_str(args, "lut_dir").map(PathBuf::from),
                enable_room_tone: opt_bool(args, "room_tone", true),
            };
            let (report, _) = mutate_project(proj_path, |p| Ok(apply_brand_kit(p, &opts)))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_edge_safe_reframe" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let threshold = opt_f64(args, "threshold").unwrap_or(0.85) as f32;
            let (upgraded, _) =
                mutate_project(proj_path, |p| Ok(apply_edge_safe_blur_fill(p, threshold)))?;
            Ok(json!({
                "upgraded_clips": upgraded,
                "threshold": threshold,
            }))
        }
        "timeline_auto_sfx" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("hype-montage")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let max_hits = opt_f64(args, "max_hits").unwrap_or(4.0).clamp(1.0, 8.0) as usize;
            let sfx_dir = opt_str(args, "sfx_dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    proj_path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or_else(|| Path::new("."))
                        .join("auto_sfx")
                });
            let (report, _) = mutate_project(proj_path, |p| {
                auto_sfx_project(p, &sfx_dir, genre, max_hits).map_err(Into::into)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_smart_transitions" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("explore-vlog")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let max_transitions = opt_f64(args, "max_transitions")
                .unwrap_or(4.0)
                .clamp(1.0, 8.0) as usize;
            let enable_l_cuts = opt_bool(args, "l_cuts", true);
            let l_cut_sec = opt_f64(args, "l_cut_sec");
            let (report, _) = mutate_project(proj_path, |p| {
                apply_smart_transitions_with_l_cut(
                    p,
                    genre,
                    max_transitions,
                    enable_l_cuts,
                    l_cut_sec,
                )
                .map_err(Into::into)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_export_storyboard" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            let out_dir = opt_str(args, "out_dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    proj_path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or_else(|| Path::new("."))
                        .join("storyboard")
                });
            let cols = opt_f64(args, "cols").unwrap_or(4.0).clamp(1.0, 6.0) as u32;
            let tile_width = opt_f64(args, "tile_width")
                .unwrap_or(320.0)
                .clamp(160.0, 480.0) as u32;
            Ok(serde_json::to_value(export_project_storyboard(
                &proj, &out_dir, cols, tile_width,
            )?)?)
        }
        "timeline_auto_chapters" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let chapter_bar = opt_bool(args, "chapter_bar", true);
            let max_chapters =
                opt_f64(args, "max_chapters").unwrap_or(6.0).clamp(2.0, 8.0) as usize;
            let (report, _) = mutate_project(proj_path, |p| {
                auto_generate_chapters(p, chapter_bar, max_chapters).map_err(Into::into)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_resolve_overlays" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let (report, _) =
                mutate_project(proj_path, |p| Ok(resolve_vector_overlay_collisions(p)))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_duck_ambience" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let duck_db = opt_f64(args, "duck_db").unwrap_or(-7.5);
            let min_breath_sec = opt_f64(args, "min_breath_sec").unwrap_or(0.85);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(duck_clip_ambience_for_voiceover(p, duck_db, min_breath_sec))
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_align_cuts_to_speech" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let max_shift_sec = opt_f64(args, "max_shift_sec").unwrap_or(1.4);
            let (report, _) = mutate_project(proj_path, |p| {
                align_cuts_to_speech(p, max_shift_sec).map_err(Into::into)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_subtitle_readability" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            let max_samples = opt_f64(args, "max_samples").unwrap_or(8.0).clamp(1.0, 16.0) as usize;
            Ok(serde_json::to_value(audit_subtitle_readability(
                &proj,
                max_samples,
            )?)?)
        }
        "timeline_fix_safe_zones" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let (report, _) = mutate_project(proj_path, |p| Ok(fix_vertical_safe_zones(p)))?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_retention_pacing" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            let max_hold_sec = opt_f64(args, "max_hold_sec").unwrap_or(4.5);
            Ok(serde_json::to_value(audit_retention_pacing(
                &proj,
                max_hold_sec,
            ))?)
        }
        "audit_publish_readiness" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            let video = opt_str(args, "video").map(Path::new);
            let genre = match opt_str(args, "genre") {
                Some(g) => Some(g.parse::<DirectorGenre>().map_err(|e| anyhow!(e))?),
                None => None,
            };
            Ok(serde_json::to_value(audit_publish_readiness(
                &proj, video, genre,
            )?)?)
        }
        "timeline_pattern_interrupts" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("explainer")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let max_hold_sec = opt_f64(args, "max_hold_sec");
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(inject_pattern_interrupts(p, genre, max_hold_sec))
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_build_cold_open_hook" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let hook_sec = opt_f64(args, "hook_sec").unwrap_or(2.0);
            let sfx_dir = opt_str(args, "sfx_dir").map(Path::new);
            let teaser_text = opt_str(args, "teaser_text");
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(build_cold_open_hook(p, hook_sec, sfx_dir, teaser_text)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_audio_mix_balance" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            let video = opt_str(args, "video").map(Path::new);
            let genre = match opt_str(args, "genre") {
                Some(g) => Some(g.parse::<DirectorGenre>().map_err(|e| anyhow!(e))?),
                None => None,
            };
            Ok(serde_json::to_value(audit_audio_mix_balance(
                &proj, video, genre,
            )?)?)
        }
        "timeline_auto_balance_mix" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("explainer")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_project(proj_path, |p| Ok(auto_balance_audio_mix(p, genre)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_apply_j_cuts" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let lead_sec = opt_f64(args, "lead_sec");
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("short-drama")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let (report, _) =
                mutate_project(proj_path, |p| Ok(apply_dialogue_j_cuts(p, lead_sec, genre)))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_snap_dialogue_cuts" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let noise_db = opt_f64(args, "noise_db").unwrap_or(-34.0);
            let min_silence_sec = opt_f64(args, "min_silence_sec").unwrap_or(0.18);
            let max_shift_sec = opt_f64(args, "max_shift_sec").unwrap_or(0.90);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(snap_dialogue_cuts_to_silence(
                    p,
                    noise_db,
                    min_silence_sec,
                    max_shift_sec,
                )?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_inject_music_breath" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let breath_sec = opt_f64(args, "breath_sec").unwrap_or(0.45);
            let drop_db = opt_f64(args, "drop_db").unwrap_or(-26.0);
            let max_drops = args
                .get("max_drops")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
                .unwrap_or(2);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(inject_music_breath_dropouts(
                    p, breath_sec, drop_db, max_drops,
                ))
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_emphasize_subtitles" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("explainer")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let keywords: Vec<String> = args
                .get("keywords")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(emphasize_subtitle_keywords(p, genre, &keywords))
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_inject_riser_impacts" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let sfx_dir = Path::new(req_str(args, "sfx_dir")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("hype-montage")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let max_combos = args
                .get("max_combos")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
                .unwrap_or(2);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(inject_riser_impact_combos(p, sfx_dir, genre, max_combos)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_inject_climax_stings" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let sfx_dir = Path::new(req_str(args, "sfx_dir")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("hype-montage")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let max_stings = args
                .get("max_stings")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
                .unwrap_or(2);
            let include_visual_fx = opt_bool(args, "include_visual_fx", true);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(inject_climax_stings(
                    p,
                    sfx_dir,
                    genre,
                    max_stings,
                    include_visual_fx,
                )?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_apply_speed_ramps" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("hype-montage")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let max_ramps = args
                .get("max_ramps")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
                .unwrap_or(3);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(apply_choreographed_speed_ramps(p, genre, max_ramps))
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_spot_vector_sfx" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let sfx_dir = Path::new(req_str(args, "sfx_dir")?);
            let volume_db = opt_f64(args, "volume_db").map(|v| v as f32);
            let min_spacing = opt_f64(args, "min_spacing_sec").unwrap_or(0.8);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(spot_vector_sfx(p, sfx_dir, volume_db, min_spacing)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_shape_pacing_curve" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let curve = opt_str(args, "curve").unwrap_or("accelerando");
            let (report, _) = mutate_project(proj_path, |p| Ok(shape_pacing_curve(p, curve)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_snap_overlays_to_cuts" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let max_snap_sec = opt_f64(args, "max_snap_sec").unwrap_or(3.2);
            let (report, _) =
                mutate_project(proj_path, |p| Ok(snap_overlays_to_cuts(p, max_snap_sec)))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_polish_subtitles" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let align_to_speech = opt_bool(args, "align_to_speech", true);
            let mut glossary: Vec<(String, String)> = Vec::new();
            if let Some(arr) = args.get("replacements").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        if let Some((from, to)) = s.split_once('=') {
                            let f = from.trim();
                            if !f.is_empty() {
                                glossary.push((f.to_string(), to.trim().to_string()));
                            }
                        }
                    } else if let Some(obj) = item.as_object() {
                        let f = obj
                            .get("from")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        let t = obj.get("to").and_then(|v| v.as_str()).unwrap_or("").trim();
                        if !f.is_empty() {
                            glossary.push((f.to_string(), t.to_string()));
                        }
                    }
                }
            }
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(polish_subtitles(p, &glossary, align_to_speech)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_smooth_cut_seams" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("documentary")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let min_delta_y = opt_f64(args, "min_delta_y").unwrap_or(45.0);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(smooth_cut_luminance_seams(p, genre, min_delta_y)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_sync_broll_to_vo" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let media_paths: Vec<PathBuf> = args
                .get("media")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(PathBuf::from))
                        .collect()
                })
                .unwrap_or_default();
            let descriptions: Vec<String> = args
                .get("media_descriptions")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(ToString::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(sync_broll_to_vo(p, &media_paths, &descriptions)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_build_chapter_cards" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let chapters_raw = opt_str(args, "chapters");
            let progress_bar = opt_bool(args, "progress_bar", true);
            let accent = opt_str(args, "accent_color");
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(build_chapter_cards(p, chapters_raw, progress_bar, accent)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_story_coherence" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            let media_paths: Vec<PathBuf> = args
                .get("media")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(PathBuf::from))
                        .collect()
                })
                .unwrap_or_default();
            Ok(serde_json::to_value(audit_story_coherence(
                &proj,
                &media_paths,
            ))?)
        }
        "timeline_apply_end_card" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let headline = req_str(args, "headline")?;
            let subheadline = opt_str(args, "subheadline");
            let badge = opt_str(args, "badge");
            let duration_sec = opt_f64(args, "duration_sec").unwrap_or(2.6);
            let accent = opt_str(args, "accent_color");
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(apply_breathing_end_card(
                    p,
                    headline,
                    subheadline,
                    badge,
                    duration_sec,
                    accent,
                )?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_balance_live_ambience" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let target_ambience_db = opt_f64(args, "target_ambience_db").unwrap_or(-24.0);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(balance_live_ambience(p, target_ambience_db)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_visual_overlays" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_visual_overlays(&proj))?)
        }
        "timeline_reposition_overlays_for_subject" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let (report, _) =
                mutate_project(proj_path, |p| Ok(reposition_overlays_for_subject(p)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_rebalance_subtitle_phrasing" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let (report, _) = mutate_project(proj_path, |p| Ok(rebalance_subtitle_phrasing(p)))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_apply_focal_ken_burns" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let max_zoom_scale = opt_f64(args, "max_zoom_scale").unwrap_or(1.08);
            let (report, _) =
                mutate_project(proj_path, |p| Ok(apply_focal_ken_burns(p, max_zoom_scale)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_audio_continuity" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_audio_continuity(&proj))?)
        }
        "audit_clip_framing" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_clip_framing(&proj)?)?)
        }
        "timeline_upgrade_closing_hero" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let min_hold_sec = opt_f64(args, "min_hold_sec").unwrap_or(1.8);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(upgrade_closing_hero_shot(p, min_hold_sec)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_transition_harmony" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_transition_harmony(&proj)?)?)
        }
        "timeline_rebalance_transitions" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("documentary")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let (report, _) =
                mutate_project(proj_path, |p| Ok(rebalance_genre_transitions(p, genre)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_visual_pacing" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_visual_pacing(&proj)?)?)
        }
        "timeline_apply_outro_hold" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let extra_hold_sec = opt_f64(args, "extra_hold_sec").unwrap_or(0.6);
            let fade_sec = opt_f64(args, "fade_sec").unwrap_or(1.1);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(apply_outro_breathing_hold(p, extra_hold_sec, fade_sec)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_shot_boundaries" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let threshold = opt_f64(args, "threshold").unwrap_or(0.24);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_shot_boundaries(
                &proj, threshold,
            )?)?)
        }
        "timeline_clean_shot_boundaries" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let threshold = opt_f64(args, "threshold").unwrap_or(0.24);
            let (report, _) =
                mutate_project(proj_path, |p| Ok(clean_shot_boundaries(p, threshold)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_color_consistency" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_color_consistency(&proj)?)?)
        }
        "timeline_match_shot_color" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let strength = opt_f64(args, "strength").unwrap_or(0.65);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(match_shot_color_consistency(p, strength)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_baked_text_collisions" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let samples = opt_u64(args, "samples_per_clip").unwrap_or(3) as usize;
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_baked_text_collisions(
                &proj, samples,
            )?)?)
        }
        "timeline_clean_baked_text" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let samples = opt_u64(args, "samples_per_clip").unwrap_or(3) as usize;
            let (report, _) =
                mutate_project(proj_path, |p| Ok(clean_baked_text_windows(p, samples)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_eyetrace_framing" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_eyetrace_framing(&proj)?)?)
        }
        "timeline_optimize_eyetrace" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let (report, _) = mutate_project(proj_path, |p| Ok(optimize_eyetrace_framing(p)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_subtitle_hygiene" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_subtitle_hygiene(&proj)?)?)
        }
        "timeline_heal_subtitles" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let (report, _) = mutate_project(proj_path, |p| Ok(heal_subtitle_hygiene(p)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_blank_frames" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_blank_frames(&proj)?)?)
        }
        "timeline_clean_blank_frames" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let (report, _) = mutate_project(proj_path, |p| Ok(clean_blank_frames(p)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_speech_cuts" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_speech_cuts(&proj)?)?)
        }
        "timeline_clean_speech_cuts" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let (report, _) = mutate_project(proj_path, |p| Ok(clean_speech_cuts(p)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_title_framing" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_title_framing(&proj)?)?)
        }
        "timeline_fix_title_framing" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let (report, _) = mutate_project(proj_path, |p| Ok(fix_title_framing(p)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "audit_dialogue_overlaps" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_dialogue_overlaps(&proj)?)?)
        }
        "timeline_clean_dialogue_overlaps" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let (report, _) = mutate_project(proj_path, |p| Ok(clean_dialogue_overlaps(p)?))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_apply_look" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("explore-vlog")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let lut_dir = opt_str(args, "lut_dir").map(Path::new);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(apply_genre_cinema_look(p, genre, lut_dir))
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_snap_beats" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let bgm = Path::new(req_str(args, "bgm")?);
            let source_in = opt_f64(args, "source_in_sec").unwrap_or(0.0);
            let max_shift = opt_f64(args, "max_shift_sec").unwrap_or(0.25);
            let prefer_bars = opt_bool(args, "prefer_bars", false);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(snap_timeline_to_beats(
                    p,
                    bgm,
                    source_in,
                    max_shift,
                    prefer_bars,
                )?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "media_track_subject" => {
            let media = Path::new(req_str(args, "media")?);
            let in_sec = opt_f64(args, "in_sec").unwrap_or(0.0);
            let out_sec = opt_f64(args, "out_sec").unwrap_or(3.0);
            let sample_fps = opt_f64(args, "sample_fps").unwrap_or(3.0);
            Ok(serde_json::to_value(probe_subject_trajectory(
                media, in_sec, out_sec, sample_fps,
            )?)?)
        }
        "media_download_face_model" => {
            let dest = opt_str(args, "dest_dir").map(Path::new);
            let p = download_face_model(dest)?;
            Ok(json!({ "model_path": p.to_string_lossy() }))
        }
        "media_detect_faces" => {
            let media = Path::new(req_str(args, "media")?);
            let in_sec = opt_f64(args, "in_sec").unwrap_or(0.0);
            let out_sec = opt_f64(args, "out_sec").unwrap_or(3.0);
            let sample_fps = opt_f64(args, "sample_fps").unwrap_or(3.0);
            let model_path = opt_str(args, "model_path").map(Path::new);
            Ok(serde_json::to_value(detect_faces_in_clip(
                media, in_sec, out_sec, sample_fps, model_path,
            )?)?)
        }
        "timeline_auto_reframe" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let sample_fps = opt_f64(args, "sample_fps").unwrap_or(3.0);
            let dynamic = opt_bool(args, "dynamic", true);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(auto_reframe_project(p, sample_fps, dynamic)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_auto_punch_in" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let scale = opt_f64(args, "scale").unwrap_or(1.12);
            let j_cut = opt_f64(args, "j_cut_lead_sec").unwrap_or(0.10);
            let (report, _) =
                mutate_project(proj_path, |p| Ok(auto_punch_in_project(p, scale, j_cut)))?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_import_bilingual" => {
            let proj_path = Path::new(req_str(args, "project")?);
            if let Some(srt_path) = opt_str(args, "srt_path") {
                let raw = std::fs::read_to_string(srt_path)?;
                let style = parse_subtitle_style(opt_str(args, "style").or(Some("cinema")))?;
                let pos = parse_subtitle_position(opt_str(args, "position"))?;
                let (ids, _) = mutate_project(proj_path, |p| {
                    Ok(import_bilingual_srt(p, &raw, style, pos)?)
                })?;
                Ok(json!({ "mode": "srt", "created_ids": ids, "count": ids.len() }))
            } else {
                let translations: Vec<String> = args
                    .get("translations")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(ToString::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let (updated, _) = mutate_project(proj_path, |p| {
                    Ok(apply_bilingual_translations(p, &translations))
                })?;
                Ok(json!({ "mode": "batch_translations", "updated_count": updated }))
            }
        }
        "timeline_auto_grade" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let target_y = opt_f64(args, "target_y");
            let soften_seams = opt_bool(args, "soften_seams", true);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(auto_grade_project(p, target_y, soften_seams)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "timeline_add_split_screen" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let left_source = req_str(args, "left_source")?.to_string();
            let right_source = req_str(args, "right_source")?.to_string();
            let left_in = opt_f64(args, "left_in_sec").unwrap_or(0.0);
            let right_in = opt_f64(args, "right_in_sec").unwrap_or(0.0);
            let at = opt_f64(args, "timeline_start_sec").unwrap_or(0.0);
            let dur = req_f64(args, "duration_sec")?;
            let layout = match opt_str(args, "layout").unwrap_or("side_by_side") {
                "top_bottom" | "top-bottom" | "vertical" => SplitScreenLayout::TopBottom,
                _ => SplitScreenLayout::SideBySide,
            };
            let border_width = opt_u32(args, "border_width", 4);
            let border_color = opt_str(args, "border_color").map(ToString::to_string);
            let left_label = opt_str(args, "left_label").map(ToString::to_string);
            let right_label = opt_str(args, "right_label").map(ToString::to_string);
            let accent_color = opt_str(args, "accent_color").map(ToString::to_string);
            let (ids, inspection) = mutate_project(proj_path, |p| {
                Ok(p.add_split_screen(
                    left_source,
                    right_source,
                    left_in,
                    right_in,
                    at,
                    dur,
                    layout,
                    border_width,
                    border_color,
                    left_label,
                    right_label,
                    accent_color,
                )?)
            })?;
            Ok(json!({ "added_ids": ids, "timeline": inspection }))
        }
        "timeline_add_bar_chart" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let start_sec = req_f64(args, "start_sec")?;
            let end_sec = req_f64(args, "end_sec")?;
            let x = opt_f64(args, "x").unwrap_or(0.5);
            let y = opt_f64(args, "y").unwrap_or(0.52);
            let title = req_str(args, "title")?.to_string();
            let accent_color = opt_str(args, "accent_color")
                .unwrap_or("#38BDF8")
                .to_string();
            let theme = match opt_str(args, "theme").unwrap_or("dark") {
                "light" => WeChatTheme::Light,
                _ => WeChatTheme::Dark,
            };
            let items: Vec<BarChartItem> = serde_json::from_value(
                args.get("items")
                    .cloned()
                    .ok_or_else(|| anyhow!("missing required array 'items'"))?,
            )?;
            let (id, inspection) = mutate_project(proj_path, |p| {
                Ok(p.add_vector_overlay(
                    start_sec,
                    end_sec,
                    x,
                    y,
                    VectorOverlayKind::BarChart {
                        title,
                        items,
                        accent_color,
                        theme,
                    },
                )?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_callout" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let start_sec = req_f64(args, "start_sec")?;
            let end_sec = req_f64(args, "end_sec")?;
            let x = opt_f64(args, "x").unwrap_or(0.30);
            let y = opt_f64(args, "y").unwrap_or(0.30);
            let target_x = req_f64(args, "target_x")? as f32;
            let target_y = req_f64(args, "target_y")? as f32;
            let label = req_str(args, "label")?.to_string();
            let sublabel = opt_str(args, "sublabel").unwrap_or("").to_string();
            let accent_color = opt_str(args, "accent_color")
                .unwrap_or("#2DD4BF")
                .to_string();
            let theme = match opt_str(args, "theme").unwrap_or("dark") {
                "light" => WeChatTheme::Light,
                _ => WeChatTheme::Dark,
            };
            let (id, inspection) = mutate_project(proj_path, |p| {
                Ok(p.add_vector_overlay(
                    start_sec,
                    end_sec,
                    x,
                    y,
                    VectorOverlayKind::CalloutPointer {
                        target_x,
                        target_y,
                        label,
                        sublabel,
                        accent_color,
                        theme,
                    },
                )?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "timeline_add_highlight_box" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let start_sec = req_f64(args, "start_sec")?;
            let end_sec = req_f64(args, "end_sec")?;
            let box_x = req_f64(args, "box_x")? as f32;
            let box_y = req_f64(args, "box_y")? as f32;
            let box_w = req_f64(args, "box_w")? as f32;
            let box_h = req_f64(args, "box_h")? as f32;
            let label = opt_str(args, "label").map(ToString::to_string);
            let accent_color = opt_str(args, "accent_color")
                .unwrap_or("#D6A35D")
                .to_string();
            let (id, inspection) = mutate_project(proj_path, |p| {
                Ok(p.add_vector_overlay(
                    start_sec,
                    end_sec,
                    box_x as f64,
                    box_y as f64,
                    VectorOverlayKind::HighlightBox {
                        box_x,
                        box_y,
                        box_w,
                        box_h,
                        label,
                        accent_color,
                    },
                )?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "asset_synth_luts" => {
            let dir = Path::new(req_str(args, "dir")?);
            let files = synthesize_cinema_luts(dir)?;
            let paths: Vec<String> = files
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            Ok(json!({ "created": paths }))
        }
        "timeline_set_audio_visualizer" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let style = opt_str(args, "style").unwrap_or("spectrum_bars");
            let cfg = match style {
                "none" | "off" | "clear" => None,
                "waveform" | "wave" => Some(AudioVisualizerConfig {
                    style: AudioVisualizerStyle::Waveform,
                    x_ratio: opt_f64(args, "x_ratio").unwrap_or(0.10) as f32,
                    y_ratio: opt_f64(args, "y_ratio").unwrap_or(0.76) as f32,
                    width_ratio: opt_f64(args, "width_ratio").unwrap_or(0.80) as f32,
                    height_ratio: opt_f64(args, "height_ratio").unwrap_or(0.10) as f32,
                    color: opt_str(args, "color").unwrap_or("#38BDF8").to_string(),
                    opacity: opt_f64(args, "opacity").unwrap_or(0.85) as f32,
                }),
                _ => Some(AudioVisualizerConfig {
                    style: AudioVisualizerStyle::SpectrumBars,
                    x_ratio: opt_f64(args, "x_ratio").unwrap_or(0.10) as f32,
                    y_ratio: opt_f64(args, "y_ratio").unwrap_or(0.76) as f32,
                    width_ratio: opt_f64(args, "width_ratio").unwrap_or(0.80) as f32,
                    height_ratio: opt_f64(args, "height_ratio").unwrap_or(0.10) as f32,
                    color: opt_str(args, "color").unwrap_or("#38BDF8").to_string(),
                    opacity: opt_f64(args, "opacity").unwrap_or(0.85) as f32,
                }),
            };
            let (_, inspection) = mutate_project(proj_path, |p| {
                p.audio_visualizer = cfg;
                Ok(())
            })?;
            Ok(json!({ "timeline": inspection }))
        }
        "video_analyze" => {
            let media = Path::new(req_str(args, "media")?);
            let out_dir = Path::new(req_str(args, "out_dir")?);
            let opts = AnalyzeOptions {
                max_shots: opt_u32(args, "max_shots", 24) as usize,
                scene_threshold: opt_f64(args, "scene_threshold").unwrap_or(0.30),
                language: opt_str(args, "language")
                    .map(ToString::to_string)
                    .or_else(|| Some("zh".to_string())),
                asr_model_name: opt_str(args, "asr_model").unwrap_or("base").to_string(),
                asr_model_path: None,
                run_asr: opt_bool(args, "run_asr", true),
                use_gpu_asr: opt_bool(args, "use_gpu_asr", true),
            };
            Ok(serde_json::to_value(analyze_video(media, out_dir, &opts)?)?)
        }
        "asr_download_model" => {
            let model = opt_str(args, "model").unwrap_or("base");
            let dest_dir = opt_str(args, "dest_dir").map(PathBuf::from);
            let path = download_whisper_model(model, dest_dir.as_deref())?;
            Ok(json!({ "model": model, "path": path.to_string_lossy() }))
        }
        "director_analyze" => {
            let paths_val = args
                .get("media")
                .and_then(|v| v.as_array())
                .ok_or_else(|| anyhow!("missing required array 'media'"))?;
            let paths: Vec<PathBuf> = paths_val
                .iter()
                .filter_map(|v| v.as_str().map(PathBuf::from))
                .collect();
            Ok(serde_json::to_value(analyze_media_library(&paths)?)?)
        }
        "director_auto_edit" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("explainer")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let paths_val = args
                .get("media")
                .and_then(|v| v.as_array())
                .ok_or_else(|| anyhow!("missing required array 'media'"))?;
            let media_paths: Vec<PathBuf> = paths_val
                .iter()
                .filter_map(|v| v.as_str().map(PathBuf::from))
                .collect();
            let chapters: Vec<String> = match args.get("chapters") {
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|v| v.as_str())
                    .flat_map(parse_chapter_list)
                    .collect(),
                Some(Value::String(s)) => parse_chapter_list(s),
                _ => Vec::new(),
            };
            let work_dir = opt_str(args, "work_dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    proj_path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| PathBuf::from("."))
                });
            let opts = DirectorAutoEditOptions {
                project_name: opt_str(args, "name")
                    .unwrap_or("director-project")
                    .to_string(),
                genre,
                media_paths,
                media_descriptions: args
                    .get("media_descriptions")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(ToString::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
                voice_text: opt_str(args, "voice_text").map(ToString::to_string),
                voice_name: opt_str(args, "voice_name").map(ToString::to_string),
                voice_rate: opt_str(args, "voice_rate").map(ToString::to_string),
                bgm_path: opt_str(args, "bgm_path").map(PathBuf::from),
                bgm_source_in_sec: opt_f64(args, "bgm_source_in_sec").unwrap_or(0.0),
                title: opt_str(args, "title").map(ToString::to_string),
                subtitle_author: opt_str(args, "subtitle_author").map(ToString::to_string),
                chapters,
                quote_highlight: opt_str(args, "quote_highlight").map(ToString::to_string),
                target_duration_sec: opt_f64(args, "target_duration_sec"),
                work_dir,
                allow_offline_tts: opt_bool(args, "allow_offline_tts", true),
            };
            let (proj, report) = director_auto_edit(&opts)?;
            with_project_lock(proj_path, || {
                save_project(proj_path, &proj)?;
                let _ = touch_preview_state(proj_path, "mcp")?;
                Ok(())
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "director_polish" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let snap_beats = opt_bool(args, "snap_beats", true);
            let auto_reframe = opt_bool(args, "auto_reframe", false);
            let auto_grade = opt_bool(args, "auto_grade", true);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(director_polish(p, snap_beats, auto_reframe, auto_grade)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "director_master_finish" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let sfx_dir = Path::new(req_str(args, "sfx_dir")?);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("explainer")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(director_master_finish(p, genre, sfx_dir)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "director_build_delivery_pack" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let out_dir = Path::new(req_str(args, "out_dir")?);
            let video = opt_str(args, "video").map(Path::new);
            let genre: DirectorGenre = opt_str(args, "genre")
                .unwrap_or("explainer")
                .parse()
                .map_err(|e: String| anyhow!(e))?;
            let proj = load_project(proj_path)?;
            Ok(serde_json::to_value(build_social_delivery_pack(
                &proj, out_dir, video, genre,
            )?)?)
        }
        "director_review_pack" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let out_dir = Path::new(req_str(args, "out_dir")?);
            let p = load_project(proj_path)?;
            Ok(serde_json::to_value(director_review_pack(&p, out_dir)?)?)
        }
        "transcript_inspect" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let p = load_project(proj_path)?;
            let min_pause = opt_f64(args, "min_pause_sec").unwrap_or(0.35);
            let tx = if let Some(asr_path) = opt_str(args, "asr_json") {
                let raw = std::fs::read_to_string(asr_path)?;
                let asr: kumocut_render::AsrTranscript =
                    serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
                build_editable_transcript(&p, &asr, min_pause)
            } else {
                build_editable_transcript_from_subtitles(&p, min_pause)
            };
            Ok(serde_json::to_value(tx)?)
        }
        "transcript_trim_fillers" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let min_pause = opt_f64(args, "min_pause_sec").unwrap_or(0.35);
            let asr_json_path = opt_str(args, "asr_json").map(PathBuf::from);
            let opts = TextEditOptions {
                remove_fillers: !opt_bool(args, "keep_fillers", false),
                max_pause_sec: Some(opt_f64(args, "max_pause_sec").unwrap_or(0.40)),
                breath_pad_sec: opt_f64(args, "breath_pad_sec").unwrap_or(0.14),
                extra_fillers: args
                    .get("extra_fillers")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                ..Default::default()
            };
            let (report, _) = mutate_project(proj_path, |p| {
                let tx = if let Some(ref ap) = asr_json_path {
                    let raw = std::fs::read_to_string(ap)?;
                    let asr: kumocut_render::AsrTranscript =
                        serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
                    build_editable_transcript(p, &asr, min_pause)
                } else {
                    build_editable_transcript_from_subtitles(p, min_pause)
                };
                Ok(apply_text_edits(p, &tx, &opts)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "transcript_apply_edits" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let min_pause = opt_f64(args, "min_pause_sec").unwrap_or(0.35);
            let asr_json_path = opt_str(args, "asr_json").map(PathBuf::from);
            let parse_ids = |key: &str| -> Vec<usize> {
                args.get(key)
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_u64)
                            .map(|v| v as usize)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let opts = TextEditOptions {
                remove_fillers: opt_bool(args, "remove_fillers", false),
                max_pause_sec: args.get("max_pause_sec").and_then(Value::as_f64),
                breath_pad_sec: opt_f64(args, "breath_pad_sec").unwrap_or(0.14),
                delete_ids: parse_ids("delete_ids"),
                keep_ids: parse_ids("keep_ids"),
                reorder_ids: parse_ids("reorder_ids"),
                ..Default::default()
            };
            let (report, _) = mutate_project(proj_path, |p| {
                let tx = if let Some(ref ap) = asr_json_path {
                    let raw = std::fs::read_to_string(ap)?;
                    let asr: kumocut_render::AsrTranscript =
                        serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
                    build_editable_transcript(p, &asr, min_pause)
                } else {
                    build_editable_transcript_from_subtitles(p, min_pause)
                };
                Ok(apply_text_edits(p, &tx, &opts)?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "audio_remix_bgm" => {
            let bgm = Path::new(req_str(args, "bgm")?);
            let target_duration = req_f64(args, "target_duration_sec")?;
            let out = Path::new(req_str(args, "out")?);
            let report = remix_bgm_to_duration(bgm, target_duration, out)?;
            Ok(serde_json::to_value(report)?)
        }
        "audio_enhance_speech" => {
            let input = Path::new(req_str(args, "input")?);
            let out = Path::new(req_str(args, "out")?);
            let preset_str = opt_str(args, "preset").unwrap_or("broadcast_warm");
            let preset: VoicePolishPreset = preset_str.parse().map_err(|e: String| anyhow!(e))?;
            let report = enhance_speech_file(input, out, preset)?;
            Ok(serde_json::to_value(report)?)
        }
        "docu_plan_gaps" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let min_gap = opt_f64(args, "min_gap_sec").unwrap_or(1.5);
            let speech_pad = opt_f64(args, "speech_pad_sec").unwrap_or(0.25);
            let reserve = opt_f64(args, "reserve_ambient_ratio").unwrap_or(0.28);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(plan_documentary_gaps(p, min_gap, speech_pad, reserve))
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "docu_add_narration" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let start_sec = req_f64(args, "start_sec")?;
            let end_sec = req_f64(args, "end_sec")?;
            let text = req_str(args, "text")?.to_string();
            let voice = opt_str(args, "voice").map(ToString::to_string);
            let rate = opt_str(args, "rate").map(ToString::to_string);
            let evidence_note = opt_str(args, "evidence_note").map(ToString::to_string);
            let fact_checked = opt_bool(args, "fact_checked", false);
            let (id, inspection) = mutate_project(proj_path, |p| {
                Ok(p.add_narration_segment(
                    start_sec,
                    end_sec,
                    text,
                    voice,
                    rate,
                    evidence_note,
                    fact_checked,
                )?)
            })?;
            Ok(json!({ "added_id": id, "timeline": inspection }))
        }
        "docu_synth_segment" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let seg_id = req_str(args, "seg_id")?.to_string();
            let cache_dir = PathBuf::from(req_str(args, "cache_dir")?);
            let allow_offline = opt_bool(args, "allow_offline_tts", true);
            let (report, _) = mutate_project(proj_path, |p| {
                Ok(synth_narration_segment(
                    p,
                    &seg_id,
                    &cache_dir,
                    allow_offline,
                )?)
            })?;
            Ok(serde_json::to_value(report)?)
        }
        "docu_audit" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let p = load_project(proj_path)?;
            Ok(serde_json::to_value(audit_documentary(&p))?)
        }
        "docu_export_bundle" => {
            let proj_path = Path::new(req_str(args, "project")?);
            let out_dir = Path::new(req_str(args, "out_dir")?);
            let crf = opt_u32(args, "crf", 20) as u8;
            let preset = opt_str(args, "preset").unwrap_or("veryfast").to_string();
            let target_lufs = opt_f64(args, "target_lufs");
            let p = load_project(proj_path)?;
            let report = export_documentary_bundle(
                &p,
                out_dir,
                RenderOptions {
                    output_path: out_dir.join("final.mp4"),
                    crf,
                    preset,
                    font_name: None,
                    backend: RenderBackend::Auto,
                    target_lufs,
                    hw_accel: false,
                },
            )?;
            Ok(serde_json::to_value(report)?)
        }
        "library_register_link" => {
            let lib_path = Path::new(req_str(args, "library")?);
            let url = req_str(args, "url")?;
            let title = opt_str(args, "title").map(ToString::to_string);
            let local_path = opt_str(args, "local_path").map(PathBuf::from);
            let notes = opt_str(args, "notes").map(ToString::to_string);
            let tags: Vec<String> = args
                .get("tags")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let mut lib = AssetLibrary::load(lib_path)?;
            let rep = lib.register_link(url, title, local_path.as_deref(), tags, notes)?;
            lib.save(lib_path)?;
            Ok(serde_json::to_value(rep)?)
        }
        "library_list" => {
            let lib_path = Path::new(req_str(args, "library")?);
            let lib = AssetLibrary::load(lib_path)?;
            let platform =
                opt_str(args, "platform").and_then(|s| match s.to_ascii_lowercase().as_str() {
                    "douyin" => Some(PlatformKind::Douyin),
                    "bilibili" => Some(PlatformKind::Bilibili),
                    "youtube" => Some(PlatformKind::YouTube),
                    "local" => Some(PlatformKind::Local),
                    "other" => Some(PlatformKind::Other),
                    _ => None,
                });
            let state = match opt_str(args, "state") {
                Some(s) => Some(s.parse::<AssetLifecycleState>().map_err(|e| anyhow!(e))?),
                None => None,
            };
            let query = opt_str(args, "query");
            let hits = lib.list_filtered(platform, state, query);
            Ok(serde_json::to_value(hits)?)
        }
        "provider_list" => {
            let reg = match opt_str(args, "registry") {
                Some(p) => ProviderRegistry::load_or_init(Path::new(p))?,
                None => ProviderRegistry::default_builtin(),
            };
            Ok(serde_json::to_value(reg)?)
        }
        "provider_probe" => {
            let provider_id = req_str(args, "provider_id")?;
            let account_id = opt_str(args, "account_id");
            let reg = match opt_str(args, "registry") {
                Some(p) => ProviderRegistry::load_or_init(Path::new(p))?,
                None => ProviderRegistry::default_builtin(),
            };
            Ok(serde_json::to_value(probe_provider_account(
                &reg,
                provider_id,
                account_id,
            ))?)
        }
        "media_generate_thumbnail" => {
            let out = Path::new(req_str(args, "out")?);
            let headline = req_str(args, "headline")?;
            let subheadline = opt_str(args, "subheadline").unwrap_or("");
            let badge = opt_str(args, "badge").unwrap_or("");
            let accent = opt_str(args, "accent").unwrap_or("#F59E0B");
            let time_sec = opt_f64(args, "time_sec");
            let width = opt_f64(args, "width").unwrap_or(1280.0).max(320.0) as u32;
            let height = opt_f64(args, "height").unwrap_or(720.0).max(180.0) as u32;
            let samples = opt_f64(args, "samples").unwrap_or(8.0).clamp(3.0, 16.0) as usize;
            let layout = ThumbnailLayout::from_str_opt(opt_str(args, "layout"));
            let report = if let Some(proj_str) = opt_str(args, "project") {
                let p = load_project(Path::new(proj_str))?;
                render_project_thumbnail_poster_with_layout(
                    &p,
                    out,
                    headline,
                    subheadline,
                    badge,
                    accent,
                    width,
                    height,
                    samples.clamp(2, 6),
                    layout,
                )?
            } else {
                let media = Path::new(req_str(args, "media")?);
                render_thumbnail_poster_with_layout(
                    media,
                    out,
                    headline,
                    subheadline,
                    badge,
                    accent,
                    time_sec,
                    width,
                    height,
                    samples,
                    layout,
                )?
            };
            Ok(serde_json::to_value(report)?)
        }
        "media_probe_hw" => Ok(json!({ "encoders": detect_available_hw_encoders() })),
        "media_make_proxies" => {
            let project_path = Path::new(req_str(args, "project")?);
            let out_dir = Path::new(req_str(args, "out_dir")?);
            let max_width = opt_f64(args, "max_width").unwrap_or(960.0).max(160.0) as u32;
            let p = load_project(project_path)?;
            let (proxied, report) = generate_project_proxies(&p, out_dir, max_width)?;
            let out_proj = opt_str(args, "out_project").map(PathBuf::from);
            if let Some(ref op) = out_proj {
                save_project(op, &proxied)?;
            }
            Ok(json!({
                "report": report,
                "out_project": out_proj.map(|x| x.to_string_lossy().to_string())
            }))
        }
        "media_export_gif" => {
            let media = Path::new(req_str(args, "media")?);
            let out = Path::new(req_str(args, "out")?);
            let opts = GifExportOptions {
                start_sec: opt_f64(args, "start_sec").unwrap_or(0.0),
                duration_sec: opt_f64(args, "duration_sec").unwrap_or(3.5),
                width: opt_f64(args, "width").unwrap_or(480.0).max(160.0) as u32,
                fps: opt_f64(args, "fps").unwrap_or(12.0).max(5.0) as u32,
            };
            Ok(serde_json::to_value(export_animated_preview(
                media, out, &opts,
            )?)?)
        }
        "media_detect_framing_bars" => {
            let media = Path::new(req_str(args, "media")?);
            let sample_sec = opt_f64(args, "sample_sec").unwrap_or(4.0);
            Ok(serde_json::to_value(detect_framing_bars(
                media, sample_sec,
            )?)?)
        }
        "media_compare_shots" => {
            let media_a = Path::new(req_str(args, "media_a")?);
            let time_a = opt_f64(args, "time_a").unwrap_or(0.0);
            let media_b = Path::new(req_str(args, "media_b")?);
            let time_b = opt_f64(args, "time_b").unwrap_or(0.0);
            Ok(serde_json::to_value(compare_media_shots(
                media_a, time_a, media_b, time_b,
            )?)?)
        }
        "media_probe_visual_profile" => {
            let media = Path::new(req_str(args, "media")?);
            Ok(serde_json::to_value(probe_media_visual_profile(media)?)?)
        }
        "media_detect_baked_text" => {
            let media = Path::new(req_str(args, "media")?);
            let samples = opt_f64(args, "samples").unwrap_or(4.0).clamp(2.0, 8.0) as usize;
            Ok(serde_json::to_value(detect_media_baked_text(
                media, samples,
            )?)?)
        }
        "director_extract_shorts" => {
            let media = Path::new(req_str(args, "media")?);
            let auto_asr = opt_bool(args, "auto_asr", false);
            let asr_model = opt_str(args, "asr_model").unwrap_or("base");
            let language = opt_str(args, "language").unwrap_or("zh");
            let transcript: Option<AsrTranscript> = match opt_str(args, "asr_json") {
                Some(p) => Some(serde_json::from_str(&std::fs::read_to_string(p)?)?),
                None if auto_asr => try_auto_transcribe_for_shorts(media, asr_model, language),
                None => None,
            };
            let min_dur = opt_f64(args, "min_dur_sec").unwrap_or(12.0);
            let max_dur = opt_f64(args, "max_dur_sec").unwrap_or(35.0);
            let max_clips = opt_f64(args, "max_clips").unwrap_or(3.0).clamp(1.0, 10.0) as usize;
            let report =
                extract_viral_shorts(media, transcript.as_ref(), min_dur, max_dur, max_clips)?;
            let mut built_projects = Vec::new();
            if let Some(dir_str) = opt_str(args, "build_project_dir") {
                let dir = Path::new(dir_str);
                std::fs::create_dir_all(dir)?;
                for cand in &report.candidates {
                    let pname = format!("short_{}", cand.rank);
                    let sp = build_short_project_from_candidate(
                        &pname,
                        media,
                        cand,
                        transcript.as_ref(),
                    )?;
                    let out_json = dir.join(format!("{pname}.timeline.json"));
                    save_project(&out_json, &sp)?;
                    built_projects.push(out_json.to_string_lossy().to_string());
                }
            }
            Ok(json!({ "report": report, "built_projects": built_projects }))
        }
        "media_select_highlight" => {
            let media = Path::new(req_str(args, "media")?);
            let duration = opt_f64(args, "duration_sec").unwrap_or(4.0).max(0.5);
            let windows = opt_f64(args, "max_windows").unwrap_or(6.0).clamp(3.0, 8.0) as usize;
            let use_face_bonus = opt_bool(args, "use_face_bonus", true);
            Ok(serde_json::to_value(select_best_clip_segment(
                media,
                duration,
                windows,
                use_face_bonus,
            )?)?)
        }
        "director_match_broll" => {
            let beats: Vec<BrollBeatQuery> = if let Some(val) = args.get("beats") {
                serde_json::from_value(val.clone())?
            } else if let Some(p) = opt_str(args, "beats_json") {
                serde_json::from_str(&std::fs::read_to_string(p)?)?
            } else {
                return Err(anyhow!("provide 'beats' array or 'beats_json' path"));
            };
            let candidates: Vec<BrollCandidate> = if let Some(val) = args.get("candidates") {
                serde_json::from_value(val.clone())?
            } else if let Some(p) = opt_str(args, "candidates_json") {
                serde_json::from_str(&std::fs::read_to_string(p)?)?
            } else {
                return Err(anyhow!(
                    "provide 'candidates' array or 'candidates_json' path"
                ));
            };
            Ok(serde_json::to_value(match_broll_to_script(
                &beats,
                &candidates,
            ))?)
        }
        "render_multi_aspect" => {
            let project_path = Path::new(req_str(args, "project")?);
            let out_dir = Path::new(req_str(args, "out_dir")?);
            let p = load_project(project_path)?;
            let mut presets = Vec::new();
            if let Some(arr) = args.get("presets").and_then(|v| v.as_array()) {
                for item in arr {
                    let s = item.as_str().unwrap_or("");
                    let preset = match s.to_ascii_lowercase().replace([':', '-'], "x").as_str() {
                        "16x9" | "landscape" | "landscape_16x9" => ProjectPreset::Landscape16x9,
                        "9x16" | "vertical" | "short_drama_9x16" => ProjectPreset::ShortDrama9x16,
                        "1x1" | "square" | "square_1x1" => ProjectPreset::Square1x1,
                        other => {
                            return Err(anyhow!("unknown preset '{other}'"));
                        }
                    };
                    if !presets.contains(&preset) {
                        presets.push(preset);
                    }
                }
            }
            if presets.is_empty() {
                presets = vec![
                    ProjectPreset::Landscape16x9,
                    ProjectPreset::ShortDrama9x16,
                    ProjectPreset::Square1x1,
                ];
            }
            let crf = opt_f64(args, "crf").unwrap_or(20.0).clamp(0.0, 51.0) as u8;
            let preset = opt_str(args, "preset").unwrap_or("veryfast").to_string();
            let disable_lufs = opt_bool(args, "disable_lufs", false);
            let target_lufs = if disable_lufs {
                None
            } else {
                opt_f64(args, "target_lufs").or(Some(-16.0))
            };
            let opts = RenderOptions {
                output_path: out_dir.join("placeholder.mp4"),
                crf,
                preset,
                backend: RenderBackend::Auto,
                target_lufs,
                ..Default::default()
            };
            Ok(serde_json::to_value(export_multi_aspect(
                &p, out_dir, &presets, &opts,
            )?)?)
        }
        "timeline_export_fcpxml" => {
            let project_path = Path::new(req_str(args, "project")?);
            let out_path = Path::new(req_str(args, "out")?);
            let p = load_project(project_path)?;
            let xml = export_fcpxml(&p);
            if let Some(parent) = out_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(out_path, &xml)?;
            Ok(json!({
                "format": "fcpxml_1_10",
                "output_path": out_path.to_string_lossy(),
                "bytes": xml.len(),
                "clips": p.video_track.len(),
                "transitions": p.transitions.len(),
                "markers": p.markers.len() + p.protected_zones.len()
            }))
        }
        "timeline_export_subtitles" => {
            let project_path = Path::new(req_str(args, "project")?);
            let out_path = Path::new(req_str(args, "out")?);
            let format = opt_str(args, "format")
                .unwrap_or("srt")
                .to_ascii_lowercase();
            let p = load_project(project_path)?;
            let body = if format == "vtt" {
                export_vtt(&p)
            } else {
                export_srt(&p)
            };
            if let Some(parent) = out_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(out_path, &body)?;
            Ok(json!({
                "format": if format == "vtt" { "vtt" } else { "srt" },
                "output_path": out_path.to_string_lossy(),
                "bytes": body.len(),
                "subtitle_count": p.subtitle_track.len()
            }))
        }
        "timeline_export_chapters" => {
            let project_path = Path::new(req_str(args, "project")?);
            let out_path = Path::new(req_str(args, "out")?);
            let p = load_project(project_path)?;
            let body = export_chapters_text(&p);
            if let Some(parent) = out_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(out_path, &body)?;
            Ok(json!({
                "output_path": out_path.to_string_lossy(),
                "bytes": body.len(),
                "chapters_text": body
            }))
        }
        "timeline_export_edl" => {
            let project_path = Path::new(req_str(args, "project")?);
            let out_path = Path::new(req_str(args, "out")?);
            let p = load_project(project_path)?;
            let edl = export_edl(&p);
            if let Some(parent) = out_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(out_path, &edl)?;
            Ok(json!({
                "format": "cmx_3600_edl",
                "output_path": out_path.to_string_lossy(),
                "bytes": edl.len(),
                "clips": p.video_track.len(),
                "transitions": p.transitions.len(),
                "markers": p.markers.len() + p.protected_zones.len()
            }))
        }
        "asset_fetch_cc0_starter" => {
            let out_dir = Path::new(req_str(args, "dir")?);
            let catalog = opt_str(args, "catalog").map(PathBuf::from);
            Ok(serde_json::to_value(fetch_bigsoundbank_cc0_starter(
                out_dir,
                catalog.as_deref(),
            )?)?)
        }
        other => Err(anyhow!("unknown tool: {other}")),
    }
}

fn tool_definitions() -> Value {
    Value::Array(vec![
        json!({
            "name": "project_init",
            "description": "Create a new declarative kumocut JSON timeline project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Path to .timeline.json file" },
                    "name": { "type": "string" },
                    "preset": { "type": "string", "enum": ["short-drama-9x16", "landscape-16x9", "square-1x1"] }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_inspect",
            "description": "Inspect timeline structure, short IDs, computed clip spans, SFX effective start times, overlays, transitions, ducking, vectors, markers, and validation issues.",
            "inputSchema": {
                "type": "object",
                "properties": { "project": { "type": "string" } },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_add_clip",
            "description": "Append a video clip segment to the sequential video track with optional scene-cut snapping and J-Cut/L-Cut audio overlap.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "source": { "type": "string" },
                    "in_sec": { "type": "number" },
                    "out_sec": { "type": "number" },
                    "volume": { "type": "number" },
                    "mute": { "type": "boolean" },
                    "fit_mode": { "type": "string", "enum": ["cover", "contain", "blur_fill"] },
                    "speed": { "type": "number" },
                    "speed_end": { "type": "number" },
                    "crop_x": { "type": "number" },
                    "crop_y": { "type": "number" },
                    "audio_lead_sec": { "type": "number" },
                    "audio_lag_sec": { "type": "number" },
                    "snap_cuts": { "type": "boolean" },
                    "snap_threshold": { "type": "number" },
                    "snap_tolerance_sec": { "type": "number" }
                },
                "required": ["project", "source", "in_sec", "out_sec"]
            }
        }),
        json!({
            "name": "timeline_update_clip",
            "description": "Update an existing video clip in place (trim, volume, mute, speed 0.25-4.0, motion, brightness/contrast/saturation, J/L-Cut audio overlap).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "id": { "type": "string" },
                    "in_sec": { "type": "number" },
                    "out_sec": { "type": "number" },
                    "volume": { "type": "number" },
                    "mute": { "type": "boolean" },
                    "speed": { "type": "number" },
                    "speed_end": { "type": "number" },
                    "clear_speed_end": { "type": "boolean" },
                    "motion": { "type": "string", "enum": ["none", "slow_zoom_in", "slow_zoom_out", "pan_left", "pan_right", "handheld", "zoom_punch_in"] },
                    "brightness": { "type": "number" },
                    "contrast": { "type": "number" },
                    "saturation": { "type": "number" },
                    "crop_x": { "type": "number" },
                    "crop_y": { "type": "number" },
                    "audio_lead_sec": { "type": "number" },
                    "audio_lag_sec": { "type": "number" }
                },
                "required": ["project", "id"]
            }
        }),
        json!({
            "name": "timeline_update_bgm",
            "description": "Update an existing BGM clip in place (source_in trim, timing, gain dB, fades, loop).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "id": { "type": "string" },
                    "source_in_sec": { "type": "number" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "clear_end": { "type": "boolean" },
                    "volume_db": { "type": "number" },
                    "fade_in_sec": { "type": "number" },
                    "fade_out_sec": { "type": "number" },
                    "loop_audio": { "type": "boolean" }
                },
                "required": ["project", "id"]
            }
        }),
        json!({
            "name": "timeline_update_subtitle",
            "description": "Update an existing subtitle's text, timing, style, position, or fade envelope in place.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "id": { "type": "string" },
                    "text": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "style": { "type": "string", "enum": ["default", "punch", "title_card", "cinema", "quote", "corner_meta", "chapter_title", "kinetic_big"] },
                    "position": { "type": "string", "enum": ["bottom", "center", "top", "bottom_left", "bottom_right", "top_left", "top_right"] },
                    "animation": { "type": "string", "enum": ["none", "cinema_tracking", "glow_reveal", "slide_up", "kinetic_pop", "typewriter", "karaoke_pop"] },
                    "fade_in_ms": { "type": "integer" },
                    "fade_out_ms": { "type": "integer" }
                },
                "required": ["project", "id"]
            }
        }),
        json!({
            "name": "timeline_batch",
            "description": "Apply an array of declarative TimelineBatchOp edits in one atomic save and undo snapshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "ops": { "type": "array", "items": { "type": "object" } }
                },
                "required": ["project", "ops"]
            }
        }),
        json!({
            "name": "timeline_set_audio_overlap",
            "description": "Configure J-Cut (audio_lead_sec) and L-Cut (audio_lag_sec) audio overlaps on an existing video clip.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "id": { "type": "string" },
                    "audio_lead_sec": { "type": "number" },
                    "audio_lag_sec": { "type": "number" }
                },
                "required": ["project", "id"]
            }
        }),
        json!({
            "name": "timeline_split_clip",
            "description": "Split an existing video clip into two consecutive clips at offset_sec relative to the clip start.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "id": { "type": "string" },
                    "offset_sec": { "type": "number" }
                },
                "required": ["project", "id", "offset_sec"]
            }
        }),
        json!({
            "name": "timeline_add_sfx",
            "description": "Place a sound effect aligned so hit_point_sec lands accurately on at_sec.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "source": { "type": "string" },
                    "at_sec": { "type": "number" },
                    "hit_point_sec": { "type": "number" },
                    "trim_start_sec": { "type": "number" },
                    "duration_sec": { "type": "number" },
                    "volume_db": { "type": "number" },
                    "asset_id": { "type": "string" }
                },
                "required": ["project", "source", "at_sec"]
            }
        }),
        json!({
            "name": "timeline_add_bgm",
            "description": "Add background music with optional looping and fade in/out.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "source": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "volume_db": { "type": "number" },
                    "loop_audio": { "type": "boolean" },
                    "fade_in_sec": { "type": "number" },
                    "fade_out_sec": { "type": "number" },
                    "asset_id": { "type": "string" }
                },
                "required": ["project", "source"]
            }
        }),
        json!({
            "name": "timeline_add_subtitle",
            "description": "Add a timed subtitle item. Wrap words in **double asterisks** to highlight them.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "text": { "type": "string" },
                    "style": { "type": "string", "enum": ["default", "punch", "title_card", "cinema", "quote", "corner_meta", "chapter_title", "kinetic_big"] },
                    "position": { "type": "string", "enum": ["bottom", "center", "top", "bottom_left", "bottom_right", "top_left", "top_right"] },
                    "animation": { "type": "string", "enum": ["none", "cinema_tracking", "glow_reveal", "slide_up", "kinetic_pop", "typewriter", "karaoke_pop"] },
                    "fade_in_ms": { "type": "integer" },
                    "fade_out_ms": { "type": "integer" }
                },
                "required": ["project", "start_sec", "end_sec", "text"]
            }
        }),
        json!({
            "name": "timeline_add_effect",
            "description": "Add a timeline visual effect (flash_white, flash_red, flash_exposure, glow_bloom, whip_blur, shake, fade_in, fade_out, zoom_punch, vignette, chromatic_aberration, grayscale, blur).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "kind": {
                        "type": "string",
                        "enum": [
                            "flash_white",
                            "flash_red",
                            "flash_exposure",
                            "light_sweep",
                            "film_halation",
                            "rgb_glitch",
                            "camera_impact",
                            "color_pulse",
                            "glow_bloom",
                            "whip_blur",
                            "shake",
                            "fade_in",
                            "fade_out",
                            "zoom_punch",
                            "vignette",
                            "chromatic_aberration",
                            "grayscale",
                            "blur"
                        ]
                    },
                    "start_sec": { "type": "number" },
                    "duration_sec": { "type": "number" },
                    "opacity": { "type": "number" },
                    "intensity": { "type": "number" },
                    "strength": { "type": "number" },
                    "scale": { "type": "number" },
                    "radius": { "type": "number" },
                    "angle_deg": { "type": "number" }
                },
                "required": ["project", "kind", "start_sec", "duration_sec"]
            }
        }),
        json!({
            "name": "timeline_set_lut",
            "description": "Set or clear a 3D .cube color grading LUT on the project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "path": { "type": "string" },
                    "intensity": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_remove",
            "description": "Remove any clip, overlay, transition, ducking rule, vector overlay, marker, SFX, BGM, subtitle, or effect by its short ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "id": { "type": "string" }
                },
                "required": ["project", "id"]
            }
        }),
        json!({
            "name": "timeline_undo",
            "description": "Undo the most recent timeline mutation.",
            "inputSchema": {
                "type": "object",
                "properties": { "project": { "type": "string" } },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_redo",
            "description": "Redo a previously undone timeline mutation.",
            "inputSchema": {
                "type": "object",
                "properties": { "project": { "type": "string" } },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_add_overlay",
            "description": "Add a multi-track PiP, still-image/Nano Banana VFX plate, light leak, film scratch, chroma-key, or blend-mode overlay clip with Z-layering and alpha fades.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "source": { "type": "string" },
                    "kind": { "type": "string", "enum": ["pip", "light_leak", "film_scratch", "chroma_key", "video_overlay"] },
                    "layer": { "type": "string", "enum": ["under_cinema", "over_cinema", "over_subtitles"] },
                    "in_sec": { "type": "number" },
                    "out_sec": { "type": "number" },
                    "timeline_start_sec": { "type": "number" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "width": { "type": "number" },
                    "height": { "type": "number" },
                    "fit_mode": { "type": "string", "enum": ["cover", "contain", "blur_fill"] },
                    "opacity": { "type": "number" },
                    "fade_in_sec": { "type": "number" },
                    "fade_out_sec": { "type": "number" },
                    "blend_mode": { "type": "string", "enum": ["normal", "screen", "add", "multiply", "overlay"] },
                    "chroma_color": { "type": "string" },
                    "chroma_similarity": { "type": "number" },
                    "chroma_blend": { "type": "number" },
                    "volume": { "type": "number" },
                    "mute": { "type": "boolean" },
                    "border_width": { "type": "integer" },
                    "border_color": { "type": "string" }
                },
                "required": ["project", "source", "in_sec", "out_sec"]
            }
        }),
        json!({
            "name": "timeline_add_keyframe",
            "description": "Attach a property keyframe (x, y, scale, opacity, rotation_deg, volume_db) to a video clip, overlay clip, or vector overlay.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "id": { "type": "string", "description": "Target clip, overlay, or vector overlay ID" },
                    "time_sec": { "type": "number" },
                    "property": { "type": "string", "enum": ["x", "y", "scale", "opacity", "rotation_deg", "volume_db"] },
                    "value": { "type": "number" },
                    "easing": { "type": "string", "enum": ["linear", "ease_in", "ease_out", "ease_in_out"] }
                },
                "required": ["project", "id", "time_sec", "property", "value"]
            }
        }),
        json!({
            "name": "timeline_add_transition",
            "description": "Add a transition between video_track[after_clip_index] and video_track[after_clip_index + 1].",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "after_clip_index": { "type": "integer" },
                    "kind": {
                        "type": "string",
                        "enum": [
                            "crossfade",
                            "wipe_left",
                            "wipe_right",
                            "wipe_up",
                            "wipe_down",
                            "slide_left",
                            "slide_right",
                            "zoom_in",
                            "radial_wipe",
                            "circle_open",
                            "circle_close",
                            "pixelize",
                            "directional_blur",
                            "glitch_slice",
                            "flash_cut",
                            "burn_black",
                            "dreamy_dissolve",
                            "spin_swirl"
                        ]
                    },
                    "duration_sec": { "type": "number" }
                },
                "required": ["project", "after_clip_index", "kind", "duration_sec"]
            }
        }),
        json!({
            "name": "timeline_add_ducking",
            "description": "Add an automatic sidechain ducking rule so dialogue ducks BGM volume.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "target_bgm_id": { "type": "string" },
                    "sidechain_source": { "type": "string", "description": "'main_dialogue' or a track ID" },
                    "threshold_db": { "type": "number" },
                    "ratio": { "type": "number" },
                    "attack_ms": { "type": "number" },
                    "release_ms": { "type": "number" },
                    "duck_depth_db": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_apply_macro",
            "description": "Apply a short-drama director combo macro atomically with a single undo snapshot.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "macro_name": {
                        "type": "string",
                        "enum": [
                            "drama.slap_combo",
                            "drama.flashback",
                            "drama.cliffhanger_freeze",
                            "drama.wechat_reveal",
                            "drama.character_intro"
                        ]
                    },
                    "at_sec": { "type": "number" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "duration_sec": { "type": "number" },
                    "sfx_source": { "type": "string" },
                    "hit_point_sec": { "type": "number" },
                    "text": { "type": "string" },
                    "sender": { "type": "string" },
                    "time_label": { "type": "string" },
                    "avatar_initials": { "type": "string" },
                    "unread_count": { "type": "integer" },
                    "theme": { "type": "string", "enum": ["light", "dark"] },
                    "character_name": { "type": "string" },
                    "role_title": { "type": "string" },
                    "accent_color": { "type": "string" },
                    "align": { "type": "string", "enum": ["left", "right"] },
                    "lut_path": { "type": "string" }
                },
                "required": ["project", "macro_name"]
            }
        }),
        json!({
            "name": "timeline_add_vector",
            "description": "Add a cosmic-text vector overlay component (WeChatPopup, CharacterNameplate, FancyCaption, LowerThird, InfoCard, StatCallout, ChapterBar, CompareLabel, or QuoteCard).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "kind": { "type": "string", "enum": ["wechat_popup", "character_nameplate", "fancy_caption", "lower_third", "info_card", "stat_callout", "chapter_bar", "compare_label", "quote_card"] },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "sender": { "type": "string" },
                    "message": { "type": "string" },
                    "time_label": { "type": "string" },
                    "avatar_initials": { "type": "string" },
                    "theme": { "type": "string", "enum": ["light", "dark"] },
                    "unread_count": { "type": "integer" },
                    "character_name": { "type": "string" },
                    "role_title": { "type": "string" },
                    "accent_color": { "type": "string" },
                    "align": { "type": "string", "enum": ["left", "right"] },
                    "text": { "type": "string" },
                    "preset": { "type": "string", "enum": ["gold_impact", "neon_shock", "sweet_pink", "danger_red"] },
                    "font_size": { "type": "number" },
                    "position": { "type": "string", "enum": ["bottom", "center", "top"] },
                    "title": { "type": "string" },
                    "subtitle": { "type": "string" },
                    "heading": { "type": "string" },
                    "body": { "type": "string" },
                    "badge": { "type": "string" },
                    "value": { "type": "string" },
                    "label": { "type": "string" },
                    "chapters": { "type": "array", "items": { "type": "string" } },
                    "active_index": { "type": "integer" },
                    "left_label": { "type": "string" },
                    "right_label": { "type": "string" },
                    "quote": { "type": "string" },
                    "author": { "type": "string" }
                },
                "required": ["project", "kind", "start_sec", "end_sec"]
            }
        }),
        json!({
            "name": "timeline_add_audio_bed",
            "description": "Add a voiceover, ambience, or music_stem audio bed with optional vocal polish (EQ/denoise/compress) and VolumeDb keyframes. Voiceover beds automatically trigger MainDialogue sidechain ducking.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "source": { "type": "string" },
                    "kind": { "type": "string", "enum": ["voiceover", "ambience", "music_stem"] },
                    "source_in_sec": { "type": "number" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "volume_db": { "type": "number" },
                    "loop_audio": { "type": "boolean" },
                    "fade_in_sec": { "type": "number" },
                    "fade_out_sec": { "type": "number" },
                    "voice_polish": { "type": "boolean" }
                },
                "required": ["project", "source"]
            }
        }),
        json!({
            "name": "voice_synth",
            "description": "Synthesize narration to 48kHz stereo WAV (+ optional WebVTT cue timings) via edge-tts with offline OS TTS fallback.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "out_wav": { "type": "string" },
                    "out_vtt": { "type": "string" },
                    "voice": { "type": "string" },
                    "rate": { "type": "string" },
                    "pitch": { "type": "string" },
                    "allow_offline_fallback": { "type": "boolean" }
                },
                "required": ["text", "out_wav"]
            }
        }),
        json!({
            "name": "timeline_add_marker",
            "description": "Add a collaborative timeline marker visible to both AI agents and the Tauri preview UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "time_sec": { "type": "number" },
                    "label": { "type": "string" },
                    "color": { "type": "string" },
                    "author": { "type": "string", "enum": ["ai", "human"] },
                    "note": { "type": "string" }
                },
                "required": ["project", "time_sec", "label"]
            }
        }),
        json!({
            "name": "asr_transcribe",
            "description": "Run pluggable ASR speech recognition (mock, openai-http, whisper-cli, or import) and optionally insert segments as timeline subtitles.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "backend": { "type": "string", "enum": ["mock", "openai-http", "whisper-cli", "ffmpeg-whisper", "import"] },
                    "language": { "type": "string" },
                    "model": { "type": "string" },
                    "prompt": { "type": "string" },
                    "endpoint_url": { "type": "string" },
                    "api_key": { "type": "string" },
                    "cli_bin": { "type": "string" },
                    "transcript_path": { "type": "string" },
                    "apply_to_project": { "type": "string", "description": "Optional .timeline.json path to insert transcribed subtitles into" },
                    "style": { "type": "string", "enum": ["default", "punch", "title_card"] },
                    "position": { "type": "string", "enum": ["bottom", "center", "top"] }
                },
                "required": ["media", "backend"]
            }
        }),
        json!({
            "name": "media_detect_silence",
            "description": "Detect silent gaps and extract padded speech segments from media via FFmpeg silencedetect.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "noise_db": { "type": "number" },
                    "min_silence_sec": { "type": "number" },
                    "keep_padding_sec": { "type": "number" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "media_detect_scenes",
            "description": "Detect visual scene cuts from video media via FFmpeg scene detection.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "threshold": { "type": "number" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "timeline_auto_cut",
            "description": "Automatically cut media by silence gaps or scene changes and append resulting clips to the timeline with undo support.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "media": { "type": "string" },
                    "mode": { "type": "string", "enum": ["silence", "scenes"] },
                    "noise_db": { "type": "number" },
                    "min_silence_sec": { "type": "number" },
                    "keep_padding_sec": { "type": "number" },
                    "scene_threshold": { "type": "number" },
                    "volume": { "type": "number" },
                    "mute": { "type": "boolean" },
                    "fit_mode": { "type": "string", "enum": ["cover", "contain"] }
                },
                "required": ["project", "media", "mode"]
            }
        }),
        json!({
            "name": "asset_split_variations",
            "description": "Split a multi-take audio file into individual single-hit WAV variations normalized to -14 LUFS with hit_point_sec metadata.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "out_dir": { "type": "string" },
                    "prefix": { "type": "string" },
                    "target_lufs": { "type": "number" },
                    "silence_db": { "type": "number" },
                    "min_silence_sec": { "type": "number" },
                    "min_hit_dur_sec": { "type": "number" },
                    "pre_pad_sec": { "type": "number" },
                    "post_pad_sec": { "type": "number" }
                },
                "required": ["path", "out_dir"]
            }
        }),
        json!({
            "name": "pack_install",
            "description": "Install an open-source (CC0/MIT/Apache-2.0/OFL-1.1) asset pack from a URL or local manifest/archive/directory and optionally register it in a catalog.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string" },
                    "dest_dir": { "type": "string" },
                    "catalog": { "type": "string" },
                    "tier": { "type": "string", "enum": ["core", "archive"] }
                },
                "required": ["source", "dest_dir"]
            }
        }),
        json!({
            "name": "preview_state_get",
            "description": "Read the shared collaborative PreviewState sidecar plus current timeline markers.",
            "inputSchema": {
                "type": "object",
                "properties": { "project": { "type": "string" } },
                "required": ["project"]
            }
        }),
        json!({
            "name": "preview_seek",
            "description": "Seek the collaborative preview playhead by frame or time_sec and notify any running UI preview window.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "frame": { "type": "integer" },
                    "time_sec": { "type": "number" },
                    "is_playing": { "type": "boolean" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "media_probe",
            "description": "Inspect video/audio duration, dimensions, fps, codecs, and audio presence via ffprobe.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        }),
        json!({
            "name": "asset_search",
            "description": "Search an asset catalog with optional license compliance filters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "catalog": { "type": "string" },
                    "query": { "type": "string" },
                    "asset_type": { "type": "string", "enum": ["sfx", "bgm", "lut", "overlay", "font", "other"] },
                    "tier": { "type": "string", "enum": ["core", "archive"] },
                    "redistribute_only": { "type": "boolean" },
                    "ai_train_only": { "type": "boolean" },
                    "max_duration_sec": { "type": "number" },
                    "limit": { "type": "integer" }
                },
                "required": ["catalog"]
            }
        }),
        json!({
            "name": "asset_analyze",
            "description": "Analyze a WAV file to measure peak/RMS dBFS, silence trim boundaries, and hit_point_sec.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }
        }),
        json!({
            "name": "preview_contact_sheet",
            "description": "Generate a timestamped grid contact-sheet image for low-token visual self-check.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "out": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "cols": { "type": "integer" },
                    "rows": { "type": "integer" },
                    "tile_width": { "type": "integer" },
                    "show_timestamps": { "type": "boolean" }
                },
                "required": ["media", "out"]
            }
        }),
        json!({
            "name": "audit_audio",
            "description": "Run volumedetect and silencedetect on a media file to detect clipping, low volume, or silent spans.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "silence_threshold_db": { "type": "number" },
                    "min_silence_sec": { "type": "number" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "render_video",
            "description": "Render a kumocut TimelineProject JSON file into an MP4 video via FFmpeg or GPU shader pipeline.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out": { "type": "string" },
                    "crf": { "type": "integer" },
                    "preset": { "type": "string" },
                    "font_name": { "type": "string" },
                    "backend": { "type": "string", "enum": ["auto", "ffmpeg", "gpu"] },
                    "target_lufs": { "type": "number" }
                },
                "required": ["project", "out"]
            }
        }),
        json!({
            "name": "media_ingest",
            "description": "Normalize video (.webm, AV1, VP9) into H.264/AAC MP4 (+ optional proxy) or audio (.ogg, .flac) into 48kHz WAV (+ optional MP3 preview).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": { "type": "string" },
                    "out_dir": { "type": "string" },
                    "max_width": { "type": "integer" },
                    "fps": { "type": "number" },
                    "crf": { "type": "integer" },
                    "proxy_width": { "type": "integer" },
                    "audio_mp3_preview": { "type": "boolean" }
                },
                "required": ["input", "out_dir"]
            }
        }),
        json!({
            "name": "timeline_set_cinema",
            "description": "Configure project-level film look (cinematic_warm, teal_orange, filmic, nostalgic, cool_night), letterbox aspect ratio (e.g. 2.35), vignette_strength, and film_grain.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "look": { "type": "string", "enum": ["none", "cinematic_warm", "teal_orange", "filmic", "nostalgic", "cool_night"] },
                    "letterbox_ratio": { "type": "number" },
                    "vignette_strength": { "type": "number" },
                    "film_grain": { "type": "number" },
                    "clear": { "type": "boolean" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "asset_synth_cinema",
            "description": "Synthesize 6 original CC0 theatrical cinema SFX WAV files (riser, sub-drop, soft/heavy whoosh, heartbeat, shutter).",
            "inputSchema": {
                "type": "object",
                "properties": { "dir": { "type": "string" } },
                "required": ["dir"]
            }
        }),
        json!({
            "name": "audit_beats",
            "description": "Analyze audio/BGM energy curve, climax timestamp, BPM, 20ms onsets, beat grid, spaced peaks, and recommended gain dB.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "window_sec": { "type": "number" },
                    "top_peaks": { "type": "integer" },
                    "min_spacing_sec": { "type": "number" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "media_probe_color",
            "description": "Probe average luma/chroma statistics via FFmpeg signalstats over a clip range to guide exposure matching.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "in_sec": { "type": "number" },
                    "out_sec": { "type": "number" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "audit_cut",
            "description": "Audit cut-boundary luminance/color jumps, pacing monotony, subtitle density/speed/overlaps, and optional rendered audio.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "video": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_quality_gate",
            "description": "Run unified pre-delivery Quality Gate (structural validate + cut continuity + documentary audit) returning a 0-100 score, pass/fail, warnings, and suggestions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "video": { "type": "string" },
                    "max_warnings": { "type": "integer" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_auto_fix",
            "description": "Self-heal Quality Gate warnings (normalize subtitles, clamp source overshoots, add SlowZoomIn to static >8.5s clips, and optionally auto-grade).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "apply_grade": { "type": "boolean" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_normalize_subtitles",
            "description": "Remove empty subtitles, sort chronologically, clamp bounds, enforce min_gap_sec between same-position lines, and clamp TimedWords.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "min_gap_sec": { "type": "number" },
                    "max_duration_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_apply_brand_kit",
            "description": "Apply a cohesive 1-click creator Brand Kit (genre cinema look + optional CC0 LUT, subtitle styling, idempotent corner badge, room tone & subtitle normalization).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "genre": { "type": "string" },
                    "brand_name": { "type": "string" },
                    "badge_corner": { "type": "string" },
                    "subtitle_style": { "type": "string" },
                    "subtitle_animation": { "type": "string" },
                    "lut_dir": { "type": "string" },
                    "room_tone": { "type": "boolean" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_edge_safe_reframe",
            "description": "Upgrade extreme edge-clamped 9:16 Cover clips to BlurFill so off-center subjects entering frame edges are never cropped out.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "threshold": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_auto_sfx",
            "description": "Idempotently synthesize (if missing) and place hit-point-aligned procedural CC0 whoosh/sub-drop SFX on major act/source cuts.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "genre": { "type": "string" },
                    "sfx_dir": { "type": "string" },
                    "max_hits": { "type": "integer" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_smart_transitions",
            "description": "Idempotently apply genre-appropriate transitions (Crossfade / DirectionalBlur / FlashCut) and optional configurable L-cuts at major act boundaries.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "genre": { "type": "string" },
                    "max_transitions": { "type": "integer" },
                    "l_cuts": { "type": "boolean" },
                    "l_cut_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_export_storyboard",
            "description": "Export a dark-studio multi-shot visual storyboard PNG contact sheet and a Markdown shot-list table from a timeline project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out_dir": { "type": "string" },
                    "cols": { "type": "integer" },
                    "tile_width": { "type": "integer" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_auto_chapters",
            "description": "Idempotently derive act chapters, timeline markers, and optional cut-aligned ChapterBar overlays from video source runs and subtitles.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "chapter_bar": { "type": "boolean" },
                    "max_chapters": { "type": "integer" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_resolve_overlays",
            "description": "Automatically separate colliding movable vector overlays (such as a corner Brand Kit badge overlapping a full-width top ChapterBar).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_duck_ambience",
            "description": "Idempotently apply smooth clip-local VolumeDb ducking keyframes on unmuted video clips under active speech spans while letting ambience breathe in pauses and preserving closing tail fades.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "duck_db": { "type": "number" },
                    "min_breath_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_align_cuts_to_speech",
            "description": "Gently nudge internal video cut points onto nearby sentence-end or speech-pause boundaries from subtitle_track, symmetrically slipping handles when headroom allows.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "max_shift_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_subtitle_readability",
            "description": "Sample background luminance behind subtitles for glare/bright-background readability and flag 9:16 vertical UI safe-zone violations.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "max_samples": { "type": "integer" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_fix_safe_zones",
            "description": "Nudge vector overlays into platform safe zones (9:16 top status bar, bottom caption chrome, and right action rail) and resolve spatial collisions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_retention_pacing",
            "description": "Diagnose retention pacing: opening 3s hook readiness, average shot length, cuts/min, static-hold drop-off risk zones, motion ratio, SFX cut coverage, and J/L-cut ratio.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "max_hold_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_publish_readiness",
            "description": "4-pillar pre-publish readiness scorecard combining Quality Gate (35%), Retention Pacing (20%), Audio Mix Balance / EBU R128 (30%), and Subtitle Readability/Safe-Zones (15%) into a single S/A/B/C grade.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "video": { "type": "string" },
                    "genre": { "type": "string", "enum": ["explainer", "tvc", "short_drama", "vlog", "compare", "hype_montage", "podcast_clip", "documentary", "knowledge_talk", "explore_vlog"] }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_pattern_interrupts",
            "description": "Inject restrained motion or midpoint Scale push-in pattern interrupts into static clips exceeding max_hold_sec (genre-tuned defaults) to prevent retention drop-off.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "genre": { "type": "string" },
                    "max_hold_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_build_cold_open_hook",
            "description": "Prepend a 1.2s-3.0s climax cold-open hook clip with ZoomPunchIn + FlashCut, avoiding source-window overlap and shifting timeline-anchored subtitles, overlays, effects, SFX, markers, and audio beds cleanly.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "hook_sec": { "type": "number" },
                    "sfx_dir": { "type": "string" },
                    "teaser_text": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_audio_mix_balance",
            "description": "Audit speech/BGM/SFX gain staging, sidechain ducking, voice polish, ambience attenuation, and optional rendered-file EBU R128 integrated LUFS and true peak (dBTP).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "video": { "type": "string" },
                    "genre": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_auto_balance_mix",
            "description": "Idempotently balance speech/BGM/SFX gain staging, enable voice_polish on voiceover beds, add sidechain ducking, attenuate unmuted camera ambience under VO, tame hot SFX below -6 dB, and add room tone when needed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "genre": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_apply_j_cuts",
            "description": "Apply handle-safe idempotent dialogue J-cuts (audio_lead_sec, incoming audio enters early before visual cut) across unmuted internal cuts with sufficient in_sec headroom.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "lead_sec": { "type": "number" },
                    "genre": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_snap_dialogue_cuts",
            "description": "Snap unmuted clip in/out boundaries onto acoustic silence pauses without overlapping sibling clips so dialogue is never cut mid-syllable.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "noise_db": { "type": "number" },
                    "min_silence_sec": { "type": "number" },
                    "max_shift_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_inject_music_breath",
            "description": "Inject smooth idempotent pre-hit music breath dropouts via additive VolumeDb keyframes on BgmClip right before climax/transition/marker hits.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "breath_sec": { "type": "number" },
                    "drop_db": { "type": "number" },
                    "max_drops": { "type": "integer" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_emphasize_subtitles",
            "description": "Highlight at most one high-impact focal keyword per subtitle using **keyword** markdown (idempotent, compatible with word-timed KaraokePop ASS emphasis).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "genre": { "type": "string" },
                    "keywords": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_inject_riser_impacts",
            "description": "Layer hit-point-locked tension Riser and Sub-Drop impact SFX combos at climax cuts (idempotent, mix-safe levels).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "sfx_dir": { "type": "string" },
                    "genre": { "type": "string" },
                    "max_combos": { "type": "integer" }
                },
                "required": ["project", "sfx_dir"]
            }
        }),
        json!({
            "name": "timeline_inject_climax_stings",
            "description": "1-click unified climax stings: locks BGM pre-hit breath dropout, Riser + Sub-Drop SFX, and optional restrained visual impact FX to the exact same climax cut frame (idempotent).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "sfx_dir": { "type": "string" },
                    "genre": { "type": "string" },
                    "max_stings": { "type": "integer" },
                    "include_visual_fx": { "type": "boolean" }
                },
                "required": ["project", "sfx_dir"]
            }
        }),
        json!({
            "name": "timeline_apply_speed_ramps",
            "description": "Apply idempotent duration-preserving exponential speed-ramp choreography onto eligible non-dialogue clips (>= 1.8s), keeping clip 0 steady and re-clamping trailing tracks/FadeOut.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "genre": { "type": "string" },
                    "max_ramps": { "type": "integer" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_spot_vector_sfx",
            "description": "Spot restrained procedural CC0 tactile foley (soft whoosh, shutter, subtle ping) onto vector overlay entry times, skipping ProgressTracker and respecting spacing (idempotent).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "sfx_dir": { "type": "string" },
                    "volume_db": { "type": "number" },
                    "min_spacing_sec": { "type": "number" }
                },
                "required": ["project", "sfx_dir"]
            }
        }),
        json!({
            "name": "timeline_shape_pacing_curve",
            "description": "Shape an emotional pacing curve ('accelerando' or 'wave'): tightens middle B-roll clips and extends/breathes the closing release shot (zero duration drift when VO is present; idempotent via marker).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "curve": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_snap_overlays_to_cuts",
            "description": "Idempotently snap editorial vector overlays to nearby shot cuts (leading snap + trailing trim) and re-align coupled tactile vector SFX so cards don't overhang across scene changes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "max_snap_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_polish_subtitles",
            "description": "Clean Chinese ASR artifacts (Traditional->Simplified + stutter trim), apply optional glossary replacements (\"old=new\" strings or {from,to} objects), nudge non-word-timed subtitle starts to acoustic speech onsets, and enforce non-overlapping monotonic bounds.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "replacements": { "type": "array", "items": { "type": ["string", "object"] } },
                    "align_to_speech": { "type": "boolean" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_smooth_cut_seams",
            "description": "Genre-aware idempotent luminance-seam smoother: inserts handle-safe Crossfade/BurnBlack transitions for narrative genres or gentle low-key-safe brightness nudges (+ optional FlashCut) for high-energy genres.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "genre": { "type": "string", "enum": ["explainer", "tvc", "short_drama", "vlog", "compare", "hype_montage", "podcast_clip", "documentary", "knowledge_talk", "explore_vlog"] },
                    "min_delta_y": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_sync_broll_to_vo",
            "description": "Idempotently re-align video clip sources to spoken VO/subtitle semantic clauses (multi-clause CJK/English bridge).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "media": { "type": "array", "items": { "type": "string" } },
                    "media_descriptions": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_build_chapter_cards",
            "description": "Idempotently build cut-aligned stepping ChapterBar overlays, synced markers, and optional bottom ProgressTracker (multi-delimiter chapter lists supported).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "chapters": { "type": "string" },
                    "progress_bar": { "type": "boolean" },
                    "accent_color": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_story_coherence",
            "description": "Audit semantic alignment between VO/subtitle visual concepts and active video clips, plus flag unused candidate media.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "media": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_apply_end_card",
            "description": "Idempotently append a breathing closing HookTitleCard with smooth fade-in/out keyframes, closing FadeOut effect, and smoothed BGM fade-out.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "headline": { "type": "string" },
                    "subheadline": { "type": "string" },
                    "badge": { "type": "string" },
                    "duration_sec": { "type": "number" },
                    "accent_color": { "type": "string" }
                },
                "required": ["project", "headline"]
            }
        }),
        json!({
            "name": "timeline_balance_live_ambience",
            "description": "Measure unmuted video clip RMS via FFmpeg volumedetect, idempotently level overly loud live ambience clips toward target_ambience_db, and deepen original_duck_db under voiceover.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "target_ambience_db": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_visual_overlays",
            "description": "Audit visual overlay timing hygiene: out-of-bounds spans, cross-cut editorial cards, ChapterBar cut drift, and simultaneous card density.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_reposition_overlays_for_subject",
            "description": "Sample active video frames under editorial overlay cards and idempotently move cards off visually busy focal subjects into calm regions while avoiding collisions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_rebalance_subtitle_phrasing",
            "description": "Idempotently repair dangling CJK verb/particle subtitle splits across adjacent cues and merge tiny orphan cues (<= 3.0 units), preserving word-timed boundaries.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_apply_focal_ken_burns",
            "description": "Idempotently apply alternating push_in/pull_out focal-point Ken Burns Scale/X/Y keyframes on Cover clips (>= 2.0s) without black bars.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "max_zoom_scale": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_audio_continuity",
            "description": "Audit timeline audio continuity: adjacent V1 clip gain jumps (>8 dB), abrupt BGM fades or early cutoffs, overlapping VO beds, and unmanaged camera audio under VO.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_clip_framing",
            "description": "Read-only audit of clip framing hygiene: passing-edge motion intrusions, weak/empty closing shots, and un-reframed off-center 9:16 landscape Cover crops.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_upgrade_closing_hero",
            "description": "Zero-drift, story-locked idempotent closing-shot upgrade replacing a weak or edge-intruded final clip window with a richer non-overlapping hero window.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "min_hold_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_transition_harmony",
            "description": "Read-only audit of timeline transition harmony: chromatic/luminance crossfade clashes, overly long dissolves, crowded pairs (<1.4s), and transition overuse.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_rebalance_transitions",
            "description": "Idempotently upgrade clashing Crossfades to crisp BurnBlack dips (<=0.40s), clamp overly long dissolves, de-crowd adjacent pairs, and enforce genre restraint caps.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "genre": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_visual_pacing",
            "description": "Read-only audit of visual cut pacing: sub-0.65s flash clips, same-source near-identical jump cuts without transitions, and abrupt VO-to-end cuts lacking breathing hold or closing FadeOut.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_apply_outro_hold",
            "description": "Idempotently append a silent visual outro breathing hold within source headroom, extending trailing BGM/ChapterBar/ProgressTracker beds and aligning a smooth closing FadeOut.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "extra_hold_sec": { "type": "number" },
                    "fade_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_shot_boundaries",
            "description": "Read-only audit checking clips for internal scene cuts straddled near clip heads or tails (0.18..=1.35s flash heads/tails).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "threshold": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_clean_shot_boundaries",
            "description": "Zero-drift idempotent cleaner that slips clip handles past internal flash heads or tails and dynamically recenters portrait Cover clips.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "threshold": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_color_consistency",
            "description": "Read-only audit of multi-camera exposure and saturation consistency, protecting intentional low-key dark shots and BurnBlack transitions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_match_shot_color",
            "description": "Gently harmonize multi-camera exposure and saturation toward timeline medians while preserving low-key dark shots (idempotent).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "strength": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_baked_text_collisions",
            "description": "Read-only audit sampling video clip interiors for burned-in subtitles or lower-third chyrons colliding with overlays.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "samples_per_clip": { "type": "integer" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_clean_baked_text",
            "description": "Zero-drift idempotent cleaner that slips clips containing baked-in text to clean same-source windows.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "samples_per_clip": { "type": "integer" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_eyetrace_framing",
            "description": "Read-only audit of portrait 2-shot face edge clipping, opening foreground obstructions, and hard-cut eye-trace whiplash.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_optimize_eyetrace",
            "description": "Idempotently frames portrait 2-shots cleanly via exact crop_x math and slips opening clips off fast foreground obstructions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_subtitle_hygiene",
            "description": "Read-only audit of Whisper bracket/CC noise, double-subtitle collisions against burned-in lower_center captions, and un-scrimmed bright-background glare.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_heal_subtitles",
            "description": "Idempotently strips Whisper stage-direction/CC noise, suppresses duplicate LiveDialogue subtitles over burned-in text (lifting narration to Top), and enables explicit lower-third glare scrim.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_blank_frames",
            "description": "Read-only audit of raw source frames across every clip for dead-black/dead-white clips, blank leaders, and blank tails.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_clean_blank_frames",
            "description": "Idempotently trims, relocates, or removes video clips sitting on dead-black or dead-white blank slates.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_speech_cuts",
            "description": "Read-only speech-boundary audit flagging mid-word dialogue clip heads, tails, and abrupt outros.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_clean_speech_cuts",
            "description": "Idempotently snaps mid-word dialogue clip heads, tails, and abrupt outros to clean speech-band silence valleys while preserving LiveDialogue lip-sync.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_title_framing",
            "description": "Read-only Pillar #15 audit detecting wide horizontal landscape title/credit cards clipped by FitMode::Cover on narrower canvases.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_fix_title_framing",
            "description": "Idempotently switches clipped wide title-card Cover clips to BlurFill, clears crop keyframes, and softens handheld shake to SlowZoomIn so full typography stays legible.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audit_dialogue_overlaps",
            "description": "Read-only Pillar #16 audit detecting J-cut / L-cut boundaries where both adjacent clips carry active dynamic speech simultaneously.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_clean_dialogue_overlaps",
            "description": "Idempotently trims colliding J-cut / L-cut simultaneous speech overlaps down to the largest safe overlap (<=25ms active clash).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_apply_look",
            "description": "Apply a restrained genre-appropriate CinemaStyleConfig (and optional matching CC0 .cube LUT from lut_dir).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "genre": { "type": "string" },
                    "lut_dir": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_snap_beats",
            "description": "Snap cumulative video cut boundaries onto nearest real 20ms drum onsets or musical bar downbeats from a BGM file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "bgm": { "type": "string" },
                    "source_in_sec": { "type": "number" },
                    "max_shift_sec": { "type": "number" },
                    "prefer_bars": { "type": "boolean" }
                },
                "required": ["project", "bgm"]
            }
        }),
        json!({
            "name": "media_track_subject",
            "description": "Track primary subject centroid trajectory (skin-tone + Sobel edge + motion saliency) for smart reframing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "in_sec": { "type": "number" },
                    "out_sec": { "type": "number" },
                    "sample_fps": { "type": "number" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "media_download_face_model",
            "description": "Download the MIT-licensed OpenCV Zoo YuNet ONNX face & 5-landmark detection model (~233 KB).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dest_dir": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "media_detect_faces",
            "description": "Detect faces, 5 facial landmarks, persistent track IDs, and mouth-ROI motion scores using pure-Rust YuNet (tract-onnx).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "in_sec": { "type": "number" },
                    "out_sec": { "type": "number" },
                    "sample_fps": { "type": "number" },
                    "model_path": { "type": "string" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "timeline_auto_reframe",
            "description": "Automatically track subjects and apply dynamic CropX/CropY keyframes to Cover clips (ideal for 16:9 -> 9:16).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "sample_fps": { "type": "number" },
                    "dynamic": { "type": "boolean" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_auto_punch_in",
            "description": "Smooth same-source talking-head jump cuts by alternating subtle Scale punch-ins and optional short J-cut audio leads.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "scale": { "type": "number" },
                    "j_cut_lead_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_import_bilingual",
            "description": "Import a bilingual SRT file or atomically apply an ordered array of secondary_text translations onto existing subtitles.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "srt_path": { "type": "string" },
                    "translations": { "type": "array", "items": { "type": "string" } },
                    "style": { "type": "string" },
                    "position": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_auto_grade",
            "description": "Automatically match exposure and contrast across clips via signalstats medians and optionally soften dark/bright seams.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "target_y": { "type": "number" },
                    "soften_seams": { "type": "boolean" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "timeline_add_split_screen",
            "description": "Add a synchronized 2-panel split-screen overlay pair (side_by_side or top_bottom) with optional divider border and CompareLabel.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "left_source": { "type": "string" },
                    "right_source": { "type": "string" },
                    "left_in_sec": { "type": "number" },
                    "right_in_sec": { "type": "number" },
                    "timeline_start_sec": { "type": "number" },
                    "duration_sec": { "type": "number" },
                    "layout": { "type": "string", "enum": ["side_by_side", "top_bottom"] },
                    "border_width": { "type": "integer" },
                    "border_color": { "type": "string" },
                    "left_label": { "type": "string" },
                    "right_label": { "type": "string" },
                    "accent_color": { "type": "string" }
                },
                "required": ["project", "left_source", "right_source", "duration_sec"]
            }
        }),
        json!({
            "name": "timeline_add_bar_chart",
            "description": "Add an animated horizontal BarChart vector overlay.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "title": { "type": "string" },
                    "items": { "type": "array" },
                    "accent_color": { "type": "string" },
                    "theme": { "type": "string", "enum": ["dark", "light"] }
                },
                "required": ["project", "start_sec", "end_sec", "title", "items"]
            }
        }),
        json!({
            "name": "timeline_add_callout",
            "description": "Add an animated CalloutPointer arrow + label card pointing at normalized (target_x, target_y).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "target_x": { "type": "number" },
                    "target_y": { "type": "number" },
                    "label": { "type": "string" },
                    "sublabel": { "type": "string" },
                    "accent_color": { "type": "string" },
                    "theme": { "type": "string", "enum": ["dark", "light"] }
                },
                "required": ["project", "start_sec", "end_sec", "target_x", "target_y", "label"]
            }
        }),
        json!({
            "name": "timeline_add_highlight_box",
            "description": "Add an animated dashed HighlightBox focus rectangle with optional tag label.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "box_x": { "type": "number" },
                    "box_y": { "type": "number" },
                    "box_w": { "type": "number" },
                    "box_h": { "type": "number" },
                    "label": { "type": "string" },
                    "accent_color": { "type": "string" }
                },
                "required": ["project", "start_sec", "end_sec", "box_x", "box_y", "box_w", "box_h"]
            }
        }),
        json!({
            "name": "asset_synth_luts",
            "description": "Synthesize 6 original CC0-1.0 procedural 17x17x17 .cube 3D LUTs for film/tech/documentary grading.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dir": { "type": "string" }
                },
                "required": ["dir"]
            }
        }),
        json!({
            "name": "timeline_set_audio_visualizer",
            "description": "Enable or clear the native FFmpeg AudioVisualizer overlay (waveform, spectrum_bars, or none).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "style": { "type": "string", "enum": ["waveform", "spectrum_bars", "none"] },
                    "x_ratio": { "type": "number" },
                    "y_ratio": { "type": "number" },
                    "width_ratio": { "type": "number" },
                    "height_ratio": { "type": "number" },
                    "color": { "type": "string" },
                    "opacity": { "type": "number" }
                },
                "required": ["project", "style"]
            }
        }),
        json!({
            "name": "video_analyze",
            "description": "Analyze a video into shots, optional offline GPU Whisper ASR transcript, baked-subtitle detection, numbered storyboard.jpg, and dossier.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "out_dir": { "type": "string" },
                    "max_shots": { "type": "integer" },
                    "scene_threshold": { "type": "number" },
                    "language": { "type": "string" },
                    "asr_model": { "type": "string" },
                    "run_asr": { "type": "boolean" },
                    "use_gpu_asr": { "type": "boolean" }
                },
                "required": ["media", "out_dir"]
            }
        }),
        json!({
            "name": "asr_download_model",
            "description": "Download a whisper.cpp GGML model (tiny, base, small, medium) for offline GPU FFmpeg Whisper ASR.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "model": { "type": "string", "enum": ["tiny", "base", "small", "medium"] },
                    "dest_dir": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "director_analyze",
            "description": "Analyze media files (duration, dimensions, color stats, suggested role) for AI Director planning.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "director_auto_edit",
            "description": "Automatically build, voice, package, reframe, grade, and audit a complete multi-track project for one of 9 genres.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "name": { "type": "string" },
                    "genre": { "type": "string", "enum": ["explainer", "tvc", "short_drama", "vlog", "compare", "hype_montage", "podcast_clip", "documentary", "knowledge_talk", "explore_vlog"] },
                    "media": { "type": "array", "items": { "type": "string" } },
                    "media_descriptions": { "type": "array", "items": { "type": "string" } },
                    "voice_text": { "type": "string" },
                    "voice_name": { "type": "string" },
                    "voice_rate": { "type": "string" },
                    "bgm_path": { "type": "string" },
                    "bgm_source_in_sec": { "type": "number" },
                    "title": { "type": "string" },
                    "subtitle_author": { "type": "string" },
                    "chapters": { "type": "array", "items": { "type": "string" } },
                    "quote_highlight": { "type": "string" },
                    "target_duration_sec": { "type": "number" },
                    "work_dir": { "type": "string" },
                    "allow_offline_tts": { "type": "boolean" }
                },
                "required": ["project", "genre", "media"]
            }
        }),
        json!({
            "name": "director_polish",
            "description": "Polish an existing timeline (voice_polish, ducking, optional beat-snap, smart reframe, auto-grade) and return before/after audit diff.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "snap_beats": { "type": "boolean" },
                    "auto_reframe": { "type": "boolean" },
                    "auto_grade": { "type": "boolean" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "director_review_pack",
            "description": "Render a lightweight watch proxy, audit cuts & loudness, and write review_pack.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out_dir": { "type": "string" }
                },
                "required": ["project", "out_dir"]
            }
        }),
        json!({
            "name": "transcript_inspect",
            "description": "Build a Descript-style editable word+pause transcript mapped to video_track source timestamps (detects Chinese/English fillers and long pauses).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "asr_json": { "type": "string" },
                    "min_pause_sec": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "transcript_trim_fillers",
            "description": "Remove Chinese/English filler words and compress long pauses down to natural breath padding while remapping word-synced subtitles (with undo).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "asr_json": { "type": "string" },
                    "min_pause_sec": { "type": "number" },
                    "max_pause_sec": { "type": "number" },
                    "breath_pad_sec": { "type": "number" },
                    "keep_fillers": { "type": "boolean" },
                    "extra_fillers": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "transcript_apply_edits",
            "description": "Apply text-based video edits (delete_ids, keep_ids, Paper Edit reorder_ids) to video_track and rebuild remapped word-synced subtitles (with undo).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "asr_json": { "type": "string" },
                    "min_pause_sec": { "type": "number" },
                    "remove_fillers": { "type": "boolean" },
                    "max_pause_sec": { "type": "number" },
                    "breath_pad_sec": { "type": "number" },
                    "delete_ids": { "type": "array", "items": { "type": "integer" } },
                    "keep_ids": { "type": "array", "items": { "type": "integer" } },
                    "reorder_ids": { "type": "array", "items": { "type": "integer" } }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "audio_remix_bgm",
            "description": "Smart Premiere-style BGM auto-remix: shorten or extend a music track on musically similar bars so the authentic ending lands at target_duration_sec.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "bgm": { "type": "string" },
                    "target_duration_sec": { "type": "number" },
                    "out": { "type": "string" }
                },
                "required": ["bgm", "target_duration_sec", "out"]
            }
        }),
        json!({
            "name": "audio_enhance_speech",
            "description": "Apply broadcast vocal DSP polish (standard, podcast_studio, voice_isolation, broadcast_warm) and export 48 kHz stereo PCM16 WAV.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": { "type": "string" },
                    "out": { "type": "string" },
                    "preset": { "type": "string" }
                },
                "required": ["input", "out"]
            }
        }),
        json!({
            "name": "docu_plan_gaps",
            "description": "Plan safe documentary narration windows respecting protected zones and reserving ambient breathing room.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "min_gap_sec": { "type": "number" },
                    "speech_pad_sec": { "type": "number" },
                    "reserve_ambient_ratio": { "type": "number" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "docu_add_narration",
            "description": "Add a tracked documentary narration segment with optional evidence note and fact_checked flag.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "end_sec": { "type": "number" },
                    "text": { "type": "string" },
                    "voice": { "type": "string" },
                    "rate": { "type": "string" },
                    "evidence_note": { "type": "string" },
                    "fact_checked": { "type": "boolean" }
                },
                "required": ["project", "start_sec", "end_sec", "text"]
            }
        }),
        json!({
            "name": "docu_synth_segment",
            "description": "Hash-cached synthesis of a single narration segment (never chops overflow audio; returns cache_hit and overflow_sec).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "seg_id": { "type": "string" },
                    "cache_dir": { "type": "string" },
                    "allow_offline_tts": { "type": "boolean" }
                },
                "required": ["project", "seg_id", "cache_dir"]
            }
        }),
        json!({
            "name": "docu_audit",
            "description": "Audit documentary invariants: protected-zone collisions, narration overflow, breathing-room ratio, unverified facts, subtitle bounds.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": ["project"]
            }
        }),
        json!({
            "name": "docu_export_bundle",
            "description": "Export full DocuStudio delivery bundle: final.mp4, dialogue.srt, narration.srt, combined.srt, script.txt, narration_stem.wav.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out_dir": { "type": "string" },
                    "crf": { "type": "integer" },
                    "preset": { "type": "string" },
                    "target_lufs": { "type": "number" }
                },
                "required": ["project", "out_dir"]
            }
        }),
        json!({
            "name": "library_register_link",
            "description": "Register a Douyin/Bilibili/YouTube/local asset link with canonical Work ID and optional SHA-256 deduplication.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "library": { "type": "string" },
                    "url": { "type": "string" },
                    "title": { "type": "string" },
                    "local_path": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "notes": { "type": "string" }
                },
                "required": ["library", "url"]
            }
        }),
        json!({
            "name": "library_list",
            "description": "List asset library entries filtered by platform, 9-state lifecycle stage, or query.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "library": { "type": "string" },
                    "platform": { "type": "string" },
                    "state": { "type": "string" },
                    "query": { "type": "string" }
                },
                "required": ["library"]
            }
        }),
        json!({
            "name": "provider_list",
            "description": "List the compliant 4-layer provider/account/model/workflow registry (stores env/keychain refs and CODEX_HOME paths only, never secrets).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "registry": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "provider_probe",
            "description": "Probe local binary availability and credential reference readiness without reading secret values or copying CLI tokens.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "provider_id": { "type": "string" },
                    "account_id": { "type": "string" },
                    "registry": { "type": "string" }
                },
                "required": ["provider_id"]
            }
        }),
        json!({
            "name": "media_generate_thumbnail",
            "description": "Score candidate frames (from either a raw media file or a clean project timeline without burned overlays/subtitles) and composite a smooth-gradient HookTitleCard thumbnail poster.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "project": { "type": "string" },
                    "out": { "type": "string" },
                    "headline": { "type": "string" },
                    "subheadline": { "type": "string" },
                    "badge": { "type": "string" },
                    "accent": { "type": "string" },
                    "time_sec": { "type": "number" },
                    "width": { "type": "integer" },
                    "height": { "type": "integer" },
                    "samples": { "type": "integer" },
                    "layout": { "type": "string", "enum": ["bottom_center", "bottom_left", "center"] }
                },
                "required": ["out", "headline"]
            }
        }),
        json!({
            "name": "media_probe_hw",
            "description": "Probe available FFmpeg hardware H.264 encoders (NVENC/QSV/AMF/VideoToolbox) via 1-frame smoke tests, always including libx264 fallback.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "media_make_proxies",
            "description": "Generate cached low-resolution editing proxies for all video clips in a timeline project without mutating the source project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out_dir": { "type": "string" },
                    "max_width": { "type": "integer" },
                    "out_project": { "type": "string" }
                },
                "required": ["project", "out_dir"]
            }
        }),
        json!({
            "name": "media_export_gif",
            "description": "Export a palettegen social GIF or animated WebP teaser clip from a video.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "out": { "type": "string" },
                    "start_sec": { "type": "number" },
                    "duration_sec": { "type": "number" },
                    "width": { "type": "integer" },
                    "fps": { "type": "integer" }
                },
                "required": ["media", "out"]
            }
        }),
        json!({
            "name": "media_detect_framing_bars",
            "description": "Sample a video with FFmpeg cropdetect to detect baked pillarbox/letterbox framing bars and return the recommended crop region.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "sample_sec": { "type": "number" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "media_compare_shots",
            "description": "Compare two video timestamps perceptually using an 8x6 spatial RGB grid signature to flag near-duplicate shots.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media_a": { "type": "string" },
                    "time_a": { "type": "number" },
                    "media_b": { "type": "string" },
                    "time_b": { "type": "number" }
                },
                "required": ["media_a", "media_b"]
            }
        }),
        json!({
            "name": "media_probe_visual_profile",
            "description": "One-shot visual pre-flight profile returning framing bars, aspect ratio, luma/lighting mood, camera stability, face presence, baked-text flags, and recommended fit/look.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "media_detect_baked_text",
            "description": "Sample lower-third zones across a video to detect burned-in subtitles or chyron badges before editing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "samples": { "type": "integer" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "director_extract_shorts",
            "description": "Extract top non-overlapping short-form clip candidates from a long video using optional transcript hook triggers (or local Whisper auto_asr) and calibrated RMS energy, optionally building 9:16 timeline projects.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "asr_json": { "type": "string" },
                    "auto_asr": { "type": "boolean" },
                    "asr_model": { "type": "string" },
                    "language": { "type": "string" },
                    "min_dur_sec": { "type": "number" },
                    "max_dur_sec": { "type": "number" },
                    "max_clips": { "type": "integer" },
                    "build_project_dir": { "type": "string" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "media_select_highlight",
            "description": "Score evenly spaced candidate windows in a video clip by sharpness, contrast, midtone balance, motion delta, and optional YuNet face bonus.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "media": { "type": "string" },
                    "duration_sec": { "type": "number" },
                    "max_windows": { "type": "integer" },
                    "use_face_bonus": { "type": "boolean" }
                },
                "required": ["media"]
            }
        }),
        json!({
            "name": "director_match_broll",
            "description": "Match bilingual (Chinese + English) script beats to B-roll candidates with CJK bigrams, ASCII tokens, and diversity penalties.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "beats": { "type": "array" },
                    "candidates": { "type": "array" },
                    "beats_json": { "type": "string" },
                    "candidates_json": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "render_multi_aspect",
            "description": "Clone and batch-render a timeline across aspect presets (16x9, 9x16, 1x1) with automatic reframing when aspect ratio changes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out_dir": { "type": "string" },
                    "presets": { "type": "array", "items": { "type": "string" } },
                    "crf": { "type": "integer" },
                    "preset": { "type": "string" }
                },
                "required": ["project", "out_dir"]
            }
        }),
        json!({
            "name": "timeline_export_fcpxml",
            "description": "Export a timeline project as Final Cut Pro / DaVinci Resolve FCPXML 1.10 with spine clips, dissolves, markers, protected zones, subtitles, and audio lanes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out": { "type": "string" }
                },
                "required": ["project", "out"]
            }
        }),
        json!({
            "name": "timeline_export_subtitles",
            "description": "Export timeline subtitles (including optional bilingual secondary_text) as SRT or WebVTT.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out": { "type": "string" },
                    "format": { "type": "string", "enum": ["srt", "vtt"] }
                },
                "required": ["project", "out"]
            }
        }),
        json!({
            "name": "timeline_export_chapters",
            "description": "Export YouTube/Bilibili description chapters (MM:SS Title) derived from ChapterBar overlays and timeline markers.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out": { "type": "string" }
                },
                "required": ["project", "out"]
            }
        }),
        json!({
            "name": "timeline_export_edl",
            "description": "Export a timeline project as CMX 3600 EDL with SMPTE HH:MM:SS:FF timecodes, dissolves, clip metadata, and * LOC: markers.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out": { "type": "string" }
                },
                "required": ["project", "out"]
            }
        }),
        json!({
            "name": "asset_fetch_cc0_starter",
            "description": "Download real curated BigSoundBank CC0-1.0 SFX, normalize to -14 LUFS, extract hit_point_sec, and build catalog.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dir": { "type": "string" },
                    "catalog": { "type": "string" }
                },
                "required": ["dir"]
            }
        }),
        json!({
            "name": "director_master_finish",
            "description": "1-click idempotent full-pipeline Master Finish: emphasizes subtitle keywords, de-conflicts safe zones, applies genre-native J-cuts/pacing curves/speed ramps/tactile vector SFX/climax stings/ShortDrama cliffhanger heartbeat, balances audio mix (persisting target_lufs), and self-heals Quality Gate warnings.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "sfx_dir": { "type": "string" },
                    "genre": { "type": "string", "enum": ["explainer", "tvc", "short_drama", "vlog", "compare", "hype_montage", "podcast_clip", "documentary", "knowledge_talk", "explore_vlog"] }
                },
                "required": ["project", "sfx_dir"]
            }
        }),
        json!({
            "name": "director_build_delivery_pack",
            "description": "Build a local zero-network social delivery pack: 4-pillar publish-readiness scorecard, SRT/VTT/chapters, genre-matched poster thumbnail, bilingual CN/EN title options, hashtags, metadata_cn_en.md, and delivery_manifest.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "out_dir": { "type": "string" },
                    "video": { "type": "string" },
                    "genre": { "type": "string", "enum": ["explainer", "tvc", "short_drama", "vlog", "compare", "hype_montage", "podcast_clip", "documentary", "knowledge_talk", "explore_vlog"] }
                },
                "required": ["project", "out_dir"]
            }
        }),
    ])
}
