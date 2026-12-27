use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hound::{SampleFormat, WavReader};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
use kumocut_assets::{AssetLibrary, analyze_wav, synthesize_starter_sfx};
use kumocut_render::{
    AsrOptions, BrandKitOptions, DirectorAutoEditOptions, DirectorGenre, GifExportOptions,
    HwEncoderInfo, ProviderRegistry, RenderBackend, RenderError, RenderOptions, RenderResult,
    TextEditOptions, ThumbnailLayout, TranscriptImportBackend, align_cuts_to_speech,
    apply_brand_kit, apply_breathing_end_card, apply_choreographed_speed_ramps,
    apply_dialogue_j_cuts, apply_edge_safe_blur_fill, apply_focal_ken_burns,
    apply_genre_cinema_look, apply_outro_breathing_hold, apply_smart_transitions_with_l_cut,
    apply_text_edits, apply_transcript_to_project, audit_audio_continuity, audit_audio_mix_balance,
    audit_baked_text_collisions, audit_blank_frames, audit_clip_framing, audit_color_consistency,
    audit_cut_continuity, audit_dialogue_overlaps, audit_documentary, audit_eyetrace_framing,
    audit_publish_readiness, audit_retention_pacing, audit_shot_boundaries, audit_speech_cuts,
    audit_story_coherence, audit_subtitle_hygiene, audit_subtitle_readability, audit_title_framing,
    audit_transition_harmony, audit_visual_overlays, audit_visual_pacing, auto_balance_audio_mix,
    auto_fix_quality_gate, auto_generate_chapters, auto_grade_project, auto_punch_in_project,
    auto_reframe_project, auto_sfx_project, balance_live_ambience, build_chapter_cards,
    build_cold_open_hook, build_editable_transcript_from_subtitles,
    build_short_project_from_candidate, build_social_delivery_pack, clean_baked_text_windows,
    clean_blank_frames, clean_dialogue_overlaps, clean_shot_boundaries, clean_speech_cuts,
    detect_available_hw_encoders, detect_framing_bars, detect_media_baked_text, director_auto_edit,
    director_master_finish, director_polish, duck_clip_ambience_for_voiceover,
    emphasize_subtitle_keywords, enhance_speech_file, evaluate_quality_gate,
    export_animated_preview, export_documentary_bundle, export_multi_aspect,
    export_project_storyboard, extract_viral_shorts, fix_title_framing, fix_vertical_safe_zones,
    generate_project_proxies, heal_subtitle_hygiene, inject_climax_stings,
    inject_music_breath_dropouts, inject_pattern_interrupts, inject_riser_impact_combos,
    match_shot_color_consistency, optimize_eyetrace_framing, parse_chapter_list,
    plan_documentary_gaps, polish_subtitles, probe_media, probe_provider_account,
    rebalance_genre_transitions, rebalance_subtitle_phrasing, remix_bgm_to_duration,
    render_frame_rgba, render_project, render_project_thumbnail_poster_with_layout,
    reposition_overlays_for_subject, resolve_vector_overlay_collisions, shape_pacing_curve,
    smooth_cut_luminance_seams, snap_dialogue_cuts_to_silence, snap_overlays_to_cuts,
    snap_timeline_to_beats, spot_vector_sfx, sync_broll_to_vo, synth_narration_segment,
    transcribe_media, try_auto_transcribe_for_shorts, upgrade_closing_hero_shot,
};
use kumocut_render_gpu::{GpuRenderError, GpuRenderer};
use kumocut_text::{TextRenderError, TextRenderer};
use kumocut_timeline::{
    ClipMotion, EffectKind, FitMode, LutConfig, MacroParams, OverlayKind, OverlayParams,
    PreviewState, ProjectPreset, SubtitleAnimation, SubtitlePosition, SubtitleStyle, TimelineError,
    TimelineInspection, TimelineProject, TransitionKind, VoicePolishPreset, WeChatTheme,
    apply_macro, export_chapters_text, export_edl, export_fcpxml, export_srt, export_vtt,
    load_or_init_preview_state, load_preview_state, load_project, mutate_preview_state_locked,
    redo as redo_timeline, save_preview_state, save_project, undo as undo_timeline,
    update_project_locked, with_project_lock,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tiny_http::{Header, Method, Response, Server, StatusCode};

const MAX_PREVIEW_DIM: u32 = 640;
const MAX_MEDIA_RANGE_BYTES: u64 = 2 * 1024 * 1024; // 2 MiB per HTTP 206 chunk
const MAX_MEDIA_WORKERS: usize = 4;

#[derive(Debug, Error)]
pub enum UiError {
    #[error("timeline error: {0}")]
    Timeline(#[from] TimelineError),
    #[error("render error: {0}")]
    Render(#[from] RenderError),
    #[error("GPU render error: {0}")]
    Gpu(#[from] GpuRenderError),
    #[error("text render error: {0}")]
    Text(#[from] TextRenderError),
    #[error("asset error: {0}")]
    Asset(#[from] kumocut_assets::AssetError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("image error: {0}")]
    Image(#[from] image::ImageError),
    #[error("HTTP bridge error: {0}")]
    Http(String),
    #[error("Tauri error: {0}")]
    Tauri(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub project: TimelineProject,
    pub inspection: TimelineInspection,
    pub preview_state: PreviewState,
    pub total_frames: u64,
    pub has_rendered_frame: bool,
    pub last_render_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportedItem {
    pub id: String,
    pub kind: String,
    pub path: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportReport {
    pub imported: Vec<ImportedItem>,
    pub errors: Vec<String>,
    pub snapshot: SessionSnapshot,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClipPropsUpdate {
    pub id: String,
    pub in_sec: Option<f64>,
    pub out_sec: Option<f64>,
    pub volume: Option<f32>,
    pub mute: Option<bool>,
    pub crop_x: Option<f32>,
    pub crop_y: Option<f32>,
    pub fit_mode: Option<String>,
    pub motion: Option<String>,
    pub speed: Option<f64>,
    pub speed_end: Option<f64>,
    pub clear_speed_end: Option<bool>,
    pub brightness: Option<f32>,
    pub contrast: Option<f32>,
    pub saturation: Option<f32>,
    #[serde(default)]
    pub optical_flow: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectorAutoEditReq {
    pub genre: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub media_paths: Vec<String>,
    #[serde(default)]
    pub voice_text: Option<String>,
    #[serde(default)]
    pub voice_name: Option<String>,
    #[serde(default)]
    pub bgm_path: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub subtitle_author: Option<String>,
    #[serde(default)]
    pub chapters: Vec<String>,
    #[serde(default)]
    pub quote_highlight: Option<String>,
}

type UpdateCallback = Arc<dyn Fn(&SessionSnapshot) + Send + Sync>;

struct RenderEngines {
    gpu: Option<GpuRenderer>,
    text: TextRenderer,
}

struct CachedView {
    project: TimelineProject,
    inspection: TimelineInspection,
    preview_state: PreviewState,
    latest_png: Vec<u8>,
    last_render_error: Option<String>,
    last_timeline_hash: u64,
}

struct SessionCore {
    project_path: PathBuf,
    control_url: String,
    op_mutex: Mutex<()>,
    engines: Mutex<RenderEngines>,
    cached: RwLock<CachedView>,
    on_update: RwLock<Option<UpdateCallback>>,
    waveform_cache: Mutex<HashMap<String, Vec<f32>>>,
    thumb_cache: Mutex<HashMap<String, Vec<u8>>>,
    active_media_workers: Arc<AtomicUsize>,
    media_worker_gate: Arc<(Mutex<()>, Condvar)>,
    hw_encoders_cache: OnceLock<Vec<HwEncoderInfo>>,
}

struct MediaWorkerGuard {
    active: Arc<AtomicUsize>,
    gate: Arc<(Mutex<()>, Condvar)>,
}

impl Drop for MediaWorkerGuard {
    fn drop(&mut self) {
        let (lk, cv) = &*self.gate;
        let _guard = lk.lock().unwrap_or_else(|e| e.into_inner());
        self.active.fetch_sub(1, Ordering::AcqRel);
        cv.notify_one();
    }
}

fn acquire_media_worker(
    active: &Arc<AtomicUsize>,
    gate: &Arc<(Mutex<()>, Condvar)>,
) -> MediaWorkerGuard {
    let (lk, cv) = &**gate;
    let mut guard = lk.lock().unwrap_or_else(|e| e.into_inner());
    while active.load(Ordering::Acquire) >= MAX_MEDIA_WORKERS {
        guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
    }
    active.fetch_add(1, Ordering::AcqRel);
    drop(guard);
    MediaWorkerGuard {
        active: Arc::clone(active),
        gate: Arc::clone(gate),
    }
}

pub struct SharedPreviewSession {
    core: Arc<SessionCore>,
    stop_flag: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl SharedPreviewSession {
    pub fn open(project_path: &Path) -> Result<Self, UiError> {
        let server = Server::http("127.0.0.1:0")
            .map_err(|e| UiError::Http(format!("failed to bind 127.0.0.1:0: {e}")))?;
        let addr = server
            .server_addr()
            .to_ip()
            .ok_or_else(|| UiError::Http("HTTP server has no IP address".to_string()))?;
        let control_url = format!("http://{addr}");

        let (project, initial_hash, preview_state) = with_project_lock(project_path, || {
            let project = load_project(project_path)?;
            let hash = hash_file_bytes(project_path);
            let ps = mutate_preview_state_locked(project_path, "ui", |ps| {
                if project.canvas.fps > 0.0 {
                    ps.fps = project.canvas.fps;
                }
                ps.ui_control_url = Some(control_url.clone());
                ps.render_dirty = false;
                if project.total_duration_sec() <= 0.0 {
                    ps.is_playing = false;
                }
                Ok(())
            })?;
            Ok((project, hash, ps))
        })?;
        let inspection = project.inspect();

        let gpu = GpuRenderer::new_headless().ok();
        let text = TextRenderer::new();
        let mut engines = RenderEngines { gpu, text };

        let (latest_png, last_render_error) =
            render_project_png_or_fallback(&project, preview_state.playhead_sec, &mut engines);

        let core = Arc::new(SessionCore {
            project_path: project_path.to_path_buf(),
            control_url,
            op_mutex: Mutex::new(()),
            engines: Mutex::new(engines),
            cached: RwLock::new(CachedView {
                project,
                inspection,
                preview_state,
                latest_png,
                last_render_error,
                last_timeline_hash: initial_hash,
            }),
            on_update: RwLock::new(None),
            waveform_cache: Mutex::new(HashMap::new()),
            thumb_cache: Mutex::new(HashMap::new()),
            active_media_workers: Arc::new(AtomicUsize::new(0)),
            media_worker_gate: Arc::new((Mutex::new(()), Condvar::new())),
            hw_encoders_cache: OnceLock::new(),
        });

        let stop_flag = Arc::new(AtomicBool::new(false));

        let http_core = Arc::clone(&core);
        let http_stop = Arc::clone(&stop_flag);
        let server_thread = thread::Builder::new()
            .name("kumocut-ui-http".to_string())
            .spawn(move || run_http_bridge(server, http_core, http_stop))?;

        let poll_core = Arc::clone(&core);
        let poll_stop = Arc::clone(&stop_flag);
        let poller_thread = thread::Builder::new()
            .name("kumocut-ui-poller".to_string())
            .spawn(move || run_external_poller(poll_core, poll_stop))?;

        Ok(Self {
            core,
            stop_flag,
            threads: vec![server_thread, poller_thread],
        })
    }

    pub fn project_path(&self) -> &Path {
        &self.core.project_path
    }

    pub fn ui_control_url(&self) -> Option<String> {
        Some(self.core.control_url.clone())
    }

    pub fn set_on_update<F>(&self, callback: F)
    where
        F: Fn(&SessionSnapshot) + Send + Sync + 'static,
    {
        if let Ok(mut guard) = self.core.on_update.write() {
            *guard = Some(Arc::new(callback));
        }
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        self.core.snapshot()
    }

    pub fn preview_png_bytes(&self) -> Vec<u8> {
        self.core
            .cached
            .read()
            .map(|c| c.latest_png.clone())
            .unwrap_or_default()
    }

    pub fn preview_png_base64(&self) -> String {
        encode_base64(&self.preview_png_bytes())
    }

    pub fn poll_external_changes(&self) -> Result<bool, UiError> {
        self.core.poll_external_changes()
    }

    pub fn seek_frame(&self, frame: u64) -> Result<SessionSnapshot, UiError> {
        self.core.seek_frame(frame, false)
    }

    pub fn seek_time(&self, time_sec: f64) -> Result<SessionSnapshot, UiError> {
        self.core.seek_time(time_sec, false)
    }

    /// Lightweight playhead sync for 60fps HTML5 playback: persists `.preview.json`
    /// without triggering expensive FFmpeg/GPU PNG frame rendering.
    pub fn sync_playhead_lightweight(
        &self,
        time_sec: f64,
        is_playing: bool,
    ) -> Result<SessionSnapshot, UiError> {
        self.core.sync_playhead_lightweight(time_sec, is_playing)
    }

    pub fn toggle_play(&self) -> Result<SessionSnapshot, UiError> {
        self.core.toggle_play(false)
    }

    pub fn add_marker(
        &self,
        time_sec: f64,
        label: impl Into<String>,
        color: Option<String>,
        note: Option<String>,
    ) -> Result<String, UiError> {
        self.core
            .add_marker(time_sec, label.into(), color, note, false)
    }

    pub fn remove_marker(&self, id: &str) -> Result<bool, UiError> {
        self.core.remove_marker(id, false)
    }

    pub fn import_media_paths(
        &self,
        paths: &[PathBuf],
        target_override: Option<&str>,
        emit_event: bool,
    ) -> Result<ImportReport, UiError> {
        self.core
            .import_media_paths(paths, target_override, emit_event)
    }

    pub fn remove_item(&self, id: &str) -> Result<SessionSnapshot, UiError> {
        self.core.remove_item(id, false)
    }

    pub fn split_at_playhead(&self) -> Result<SessionSnapshot, UiError> {
        self.core.split_at_playhead(false)
    }

    pub fn trim_clip(
        &self,
        id: &str,
        in_sec: f64,
        out_sec: f64,
    ) -> Result<SessionSnapshot, UiError> {
        self.core.trim_clip(id, in_sec, out_sec, false)
    }

    pub fn move_item_time(&self, id: &str, new_time_sec: f64) -> Result<SessionSnapshot, UiError> {
        self.core.move_item_time(id, new_time_sec, false)
    }

    pub fn update_clip_audio(
        &self,
        id: &str,
        volume: f32,
        mute: bool,
    ) -> Result<SessionSnapshot, UiError> {
        self.core.update_clip_audio(id, volume, mute, false)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_subtitle(
        &self,
        id: &str,
        text: Option<String>,
        start_sec: Option<f64>,
        end_sec: Option<f64>,
        style: Option<String>,
        position: Option<String>,
    ) -> Result<SessionSnapshot, UiError> {
        self.core
            .update_subtitle(id, text, start_sec, end_sec, style, position, false)
    }

    pub fn add_quick_subtitle(
        &self,
        start_sec: f64,
        end_sec: f64,
        text: String,
        style: Option<String>,
        position: Option<String>,
    ) -> Result<SessionSnapshot, UiError> {
        self.core
            .add_quick_subtitle(start_sec, end_sec, text, style, position, false)
    }

    pub fn add_quick_transition(
        &self,
        after_clip_index: usize,
        kind: String,
        duration_sec: f64,
    ) -> Result<SessionSnapshot, UiError> {
        self.core
            .add_quick_transition(after_clip_index, kind, duration_sec, false)
    }

    pub fn add_quick_effect(
        &self,
        kind: String,
        start_sec: f64,
        duration_sec: f64,
    ) -> Result<SessionSnapshot, UiError> {
        self.core
            .add_quick_effect(kind, start_sec, duration_sec, false)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_director_macro(
        &self,
        name: String,
        at_sec: Option<f64>,
        start_sec: Option<f64>,
        end_sec: Option<f64>,
        text: Option<String>,
        sender: Option<String>,
        character: Option<String>,
        role: Option<String>,
    ) -> Result<SessionSnapshot, UiError> {
        self.core.apply_director_macro(
            name, at_sec, start_sec, end_sec, text, sender, character, role, false,
        )
    }

    pub fn undo(&self) -> Result<SessionSnapshot, UiError> {
        self.core.undo(false)
    }

    pub fn redo(&self) -> Result<SessionSnapshot, UiError> {
        self.core.redo(false)
    }

    pub fn add_demo_clip(&self) -> Result<ImportReport, UiError> {
        self.core.add_demo_clip()
    }

    pub fn export_mp4(&self, output_path: Option<PathBuf>) -> Result<RenderResult, UiError> {
        self.core.export_mp4(output_path, None, false)
    }

    pub fn export_mp4_with_lufs(
        &self,
        output_path: Option<PathBuf>,
        target_lufs: Option<f64>,
        hw_accel: bool,
    ) -> Result<RenderResult, UiError> {
        self.core.export_mp4(output_path, target_lufs, hw_accel)
    }

    pub fn audit_cut(&self) -> Result<serde_json::Value, UiError> {
        self.core.audit_cut()
    }

    pub fn run_auto_reframe(
        &self,
        sample_fps: f64,
        dynamic: bool,
    ) -> Result<serde_json::Value, UiError> {
        self.core.run_auto_reframe(sample_fps, dynamic, false)
    }

    pub fn run_auto_grade(
        &self,
        target_y: Option<f64>,
        soften_seams: bool,
    ) -> Result<serde_json::Value, UiError> {
        self.core.run_auto_grade(target_y, soften_seams, false)
    }

    pub fn run_snap_beats(
        &self,
        max_shift: f64,
        prefer_bars: bool,
    ) -> Result<serde_json::Value, UiError> {
        self.core.run_snap_beats(max_shift, prefer_bars, false)
    }

    pub fn run_director_polish(
        &self,
        snap_beats: bool,
        auto_reframe: bool,
        auto_grade: bool,
    ) -> Result<serde_json::Value, UiError> {
        self.core
            .run_director_polish(snap_beats, auto_reframe, auto_grade, false)
    }

    pub fn run_director_auto_edit(
        &self,
        req: DirectorAutoEditReq,
    ) -> Result<serde_json::Value, UiError> {
        self.core.run_director_auto_edit(req, false)
    }

    pub fn update_clip_props(&self, req: ClipPropsUpdate) -> Result<SessionSnapshot, UiError> {
        self.core.update_clip_props(req, false)
    }
}

impl Drop for SharedPreviewSession {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
        let _ = with_project_lock(&self.core.project_path, || {
            if let Some(mut ps) = load_preview_state(&self.core.project_path)?
                && ps.ui_control_url.as_deref() == Some(self.core.control_url.as_str())
            {
                ps.ui_control_url = None;
                save_preview_state(&self.core.project_path, &ps)?;
            }
            Ok(())
        });
    }
}

impl SessionCore {
    fn snapshot(&self) -> SessionSnapshot {
        let guard = self.cached.read().expect("cached view lock poisoned");
        Self::snapshot_from_cached(&guard)
    }

    fn snapshot_from_cached(c: &CachedView) -> SessionSnapshot {
        let fps = if c.preview_state.fps > 0.0 {
            c.preview_state.fps
        } else if c.project.canvas.fps > 0.0 {
            c.project.canvas.fps
        } else {
            30.0
        };
        let total_frames = ((c.inspection.total_duration_sec * fps).ceil() as u64).max(1);
        SessionSnapshot {
            project: c.project.clone(),
            inspection: c.inspection.clone(),
            preview_state: c.preview_state.clone(),
            total_frames,
            has_rendered_frame: !c.latest_png.is_empty(),
            last_render_error: c.last_render_error.clone(),
        }
    }

    fn emit_update(&self, snapshot: &SessionSnapshot) {
        if let Ok(guard) = self.on_update.read()
            && let Some(cb) = guard.as_ref()
        {
            cb(snapshot);
        }
    }

    fn reload_and_render(&self, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let (project, inspection, ps, hash) = with_project_lock(&self.project_path, || {
            let project = load_project(&self.project_path)?;
            let inspection = project.inspect();
            let hash = hash_file_bytes(&self.project_path);
            let fps = if project.canvas.fps > 0.0 {
                project.canvas.fps
            } else {
                30.0
            };
            let max_dur = inspection.total_duration_sec.max(0.0);
            let ps = mutate_preview_state_locked(&self.project_path, "ui", |ps| {
                ps.fps = fps;
                ps.ui_control_url = Some(self.control_url.clone());
                ps.render_dirty = false;
                if max_dur <= 0.0 {
                    ps.is_playing = false;
                    ps.playhead_sec = 0.0;
                    ps.playhead_frame = 0;
                } else if ps.playhead_sec > max_dur {
                    ps.playhead_sec = max_dur;
                    ps.playhead_frame = (max_dur * fps).round() as u64;
                }
                Ok(())
            })?;
            Ok((project, inspection, ps, hash))
        })?;

        let (png, render_err) = {
            let mut engines = self.engines.lock().expect("engines lock poisoned");
            render_project_png_or_fallback(&project, ps.playhead_sec, &mut engines)
        };

        let snapshot = {
            let mut c = self.cached.write().expect("cached lock poisoned");
            c.project = project;
            c.inspection = inspection;
            c.preview_state = ps;
            c.latest_png = png;
            c.last_render_error = render_err;
            c.last_timeline_hash = hash;
            Self::snapshot_from_cached(&c)
        };
        if emit_event {
            self.emit_update(&snapshot);
        }
        Ok(snapshot)
    }

    fn reload_metadata_only(&self, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let snapshot = with_project_lock(&self.project_path, || {
            let project = load_project(&self.project_path)?;
            let inspection = project.inspect();
            let hash = hash_file_bytes(&self.project_path);
            let fps = if project.canvas.fps > 0.0 {
                project.canvas.fps
            } else {
                30.0
            };
            let max_dur = inspection.total_duration_sec.max(0.0);
            let ps = mutate_preview_state_locked(&self.project_path, "ui", |ps| {
                ps.fps = fps;
                ps.ui_control_url = Some(self.control_url.clone());
                ps.render_dirty = false;
                if max_dur <= 0.0 {
                    ps.is_playing = false;
                    ps.playhead_sec = 0.0;
                    ps.playhead_frame = 0;
                } else if ps.playhead_sec > max_dur {
                    ps.playhead_sec = max_dur;
                    ps.playhead_frame = (max_dur * fps).round() as u64;
                }
                Ok(())
            })?;

            let mut c = self.cached.write().expect("cached lock poisoned");
            c.project = project;
            c.inspection = inspection;
            c.preview_state = ps;
            c.last_timeline_hash = hash;
            Ok(Self::snapshot_from_cached(&c))
        })?;
        if emit_event {
            self.emit_update(&snapshot);
        }
        Ok(snapshot)
    }

    fn sync_playhead_lightweight(
        &self,
        time_sec: f64,
        is_playing: bool,
    ) -> Result<SessionSnapshot, UiError> {
        let snapshot = with_project_lock(&self.project_path, || {
            let mut c = self.cached.write().expect("cached lock poisoned");
            let fps = if c.preview_state.fps > 0.0 {
                c.preview_state.fps
            } else if c.project.canvas.fps > 0.0 {
                c.project.canvas.fps
            } else {
                30.0
            };
            let max_dur = c.inspection.total_duration_sec.max(0.0);
            let clamped_sec = if !time_sec.is_finite() {
                0.0
            } else if max_dur > 0.0 {
                time_sec.clamp(0.0, max_dur)
            } else {
                0.0
            };
            let frame = (clamped_sec * fps).round().max(0.0) as u64;
            let ps = mutate_preview_state_locked(&self.project_path, "ui", |ps| {
                ps.fps = fps;
                ps.playhead_sec = clamped_sec;
                ps.playhead_frame = frame;
                ps.is_playing = is_playing && max_dur > 0.0;
                ps.ui_control_url = Some(self.control_url.clone());
                Ok(())
            })?;
            c.preview_state = ps;
            Ok(Self::snapshot_from_cached(&c))
        })?;
        Ok(snapshot)
    }

    fn poll_external_changes(&self) -> Result<bool, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");

        let pending = with_project_lock(&self.project_path, || {
            let external_ps = load_preview_state(&self.project_path)?;
            let current_hash = hash_file_bytes(&self.project_path);

            let (
                cached_rev,
                cached_hash,
                cached_playhead_sec,
                cached_playhead_frame,
                cached_playing,
            ) = {
                let c = self.cached.read().expect("cached lock poisoned");
                (
                    c.preview_state.revision,
                    c.last_timeline_hash,
                    c.preview_state.playhead_sec,
                    c.preview_state.playhead_frame,
                    c.preview_state.is_playing,
                )
            };

            let rev_changed = external_ps
                .as_ref()
                .is_some_and(|ps| ps.revision != cached_rev);
            let dirty_external = external_ps
                .as_ref()
                .is_some_and(|ps| ps.render_dirty && ps.last_updated_by != "ui");
            let timeline_changed = current_hash != 0 && current_hash != cached_hash;
            let playhead_changed_externally = external_ps.as_ref().is_some_and(|ps| {
                ps.last_updated_by != "ui"
                    && (ps.playhead_frame != cached_playhead_frame
                        || (ps.playhead_sec - cached_playhead_sec).abs() > 1e-6
                        || ps.is_playing != cached_playing)
            });

            if !rev_changed && !dirty_external && !timeline_changed && !playhead_changed_externally
            {
                return Ok(None);
            }

            let project = load_project(&self.project_path)?;
            let inspection = project.inspect();
            let new_hash = hash_file_bytes(&self.project_path);

            let base_ps = external_ps.unwrap_or_else(|| {
                self.cached
                    .read()
                    .expect("cached lock poisoned")
                    .preview_state
                    .clone()
            });
            let was_dirty = base_ps.render_dirty;
            let missing_url = base_ps.ui_control_url.as_deref() != Some(self.control_url.as_str());
            let actor = if base_ps.last_updated_by.trim().is_empty() {
                "cli".to_string()
            } else {
                base_ps.last_updated_by.clone()
            };

            let fps = if project.canvas.fps > 0.0 {
                project.canvas.fps
            } else if base_ps.fps > 0.0 {
                base_ps.fps
            } else {
                30.0
            };
            let max_dur = inspection.total_duration_sec.max(0.0);
            let (target_sec, target_frame) = if max_dur > 0.0 && base_ps.playhead_sec > max_dur {
                (max_dur, (max_dur * fps).round() as u64)
            } else {
                (base_ps.playhead_sec, base_ps.playhead_frame)
            };

            let ps = if was_dirty || missing_url || (timeline_changed && !rev_changed) {
                mutate_preview_state_locked(&self.project_path, &actor, |ps| {
                    ps.ui_control_url = Some(self.control_url.clone());
                    ps.fps = fps;
                    ps.playhead_sec = target_sec;
                    ps.playhead_frame = target_frame;
                    ps.render_dirty = false;
                    Ok(())
                })?
            } else {
                base_ps
            };

            Ok(Some((project, inspection, ps, new_hash)))
        })?;

        let Some((project, inspection, ps, new_hash)) = pending else {
            return Ok(false);
        };

        let (png, render_err) = {
            let mut engines = self.engines.lock().expect("engines lock poisoned");
            render_project_png_or_fallback(&project, ps.playhead_sec, &mut engines)
        };

        let snapshot = {
            let mut c = self.cached.write().expect("cached lock poisoned");
            c.project = project;
            c.inspection = inspection;
            c.preview_state = ps;
            c.latest_png = png;
            c.last_render_error = render_err;
            c.last_timeline_hash = new_hash;
            Self::snapshot_from_cached(&c)
        };

        self.emit_update(&snapshot);
        Ok(true)
    }

    fn seek_frame(&self, frame: u64, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let (cached_frame, cached_hash, has_png) = {
            let c = self.cached.read().expect("cached lock poisoned");
            (
                c.preview_state.playhead_frame,
                c.last_timeline_hash,
                !c.latest_png.is_empty(),
            )
        };

        let (project, inspection, ps, hash) = with_project_lock(&self.project_path, || {
            let project = load_project(&self.project_path)?;
            let inspection = project.inspect();
            let hash = hash_file_bytes(&self.project_path);

            let current_ps = load_or_init_preview_state(&self.project_path, project.canvas.fps)?;
            let fps = if current_ps.fps > 0.0 {
                current_ps.fps
            } else if project.canvas.fps > 0.0 {
                project.canvas.fps
            } else {
                30.0
            };
            let raw_sec = (frame as f64) / fps;
            let max_dur = inspection.total_duration_sec.max(0.0);
            let clamped_sec = if max_dur > 0.0 {
                raw_sec.clamp(0.0, max_dur)
            } else {
                0.0
            };
            let clamped_frame = if max_dur > 0.0 {
                (clamped_sec * fps).round() as u64
            } else {
                0
            };

            let ps = mutate_preview_state_locked(&self.project_path, "ui", |ps| {
                ps.fps = fps;
                ps.playhead_sec = clamped_sec;
                ps.playhead_frame = clamped_frame;
                ps.render_dirty = false;
                ps.ui_control_url = Some(self.control_url.clone());
                Ok(())
            })?;

            Ok((project, inspection, ps, hash))
        })?;

        let need_render = !(has_png && ps.playhead_frame == cached_frame && hash == cached_hash);

        let rendered = if need_render {
            let mut engines = self.engines.lock().expect("engines lock poisoned");
            Some(render_project_png_or_fallback(
                &project,
                ps.playhead_sec,
                &mut engines,
            ))
        } else {
            None
        };

        let snapshot = {
            let mut c = self.cached.write().expect("cached lock poisoned");
            c.project = project;
            c.inspection = inspection;
            c.preview_state = ps;
            if let Some((png, render_err)) = rendered {
                c.latest_png = png;
                c.last_render_error = render_err;
            }
            c.last_timeline_hash = hash;
            Self::snapshot_from_cached(&c)
        };
        if emit_event {
            self.emit_update(&snapshot);
        }
        Ok(snapshot)
    }

    fn seek_time(&self, time_sec: f64, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let (cached_frame, cached_hash, has_png) = {
            let c = self.cached.read().expect("cached lock poisoned");
            (
                c.preview_state.playhead_frame,
                c.last_timeline_hash,
                !c.latest_png.is_empty(),
            )
        };

        let (project, inspection, ps, hash) = with_project_lock(&self.project_path, || {
            let project = load_project(&self.project_path)?;
            let inspection = project.inspect();
            let hash = hash_file_bytes(&self.project_path);

            let current_ps = load_or_init_preview_state(&self.project_path, project.canvas.fps)?;
            let fps = if current_ps.fps > 0.0 {
                current_ps.fps
            } else if project.canvas.fps > 0.0 {
                project.canvas.fps
            } else {
                30.0
            };
            let max_dur = inspection.total_duration_sec.max(0.0);
            let clamped_sec = if !time_sec.is_finite() {
                0.0
            } else if max_dur > 0.0 {
                time_sec.clamp(0.0, max_dur)
            } else {
                0.0
            };
            let frame = (clamped_sec * fps).round().max(0.0) as u64;

            let ps = mutate_preview_state_locked(&self.project_path, "ui", |ps| {
                ps.fps = fps;
                ps.playhead_sec = clamped_sec;
                ps.playhead_frame = frame;
                ps.render_dirty = false;
                ps.ui_control_url = Some(self.control_url.clone());
                Ok(())
            })?;

            Ok((project, inspection, ps, hash))
        })?;

        let need_render = !(has_png && ps.playhead_frame == cached_frame && hash == cached_hash);

        let rendered = if need_render {
            let mut engines = self.engines.lock().expect("engines lock poisoned");
            Some(render_project_png_or_fallback(
                &project,
                ps.playhead_sec,
                &mut engines,
            ))
        } else {
            None
        };

        let snapshot = {
            let mut c = self.cached.write().expect("cached lock poisoned");
            c.project = project;
            c.inspection = inspection;
            c.preview_state = ps;
            if let Some((png, render_err)) = rendered {
                c.latest_png = png;
                c.last_render_error = render_err;
            }
            c.last_timeline_hash = hash;
            Self::snapshot_from_cached(&c)
        };
        if emit_event {
            self.emit_update(&snapshot);
        }
        Ok(snapshot)
    }

    fn toggle_play(&self, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let snapshot = with_project_lock(&self.project_path, || {
            let project = load_project(&self.project_path)?;
            let inspection = project.inspect();
            let hash = hash_file_bytes(&self.project_path);

            let current_ps = load_or_init_preview_state(&self.project_path, project.canvas.fps)?;
            if !current_ps.is_playing && inspection.total_duration_sec <= 0.0 {
                return Err(TimelineError::InvalidParam(
                    "timeline has no video clips yet; drop a video file first".to_string(),
                ));
            }

            let ps = mutate_preview_state_locked(&self.project_path, "ui", |ps| {
                ps.is_playing = !ps.is_playing;
                ps.ui_control_url = Some(self.control_url.clone());
                Ok(())
            })?;

            let mut c = self.cached.write().expect("cached lock poisoned");
            c.project = project;
            c.inspection = inspection;
            c.preview_state = ps;
            c.last_timeline_hash = hash;
            Ok(Self::snapshot_from_cached(&c))
        })?;
        if emit_event {
            self.emit_update(&snapshot);
        }
        Ok(snapshot)
    }

    fn add_marker(
        &self,
        time_sec: f64,
        label: String,
        color: Option<String>,
        note: Option<String>,
        emit_event: bool,
    ) -> Result<String, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let (marker_id, snapshot) = with_project_lock(&self.project_path, || {
            let (project, _touched_ps, marker_id) =
                update_project_locked(&self.project_path, "ui", |project| {
                    project.add_marker(time_sec, label, color, "human", note)
                })?;

            let inspection = project.inspect();
            let hash = hash_file_bytes(&self.project_path);

            let ps = mutate_preview_state_locked(&self.project_path, "ui", |ps| {
                ps.ui_control_url = Some(self.control_url.clone());
                ps.render_dirty = false;
                Ok(())
            })?;

            let mut c = self.cached.write().expect("cached lock poisoned");
            c.project = project;
            c.inspection = inspection;
            c.preview_state = ps;
            c.last_timeline_hash = hash;
            Ok((marker_id, Self::snapshot_from_cached(&c)))
        })?;
        if emit_event {
            self.emit_update(&snapshot);
        }
        Ok(marker_id)
    }

    fn remove_marker(&self, id: &str, emit_event: bool) -> Result<bool, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let (removed, snapshot_opt) = with_project_lock(&self.project_path, || {
            let (project, _touched_ps, removed) =
                update_project_locked(&self.project_path, "ui", |project| {
                    if !project.markers.iter().any(|m| m.id == id) {
                        return Ok(false);
                    }
                    project.remove_by_id(id)?;
                    Ok(true)
                })?;

            if !removed {
                return Ok((false, None));
            }

            let inspection = project.inspect();
            let hash = hash_file_bytes(&self.project_path);

            let ps = mutate_preview_state_locked(&self.project_path, "ui", |ps| {
                ps.ui_control_url = Some(self.control_url.clone());
                ps.render_dirty = false;
                Ok(())
            })?;

            let mut c = self.cached.write().expect("cached lock poisoned");
            c.project = project;
            c.inspection = inspection;
            c.preview_state = ps;
            c.last_timeline_hash = hash;
            Ok((true, Some(Self::snapshot_from_cached(&c))))
        })?;
        if emit_event && let Some(snapshot) = snapshot_opt {
            self.emit_update(&snapshot);
        }
        Ok(removed)
    }

    fn import_media_paths(
        &self,
        paths: &[PathBuf],
        target_override: Option<&str>,
        emit_event: bool,
    ) -> Result<ImportReport, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");

        let playhead_sec = self
            .cached
            .read()
            .expect("cached lock poisoned")
            .preview_state
            .playhead_sec;

        enum PreparedImport {
            Video {
                path: String,
                duration_sec: f64,
                as_overlay: bool,
            },
            Sfx {
                path: String,
                at_sec: f64,
                hit_point_sec: f64,
                duration_sec: f64,
            },
            Bgm {
                path: String,
                duration_sec: f64,
            },
            Lut {
                path: String,
            },
            Transcript {
                path: String,
                transcript: kumocut_render::AsrTranscript,
            },
        }

        let mut prepared = Vec::new();
        let mut errors = Vec::new();

        for raw_path in paths {
            let trimmed = raw_path
                .to_string_lossy()
                .trim()
                .trim_matches('"')
                .to_string();
            if trimmed.is_empty() {
                continue;
            }
            let p = PathBuf::from(&trimmed);
            if !p.exists() {
                errors.push(format!("File not found: {}", p.display()));
                continue;
            }
            let abs = p.canonicalize().unwrap_or(p);
            let abs_str = abs.to_string_lossy().to_string();
            let ext = abs
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let target = target_override.unwrap_or("auto");

            match (target, ext.as_str()) {
                ("lut", _) | ("auto", "cube") => {
                    prepared.push(PreparedImport::Lut { path: abs_str });
                }
                ("subtitle", _) | ("auto", "srt" | "vtt" | "txt") => {
                    let backend = TranscriptImportBackend::from_path(&abs);
                    match transcribe_media(&abs, &backend, &AsrOptions::default()) {
                        Ok(transcript) => {
                            prepared.push(PreparedImport::Transcript {
                                path: abs_str,
                                transcript,
                            });
                        }
                        Err(err) => {
                            errors.push(format!(
                                "Failed to import subtitle {}: {err}",
                                abs.display()
                            ));
                        }
                    }
                }
                ("overlay", _)
                | ("video", _)
                | ("auto", "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v") => {
                    match probe_media(&abs) {
                        Ok(info) => {
                            let dur = info.duration_sec.max(0.1);
                            prepared.push(PreparedImport::Video {
                                path: abs_str,
                                duration_sec: dur,
                                as_overlay: target == "overlay",
                            });
                        }
                        Err(err) => {
                            errors.push(format!("Failed to probe video {}: {err}", abs.display()));
                        }
                    }
                }
                ("sfx", _)
                | ("bgm", _)
                | ("auto", "wav" | "mp3" | "flac" | "aac" | "m4a" | "ogg") => {
                    let (dur, hit_point) = if ext == "wav" {
                        match analyze_wav(&abs) {
                            Ok(a) => (a.duration_sec.max(0.05), a.hit_point_sec.max(0.0)),
                            Err(_) => match probe_media(&abs) {
                                Ok(info) => (info.duration_sec.max(0.05), 0.0),
                                Err(err) => {
                                    errors.push(format!(
                                        "Failed to analyze audio {}: {err}",
                                        abs.display()
                                    ));
                                    continue;
                                }
                            },
                        }
                    } else {
                        match probe_media(&abs) {
                            Ok(info) => (info.duration_sec.max(0.05), 0.0),
                            Err(err) => {
                                errors.push(format!(
                                    "Failed to probe audio {}: {err}",
                                    abs.display()
                                ));
                                continue;
                            }
                        }
                    };

                    let as_sfx = match target {
                        "sfx" => true,
                        "bgm" => false,
                        _ => dur <= 10.0,
                    };
                    if as_sfx {
                        prepared.push(PreparedImport::Sfx {
                            path: abs_str,
                            at_sec: playhead_sec,
                            hit_point_sec: hit_point,
                            duration_sec: dur,
                        });
                    } else {
                        prepared.push(PreparedImport::Bgm {
                            path: abs_str,
                            duration_sec: dur,
                        });
                    }
                }
                _ => {
                    errors.push(format!("Unsupported file type '.{ext}': {}", abs.display()));
                }
            }
        }

        let mut imported = Vec::new();
        if !prepared.is_empty() {
            update_project_locked(&self.project_path, "ui", |project| {
                for item in prepared {
                    match item {
                        PreparedImport::Video {
                            path,
                            duration_sec,
                            as_overlay,
                        } => {
                            if as_overlay {
                                let id = project.add_overlay(OverlayParams {
                                    source: path.clone(),
                                    kind: OverlayKind::Pip,
                                    in_sec: 0.0,
                                    out_sec: duration_sec,
                                    timeline_start_sec: playhead_sec,
                                    x: 0.58,
                                    y: 0.08,
                                    width: 0.36,
                                    height: 0.36,
                                    fit_mode: None,
                                    opacity: 1.0,
                                    ..Default::default()
                                })?;
                                imported.push(ImportedItem {
                                    id,
                                    kind: "overlay".to_string(),
                                    path,
                                    detail: format!("{duration_sec:.2}s PiP overlay"),
                                });
                            } else {
                                let id = project.add_video_clip(
                                    path.clone(),
                                    0.0,
                                    duration_sec,
                                    1.0,
                                    false,
                                    FitMode::Cover,
                                )?;
                                imported.push(ImportedItem {
                                    id,
                                    kind: "video".to_string(),
                                    path,
                                    detail: format!("{duration_sec:.2}s video clip"),
                                });
                            }
                        }
                        PreparedImport::Sfx {
                            path,
                            at_sec,
                            hit_point_sec,
                            duration_sec,
                        } => {
                            let id = project.add_sfx(
                                path.clone(),
                                at_sec,
                                hit_point_sec,
                                0.0,
                                None,
                                -6.0,
                                None,
                            )?;
                            imported.push(ImportedItem {
                                id,
                                kind: "sfx".to_string(),
                                path,
                                detail: format!(
                                    "{duration_sec:.2}s SFX @ {at_sec:.2}s (hit {hit_point_sec:.3}s)"
                                ),
                            });
                        }
                        PreparedImport::Bgm { path, duration_sec } => {
                            let id = project.add_bgm(
                                path.clone(),
                                0.0,
                                None,
                                -18.0,
                                true,
                                0.3,
                                0.5,
                                None,
                            )?;
                            imported.push(ImportedItem {
                                id,
                                kind: "bgm".to_string(),
                                path,
                                detail: format!("{duration_sec:.2}s looping BGM"),
                            });
                        }
                        PreparedImport::Lut { path } => {
                            project.set_lut(Some(LutConfig {
                                path: path.clone(),
                                intensity: 1.0,
                            }))?;
                            imported.push(ImportedItem {
                                id: "lut".to_string(),
                                kind: "lut".to_string(),
                                path,
                                detail: "3D LUT applied".to_string(),
                            });
                        }
                        PreparedImport::Transcript { path, transcript } => {
                            let ids = apply_transcript_to_project(
                                project,
                                &transcript,
                                SubtitleStyle::Default,
                                SubtitlePosition::Bottom,
                            )
                            .map_err(|e| TimelineError::InvalidParam(e.to_string()))?;
                            imported.push(ImportedItem {
                                id: format!("{} subs", ids.len()),
                                kind: "subtitle".to_string(),
                                path,
                                detail: format!("Imported {} subtitle segment(s)", ids.len()),
                            });
                        }
                    }
                }
                Ok(())
            })?;
        }

        let snapshot = self.reload_and_render(emit_event)?;
        Ok(ImportReport {
            imported,
            errors,
            snapshot,
        })
    }

    fn remove_item(&self, id: &str, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        update_project_locked(&self.project_path, "ui", |project| {
            project.remove_by_id(id)?;
            Ok(())
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn split_at_playhead(&self, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let playhead_sec = self
            .cached
            .read()
            .expect("cached lock poisoned")
            .preview_state
            .playhead_sec;
        update_project_locked(&self.project_path, "ui", |project| {
            let insp = project.inspect();
            let target = insp.video_clips.iter().find(|c| {
                playhead_sec > c.timeline_start_sec + 0.05
                    && playhead_sec < c.timeline_end_sec - 0.05
            });
            let Some(clip) = target else {
                return Err(TimelineError::InvalidParam(
                    "move the playhead inside a video clip before splitting".to_string(),
                ));
            };
            let offset = playhead_sec - clip.timeline_start_sec;
            project.split_video_clip(&clip.id, offset)?;
            Ok(())
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn trim_clip(
        &self,
        id: &str,
        in_sec: f64,
        out_sec: f64,
        emit_event: bool,
    ) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        update_project_locked(&self.project_path, "ui", |project| {
            project.trim_video_clip(id, in_sec, out_sec)
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn move_item_time(
        &self,
        id: &str,
        new_time_sec: f64,
        emit_event: bool,
    ) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        update_project_locked(&self.project_path, "ui", |project| {
            let moved = project.move_item_time(id, new_time_sec)?;
            if !moved {
                return Err(TimelineError::ItemNotFound(id.to_string()));
            }
            Ok(())
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn update_clip_audio(
        &self,
        id: &str,
        volume: f32,
        mute: bool,
        emit_event: bool,
    ) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        update_project_locked(&self.project_path, "ui", |project| {
            project.update_video_clip_audio(id, volume, mute)
        })?;
        self.reload_metadata_only(emit_event)
    }

    #[allow(clippy::too_many_arguments)]
    fn update_subtitle(
        &self,
        id: &str,
        text: Option<String>,
        start_sec: Option<f64>,
        end_sec: Option<f64>,
        style: Option<String>,
        position: Option<String>,
        emit_event: bool,
    ) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let parsed_style = style.as_deref().map(parse_sub_style);
        let parsed_pos = position.as_deref().map(parse_sub_pos);
        update_project_locked(&self.project_path, "ui", |project| {
            project.update_subtitle(id, text, start_sec, end_sec, parsed_style, parsed_pos)
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn add_quick_subtitle(
        &self,
        start_sec: f64,
        end_sec: f64,
        text: String,
        style: Option<String>,
        position: Option<String>,
        emit_event: bool,
    ) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let st = style
            .as_deref()
            .map(parse_sub_style)
            .unwrap_or(SubtitleStyle::Punch);
        let pos = position
            .as_deref()
            .map(parse_sub_pos)
            .unwrap_or(SubtitlePosition::Bottom);
        update_project_locked(&self.project_path, "ui", |project| {
            project.add_subtitle(start_sec, end_sec, text, st, pos)?;
            Ok(())
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn add_quick_transition(
        &self,
        after_clip_index: usize,
        kind: String,
        duration_sec: f64,
        emit_event: bool,
    ) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let tr_kind = parse_transition_kind(&kind)?;
        update_project_locked(&self.project_path, "ui", |project| {
            project.add_transition(after_clip_index, tr_kind, duration_sec)?;
            Ok(())
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn add_quick_effect(
        &self,
        kind: String,
        start_sec: f64,
        duration_sec: f64,
        emit_event: bool,
    ) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let eff = match kind.as_str() {
            "flash_white" | "flash-white" => EffectKind::FlashWhite {
                duration_sec,
                opacity: 0.85,
            },
            "shake" => EffectKind::Shake {
                duration_sec,
                intensity: 14.0,
            },
            "zoom_punch" | "zoom-punch" => EffectKind::ZoomPunch {
                duration_sec,
                scale: 1.16,
            },
            "fade_in" | "fade-in" => EffectKind::FadeIn { duration_sec },
            "fade_out" | "fade-out" => EffectKind::FadeOut { duration_sec },
            "vignette" => EffectKind::Vignette {
                duration_sec,
                intensity: 0.55,
            },
            "glow_bloom" | "glow-bloom" => EffectKind::GlowBloom {
                duration_sec,
                intensity: 0.45,
            },
            "whip_blur" | "whip-blur" => EffectKind::WhipBlur {
                duration_sec,
                strength: 22.0,
            },
            "flash_exposure" | "flash-exposure" => EffectKind::FlashExposure {
                duration_sec,
                intensity: 0.72,
            },
            "light_sweep" | "light-sweep" => EffectKind::LightSweep {
                duration_sec,
                intensity: 0.42,
                angle_deg: 25.0,
            },
            "film_halation" | "film-halation" => EffectKind::FilmHalation {
                duration_sec,
                intensity: 0.30,
            },
            "rgb_glitch" | "rgb-glitch" => EffectKind::RgbGlitch {
                duration_sec,
                intensity: 9.0,
            },
            "camera_impact" | "camera-impact" => EffectKind::CameraImpact {
                duration_sec,
                intensity: 0.10,
            },
            "color_pulse" | "color-pulse" => EffectKind::ColorPulse {
                duration_sec,
                intensity: 0.38,
            },
            other => {
                return Err(UiError::Timeline(TimelineError::InvalidParam(format!(
                    "unsupported quick effect: {other}"
                ))));
            }
        };
        update_project_locked(&self.project_path, "ui", |project| {
            project.add_effect(eff, start_sec)?;
            Ok(())
        })?;
        self.reload_metadata_only(emit_event)
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_director_macro(
        &self,
        name: String,
        at_sec: Option<f64>,
        start_sec: Option<f64>,
        end_sec: Option<f64>,
        text: Option<String>,
        sender: Option<String>,
        character: Option<String>,
        role: Option<String>,
        emit_event: bool,
    ) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let params = MacroParams {
            at_sec,
            start_sec,
            end_sec,
            text,
            sender,
            character_name: character,
            role_title: role,
            theme: Some(WeChatTheme::Light),
            ..Default::default()
        };
        update_project_locked(&self.project_path, "ui", |project| {
            apply_macro(project, &name, &params)?;
            Ok(())
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn undo(&self, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        with_project_lock(&self.project_path, || {
            undo_timeline(&self.project_path)?;
            Ok(())
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn redo(&self, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        with_project_lock(&self.project_path, || {
            redo_timeline(&self.project_path)?;
            Ok(())
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn add_demo_clip(&self) -> Result<ImportReport, UiError> {
        let base_dir = self
            .project_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let demo_dir = base_dir.join("demo_assets");
        fs::create_dir_all(&demo_dir)?;

        let demo_mp4 = demo_dir.join("demo_short_drama_9x16.mp4");
        if !demo_mp4.exists() {
            let status = Command::new("ffmpeg")
                .args([
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=3:size=360x640:rate=30",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=330:duration=3",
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
                .arg(&demo_mp4)
                .status()?;
            if !status.success() {
                return Err(UiError::Render(RenderError::CommandFailed {
                    program: "ffmpeg".to_string(),
                    code: status.code(),
                    stderr: "failed to generate synthetic demo clip".to_string(),
                }));
            }
        }

        let sfx_files = synthesize_starter_sfx(&demo_dir)?;
        let slap_wav = sfx_files[1].clone();

        let mut report = self.import_media_paths(&[demo_mp4, slap_wav], None, false)?;
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        update_project_locked(&self.project_path, "ui", |project| {
            let sub_id = project.add_subtitle(
                0.2,
                2.5,
                "演示片段已就绪 — **拖入**你自己的 MP4/WAV！",
                SubtitleStyle::Punch,
                SubtitlePosition::Bottom,
            )?;
            report.imported.push(ImportedItem {
                id: sub_id,
                kind: "subtitle".to_string(),
                path: String::new(),
                detail: "Added starter punch subtitle".to_string(),
            });
            Ok(())
        })?;
        drop(_op);

        report.snapshot = self.reload_and_render(false)?;
        Ok(report)
    }

    fn export_mp4(
        &self,
        output_path: Option<PathBuf>,
        target_lufs: Option<f64>,
        hw_accel: bool,
    ) -> Result<RenderResult, UiError> {
        let project = with_project_lock(&self.project_path, || load_project(&self.project_path))?;
        let out_path = output_path.unwrap_or_else(|| {
            let stem = self
                .project_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("kumocut-output");
            let clean = stem.strip_suffix(".timeline").unwrap_or(stem);
            let parent = self
                .project_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            parent.join(format!("{clean}.out.mp4"))
        });
        let mut opts = RenderOptions::new(out_path);
        opts.target_lufs = target_lufs.or(Some(-16.0));
        opts.hw_accel = hw_accel;
        let result = render_project(&project, &opts)?;
        Ok(result)
    }

    fn audit_cut(&self) -> Result<serde_json::Value, UiError> {
        let project = with_project_lock(&self.project_path, || load_project(&self.project_path))?;
        let report = audit_cut_continuity(&project, None)?;
        let warning_count = report.cut_jumps.iter().filter(|j| j.warning).count()
            + report.pacing_warnings.len()
            + report.subtitle_warnings.len()
            + report.probe_warnings.len();
        Ok(serde_json::json!({
            "warning_count": warning_count,
            "report": report,
        }))
    }

    fn run_auto_reframe(
        &self,
        sample_fps: f64,
        dynamic: bool,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let mut rep_opt = None;
        update_project_locked(&self.project_path, "ui", |project| {
            let r = auto_reframe_project(project, sample_fps, dynamic)
                .map_err(|e| TimelineError::InvalidParam(e.to_string()))?;
            rep_opt = Some(r);
            Ok(())
        })?;
        let snap = self.reload_metadata_only(emit_event)?;
        Ok(serde_json::json!({ "report": rep_opt, "snapshot": snap }))
    }

    fn run_auto_grade(
        &self,
        target_y: Option<f64>,
        soften_seams: bool,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let mut rep_opt = None;
        update_project_locked(&self.project_path, "ui", |project| {
            let r = auto_grade_project(project, target_y, soften_seams)
                .map_err(|e| TimelineError::InvalidParam(e.to_string()))?;
            rep_opt = Some(r);
            Ok(())
        })?;
        let snap = self.reload_metadata_only(emit_event)?;
        Ok(serde_json::json!({ "report": rep_opt, "snapshot": snap }))
    }

    fn run_snap_beats(
        &self,
        max_shift: f64,
        prefer_bars: bool,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let mut rep_opt = None;
        update_project_locked(&self.project_path, "ui", |project| {
            let Some(bgm) = project.bgm_track.first().cloned() else {
                return Err(TimelineError::InvalidParam(
                    "project has no BGM track to snap beats against".to_string(),
                ));
            };
            let r = snap_timeline_to_beats(
                project,
                Path::new(&bgm.source),
                bgm.source_in_sec,
                max_shift,
                prefer_bars,
            )
            .map_err(|e| TimelineError::InvalidParam(e.to_string()))?;
            rep_opt = Some(r);
            Ok(())
        })?;
        let snap = self.reload_metadata_only(emit_event)?;
        Ok(serde_json::json!({ "report": rep_opt, "snapshot": snap }))
    }

    fn run_director_polish(
        &self,
        snap_beats: bool,
        auto_reframe: bool,
        auto_grade: bool,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let mut rep_opt = None;
        update_project_locked(&self.project_path, "ui", |project| {
            let r = director_polish(project, snap_beats, auto_reframe, auto_grade)
                .map_err(|e| TimelineError::InvalidParam(e.to_string()))?;
            rep_opt = Some(r);
            Ok(())
        })?;
        let snap = self.reload_metadata_only(emit_event)?;
        Ok(serde_json::json!({ "report": rep_opt, "snapshot": snap }))
    }

    fn run_director_auto_edit(
        &self,
        req: DirectorAutoEditReq,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let genre: DirectorGenre = req.genre.parse().map_err(|e: String| UiError::Http(e))?;
        let existing_media: Vec<PathBuf> = if req.media_paths.is_empty() {
            let cur = with_project_lock(&self.project_path, || load_project(&self.project_path))?;
            let mut seen = Vec::new();
            for c in cur.video_track {
                let p = PathBuf::from(&c.source);
                if p.exists() && !seen.contains(&p) {
                    seen.push(p);
                }
            }
            seen
        } else {
            req.media_paths.into_iter().map(PathBuf::from).collect()
        };
        if existing_media.is_empty() {
            return Err(UiError::Http(
                "no media paths provided and current timeline has no existing clips".to_string(),
            ));
        }
        let work_dir = self
            .project_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let opts = DirectorAutoEditOptions {
            project_name: req.name.unwrap_or_else(|| "ai-director-studio".to_string()),
            genre,
            media_paths: existing_media,
            media_descriptions: Vec::new(),
            voice_text: req.voice_text,
            voice_name: req.voice_name,
            voice_rate: None,
            bgm_path: req
                .bgm_path
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from),
            bgm_source_in_sec: 0.0,
            title: req.title,
            subtitle_author: req.subtitle_author,
            chapters: req
                .chapters
                .iter()
                .flat_map(|s| parse_chapter_list(s))
                .collect(),
            quote_highlight: req.quote_highlight,
            target_duration_sec: None,
            work_dir,
            allow_offline_tts: true,
        };
        let (new_proj, report) = director_auto_edit(&opts)?;
        with_project_lock(&self.project_path, || {
            save_project(&self.project_path, &new_proj)?;
            let _ = mutate_preview_state_locked(&self.project_path, "ui", |ps| {
                ps.render_dirty = true;
                Ok(())
            })?;
            Ok(())
        })?;
        let snap = self.reload_and_render(emit_event)?;
        Ok(serde_json::json!({ "report": report, "snapshot": snap }))
    }

    fn get_transcript(&self, min_pause_sec: f64) -> Result<serde_json::Value, UiError> {
        let project = with_project_lock(&self.project_path, || load_project(&self.project_path))?;
        let tr = build_editable_transcript_from_subtitles(&project, min_pause_sec);
        Ok(serde_json::to_value(tr)?)
    }

    fn apply_transcript_edit(
        &self,
        opts: TextEditOptions,
        min_pause_sec: f64,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let mut rep_opt = None;
        let mut next_tr = None;
        update_project_locked(&self.project_path, "ui", |project| {
            let tr = build_editable_transcript_from_subtitles(project, min_pause_sec);
            let rep = apply_text_edits(project, &tr, &opts)
                .map_err(|e| TimelineError::InvalidParam(e.to_string()))?;
            next_tr = Some(build_editable_transcript_from_subtitles(
                project,
                min_pause_sec,
            ));
            rep_opt = Some(rep);
            Ok(())
        })?;
        let snap = self.reload_and_render(emit_event)?;
        Ok(serde_json::json!({
            "report": rep_opt,
            "transcript": next_tr,
            "snapshot": snap
        }))
    }

    fn run_remix_bgm(
        &self,
        bgm_path: Option<String>,
        target_duration_sec: Option<f64>,
        volume_db: f32,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let cur = with_project_lock(&self.project_path, || load_project(&self.project_path))?;
        let src_path = bgm_path
            .filter(|s| !s.trim().is_empty())
            .or_else(|| cur.bgm_track.first().map(|b| b.source.clone()))
            .ok_or_else(|| {
                UiError::Http("no BGM path provided and timeline has no existing BGM".to_string())
            })?;
        let target_dur = target_duration_sec
            .unwrap_or_else(|| cur.total_duration_sec().max(1.0))
            .max(1.0);
        let parent = self
            .project_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let stem = self
            .project_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("kumocut");
        let out_wav = parent.join(format!("{stem}_bgm_remix.wav"));
        let report = remix_bgm_to_duration(Path::new(&src_path), target_dur, &out_wav)?;
        update_project_locked(&self.project_path, "ui", |project| {
            project.bgm_track.clear();
            project.add_bgm(
                &report.output_path,
                0.0,
                Some(report.output_duration_sec),
                volume_db,
                false,
                0.8,
                1.4,
                None,
            )?;
            Ok(())
        })?;
        let snap = self.reload_metadata_only(emit_event)?;
        Ok(serde_json::json!({ "report": report, "snapshot": snap }))
    }

    fn run_enhance_speech(
        &self,
        input_path: Option<String>,
        preset_str: &str,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let preset: VoicePolishPreset = preset_str.parse().map_err(UiError::Http)?;
        let cur = with_project_lock(&self.project_path, || load_project(&self.project_path))?;
        let src_path = input_path
            .filter(|s| !s.trim().is_empty())
            .or_else(|| cur.audio_beds.first().map(|b| b.source.clone()))
            .or_else(|| cur.video_track.first().map(|v| v.source.clone()))
            .ok_or_else(|| {
                UiError::Http(
                    "no input path provided and timeline has no audio beds or video clips"
                        .to_string(),
                )
            })?;
        let parent = self
            .project_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let stem = self
            .project_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("kumocut");
        let safe_preset = preset_str.replace(['/', '\\', ' '], "_");
        let out_wav = parent.join(format!("{stem}_voice_{safe_preset}.wav"));
        let report = enhance_speech_file(Path::new(&src_path), &out_wav, preset)?;
        update_project_locked(&self.project_path, "ui", |project| {
            for bed in &mut project.audio_beds {
                if bed.source == src_path {
                    bed.source = report.output_path.clone();
                    bed.voice_polish = true;
                    bed.voice_preset = preset;
                }
            }
            Ok(())
        })?;
        let snap = self.reload_metadata_only(emit_event)?;
        Ok(serde_json::json!({ "report": report, "snapshot": snap }))
    }

    fn docu_state_value(project: &TimelineProject) -> serde_json::Value {
        let audit = audit_documentary(project);
        serde_json::json!({
            "docu_mode": project.docu_mode,
            "docu_style": project.docu_style,
            "original_duck_db": project.original_duck_db,
            "protected_zones": project.protected_zones,
            "narration_segments": project.narration_segments,
            "audit": audit,
        })
    }

    fn get_docu_state(&self) -> Result<serde_json::Value, UiError> {
        let project = with_project_lock(&self.project_path, || load_project(&self.project_path))?;
        Ok(Self::docu_state_value(&project))
    }

    fn run_docu_plan_gaps(
        &self,
        min_gap_sec: f64,
        speech_pad_sec: f64,
        reserve_ambient_ratio: f64,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let mut rep_opt = None;
        let mut state_val = None;
        update_project_locked(&self.project_path, "ui", |project| {
            let rep =
                plan_documentary_gaps(project, min_gap_sec, speech_pad_sec, reserve_ambient_ratio);
            state_val = Some(Self::docu_state_value(project));
            rep_opt = Some(rep);
            Ok(())
        })?;
        let snap = self.reload_metadata_only(emit_event)?;
        Ok(serde_json::json!({
            "report": rep_opt,
            "state": state_val,
            "snapshot": snap
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn run_docu_update_narration(
        &self,
        id: &str,
        start_sec: Option<f64>,
        end_sec: Option<f64>,
        text: Option<String>,
        voice_name: Option<String>,
        voice_rate: Option<String>,
        evidence_note: Option<String>,
        fact_checked: Option<bool>,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let mut state_val = None;
        update_project_locked(&self.project_path, "ui", |project| {
            project.update_narration_segment(
                id,
                start_sec,
                end_sec,
                text,
                voice_name,
                voice_rate,
                evidence_note,
                fact_checked,
            )?;
            state_val = Some(Self::docu_state_value(project));
            Ok(())
        })?;
        let snap = self.reload_metadata_only(emit_event)?;
        Ok(serde_json::json!({ "state": state_val, "snapshot": snap }))
    }

    fn run_docu_synth_segment(
        &self,
        seg_id: &str,
        allow_offline_tts: bool,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let parent = self
            .project_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let cache_dir = parent.join("narr_cache");
        let mut rep_opt = None;
        let mut state_val = None;
        update_project_locked(&self.project_path, "ui", |project| {
            let rep = synth_narration_segment(project, seg_id, &cache_dir, allow_offline_tts)
                .map_err(|e| TimelineError::InvalidParam(e.to_string()))?;
            state_val = Some(Self::docu_state_value(project));
            rep_opt = Some(rep);
            Ok(())
        })?;
        let snap = self.reload_metadata_only(emit_event)?;
        Ok(serde_json::json!({
            "report": rep_opt,
            "state": state_val,
            "snapshot": snap
        }))
    }

    fn run_docu_lock_narration(
        &self,
        seg_id: &str,
        locked: bool,
        emit_event: bool,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let mut state_val = None;
        update_project_locked(&self.project_path, "ui", |project| {
            project.set_narration_locked(seg_id, locked)?;
            state_val = Some(Self::docu_state_value(project));
            Ok(())
        })?;
        let snap = self.reload_metadata_only(emit_event)?;
        Ok(serde_json::json!({ "state": state_val, "snapshot": snap }))
    }

    fn get_docu_audit(&self) -> Result<serde_json::Value, UiError> {
        let project = with_project_lock(&self.project_path, || load_project(&self.project_path))?;
        Ok(serde_json::to_value(audit_documentary(&project))?)
    }

    fn run_docu_export_bundle(
        &self,
        out_dir: Option<PathBuf>,
        crf: u8,
        preset: String,
        target_lufs: Option<f64>,
    ) -> Result<serde_json::Value, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let project = with_project_lock(&self.project_path, || load_project(&self.project_path))?;
        let dest = out_dir.unwrap_or_else(|| {
            self.project_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .join("docu_bundle")
        });
        let rep = export_documentary_bundle(
            &project,
            &dest,
            RenderOptions {
                output_path: dest.join("final.mp4"),
                crf,
                preset,
                font_name: None,
                backend: kumocut_render::RenderBackend::Auto,
                target_lufs,
                hw_accel: false,
            },
        )?;
        Ok(serde_json::to_value(rep)?)
    }

    fn list_providers_with_probes(&self) -> serde_json::Value {
        let reg = ProviderRegistry::default_builtin();
        let probes: Vec<_> = reg
            .providers
            .iter()
            .map(|p| probe_provider_account(&reg, &p.id, None))
            .collect();
        let ready_count = probes.iter().filter(|p| p.status == "ready").count();
        serde_json::json!({
            "providers": reg.providers,
            "probes": probes,
            "ready_count": ready_count,
            "total_count": probes.len(),
        })
    }

    fn update_clip_props(
        &self,
        req: ClipPropsUpdate,
        emit_event: bool,
    ) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        update_project_locked(&self.project_path, "ui", |project| {
            let clip = project
                .video_track
                .iter_mut()
                .find(|c| c.id == req.id)
                .ok_or_else(|| TimelineError::ItemNotFound(req.id.clone()))?;
            if let Some(v) = req.in_sec {
                clip.in_sec = v.max(0.0);
            }
            if let Some(v) = req.out_sec {
                clip.out_sec = v.max(clip.in_sec + 0.05);
            }
            if let Some(v) = req.volume {
                clip.volume = v.max(0.0);
            }
            if let Some(v) = req.mute {
                clip.mute = v;
            }
            if let Some(v) = req.crop_x {
                clip.crop_x = v.clamp(-1.0, 1.0);
            }
            if let Some(v) = req.crop_y {
                clip.crop_y = v.clamp(-1.0, 1.0);
            }
            if let Some(fm) = req.fit_mode.as_deref() {
                clip.fit_mode = match fm {
                    "contain" => FitMode::Contain,
                    "blur_fill" | "blur-fill" => FitMode::BlurFill,
                    _ => FitMode::Cover,
                };
            }
            if let Some(m) = req.motion.as_deref() {
                clip.motion = match m {
                    "slow_zoom_in" | "slow-zoom-in" => ClipMotion::SlowZoomIn,
                    "slow_zoom_out" | "slow-zoom-out" => ClipMotion::SlowZoomOut,
                    "handheld" => ClipMotion::Handheld,
                    "zoom_punch_in" | "zoom-punch-in" => ClipMotion::ZoomPunchIn,
                    _ => ClipMotion::None,
                };
            }
            if let Some(s) = req.speed {
                clip.speed = s.clamp(0.25, 4.0);
            }
            if req.clear_speed_end.unwrap_or(false) {
                clip.speed_end = None;
            } else if let Some(se) = req.speed_end {
                clip.speed_end = Some(se.clamp(0.25, 4.0));
            }
            if let Some(b) = req.brightness {
                clip.brightness = b.clamp(-0.5, 0.5);
            }
            if let Some(c) = req.contrast {
                clip.contrast = c.clamp(0.5, 2.0);
            }
            if let Some(s) = req.saturation {
                clip.saturation = s.clamp(0.0, 2.0);
            }
            if let Some(of) = req.optical_flow {
                clip.optical_flow = of;
            }
            Ok(())
        })?;
        self.reload_metadata_only(emit_event)
    }

    fn get_or_compute_waveform(&self, path: &Path, bars: usize) -> Result<Vec<f32>, UiError> {
        let clamped_bars = bars.clamp(16, 512);
        let key = format!("{}|{clamped_bars}", path.to_string_lossy());
        if let Ok(guard) = self.waveform_cache.lock()
            && let Some(cached) = guard.get(&key)
        {
            return Ok(cached.clone());
        }

        let is_wav = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("wav"));

        let samples: Vec<f32> = if is_wav {
            let mut reader = WavReader::open(path).map_err(kumocut_assets::AssetError::Wav)?;
            let spec = reader.spec();
            let ch = spec.channels.max(1) as usize;
            let raw: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
                (SampleFormat::Float, 32) => reader
                    .samples::<f32>()
                    .filter_map(Result::ok)
                    .map(|s| s.abs())
                    .collect(),
                (SampleFormat::Int, bits) if bits <= 32 => {
                    let denom = ((1_i64 << bits.saturating_sub(1)) as f32).max(1.0);
                    reader
                        .samples::<i32>()
                        .filter_map(Result::ok)
                        .map(|s| (s as f32 / denom).abs())
                        .collect()
                }
                _ => Vec::new(),
            };
            raw.chunks(ch)
                .map(|frame| frame.iter().copied().fold(0.0_f32, f32::max))
                .collect()
        } else {
            let output = Command::new("ffmpeg")
                .args([
                    "-i",
                    &path.to_string_lossy(),
                    "-vn",
                    "-ac",
                    "1",
                    "-ar",
                    "4000",
                    "-f",
                    "f32le",
                    "-",
                ])
                .output()?;
            if !output.status.success() {
                return Ok(vec![0.0; clamped_bars]);
            }
            output
                .stdout
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c).abs())
                .collect()
        };

        let mut peaks = vec![0.0_f32; clamped_bars];
        if !samples.is_empty() {
            for (i, peak) in peaks.iter_mut().enumerate() {
                let s0 = (i * samples.len()) / clamped_bars;
                let s1 = (((i + 1) * samples.len()) / clamped_bars)
                    .max(s0 + 1)
                    .min(samples.len());
                let max_amp = samples[s0..s1].iter().copied().fold(0.0_f32, f32::max);
                *peak = max_amp.clamp(0.0, 1.0);
            }
            let global_max = peaks.iter().copied().fold(0.0_f32, f32::max);
            if global_max > 1e-4 {
                for p in &mut peaks {
                    *p = ((*p / global_max) * 1000.0).round() / 1000.0;
                }
            }
        }

        if let Ok(mut guard) = self.waveform_cache.lock() {
            if guard.len() > 64 {
                guard.clear();
            }
            guard.insert(key, peaks.clone());
        }
        Ok(peaks)
    }

    fn get_or_compute_thumb(
        &self,
        path: &Path,
        time_sec: f64,
        width: u32,
    ) -> Result<Vec<u8>, UiError> {
        let q_time = (time_sec.max(0.0) * 4.0).round() / 4.0;
        let w = width.clamp(48, 320);
        let key = format!("{}|{q_time:.2}|{w}", path.to_string_lossy());
        if let Ok(guard) = self.thumb_cache.lock()
            && let Some(cached) = guard.get(&key)
        {
            return Ok(cached.clone());
        }

        let output = Command::new("ffmpeg")
            .args([
                "-ss",
                &format!("{q_time:.2}"),
                "-i",
                &path.to_string_lossy(),
                "-frames:v",
                "1",
                "-vf",
                &format!("scale={w}:-2"),
                "-f",
                "image2",
                "-vcodec",
                "mjpeg",
                "-q:v",
                "6",
                "-",
            ])
            .output()?;
        if !output.status.success() || output.stdout.is_empty() {
            return Err(UiError::Http("thumbnail extraction failed".to_string()));
        }

        let bytes = output.stdout;
        if let Ok(mut guard) = self.thumb_cache.lock() {
            if guard.len() > 256 {
                guard.clear();
            }
            guard.insert(key, bytes.clone());
        }
        Ok(bytes)
    }
}

fn add_cors_headers<R: Read>(mut resp: Response<R>) -> Response<R> {
    for (k, v) in [
        ("Access-Control-Allow-Origin", "*"),
        ("Access-Control-Allow-Methods", "GET, POST, OPTIONS"),
        ("Access-Control-Allow-Headers", "Range, Content-Type"),
        (
            "Access-Control-Expose-Headers",
            "Content-Range, Accept-Ranges, Content-Length, X-Overlay-X, X-Overlay-Y, X-Canvas-W, X-Canvas-H",
        ),
    ] {
        if let Ok(hdr) = Header::from_bytes(k, v) {
            resp = resp.with_header(hdr);
        }
    }
    resp
}

fn json_response(status: u16, payload: &serde_json::Value) -> Response<Cursor<Vec<u8>>> {
    let bytes = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = Response::from_data(bytes).with_status_code(StatusCode(status));
    if let Ok(hdr) = Header::from_bytes("Content-Type", "application/json; charset=utf-8") {
        resp = resp.with_header(hdr);
    }
    add_cors_headers(resp)
}

fn run_http_bridge(server: Server, core: Arc<SessionCore>, stop_flag: Arc<AtomicBool>) {
    while !stop_flag.load(Ordering::Relaxed) {
        match server.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(mut request)) => {
                let raw_url = request.url().to_string();
                let (path, query_map) = split_url_query(&raw_url);
                let method = request.method().clone();

                if method == Method::Options {
                    let resp = add_cors_headers(
                        Response::from_data(Vec::new()).with_status_code(StatusCode(204)),
                    );
                    let _ = request.respond(resp);
                    continue;
                }

                // Serve bundled AI Studio UI assets directly over HTTP for `--web` browser mode.
                if method == Method::Get
                    && matches!(
                        path.as_str(),
                        "/" | "/index.html" | "/app.js" | "/styles.css"
                    )
                {
                    let (body_str, content_type) = match path.as_str() {
                        "/" | "/index.html" => {
                            (include_str!("../ui/index.html"), "text/html; charset=utf-8")
                        }
                        "/app.js" => (
                            include_str!("../ui/app.js"),
                            "application/javascript; charset=utf-8",
                        ),
                        _ => (include_str!("../ui/styles.css"), "text/css; charset=utf-8"),
                    };
                    let mut resp = Response::from_data(body_str.as_bytes().to_vec())
                        .with_status_code(StatusCode(200));
                    if let Ok(hdr) = Header::from_bytes("Content-Type", content_type) {
                        resp = resp.with_header(hdr);
                    }
                    let _ = request.respond(add_cors_headers(resp));
                    continue;
                }

                // Exact composited PNG single-frame renderer for --web GPU preview mode
                if method == Method::Get && path == "/frame" {
                    let project = match load_project(&core.project_path) {
                        Ok(p) => p,
                        Err(err) => {
                            let _ = request.respond(json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ));
                            continue;
                        }
                    };
                    let default_t = core
                        .cached
                        .read()
                        .map(|c| c.preview_state.playhead_sec)
                        .unwrap_or(0.0);
                    let t = query_map
                        .get("t")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(default_t)
                        .clamp(0.0, project.total_duration_sec().max(0.0));
                    let (png, _render_err) = {
                        let mut engines = core.engines.lock().expect("engines lock poisoned");
                        render_project_png_or_fallback(&project, t, &mut engines)
                    };
                    let mut resp = Response::from_data(png).with_status_code(StatusCode(200));
                    for (k, v) in [("Content-Type", "image/png"), ("Cache-Control", "no-store")] {
                        if let Ok(hdr) = Header::from_bytes(k, v) {
                            resp = resp.with_header(hdr);
                        }
                    }
                    let _ = request.respond(add_cors_headers(resp));
                    continue;
                }

                // Streaming media endpoint with HTTP 206 Range support
                if method == Method::Get && path == "/media" {
                    let Some(media_path_str) = query_map.get("path") else {
                        let _ = request.respond(json_response(
                            400,
                            &serde_json::json!({ "error": "missing 'path' query param" }),
                        ));
                        continue;
                    };
                    let media_path = PathBuf::from(media_path_str);
                    if !media_path.is_file() {
                        let _ = request.respond(json_response(
                            404,
                            &serde_json::json!({ "error": "media file not found" }),
                        ));
                        continue;
                    }
                    let range_hdr = request
                        .headers()
                        .iter()
                        .find(|h| h.field.as_str().to_string().eq_ignore_ascii_case("range"))
                        .map(|h| h.value.as_str().to_string());
                    serve_media_file(request, &media_path, range_hdr.as_deref());
                    continue;
                }

                // Audio waveform peaks endpoint (offloaded to bounded worker pool)
                if method == Method::Get && path == "/waveform" {
                    let Some(media_path_str) = query_map.get("path").cloned() else {
                        let _ = request.respond(json_response(
                            400,
                            &serde_json::json!({ "error": "missing 'path' query param" }),
                        ));
                        continue;
                    };
                    let bars = query_map
                        .get("bars")
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(160);
                    let worker_core = Arc::clone(&core);
                    let _ = thread::spawn(move || {
                        let _guard = acquire_media_worker(
                            &worker_core.active_media_workers,
                            &worker_core.media_worker_gate,
                        );
                        let resp = match worker_core
                            .get_or_compute_waveform(Path::new(&media_path_str), bars)
                        {
                            Ok(peaks) => json_response(200, &serde_json::json!({ "bars": peaks })),
                            Err(err) => {
                                json_response(500, &serde_json::json!({ "error": err.to_string() }))
                            }
                        };
                        let _ = request.respond(resp);
                    });
                    continue;
                }

                // Video filmstrip thumbnail endpoint (offloaded to bounded worker pool)
                if method == Method::Get && path == "/thumb" {
                    let Some(media_path_str) = query_map.get("path").cloned() else {
                        let _ = request.respond(json_response(
                            400,
                            &serde_json::json!({ "error": "missing 'path' query param" }),
                        ));
                        continue;
                    };
                    let t = query_map
                        .get("t")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let w = query_map
                        .get("w")
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(120);
                    let worker_core = Arc::clone(&core);
                    let _ = thread::spawn(move || {
                        let _guard = acquire_media_worker(
                            &worker_core.active_media_workers,
                            &worker_core.media_worker_gate,
                        );
                        match worker_core.get_or_compute_thumb(Path::new(&media_path_str), t, w) {
                            Ok(bytes) => {
                                let mut resp =
                                    Response::from_data(bytes).with_status_code(StatusCode(200));
                                if let Ok(hdr) = Header::from_bytes("Content-Type", "image/jpeg") {
                                    resp = resp.with_header(hdr);
                                }
                                if let Ok(hdr) = Header::from_bytes("Cache-Control", "max-age=300")
                                {
                                    resp = resp.with_header(hdr);
                                }
                                let _ = request.respond(add_cors_headers(resp));
                            }
                            Err(err) => {
                                let _ = request.respond(json_response(
                                    500,
                                    &serde_json::json!({ "error": err.to_string() }),
                                ));
                            }
                        }
                    });
                    continue;
                }

                // Active vector overlay metadata & rasterized PNG for 60fps HTML overlay stage
                if method == Method::Get && path == "/vector-meta" {
                    let t = query_map
                        .get("t")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let proj = core
                        .cached
                        .read()
                        .expect("cached lock poisoned")
                        .project
                        .clone();
                    let active: Vec<serde_json::Value> = proj
                        .vector_overlays
                        .iter()
                        .filter(|v| t >= v.start_sec && t <= v.end_sec)
                        .map(|v| {
                            serde_json::json!({
                                "id": v.id,
                                "start_sec": v.start_sec,
                                "end_sec": v.end_sec,
                                "url": format!("{}/vector-png?id={}&t={t:.2}", core.control_url, percent_encode(&v.id))
                            })
                        })
                        .collect();
                    let _ = request.respond(json_response(
                        200,
                        &serde_json::json!({
                            "canvas_w": proj.canvas.width,
                            "canvas_h": proj.canvas.height,
                            "items": active
                        }),
                    ));
                    continue;
                }

                if method == Method::Get && path == "/vector-png" {
                    let Some(id) = query_map.get("id") else {
                        let _ = request.respond(json_response(
                            400,
                            &serde_json::json!({ "error": "missing 'id'" }),
                        ));
                        continue;
                    };
                    let t = query_map
                        .get("t")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let proj = core
                        .cached
                        .read()
                        .expect("cached lock poisoned")
                        .project
                        .clone();
                    let preview_proj = preview_scaled_project(&proj);
                    let pw = preview_proj.canvas.width.max(16);
                    let ph = preview_proj.canvas.height.max(16);
                    let Some(item) = preview_proj.vector_overlays.iter().find(|v| v.id == *id)
                    else {
                        let _ = request.respond(json_response(
                            404,
                            &serde_json::json!({ "error": "vector overlay not found" }),
                        ));
                        continue;
                    };
                    let res = {
                        let mut engines = core.engines.lock().expect("engines lock poisoned");
                        engines.text.rasterize_vector_overlay(item, pw, ph, t)
                    };
                    match res {
                        Ok(ov) => match encode_rgba_png(&ov.rgba, ov.width, ov.height) {
                            Ok(png) => {
                                let mut resp =
                                    Response::from_data(png).with_status_code(StatusCode(200));
                                for (k, v) in [
                                    ("Content-Type", "image/png".to_string()),
                                    ("X-Overlay-X", ov.x_px.to_string()),
                                    ("X-Overlay-Y", ov.y_px.to_string()),
                                    ("X-Canvas-W", pw.to_string()),
                                    ("X-Canvas-H", ph.to_string()),
                                ] {
                                    if let Ok(hdr) = Header::from_bytes(k, v) {
                                        resp = resp.with_header(hdr);
                                    }
                                }
                                let _ = request.respond(add_cors_headers(resp));
                            }
                            Err(err) => {
                                let _ = request.respond(json_response(
                                    500,
                                    &serde_json::json!({ "error": err.to_string() }),
                                ));
                            }
                        },
                        Err(err) => {
                            let _ = request.respond(json_response(
                                500,
                                &serde_json::json!({ "error": err.to_string() }),
                            ));
                        }
                    }
                    continue;
                }

                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);

                let resp = match (method, path.as_str()) {
                    (Method::Post, "/notify") => match core.poll_external_changes() {
                        Ok(updated) => {
                            let snap = core.snapshot();
                            json_response(
                                200,
                                &serde_json::json!({
                                    "ok": true,
                                    "updated": updated,
                                    "revision": snap.preview_state.revision,
                                    "playhead_frame": snap.preview_state.playhead_frame,
                                }),
                            )
                        }
                        Err(err) => json_response(
                            500,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Get, "/state") => {
                        let snap = core.snapshot();
                        let val = serde_json::to_value(&snap)
                            .unwrap_or_else(|e| serde_json::json!({ "error": e.to_string() }));
                        json_response(200, &val)
                    }
                    (Method::Get, "/audit/cut") => match core.audit_cut() {
                        Ok(val) => json_response(200, &val),
                        Err(err) => json_response(
                            500,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Get, "/audit/gate") => {
                        let gate_res = (|| -> Result<serde_json::Value, UiError> {
                            let project = with_project_lock(&core.project_path, || {
                                load_project(&core.project_path)
                            })?;
                            let report = evaluate_quality_gate(&project, None, 0)?;
                            Ok(serde_json::json!({ "ok": true, "report": report }))
                        })();
                        match gate_res {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/brand-kit") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("explore-vlog");
                        let brand_name = v
                            .get("brand_name")
                            .and_then(|x| x.as_str())
                            .map(str::to_string);
                        let badge_corner = v
                            .get("badge_corner")
                            .and_then(|x| x.as_str())
                            .unwrap_or("top-right")
                            .to_string();
                        let room_tone =
                            v.get("room_tone").and_then(|x| x.as_bool()).unwrap_or(true);
                        match genre_str.parse::<DirectorGenre>() {
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err }),
                            ),
                            Ok(genre) => {
                                let opts = BrandKitOptions {
                                    genre,
                                    brand_name,
                                    badge_corner,
                                    subtitle_style: None,
                                    subtitle_animation: None,
                                    lut_dir: None,
                                    enable_room_tone: room_tone,
                                };
                                let mut rep_opt = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_opt = Some(apply_brand_kit(project, &opts));
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match core.reload_metadata_only(true) {
                                        Ok(snapshot) => json_response(
                                            200,
                                            &serde_json::json!({
                                                "ok": true,
                                                "report": rep_opt,
                                                "snapshot": snapshot
                                            }),
                                        ),
                                        Err(err) => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/media/export-gif") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let start_sec = v.get("start_sec").and_then(|x| x.as_f64()).unwrap_or(0.0);
                        let duration_sec = v
                            .get("duration_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(3.0);
                        let width = v.get("width").and_then(|x| x.as_u64()).unwrap_or(480) as u32;
                        let fps = v.get("fps").and_then(|x| x.as_u64()).unwrap_or(12) as u32;
                        let gif_res = (|| -> Result<serde_json::Value, UiError> {
                            let project = with_project_lock(&core.project_path, || {
                                load_project(&core.project_path)
                            })?;
                            let media_path = v
                                .get("media_path")
                                .and_then(|x| x.as_str())
                                .map(PathBuf::from)
                                .or_else(|| {
                                    project
                                        .video_track
                                        .first()
                                        .map(|c| PathBuf::from(&c.source))
                                })
                                .ok_or_else(|| {
                                    UiError::Render(RenderError::Probe(
                                        "no video clip available for GIF export".to_string(),
                                    ))
                                })?;
                            let out_path = v
                                .get("out_path")
                                .and_then(|x| x.as_str())
                                .map(PathBuf::from)
                                .unwrap_or_else(|| {
                                    let dir = core
                                        .project_path
                                        .parent()
                                        .unwrap_or_else(|| Path::new("."));
                                    let stem = core
                                        .project_path
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("kumocut");
                                    dir.join(format!("{stem}_teaser.gif"))
                                });
                            let opts = GifExportOptions {
                                start_sec,
                                duration_sec,
                                width,
                                fps,
                            };
                            let report = export_animated_preview(&media_path, &out_path, &opts)?;
                            let preview_url = format!(
                                "{}/media?path={}",
                                core.control_url,
                                percent_encode(&report.output_path)
                            );
                            Ok(serde_json::json!({
                                "ok": true,
                                "report": report,
                                "preview_url": preview_url
                            }))
                        })();
                        match gif_res {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/media/detect-bars") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let sample_sec =
                            v.get("sample_sec").and_then(|x| x.as_f64()).unwrap_or(4.0);
                        let bars_res = (|| -> Result<serde_json::Value, UiError> {
                            let mut targets: Vec<PathBuf> = Vec::new();
                            if let Some(mp) = v.get("media_path").and_then(|x| x.as_str()) {
                                targets.push(PathBuf::from(mp));
                            } else {
                                let project = with_project_lock(&core.project_path, || {
                                    load_project(&core.project_path)
                                })?;
                                let mut seen = std::collections::HashSet::new();
                                for clip in &project.video_track {
                                    if seen.insert(clip.source.clone()) {
                                        let p = PathBuf::from(&clip.source);
                                        if p.exists() {
                                            targets.push(p);
                                        }
                                    }
                                    if targets.len() >= 12 {
                                        break;
                                    }
                                }
                            }
                            let mut items = Vec::new();
                            let mut flagged_count = 0_usize;
                            for path in targets {
                                if let Ok(rep) = detect_framing_bars(&path, sample_sec) {
                                    if rep.has_pillarbox || rep.has_letterbox {
                                        flagged_count += 1;
                                    }
                                    items.push(rep);
                                }
                            }
                            Ok(serde_json::json!({
                                "ok": true,
                                "items": items,
                                "flagged_count": flagged_count
                            }))
                        })();
                        match bars_res {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/auto-sfx") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("hype-montage");
                        let max_hits = v
                            .get("max_hits")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(4)
                            .clamp(1, 8) as usize;
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(genre) => {
                                let sfx_dir = core
                                    .project_path
                                    .parent()
                                    .filter(|p| !p.as_os_str().is_empty())
                                    .unwrap_or_else(|| Path::new("."))
                                    .join("auto_sfx");
                                let mut rep_res: Option<Result<_, String>> = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_res = Some(
                                            auto_sfx_project(project, &sfx_dir, genre, max_hits)
                                                .map_err(|e| e.to_string()),
                                        );
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match rep_res {
                                        Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                            Ok(snapshot) => json_response(
                                                200,
                                                &serde_json::json!({
                                                    "ok": true,
                                                    "report": rep,
                                                    "snapshot": snapshot
                                                }),
                                            ),
                                            Err(err) => json_response(
                                                500,
                                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                            ),
                                        },
                                        Some(Err(msg)) => json_response(
                                            400,
                                            &serde_json::json!({ "ok": false, "error": msg }),
                                        ),
                                        None => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": "missing auto-sfx report" }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/auto-chapters") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let chapter_bar = v
                            .get("chapter_bar")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true);
                        let max_chapters = v
                            .get("max_chapters")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(6)
                            .clamp(2, 8) as usize;
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    auto_generate_chapters(project, chapter_bar, max_chapters)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing auto-chapters report" }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/resolve-overlays") => {
                        let mut rep_opt = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_opt = Some(resolve_vector_overlay_collisions(project));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match core.reload_metadata_only(true) {
                                Ok(snapshot) => json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": rep_opt,
                                        "snapshot": snapshot
                                    }),
                                ),
                                Err(err) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/duck-ambience") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let duck_db = v.get("duck_db").and_then(|x| x.as_f64()).unwrap_or(-7.5);
                        let min_breath_sec = v
                            .get("min_breath_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.85);
                        let mut rep_opt = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_opt = Some(duck_clip_ambience_for_voiceover(
                                    project,
                                    duck_db,
                                    min_breath_sec,
                                ));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match core.reload_metadata_only(true) {
                                Ok(snapshot) => json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": rep_opt,
                                        "snapshot": snapshot
                                    }),
                                ),
                                Err(err) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/align-cuts") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let max_shift_sec = v
                            .get("max_shift_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(1.4);
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    align_cuts_to_speech(project, max_shift_sec)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing align-cuts report" }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/media/detect-text") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let samples = v
                            .get("samples")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(4)
                            .clamp(2, 8) as usize;
                        let txt_res = (|| -> Result<serde_json::Value, UiError> {
                            let mut targets: Vec<PathBuf> = Vec::new();
                            if let Some(mp) = v.get("media_path").and_then(|x| x.as_str()) {
                                targets.push(PathBuf::from(mp));
                            } else {
                                let project = with_project_lock(&core.project_path, || {
                                    load_project(&core.project_path)
                                })?;
                                let mut seen = std::collections::HashSet::new();
                                for clip in &project.video_track {
                                    if seen.insert(clip.source.clone()) {
                                        let p = PathBuf::from(&clip.source);
                                        if p.exists() {
                                            targets.push(p);
                                        }
                                    }
                                }
                            }
                            let mut items = Vec::new();
                            for p in targets {
                                if let Ok(rep) = detect_media_baked_text(&p, samples) {
                                    items.push(rep);
                                }
                            }
                            Ok(serde_json::json!({ "ok": true, "items": items }))
                        })();
                        match txt_res {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/smart-transitions") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("explore-vlog");
                        let max_transitions = v
                            .get("max_transitions")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(4)
                            .clamp(1, 8) as usize;
                        let enable_l_cuts =
                            v.get("l_cuts").and_then(|x| x.as_bool()).unwrap_or(true);
                        let l_cut_sec = v.get("l_cut_sec").and_then(|x| x.as_f64());
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(genre) => {
                                let mut rep_res: Option<Result<_, String>> = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_res = Some(
                                            apply_smart_transitions_with_l_cut(
                                                project,
                                                genre,
                                                max_transitions,
                                                enable_l_cuts,
                                                l_cut_sec,
                                            )
                                            .map_err(|e| e.to_string()),
                                        );
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match rep_res {
                                        Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                            Ok(snapshot) => json_response(
                                                200,
                                                &serde_json::json!({
                                                    "ok": true,
                                                    "report": rep,
                                                    "snapshot": snapshot
                                                }),
                                            ),
                                            Err(err) => json_response(
                                                500,
                                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                            ),
                                        },
                                        Some(Err(msg)) => json_response(
                                            400,
                                            &serde_json::json!({ "ok": false, "error": msg }),
                                        ),
                                        None => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": "missing smart-transitions report" }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/audit/readability") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let max_samples = v
                            .get("max_samples")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(8)
                            .clamp(1, 16) as usize;
                        let rd_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            load_project(&core.project_path)
                                .map_err(|e| e.to_string())
                                .and_then(|p| {
                                    audit_subtitle_readability(&p, max_samples)
                                        .map_err(|e| e.to_string())
                                })
                        };
                        match rd_res {
                            Ok(rep) => json_response(
                                200,
                                &serde_json::json!({ "ok": true, "report": rep }),
                            ),
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                        }
                    }
                    (Method::Post, "/director/fix-safe-zones") => {
                        let mut rep_opt = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_opt = Some(fix_vertical_safe_zones(project));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match core.reload_metadata_only(true) {
                                Ok(snapshot) => json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": rep_opt,
                                        "snapshot": snapshot
                                    }),
                                ),
                                Err(err) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/pacing") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let max_hold_sec = v
                            .get("max_hold_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(4.5);
                        let p_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            load_project(&core.project_path)
                                .map(|p| audit_retention_pacing(&p, max_hold_sec))
                                .map_err(|e| e.to_string())
                        };
                        match p_res {
                            Ok(rep) => json_response(
                                200,
                                &serde_json::json!({ "ok": true, "report": rep }),
                            ),
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                        }
                    }
                    (Method::Post, "/director/pattern-interrupts") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("explainer");
                        let max_hold_sec = v.get("max_hold_sec").and_then(|x| x.as_f64());
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(genre) => {
                                let mut rep_opt = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_opt = Some(inject_pattern_interrupts(
                                            project,
                                            genre,
                                            max_hold_sec,
                                        ));
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match core.reload_metadata_only(true) {
                                        Ok(snapshot) => json_response(
                                            200,
                                            &serde_json::json!({
                                                "ok": true,
                                                "report": rep_opt,
                                                "snapshot": snapshot
                                            }),
                                        ),
                                        Err(err) => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/cold-open-hook") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let hook_sec = v.get("hook_sec").and_then(|x| x.as_f64()).unwrap_or(2.0);
                        let teaser_text = v
                            .get("teaser_text")
                            .and_then(|x| x.as_str())
                            .map(str::to_string);
                        let sfx_dir = core
                            .project_path
                            .parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."))
                            .join("auto_sfx");
                        let mut rep_opt = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                let rep = build_cold_open_hook(
                                    project,
                                    hook_sec,
                                    Some(&sfx_dir),
                                    teaser_text.as_deref(),
                                )
                                .map_err(|e| TimelineError::InvalidParam(e.to_string()))?;
                                rep_opt = Some(rep);
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match core.reload_metadata_only(true) {
                                Ok(snapshot) => json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": rep_opt,
                                        "snapshot": snapshot
                                    }),
                                ),
                                Err(err) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/mix") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_parse: Result<Option<DirectorGenre>, String> =
                            match v.get("genre").and_then(|x| x.as_str()) {
                                Some(gs) if !gs.trim().is_empty() => {
                                    gs.parse::<DirectorGenre>().map(Some)
                                }
                                _ => Ok(None),
                            };
                        match genre_parse {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(parsed_genre) => {
                                let p_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    load_project(&core.project_path)
                                        .map_err(|e| e.to_string())
                                        .and_then(|p| {
                                            audit_audio_mix_balance(&p, None, parsed_genre)
                                                .map_err(|e| e.to_string())
                                        })
                                };
                                match p_res {
                                    Ok(rep) => json_response(
                                        200,
                                        &serde_json::json!({ "ok": true, "report": rep }),
                                    ),
                                    Err(msg) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": msg }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/audit/publish-ready") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_parse: Result<Option<DirectorGenre>, String> =
                            match v.get("genre").and_then(|x| x.as_str()) {
                                Some(gs) if !gs.trim().is_empty() => {
                                    gs.parse::<DirectorGenre>().map(Some)
                                }
                                _ => Ok(None),
                            };
                        match genre_parse {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(parsed_genre) => {
                                let p_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    with_project_lock(&core.project_path, || {
                                        load_project(&core.project_path)
                                    })
                                    .map_err(|e| e.to_string())
                                    .and_then(|p| {
                                        audit_publish_readiness(&p, None, parsed_genre)
                                            .map_err(|e| e.to_string())
                                    })
                                };
                                match p_res {
                                    Ok(rep) => json_response(
                                        200,
                                        &serde_json::json!({ "ok": true, "report": rep }),
                                    ),
                                    Err(msg) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": msg }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/auto-mix") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("explainer");
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(genre) => {
                                let mut rep_opt = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        let rep = auto_balance_audio_mix(project, genre).map_err(
                                            |e| TimelineError::InvalidParam(e.to_string()),
                                        )?;
                                        rep_opt = Some(rep);
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match core.reload_metadata_only(true) {
                                        Ok(snapshot) => json_response(
                                            200,
                                            &serde_json::json!({
                                                "ok": true,
                                                "report": rep_opt,
                                                "snapshot": snapshot
                                            }),
                                        ),
                                        Err(err) => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/apply-j-cuts") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let lead_sec = v.get("lead_sec").and_then(|x| x.as_f64());
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("short-drama");
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(genre) => {
                                let mut rep_opt = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_opt =
                                            Some(apply_dialogue_j_cuts(project, lead_sec, genre));
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match core.reload_metadata_only(true) {
                                        Ok(snapshot) => json_response(
                                            200,
                                            &serde_json::json!({
                                                "ok": true,
                                                "report": rep_opt,
                                                "snapshot": snapshot
                                            }),
                                        ),
                                        Err(err) => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/snap-dialogue-cuts") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let noise_db = v.get("noise_db").and_then(|x| x.as_f64()).unwrap_or(-34.0);
                        let min_silence_sec = v
                            .get("min_silence_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.18);
                        let max_shift_sec = v
                            .get("max_shift_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.90);
                        let mut rep_opt = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                let rep = snap_dialogue_cuts_to_silence(
                                    project,
                                    noise_db,
                                    min_silence_sec,
                                    max_shift_sec,
                                )
                                .map_err(|e| TimelineError::InvalidParam(e.to_string()))?;
                                rep_opt = Some(rep);
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match core.reload_metadata_only(true) {
                                Ok(snapshot) => json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": rep_opt,
                                        "snapshot": snapshot
                                    }),
                                ),
                                Err(err) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/music-breath") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let breath_sec =
                            v.get("breath_sec").and_then(|x| x.as_f64()).unwrap_or(0.45);
                        let drop_db = v.get("drop_db").and_then(|x| x.as_f64()).unwrap_or(-26.0);
                        let max_drops = v
                            .get("max_drops")
                            .and_then(|x| x.as_u64())
                            .map(|x| x as usize)
                            .unwrap_or(2);
                        let mut rep_opt = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_opt = Some(inject_music_breath_dropouts(
                                    project, breath_sec, drop_db, max_drops,
                                ));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match core.reload_metadata_only(true) {
                                Ok(snapshot) => json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": rep_opt,
                                        "snapshot": snapshot
                                    }),
                                ),
                                Err(err) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/emphasize-subtitles") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("explainer");
                        let keywords: Vec<String> = v
                            .get("keywords")
                            .and_then(|x| x.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|it| it.as_str().map(String::from))
                                    .collect()
                            })
                            .unwrap_or_default();
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(genre) => {
                                let mut rep_opt = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_opt = Some(emphasize_subtitle_keywords(
                                            project, genre, &keywords,
                                        ));
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match core.reload_metadata_only(true) {
                                        Ok(snapshot) => json_response(
                                            200,
                                            &serde_json::json!({
                                                "ok": true,
                                                "report": rep_opt,
                                                "snapshot": snapshot
                                            }),
                                        ),
                                        Err(err) => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/riser-impacts") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("hype-montage");
                        let max_combos = v
                            .get("max_combos")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(2)
                            .clamp(1, 4) as usize;
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(genre) => {
                                let sfx_dir = core
                                    .project_path
                                    .parent()
                                    .filter(|p| !p.as_os_str().is_empty())
                                    .unwrap_or_else(|| Path::new("."))
                                    .join("auto_sfx");
                                let mut rep_res: Option<Result<_, String>> = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_res = Some(
                                            inject_riser_impact_combos(
                                                project, &sfx_dir, genre, max_combos,
                                            )
                                            .map_err(|e| e.to_string()),
                                        );
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match rep_res {
                                        Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                            Ok(snapshot) => json_response(
                                                200,
                                                &serde_json::json!({
                                                    "ok": true,
                                                    "report": rep,
                                                    "snapshot": snapshot
                                                }),
                                            ),
                                            Err(err) => json_response(
                                                500,
                                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                            ),
                                        },
                                        Some(Err(msg)) => json_response(
                                            400,
                                            &serde_json::json!({ "ok": false, "error": msg }),
                                        ),
                                        None => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": "missing report" }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/climax-stings") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("hype-montage");
                        let max_stings = v
                            .get("max_stings")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(2)
                            .clamp(1, 4) as usize;
                        let include_visual_fx = v
                            .get("include_visual_fx")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true);
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(genre) => {
                                let sfx_dir = core
                                    .project_path
                                    .parent()
                                    .filter(|p| !p.as_os_str().is_empty())
                                    .unwrap_or_else(|| Path::new("."))
                                    .join("auto_sfx");
                                let mut rep_res: Option<Result<_, String>> = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_res = Some(
                                            inject_climax_stings(
                                                project,
                                                &sfx_dir,
                                                genre,
                                                max_stings,
                                                include_visual_fx,
                                            )
                                            .map_err(|e| e.to_string()),
                                        );
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match rep_res {
                                        Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                            Ok(snapshot) => json_response(
                                                200,
                                                &serde_json::json!({
                                                    "ok": true,
                                                    "report": rep,
                                                    "snapshot": snapshot
                                                }),
                                            ),
                                            Err(err) => json_response(
                                                500,
                                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                            ),
                                        },
                                        Some(Err(msg)) => json_response(
                                            400,
                                            &serde_json::json!({ "ok": false, "error": msg }),
                                        ),
                                        None => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": "missing report" }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/speed-ramps") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("hype-montage");
                        let max_ramps = v
                            .get("max_ramps")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(3)
                            .clamp(1, 6) as usize;
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(genre) => {
                                let mut rep_opt = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_opt = Some(apply_choreographed_speed_ramps(
                                            project, genre, max_ramps,
                                        ));
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match core.reload_metadata_only(true) {
                                        Ok(snapshot) => json_response(
                                            200,
                                            &serde_json::json!({
                                                "ok": true,
                                                "report": rep_opt,
                                                "snapshot": snapshot
                                            }),
                                        ),
                                        Err(err) => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/spot-vector-sfx") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let volume_db = v
                            .get("volume_db")
                            .and_then(|x| x.as_f64())
                            .map(|x| x as f32);
                        let min_spacing_sec = v
                            .get("min_spacing_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.8);
                        let sfx_dir = core
                            .project_path
                            .parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."))
                            .join("auto_sfx");
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    spot_vector_sfx(project, &sfx_dir, volume_db, min_spacing_sec)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing report" }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/pacing-curve") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let curve = v
                            .get("curve")
                            .and_then(|x| x.as_str())
                            .unwrap_or("accelerando");
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    shape_pacing_curve(project, curve).map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing report" }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/master-finish") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("explainer");
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(parsed_genre) => {
                                let sfx_dir = core
                                    .project_path
                                    .parent()
                                    .filter(|p| !p.as_os_str().is_empty())
                                    .unwrap_or_else(|| Path::new("."))
                                    .join("auto_sfx");
                                let mut rep_res: Option<Result<_, String>> = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_res = Some(
                                            director_master_finish(project, parsed_genre, &sfx_dir)
                                                .map_err(|e| e.to_string()),
                                        );
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match rep_res {
                                        Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                            Ok(snapshot) => json_response(
                                                200,
                                                &serde_json::json!({
                                                    "ok": true,
                                                    "report": rep,
                                                    "snapshot": snapshot
                                                }),
                                            ),
                                            Err(err) => json_response(
                                                500,
                                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                            ),
                                        },
                                        Some(Err(msg)) => json_response(
                                            400,
                                            &serde_json::json!({ "ok": false, "error": msg }),
                                        ),
                                        None => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": "missing report" }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/snap-overlays") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let max_snap_sec = v
                            .get("max_snap_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(3.2);
                        let mut rep_res = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(snap_overlays_to_cuts(project, max_snap_sec));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match (rep_res, core.reload_metadata_only(true)) {
                                (Some(rep), Ok(snapshot)) => json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": rep,
                                        "snapshot": snapshot
                                    }),
                                ),
                                (_, Err(err)) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                                (None, _) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing report" }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/polish-subtitles") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let align_to_speech = v
                            .get("align_to_speech")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true);
                        let mut glossary: Vec<(String, String)> = Vec::new();
                        if let Some(arr) = v.get("replacements").and_then(|x| x.as_array()) {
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
                                        .and_then(|x| x.as_str())
                                        .unwrap_or("")
                                        .trim();
                                    let t =
                                        obj.get("to").and_then(|x| x.as_str()).unwrap_or("").trim();
                                    if !f.is_empty() {
                                        glossary.push((f.to_string(), t.to_string()));
                                    }
                                }
                            }
                        }
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    polish_subtitles(project, &glossary, align_to_speech)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing report" }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/smooth-seams") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("documentary");
                        let min_delta_y = v
                            .get("min_delta_y")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(45.0);
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(parsed_genre) => {
                                let mut rep_res: Option<Result<_, String>> = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_res = Some(
                                            smooth_cut_luminance_seams(
                                                project,
                                                parsed_genre,
                                                min_delta_y,
                                            )
                                            .map_err(|e| e.to_string()),
                                        );
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match rep_res {
                                        Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                            Ok(snapshot) => json_response(
                                                200,
                                                &serde_json::json!({
                                                    "ok": true,
                                                    "report": rep,
                                                    "snapshot": snapshot
                                                }),
                                            ),
                                            Err(err) => json_response(
                                                500,
                                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                            ),
                                        },
                                        Some(Err(msg)) => json_response(
                                            400,
                                            &serde_json::json!({ "ok": false, "error": msg }),
                                        ),
                                        None => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": "missing report" }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/sync-broll") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let media_paths: Vec<PathBuf> = v
                            .get("media")
                            .and_then(|x| x.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|i| i.as_str().map(PathBuf::from))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let descriptions: Vec<String> = v
                            .get("media_descriptions")
                            .and_then(|x| x.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|i| i.as_str().map(ToString::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    sync_broll_to_vo(project, &media_paths, &descriptions)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing report" }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/chapter-cards") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let chapters_raw = v.get("chapters").and_then(|x| x.as_str());
                        let progress_bar = v
                            .get("progress_bar")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true);
                        let accent = v.get("accent_color").and_then(|x| x.as_str());
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    build_chapter_cards(
                                        project,
                                        chapters_raw,
                                        progress_bar,
                                        accent,
                                    )
                                    .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing report" }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/balance-ambience") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let target_ambience_db = v
                            .get("target_ambience_db")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(-24.0);
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    balance_live_ambience(project, target_ambience_db)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing balance report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/focal-ken-burns") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let max_zoom_scale = v
                            .get("max_zoom_scale")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(1.08);
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    apply_focal_ken_burns(project, max_zoom_scale)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing ken-burns report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/audio-continuity") => {
                        match load_project(&core.project_path) {
                            Ok(project) => {
                                let rep = audit_audio_continuity(&project);
                                json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                )
                            }
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/framing") => match load_project(&core.project_path) {
                        Ok(project) => match audit_clip_framing(&project) {
                            Ok(rep) => json_response(
                                200,
                                &serde_json::json!({ "ok": true, "report": rep }),
                            ),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        },
                        Err(err) => json_response(
                            500,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Post, "/director/closing-hero") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let min_hold_sec = v
                            .get("min_hold_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(1.8);
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    upgrade_closing_hero_shot(project, min_hold_sec)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing closing-hero report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/transitions") => {
                        match load_project(&core.project_path) {
                            Ok(project) => match audit_transition_harmony(&project) {
                                Ok(rep) => json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/rebalance-transitions") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre: DirectorGenre = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("documentary")
                            .parse()
                            .unwrap_or(DirectorGenre::Documentary);
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    rebalance_genre_transitions(project, genre)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing transition rebalance report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/visual-pacing") => {
                        match load_project(&core.project_path) {
                            Ok(project) => match audit_visual_pacing(&project) {
                                Ok(rep) => json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/outro-hold") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let extra_hold_sec = v
                            .get("extra_hold_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.6);
                        let fade_sec = v.get("fade_sec").and_then(|x| x.as_f64()).unwrap_or(1.1);
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    apply_outro_breathing_hold(project, extra_hold_sec, fade_sec)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing outro hold report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/shot-boundaries") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let threshold = v.get("threshold").and_then(|x| x.as_f64()).unwrap_or(0.24);
                        match load_project(&core.project_path) {
                            Ok(project) => match audit_shot_boundaries(&project, threshold) {
                                Ok(rep) => json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/clean-boundaries") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let threshold = v.get("threshold").and_then(|x| x.as_f64()).unwrap_or(0.24);
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    clean_shot_boundaries(project, threshold)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing shot boundary clean report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/color") => match load_project(&core.project_path) {
                        Ok(project) => match audit_color_consistency(&project) {
                            Ok(rep) => json_response(
                                200,
                                &serde_json::json!({ "ok": true, "report": rep }),
                            ),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        },
                        Err(err) => json_response(
                            500,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Post, "/director/match-color") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let strength = v.get("strength").and_then(|x| x.as_f64()).unwrap_or(0.65);
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    match_shot_color_consistency(project, strength)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing color match report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/baked-text") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let samples = v
                            .get("samples_per_clip")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(3) as usize;
                        match load_project(&core.project_path) {
                            Ok(project) => match audit_baked_text_collisions(&project, samples) {
                                Ok(rep) => json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/clean-baked-text") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let samples = v
                            .get("samples_per_clip")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(3) as usize;
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    clean_baked_text_windows(project, samples)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing baked text clean report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/eyetrace") => match load_project(&core.project_path) {
                        Ok(project) => match audit_eyetrace_framing(&project) {
                            Ok(rep) => json_response(
                                200,
                                &serde_json::json!({ "ok": true, "report": rep }),
                            ),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        },
                        Err(err) => json_response(
                            500,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Post, "/director/optimize-eyetrace") => {
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    optimize_eyetrace_framing(project).map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing eyetrace report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/subtitle-hygiene") => {
                        match load_project(&core.project_path) {
                            Ok(project) => match audit_subtitle_hygiene(&project) {
                                Ok(rep) => json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/heal-subtitles") => {
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res =
                                    Some(heal_subtitle_hygiene(project).map_err(|e| e.to_string()));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing subtitle hygiene report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/blank-frames") => {
                        match load_project(&core.project_path) {
                            Ok(project) => match audit_blank_frames(&project) {
                                Ok(rep) => json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/clean-blanks") => {
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res =
                                    Some(clean_blank_frames(project).map_err(|e| e.to_string()));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing blank-frame cleanup report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/speech-cuts") => {
                        match load_project(&core.project_path) {
                            Ok(project) => match audit_speech_cuts(&project) {
                                Ok(rep) => json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/clean-speech-cuts") => {
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res =
                                    Some(clean_speech_cuts(project).map_err(|e| e.to_string()));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing speech-cut cleanup report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/title-framing") => {
                        match load_project(&core.project_path) {
                            Ok(project) => match audit_title_framing(&project) {
                                Ok(rep) => json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/fix-title-framing") => {
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res =
                                    Some(fix_title_framing(project).map_err(|e| e.to_string()));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing title-framing fix report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/dialogue-overlaps") => {
                        match load_project(&core.project_path) {
                            Ok(project) => match audit_dialogue_overlaps(&project) {
                                Ok(rep) => json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/clean-dialogue-overlaps") => {
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    clean_dialogue_overlaps(project).map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing dialogue-overlaps cleanup report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/dodge-subjects") => {
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    reposition_overlays_for_subject(project)
                                        .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing subject-dodge report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/fix-phrasing") => {
                        let mut rep_res = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(rebalance_subtitle_phrasing(project));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(rep) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing phrasing report" }),
                                ),
                            },
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/overlays") => match load_project(&core.project_path) {
                        Ok(project) => {
                            let rep = audit_visual_overlays(&project);
                            json_response(200, &serde_json::json!({ "ok": true, "report": rep }))
                        }
                        Err(err) => json_response(
                            500,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Post, "/audit/story") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let media_paths: Vec<PathBuf> = v
                            .get("media")
                            .and_then(|x| x.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|i| i.as_str().map(PathBuf::from))
                                    .collect()
                            })
                            .unwrap_or_default();
                        match load_project(&core.project_path) {
                            Ok(project) => {
                                let rep = audit_story_coherence(&project, &media_paths);
                                json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "report": rep }),
                                )
                            }
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/end-card") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let headline = v
                            .get("headline")
                            .and_then(|x| x.as_str())
                            .unwrap_or("记录每一次出发")
                            .to_string();
                        let subheadline = v
                            .get("subheadline")
                            .and_then(|x| x.as_str())
                            .map(ToString::to_string);
                        let badge = v
                            .get("badge")
                            .and_then(|x| x.as_str())
                            .map(ToString::to_string);
                        let duration_sec = v
                            .get("duration_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(2.6);
                        let accent = v
                            .get("accent_color")
                            .and_then(|x| x.as_str())
                            .map(ToString::to_string);
                        let mut rep_res: Option<Result<_, String>> = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_res = Some(
                                    apply_breathing_end_card(
                                        project,
                                        &headline,
                                        subheadline.as_deref(),
                                        badge.as_deref(),
                                        duration_sec,
                                        accent.as_deref(),
                                    )
                                    .map_err(|e| e.to_string()),
                                );
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match rep_res {
                                Some(Ok(rep)) => match core.reload_metadata_only(true) {
                                    Ok(snapshot) => json_response(
                                        200,
                                        &serde_json::json!({
                                            "ok": true,
                                            "report": rep,
                                            "snapshot": snapshot
                                        }),
                                    ),
                                    Err(err) => json_response(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                },
                                Some(Err(msg)) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": msg }),
                                ),
                                None => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": "missing report" }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/delivery-pack") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("explainer");
                        match genre_str.parse::<DirectorGenre>() {
                            Err(msg) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": msg }),
                            ),
                            Ok(parsed_genre) => {
                                let out_dir = core
                                    .project_path
                                    .parent()
                                    .filter(|p| !p.as_os_str().is_empty())
                                    .unwrap_or_else(|| Path::new("."))
                                    .join("delivery_pack");
                                let p_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    with_project_lock(&core.project_path, || {
                                        load_project(&core.project_path)
                                    })
                                    .map_err(|e| e.to_string())
                                    .and_then(|p| {
                                        build_social_delivery_pack(&p, &out_dir, None, parsed_genre)
                                            .map_err(|e| e.to_string())
                                    })
                                };
                                match p_res {
                                    Ok(rep) => json_response(
                                        200,
                                        &serde_json::json!({ "ok": true, "report": rep }),
                                    ),
                                    Err(msg) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": msg }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/export/storyboard") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let cols = v
                            .get("cols")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(4)
                            .clamp(1, 6) as u32;
                        let tile_width = v
                            .get("tile_width")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(280)
                            .clamp(160, 480) as u32;
                        let sb_res = (|| -> Result<serde_json::Value, UiError> {
                            let project = with_project_lock(&core.project_path, || {
                                load_project(&core.project_path)
                            })?;
                            let out_dir = core
                                .project_path
                                .parent()
                                .filter(|p| !p.as_os_str().is_empty())
                                .unwrap_or_else(|| Path::new("."))
                                .join("storyboard");
                            let report =
                                export_project_storyboard(&project, &out_dir, cols, tile_width)?;
                            let preview_url = format!(
                                "{}/media?path={}",
                                core.control_url,
                                percent_encode(&report.sheet_png_path)
                            );
                            Ok(serde_json::json!({
                                "ok": true,
                                "report": report,
                                "preview_url": preview_url
                            }))
                        })();
                        match sb_res {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/edge-safe-reframe") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let threshold =
                            v.get("threshold").and_then(|x| x.as_f64()).unwrap_or(0.85) as f32;
                        let mut upgraded = 0_usize;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                upgraded = apply_edge_safe_blur_fill(project, threshold);
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match core.reload_metadata_only(true) {
                                Ok(snapshot) => json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "upgraded_clips": upgraded,
                                        "threshold": threshold,
                                        "snapshot": snapshot
                                    }),
                                ),
                                Err(err) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/audit/fix") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let apply_grade = v
                            .get("apply_grade")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true);
                        let mut rep_opt = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                let r = auto_fix_quality_gate(project, apply_grade)
                                    .map_err(|e| TimelineError::InvalidParam(e.to_string()))?;
                                rep_opt = Some(r);
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match core.reload_metadata_only(true) {
                                Ok(snapshot) => json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": rep_opt,
                                        "snapshot": snapshot
                                    }),
                                ),
                                Err(err) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/auto-reframe") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let fps = v.get("sample_fps").and_then(|x| x.as_f64()).unwrap_or(3.0);
                        let dyn_kf = v.get("dynamic").and_then(|x| x.as_bool()).unwrap_or(true);
                        match core.run_auto_reframe(fps, dyn_kf, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/auto-grade") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let ty = v.get("target_y").and_then(|x| x.as_f64());
                        let soften = v
                            .get("soften_seams")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true);
                        match core.run_auto_grade(ty, soften, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/apply-look") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let genre_str = v
                            .get("genre")
                            .and_then(|x| x.as_str())
                            .unwrap_or("explore-vlog");
                        let lut_dir = v.get("lut_dir").and_then(|x| x.as_str()).map(PathBuf::from);
                        let parsed_genre: Result<DirectorGenre, String> = genre_str.parse();
                        match parsed_genre {
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err }),
                            ),
                            Ok(genre) => {
                                let mut rep_opt = None;
                                let update_res = {
                                    let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                                    update_project_locked(&core.project_path, "ui", |project| {
                                        rep_opt = Some(apply_genre_cinema_look(
                                            project,
                                            genre,
                                            lut_dir.as_deref(),
                                        ));
                                        Ok(())
                                    })
                                };
                                match update_res {
                                    Ok(_) => match core.reload_metadata_only(true) {
                                        Ok(snapshot) => json_response(
                                            200,
                                            &serde_json::json!({
                                                "ok": true,
                                                "report": rep_opt,
                                                "snapshot": snapshot
                                            }),
                                        ),
                                        Err(err) => json_response(
                                            500,
                                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                        ),
                                    },
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                        }
                    }
                    (Method::Post, "/director/snap-beats") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let ms = v.get("max_shift").and_then(|x| x.as_f64()).unwrap_or(0.25);
                        let pb = v
                            .get("prefer_bars")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true);
                        match core.run_snap_beats(ms, pb, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/polish") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let sb = v
                            .get("snap_beats")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true);
                        let ar = v
                            .get("auto_reframe")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false);
                        let ag = v
                            .get("auto_grade")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true);
                        match core.run_director_polish(sb, ar, ag, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Get, "/docu/state") => match core.get_docu_state() {
                        Ok(val) => json_response(200, &val),
                        Err(err) => json_response(
                            500,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Post, "/docu/plan-gaps") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let min_gap = v.get("min_gap_sec").and_then(|x| x.as_f64()).unwrap_or(1.5);
                        let pad = v
                            .get("speech_pad_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.25);
                        let reserve = v
                            .get("reserve_ambient_ratio")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.28);
                        match core.run_docu_plan_gaps(min_gap, pad, reserve, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/docu/narration/update") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("");
                        let start_sec = v.get("start_sec").and_then(|x| x.as_f64());
                        let end_sec = v.get("end_sec").and_then(|x| x.as_f64());
                        let text = v.get("text").and_then(|x| x.as_str()).map(String::from);
                        let voice_name = v
                            .get("voice_name")
                            .and_then(|x| x.as_str())
                            .map(String::from);
                        let voice_rate = v
                            .get("voice_rate")
                            .and_then(|x| x.as_str())
                            .map(String::from);
                        let evidence_note = v
                            .get("evidence_note")
                            .and_then(|x| x.as_str())
                            .map(String::from);
                        let fact_checked = v.get("fact_checked").and_then(|x| x.as_bool());
                        match core.run_docu_update_narration(
                            id,
                            start_sec,
                            end_sec,
                            text,
                            voice_name,
                            voice_rate,
                            evidence_note,
                            fact_checked,
                            true,
                        ) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/docu/narration/synth") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let seg_id = v.get("seg_id").and_then(|x| x.as_str()).unwrap_or("");
                        let allow_offline = v
                            .get("allow_offline_tts")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(true);
                        match core.run_docu_synth_segment(seg_id, allow_offline, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/docu/narration/lock") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let seg_id = v.get("seg_id").and_then(|x| x.as_str()).unwrap_or("");
                        let locked = v.get("locked").and_then(|x| x.as_bool()).unwrap_or(true);
                        match core.run_docu_lock_narration(seg_id, locked, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Get, "/docu/audit") => match core.get_docu_audit() {
                        Ok(val) => json_response(200, &val),
                        Err(err) => json_response(
                            500,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Post, "/docu/export-bundle") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let out_dir = v
                            .get("out_dir")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from);
                        let crf = v.get("crf").and_then(|x| x.as_u64()).unwrap_or(20) as u8;
                        let preset = v
                            .get("preset")
                            .and_then(|x| x.as_str())
                            .unwrap_or("veryfast")
                            .to_string();
                        let target_lufs = v.get("target_lufs").and_then(|x| x.as_f64());
                        match core.run_docu_export_bundle(out_dir, crf, preset, target_lufs) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/export/nle") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let fmt = v
                            .get("format")
                            .and_then(|x| x.as_str())
                            .unwrap_or("fcpxml")
                            .to_ascii_lowercase();
                        let p = core
                            .cached
                            .read()
                            .expect("cached lock poisoned")
                            .project
                            .clone();
                        let stem = core
                            .project_path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("timeline")
                            .trim_end_matches(".timeline");
                        let parent = core
                            .project_path
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."));
                        let (ext, content, fmt_tag) = if fmt == "edl" {
                            ("edl", export_edl(&p), "cmx_3600_edl")
                        } else {
                            ("fcpxml", export_fcpxml(&p), "fcpxml_1_10")
                        };
                        let out_path = v
                            .get("out_path")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from)
                            .unwrap_or_else(|| parent.join(format!("{stem}.{ext}")));
                        if let Some(par) = out_path.parent()
                            && !par.as_os_str().is_empty()
                        {
                            let _ = fs::create_dir_all(par);
                        }
                        match fs::write(&out_path, &content) {
                            Ok(()) => json_response(
                                200,
                                &serde_json::json!({
                                    "ok": true,
                                    "format": fmt_tag,
                                    "output_path": out_path.to_string_lossy(),
                                    "bytes": content.len()
                                }),
                            ),
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/export/batch") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let p = core
                            .cached
                            .read()
                            .expect("cached lock poisoned")
                            .project
                            .clone();
                        let parent = core
                            .project_path
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."));
                        let out_dir = v
                            .get("out_dir")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from)
                            .unwrap_or_else(|| parent.join("batch_exports"));
                        let mut presets = Vec::new();
                        if let Some(arr) = v.get("presets").and_then(|x| x.as_array()) {
                            for item in arr {
                                let s = item.as_str().unwrap_or("");
                                let preset = match s
                                    .to_ascii_lowercase()
                                    .replace([':', '-'], "x")
                                    .as_str()
                                {
                                    "16x9" | "landscape" => ProjectPreset::Landscape16x9,
                                    "9x16" | "vertical" => ProjectPreset::ShortDrama9x16,
                                    "1x1" | "square" => ProjectPreset::Square1x1,
                                    _ => continue,
                                };
                                if !presets.contains(&preset) {
                                    presets.push(preset);
                                }
                            }
                        }
                        if presets.is_empty() {
                            presets =
                                vec![ProjectPreset::Landscape16x9, ProjectPreset::ShortDrama9x16];
                        }
                        let crf = v.get("crf").and_then(|x| x.as_u64()).unwrap_or(22).min(51) as u8;
                        let preset_str = v
                            .get("preset")
                            .and_then(|x| x.as_str())
                            .unwrap_or("veryfast")
                            .to_string();
                        let target_lufs = v
                            .get("target_lufs")
                            .and_then(|x| x.as_f64())
                            .or(Some(-16.0));
                        let opts = RenderOptions {
                            output_path: out_dir.join("placeholder.mp4"),
                            crf,
                            preset: preset_str,
                            backend: RenderBackend::Auto,
                            target_lufs,
                            ..Default::default()
                        };
                        match export_multi_aspect(&p, &out_dir, &presets, &opts) {
                            Ok(rep) => {
                                json_response(200, &serde_json::to_value(&rep).unwrap_or_default())
                            }
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/media/thumbnail") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let headline = v
                            .get("headline")
                            .and_then(|x| x.as_str())
                            .unwrap_or("精选纪实")
                            .to_string();
                        let subheadline = v
                            .get("subheadline")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        let badge = v
                            .get("badge")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        let accent = v
                            .get("accent")
                            .and_then(|x| x.as_str())
                            .unwrap_or("#F59E0B")
                            .to_string();
                        let width = v
                            .get("width")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(1280)
                            .max(320) as u32;
                        let height = v
                            .get("height")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(720)
                            .max(180) as u32;
                        let samples = v
                            .get("samples")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(4)
                            .clamp(2, 6) as usize;
                        let p = core
                            .cached
                            .read()
                            .expect("cached lock poisoned")
                            .project
                            .clone();
                        let parent = core
                            .project_path
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."));
                        let out_path = v
                            .get("out_path")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from)
                            .unwrap_or_else(|| parent.join("thumbnail_poster.png"));
                        let layout =
                            ThumbnailLayout::from_str_opt(v.get("layout").and_then(|x| x.as_str()));
                        match render_project_thumbnail_poster_with_layout(
                            &p,
                            &out_path,
                            &headline,
                            &subheadline,
                            &badge,
                            &accent,
                            width,
                            height,
                            samples,
                            layout,
                        ) {
                            Ok(report) => {
                                let preview_url = format!(
                                    "{}/media?path={}",
                                    core.control_url,
                                    percent_encode(&report.output_path)
                                );
                                json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": report,
                                        "preview_url": preview_url
                                    }),
                                )
                            }
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Get, "/providers") => {
                        json_response(200, &core.list_providers_with_probes())
                    }
                    (Method::Get, "/system/hw") => {
                        let encs = core
                            .hw_encoders_cache
                            .get_or_init(detect_available_hw_encoders);
                        json_response(200, &serde_json::json!({ "encoders": encs }))
                    }
                    (Method::Get, "/library") => {
                        let lib_path = core
                            .project_path
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."))
                            .join("asset_library.json");
                        match AssetLibrary::load(&lib_path) {
                            Ok(lib) => json_response(
                                200,
                                &serde_json::json!({
                                    "library_path": lib_path.to_string_lossy(),
                                    "entries": lib.entries
                                }),
                            ),
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/library/register") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let Some(url) = v
                            .get("url")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty())
                        else {
                            let _ = request.respond(json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": "missing 'url'" }),
                            ));
                            continue;
                        };
                        let title = v
                            .get("title")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(ToString::to_string);
                        let notes = v
                            .get("notes")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(ToString::to_string);
                        let tags: Vec<String> = v
                            .get("tags")
                            .and_then(|x| x.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|t| t.as_str().map(ToString::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let lib_path = core
                            .project_path
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."))
                            .join("asset_library.json");
                        match AssetLibrary::load(&lib_path).and_then(|mut lib| {
                            let report = lib.register_link(url, title, None, tags, notes)?;
                            lib.save(&lib_path)?;
                            Ok((report, lib.entries))
                        }) {
                            Ok((report, entries)) => json_response(
                                200,
                                &serde_json::json!({
                                    "ok": true,
                                    "report": report,
                                    "entries": entries
                                }),
                            ),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/export/publish") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let p = core
                            .cached
                            .read()
                            .expect("cached lock poisoned")
                            .project
                            .clone();
                        let stem = core
                            .project_path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("timeline")
                            .trim_end_matches(".timeline");
                        let parent = core
                            .project_path
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."));
                        let out_dir = v
                            .get("out_dir")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from)
                            .unwrap_or_else(|| parent.to_path_buf());
                        let _ = fs::create_dir_all(&out_dir);
                        let srt_path = out_dir.join(format!("{stem}.srt"));
                        let vtt_path = out_dir.join(format!("{stem}.vtt"));
                        let chapters_path = out_dir.join(format!("{stem}_chapters.txt"));
                        let srt = export_srt(&p);
                        let vtt = export_vtt(&p);
                        let chapters = export_chapters_text(&p);
                        let write_res = fs::write(&srt_path, &srt)
                            .and_then(|()| fs::write(&vtt_path, &vtt))
                            .and_then(|()| fs::write(&chapters_path, &chapters));
                        match write_res {
                            Ok(()) => json_response(
                                200,
                                &serde_json::json!({
                                    "ok": true,
                                    "srt_path": srt_path.to_string_lossy(),
                                    "vtt_path": vtt_path.to_string_lossy(),
                                    "chapters_path": chapters_path.to_string_lossy(),
                                    "chapters_text": chapters
                                }),
                            ),
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Get, "/transcript") => {
                        let min_pause = query_map
                            .get("min_pause_sec")
                            .and_then(|s| s.parse::<f64>().ok())
                            .unwrap_or(0.35);
                        match core.get_transcript(min_pause) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/transcript/trim-fillers") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let min_pause = v
                            .get("min_pause_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.35);
                        let max_pause = v
                            .get("max_pause_sec")
                            .and_then(|x| x.as_f64())
                            .or(Some(0.40));
                        let breath_pad = v
                            .get("breath_pad_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.14);
                        let opts = TextEditOptions {
                            remove_fillers: true,
                            max_pause_sec: max_pause,
                            breath_pad_sec: breath_pad,
                            ..Default::default()
                        };
                        match core.apply_transcript_edit(opts, min_pause, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/transcript/apply") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let min_pause = v
                            .get("min_pause_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.35);
                        let opts: TextEditOptions = serde_json::from_value(v).unwrap_or_default();
                        match core.apply_transcript_edit(opts, min_pause, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/remix-bgm") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let bgm_path = v.get("bgm_path").and_then(|x| x.as_str()).map(String::from);
                        let target_dur = v.get("target_duration_sec").and_then(|x| x.as_f64());
                        let vol_db =
                            v.get("volume_db").and_then(|x| x.as_f64()).unwrap_or(-14.0) as f32;
                        match core.run_remix_bgm(bgm_path, target_dur, vol_db, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/enhance-speech") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let input_path = v
                            .get("input_path")
                            .and_then(|x| x.as_str())
                            .map(String::from);
                        let preset = v
                            .get("preset")
                            .and_then(|x| x.as_str())
                            .unwrap_or("broadcast-warm");
                        match core.run_enhance_speech(input_path, preset, true) {
                            Ok(val) => json_response(200, &val),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/auto-edit") => {
                        match serde_json::from_str::<DirectorAutoEditReq>(&body) {
                            Ok(req) => match core.run_director_auto_edit(req, true) {
                                Ok(val) => json_response(200, &val),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/undo") => match core.undo(true) {
                        Ok(snap) => {
                            json_response(200, &serde_json::to_value(&snap).unwrap_or_default())
                        }
                        Err(err) => json_response(
                            400,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Post, "/redo") => match core.redo(true) {
                        Ok(snap) => {
                            json_response(200, &serde_json::to_value(&snap).unwrap_or_default())
                        }
                        Err(err) => json_response(
                            400,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Post, "/split") => match core.split_at_playhead(true) {
                        Ok(snap) => {
                            json_response(200, &serde_json::to_value(&snap).unwrap_or_default())
                        }
                        Err(err) => json_response(
                            400,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Post, "/clip/update") => {
                        match serde_json::from_str::<ClipPropsUpdate>(&body) {
                            Ok(req) => match core.update_clip_props(req, true) {
                                Ok(snap) => json_response(
                                    200,
                                    &serde_json::to_value(&snap).unwrap_or_default(),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/subtitle/add") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let start_sec = v.get("start_sec").and_then(|x| x.as_f64()).unwrap_or(0.0);
                        let end_sec = v
                            .get("end_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(start_sec + 2.5);
                        let text = v
                            .get("text")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        let style = v.get("style").and_then(|x| x.as_str()).map(String::from);
                        let pos = v.get("position").and_then(|x| x.as_str()).map(String::from);
                        let anim = v.get("animation").and_then(|x| x.as_str());
                        let mut res =
                            core.add_quick_subtitle(start_sec, end_sec, text, style, pos, true);
                        if res.is_ok()
                            && let Some(a_str) = anim
                        {
                            let parsed_anim = match a_str {
                                "karaoke_pop" | "karaoke-pop" => SubtitleAnimation::KaraokePop,
                                "kinetic_pop" | "kinetic-pop" => SubtitleAnimation::KineticPop,
                                "cinema_tracking" | "cinema-tracking" => {
                                    SubtitleAnimation::CinemaTracking
                                }
                                "glow_reveal" | "glow-reveal" => SubtitleAnimation::GlowReveal,
                                "slide_up" | "slide-up" => SubtitleAnimation::SlideUp,
                                "typewriter" => SubtitleAnimation::Typewriter,
                                _ => SubtitleAnimation::None,
                            };
                            let _ = update_project_locked(&core.project_path, "ui", |p| {
                                if let Some(last) = p.subtitle_track.last_mut() {
                                    last.animation = parsed_anim;
                                }
                                Ok(())
                            });
                            res = core.reload_metadata_only(true);
                        }
                        match res {
                            Ok(snap) => {
                                json_response(200, &serde_json::to_value(&snap).unwrap_or_default())
                            }
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/effect/add") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let kind = v
                            .get("kind")
                            .and_then(|x| x.as_str())
                            .unwrap_or("flash_white")
                            .to_string();
                        let start_sec = v.get("start_sec").and_then(|x| x.as_f64()).unwrap_or(0.0);
                        let dur = v
                            .get("duration_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.25);
                        match core.add_quick_effect(kind, start_sec, dur, true) {
                            Ok(snap) => {
                                json_response(200, &serde_json::to_value(&snap).unwrap_or_default())
                            }
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/transition/add") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let idx = v
                            .get("after_clip_index")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(0) as usize;
                        let kind = v
                            .get("kind")
                            .and_then(|x| x.as_str())
                            .unwrap_or("crossfade")
                            .to_string();
                        let dur = v
                            .get("duration_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.4);
                        match core.add_quick_transition(idx, kind, dur, true) {
                            Ok(snap) => {
                                json_response(200, &serde_json::to_value(&snap).unwrap_or_default())
                            }
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/demo-clip") => match core.add_demo_clip() {
                        Ok(rep) => {
                            json_response(200, &serde_json::to_value(&rep).unwrap_or_default())
                        }
                        Err(err) => json_response(
                            400,
                            &serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Post, "/remove") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("");
                        match core.remove_item(id, true) {
                            Ok(snap) => {
                                json_response(200, &serde_json::to_value(&snap).unwrap_or_default())
                            }
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/media/make-proxies") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let max_width = v
                            .get("max_width")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(640)
                            .max(160) as u32;
                        let parent = core
                            .project_path
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty())
                            .unwrap_or_else(|| Path::new("."));
                        let out_dir = v
                            .get("out_dir")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.trim().is_empty())
                            .map(PathBuf::from)
                            .unwrap_or_else(|| parent.join("proxies"));
                        let p = core
                            .cached
                            .read()
                            .expect("cached lock poisoned")
                            .project
                            .clone();
                        match generate_project_proxies(&p, &out_dir, max_width) {
                            Ok((_proxied, report)) => json_response(
                                200,
                                &serde_json::json!({ "ok": true, "report": report }),
                            ),
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/auto-punch-in") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let scale = v.get("scale").and_then(|x| x.as_f64()).unwrap_or(1.12);
                        let j_cut = v
                            .get("j_cut_lead_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.10);
                        let mut rep_opt = None;
                        let update_res = {
                            let _op = core.op_mutex.lock().expect("op_mutex poisoned");
                            update_project_locked(&core.project_path, "ui", |project| {
                                rep_opt = Some(auto_punch_in_project(project, scale, j_cut));
                                Ok(())
                            })
                        };
                        match update_res {
                            Ok(_) => match core.reload_metadata_only(true) {
                                Ok(snapshot) => json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": rep_opt,
                                        "snapshot": snapshot
                                    }),
                                ),
                                Err(err) => json_response(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/director/extract-shorts") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let min_dur = v.get("min_dur_sec").and_then(|x| x.as_f64()).unwrap_or(8.0);
                        let max_dur = v
                            .get("max_dur_sec")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(20.0);
                        let max_clips = v
                            .get("max_clips")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(3)
                            .clamp(1, 10) as usize;
                        let auto_asr = v.get("auto_asr").and_then(|x| x.as_bool()).unwrap_or(false);
                        let asr_model = v
                            .get("asr_model")
                            .and_then(|x| x.as_str())
                            .unwrap_or("base");
                        let lang = v.get("language").and_then(|x| x.as_str()).unwrap_or("zh");
                        let p = core
                            .cached
                            .read()
                            .expect("cached lock poisoned")
                            .project
                            .clone();
                        let media_path =
                            v.get("media")
                                .and_then(|x| x.as_str())
                                .filter(|s| !s.trim().is_empty())
                                .map(PathBuf::from)
                                .or_else(|| {
                                    p.video_track.iter().map(|c| PathBuf::from(&c.source)).find(
                                        |mp| {
                                            let ext = mp
                                                .extension()
                                                .and_then(|e| e.to_str())
                                                .map(|s| s.to_ascii_lowercase())
                                                .unwrap_or_default();
                                            mp.is_file()
                                                && !matches!(
                                                    ext.as_str(),
                                                    "png" | "jpg" | "jpeg" | "webp" | "bmp"
                                                )
                                        },
                                    )
                                });
                        let Some(media_path) = media_path else {
                            let _ = request.respond(json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": "no video clip available for shorts extraction" }),
                            ));
                            continue;
                        };
                        let tr = if auto_asr {
                            try_auto_transcribe_for_shorts(&media_path, asr_model, lang)
                        } else {
                            None
                        };
                        match extract_viral_shorts(
                            &media_path,
                            tr.as_ref(),
                            min_dur,
                            max_dur,
                            max_clips,
                        ) {
                            Ok(report) => {
                                let mut built_projects = Vec::new();
                                if let Some(dir_str) = v
                                    .get("build_project_dir")
                                    .and_then(|x| x.as_str())
                                    .filter(|s| !s.trim().is_empty())
                                {
                                    let dir = Path::new(dir_str);
                                    let _ = fs::create_dir_all(dir);
                                    for cand in &report.candidates {
                                        let pname = format!("short_{}", cand.rank);
                                        if let Ok(sp) = build_short_project_from_candidate(
                                            &pname,
                                            &media_path,
                                            cand,
                                            tr.as_ref(),
                                        ) {
                                            let out_json =
                                                dir.join(format!("{pname}.timeline.json"));
                                            if save_project(&out_json, &sp).is_ok() {
                                                built_projects
                                                    .push(out_json.to_string_lossy().to_string());
                                            }
                                        }
                                    }
                                }
                                json_response(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "report": report,
                                        "built_projects": built_projects
                                    }),
                                )
                            }
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/export") => {
                        let v: serde_json::Value =
                            serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
                        let out = v
                            .get("output_path")
                            .and_then(|x| x.as_str())
                            .map(PathBuf::from);
                        let lufs = v.get("target_lufs").and_then(|x| x.as_f64());
                        let hw_accel = v.get("hw_accel").and_then(|x| x.as_bool()).unwrap_or(false);
                        match core.export_mp4(out, lufs, hw_accel) {
                            Ok(res) => {
                                json_response(200, &serde_json::to_value(&res).unwrap_or_default())
                            }
                            Err(err) => json_response(
                                500,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/seek") => {
                        #[derive(Deserialize)]
                        struct SeekReq {
                            frame: Option<u64>,
                            time_sec: Option<f64>,
                        }
                        match serde_json::from_str::<SeekReq>(&body) {
                            Ok(req) => {
                                let res = if let Some(frame) = req.frame {
                                    core.seek_frame(frame, true)
                                } else if let Some(t) = req.time_sec {
                                    core.seek_time(t, true)
                                } else {
                                    Err(UiError::Http(
                                        "expected 'frame' or 'time_sec' in /seek body".to_string(),
                                    ))
                                };
                                match res {
                                    Ok(snap) => json_response(
                                        200,
                                        &serde_json::to_value(&snap).unwrap_or_default(),
                                    ),
                                    Err(err) => json_response(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    (Method::Post, "/marker") => {
                        #[derive(Deserialize)]
                        struct MarkerReq {
                            time_sec: f64,
                            label: String,
                            color: Option<String>,
                            note: Option<String>,
                        }
                        match serde_json::from_str::<MarkerReq>(&body) {
                            Ok(req) => match core.add_marker(
                                req.time_sec,
                                req.label,
                                req.color,
                                req.note,
                                true,
                            ) {
                                Ok(id) => json_response(
                                    200,
                                    &serde_json::json!({ "ok": true, "added_id": id }),
                                ),
                                Err(err) => json_response(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": err.to_string() }),
                                ),
                            },
                            Err(err) => json_response(
                                400,
                                &serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    _ => json_response(
                        404,
                        &serde_json::json!({ "ok": false, "error": "not found" }),
                    ),
                };

                let _ = request.respond(resp);
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
}

fn serve_media_file(request: tiny_http::Request, path: &Path, range_header: Option<&str>) {
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(err) => {
            let _ = request.respond(json_response(
                500,
                &serde_json::json!({ "error": err.to_string() }),
            ));
            return;
        }
    };
    let total_len = match file.metadata() {
        Ok(m) => m.len(),
        Err(err) => {
            let _ = request.respond(json_response(
                500,
                &serde_json::json!({ "error": err.to_string() }),
            ));
            return;
        }
    };
    let mime = guess_mime(path);

    if let Some(raw_range) = range_header
        && let Some((start, end_opt)) = parse_byte_range(raw_range, total_len)
    {
        let max_end = start
            .saturating_add(MAX_MEDIA_RANGE_BYTES - 1)
            .min(total_len.saturating_sub(1));
        let end = end_opt.map(|e| e.min(max_end)).unwrap_or(max_end);
        let chunk_len = end.saturating_sub(start) + 1;

        if file.seek(SeekFrom::Start(start)).is_err() {
            let _ = request.respond(json_response(
                500,
                &serde_json::json!({ "error": "seek failed" }),
            ));
            return;
        }
        let mut buf = Vec::with_capacity(chunk_len as usize);
        if file.take(chunk_len).read_to_end(&mut buf).is_err() {
            let _ = request.respond(json_response(
                500,
                &serde_json::json!({ "error": "read failed" }),
            ));
            return;
        }

        let mut resp = Response::from_data(buf).with_status_code(StatusCode(206));
        for (k, v) in [
            ("Content-Type", mime.to_string()),
            ("Accept-Ranges", "bytes".to_string()),
            ("Content-Range", format!("bytes {start}-{end}/{total_len}")),
        ] {
            if let Ok(hdr) = Header::from_bytes(k, v) {
                resp = resp.with_header(hdr);
            }
        }
        let _ = request.respond(add_cors_headers(resp));
        return;
    }

    // Fallback: serve full file via tiny_http reader (tiny_http sets Content-Length automatically)
    let mut resp = Response::from_file(file).with_status_code(StatusCode(200));
    for (k, v) in [
        ("Content-Type", mime.to_string()),
        ("Accept-Ranges", "bytes".to_string()),
    ] {
        if let Ok(hdr) = Header::from_bytes(k, v) {
            resp = resp.with_header(hdr);
        }
    }
    let _ = request.respond(add_cors_headers(resp));
}

fn parse_byte_range(raw: &str, total_len: u64) -> Option<(u64, Option<u64>)> {
    if total_len == 0 {
        return None;
    }
    let spec = raw.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;
    let start = start_s.trim().parse::<u64>().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_s.trim().is_empty() {
        None
    } else {
        Some(end_s.trim().parse::<u64>().ok()?.min(total_len - 1))
    };
    if let Some(e) = end
        && e < start
    {
        return None;
    }
    Some((start, end))
}

fn guess_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("avi") => "video/x-msvideo",
        Some("wav") => "audio/wav",
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("aac" | "m4a") => "audio/mp4",
        Some("ogg") => "audio/ogg",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "application/octet-stream",
    }
}

fn split_url_query(raw_url: &str) -> (String, HashMap<String, String>) {
    let mut map = HashMap::new();
    let Some((path, query)) = raw_url.split_once('?') else {
        return (raw_url.to_string(), map);
    };
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    (path.to_string(), map)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

fn parse_sub_style(raw: &str) -> SubtitleStyle {
    match raw.trim().to_ascii_lowercase().as_str() {
        "punch" => SubtitleStyle::Punch,
        "title_card" | "title-card" => SubtitleStyle::TitleCard,
        _ => SubtitleStyle::Default,
    }
}

fn parse_sub_pos(raw: &str) -> SubtitlePosition {
    match raw.trim().to_ascii_lowercase().as_str() {
        "top" => SubtitlePosition::Top,
        "center" => SubtitlePosition::Center,
        _ => SubtitlePosition::Bottom,
    }
}

fn parse_transition_kind(raw: &str) -> Result<TransitionKind, UiError> {
    let json_str = format!("\"{}\"", raw.trim().replace('-', "_"));
    serde_json::from_str::<TransitionKind>(&json_str).map_err(|_| {
        UiError::Timeline(TimelineError::InvalidParam(format!(
            "unknown transition kind: {raw}"
        )))
    })
}

fn run_external_poller(core: Arc<SessionCore>, stop_flag: Arc<AtomicBool>) {
    while !stop_flag.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(250));
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }
        let _ = core.poll_external_changes();
    }
}

fn preview_scaled_project(project: &TimelineProject) -> TimelineProject {
    let mut scaled = project.clone();
    let w = scaled.canvas.width.max(16);
    let h = scaled.canvas.height.max(16);
    let max_side = w.max(h);
    if max_side > MAX_PREVIEW_DIM {
        let ratio = MAX_PREVIEW_DIM as f64 / max_side as f64;
        let nw = (((w as f64 * ratio).round() as u32) / 2 * 2).max(16);
        let nh = (((h as f64 * ratio).round() as u32) / 2 * 2).max(16);
        scaled.canvas.width = nw;
        scaled.canvas.height = nh;
    }
    scaled
}

fn render_project_png_or_fallback(
    project: &TimelineProject,
    time_sec: f64,
    engines: &mut RenderEngines,
) -> (Vec<u8>, Option<String>) {
    let preview_proj = preview_scaled_project(project);
    let w = preview_proj.canvas.width.max(16);
    let h = preview_proj.canvas.height.max(16);

    if let Some(gpu) = engines.gpu.as_mut() {
        match render_frame_rgba(&preview_proj, time_sec, gpu, &mut engines.text) {
            Ok((rgba, rw, rh)) => match encode_rgba_png(&rgba, rw, rh) {
                Ok(png) => return (png, None),
                Err(err) => {
                    let fallback = encode_fallback_png(w, h, &preview_proj.canvas.background_color);
                    return (fallback, Some(err.to_string()));
                }
            },
            Err(err) => {
                let fallback = encode_fallback_png(w, h, &preview_proj.canvas.background_color);
                return (fallback, Some(err.to_string()));
            }
        }
    }

    let fallback = encode_fallback_png(w, h, &preview_proj.canvas.background_color);
    (
        fallback,
        Some("GPU renderer unavailable; showing canvas placeholder".to_string()),
    )
}

fn encode_rgba_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, UiError> {
    let expected = (width as usize) * (height as usize) * 4;
    if rgba.len() != expected {
        return Err(UiError::Http(format!(
            "invalid RGBA buffer size for {width}x{height} (expected {expected}, got {})",
            rgba.len()
        )));
    }
    let mut buf = Cursor::new(Vec::with_capacity(expected / 4));
    let encoder =
        PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::NoFilter);
    encoder.write_image(rgba, width, height, ExtendedColorType::Rgba8)?;
    Ok(buf.into_inner())
}

fn encode_fallback_png(width: u32, height: u32, hex_bg: &str) -> Vec<u8> {
    let [r, g, b, a] = parse_hex_rgba(hex_bg).unwrap_or([16, 20, 28, 255]);
    let img = RgbaImage::from_pixel(width, height, Rgba([r, g, b, a]));
    let mut buf = Cursor::new(Vec::new());
    let encoder =
        PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::NoFilter);
    let _ = encoder.write_image(img.as_raw(), width, height, ExtendedColorType::Rgba8);
    buf.into_inner()
}

fn parse_hex_rgba(raw: &str) -> Option<[u8; 4]> {
    let hex = raw.trim().trim_start_matches('#').trim_start_matches("0x");
    if hex.len() == 6 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some([r, g, b, 255])
    } else if hex.len() == 8 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
        Some([r, g, b, a])
    } else {
        None
    }
}

fn hash_file_bytes(path: &Path) -> u64 {
    let Ok(bytes) = fs::read(path) else {
        return 0;
    };
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    if hash == 0 { 1 } else { hash }
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
