use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
use kumocut_assets::{analyze_wav, synthesize_starter_sfx};
use kumocut_render::{
    AsrOptions, RenderError, RenderOptions, RenderResult, TranscriptImportBackend,
    apply_transcript_to_project, probe_media, render_frame_rgba, render_project, transcribe_media,
};
use kumocut_render_gpu::{GpuRenderError, GpuRenderer};
use kumocut_text::{TextRenderError, TextRenderer};
use kumocut_timeline::{
    FitMode, LutConfig, OverlayKind, OverlayParams, PreviewState, SubtitlePosition, SubtitleStyle,
    TimelineError, TimelineInspection, TimelineProject, load_or_init_preview_state,
    load_preview_state, load_project, mutate_preview_state_locked, redo as redo_timeline,
    save_preview_state, undo as undo_timeline, update_project_locked, with_project_lock,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tiny_http::{Header, Method, Response, Server, StatusCode};

const MAX_PREVIEW_DIM: u32 = 640;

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
}

pub struct SharedPreviewSession {
    core: Arc<SessionCore>,
    stop_flag: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl SharedPreviewSession {
    /// Opens a collaborative preview session for `project_path`, binds an ephemeral
    /// local HTTP control bridge (`127.0.0.1:0`), writes `ui_control_url` into
    /// `<project>.preview.json` under `<project>.lock`, renders the initial frame,
    /// and starts the background `/notify` + external-change poller threads.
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
                // Avoid booting into an auto-play loop on an empty timeline.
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
        let bytes = self.preview_png_bytes();
        encode_base64(&bytes)
    }

    /// Checks `<project>.preview.json` and `<project>.timeline.json` for external AI/CLI
    /// updates, reloads the timeline if changed, re-renders the current playhead frame,
    /// clears `render_dirty`, and triggers the update callback. Returns `true` if updated.
    pub fn poll_external_changes(&self) -> Result<bool, UiError> {
        self.core.poll_external_changes()
    }

    /// Human seek by frame index: updates `PreviewState` (`last_updated_by = "ui"`),
    /// renders the new frame when changed, and atomically persists `<project>.preview.json`.
    pub fn seek_frame(&self, frame: u64) -> Result<SessionSnapshot, UiError> {
        self.core.seek_frame(frame, false)
    }

    /// Human seek by timestamp in seconds: updates `PreviewState` (`last_updated_by = "ui"`),
    /// renders the new frame when changed, and atomically persists `<project>.preview.json`.
    pub fn seek_time(&self, time_sec: f64) -> Result<SessionSnapshot, UiError> {
        self.core.seek_time(time_sec, false)
    }

    /// Toggles `is_playing` in `PreviewState` (`last_updated_by = "ui"`) and persists atomically.
    /// Refuses to start playback on an empty timeline so the UI never spins on frame 0.
    pub fn toggle_play(&self) -> Result<SessionSnapshot, UiError> {
        self.core.toggle_play(false)
    }

    /// Adds a human-authored `TimelineMarker` using `update_project_locked` under `<project>.lock`.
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

    /// Removes a marker by ID using `update_project_locked` under `<project>.lock`.
    pub fn remove_marker(&self, id: &str) -> Result<bool, UiError> {
        self.core.remove_marker(id, false)
    }

    /// Imports local video, audio, LUT (`.cube`), or subtitle (`.srt`/`.vtt`/`.txt`) files
    /// into the shared project under `<project>.lock` and refreshes the preview frame.
    pub fn import_media_paths(
        &self,
        paths: &[PathBuf],
        target_override: Option<&str>,
        emit_event: bool,
    ) -> Result<ImportReport, UiError> {
        self.core
            .import_media_paths(paths, target_override, emit_event)
    }

    /// Removes any clip, overlay, SFX, BGM, subtitle, effect, or marker by short ID.
    pub fn remove_item(&self, id: &str) -> Result<SessionSnapshot, UiError> {
        self.core.remove_item(id, false)
    }

    /// Undoes the last timeline mutation and refreshes the preview frame.
    pub fn undo(&self) -> Result<SessionSnapshot, UiError> {
        self.core.undo(false)
    }

    /// Redoes the next timeline mutation and refreshes the preview frame.
    pub fn redo(&self) -> Result<SessionSnapshot, UiError> {
        self.core.redo(false)
    }

    /// Generates a 3-second synthetic CC0 demo clip + starter SFX locally under
    /// `<project_dir>/demo_assets/` and imports them with a sample subtitle.
    pub fn add_demo_clip(&self) -> Result<ImportReport, UiError> {
        self.core.add_demo_clip()
    }

    /// Renders the current project timeline to an MP4 file via FFmpeg.
    pub fn export_mp4(&self, output_path: Option<PathBuf>) -> Result<RenderResult, UiError> {
        self.core.export_mp4(output_path)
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

        // Render outside `<project>.lock` so external writers are never blocked on FFmpeg/GPU.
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
        self.reload_and_render(emit_event)
    }

    fn undo(&self, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        with_project_lock(&self.project_path, || {
            undo_timeline(&self.project_path)?;
            Ok(())
        })?;
        self.reload_and_render(emit_event)
    }

    fn redo(&self, emit_event: bool) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        with_project_lock(&self.project_path, || {
            redo_timeline(&self.project_path)?;
            Ok(())
        })?;
        self.reload_and_render(emit_event)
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
                "Demo clip **ready** — drop your own MP4/WAV!",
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

    fn export_mp4(&self, output_path: Option<PathBuf>) -> Result<RenderResult, UiError> {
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
        let result = render_project(&project, &RenderOptions::new(out_path))?;
        Ok(result)
    }
}

fn run_http_bridge(server: Server, core: Arc<SessionCore>, stop_flag: Arc<AtomicBool>) {
    while !stop_flag.load(Ordering::Relaxed) {
        match server.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(mut request)) => {
                let path = request.url().split('?').next().unwrap_or("/").to_string();
                let method = request.method().clone();
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);

                let (status, payload) = match (method, path.as_str()) {
                    (Method::Post, "/notify") => match core.poll_external_changes() {
                        Ok(updated) => {
                            let snap = core.snapshot();
                            (
                                StatusCode(200),
                                serde_json::json!({
                                    "ok": true,
                                    "updated": updated,
                                    "revision": snap.preview_state.revision,
                                    "playhead_frame": snap.preview_state.playhead_frame,
                                }),
                            )
                        }
                        Err(err) => (
                            StatusCode(500),
                            serde_json::json!({ "ok": false, "error": err.to_string() }),
                        ),
                    },
                    (Method::Get, "/state") => {
                        let snap = core.snapshot();
                        (
                            StatusCode(200),
                            serde_json::to_value(&snap)
                                .unwrap_or_else(|e| serde_json::json!({ "error": e.to_string() })),
                        )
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
                                    Ok(snap) => (
                                        StatusCode(200),
                                        serde_json::to_value(&snap).unwrap_or_default(),
                                    ),
                                    Err(err) => (
                                        StatusCode(400),
                                        serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                            Err(err) => (
                                StatusCode(400),
                                serde_json::json!({ "ok": false, "error": err.to_string() }),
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
                            Ok(req) => {
                                match core.add_marker(
                                    req.time_sec,
                                    req.label,
                                    req.color,
                                    req.note,
                                    true,
                                ) {
                                    Ok(id) => (
                                        StatusCode(200),
                                        serde_json::json!({ "ok": true, "added_id": id }),
                                    ),
                                    Err(err) => (
                                        StatusCode(400),
                                        serde_json::json!({ "ok": false, "error": err.to_string() }),
                                    ),
                                }
                            }
                            Err(err) => (
                                StatusCode(400),
                                serde_json::json!({ "ok": false, "error": err.to_string() }),
                            ),
                        }
                    }
                    _ => (
                        StatusCode(404),
                        serde_json::json!({ "ok": false, "error": "not found" }),
                    ),
                };

                let json_bytes = serde_json::to_vec(&payload).unwrap_or_else(|_| b"{}".to_vec());
                let mut resp = Response::from_data(json_bytes).with_status_code(status);
                if let Ok(hdr) = Header::from_bytes("Content-Type", "application/json") {
                    resp = resp.with_header(hdr);
                }
                let _ = request.respond(resp);
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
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
