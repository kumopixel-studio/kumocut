use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use image::{ImageFormat, Rgba, RgbaImage};
use kumocut_render::{RenderError, render_frame_rgba};
use kumocut_render_gpu::{GpuRenderError, GpuRenderer};
use kumocut_text::{TextRenderError, TextRenderer};
use kumocut_timeline::{
    PreviewState, TimelineError, TimelineInspection, TimelineProject, load_or_init_preview_state,
    load_preview_state, load_project, mutate_preview_state_locked, save_preview_state,
    update_project_locked, with_project_lock,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tiny_http::{Header, Method, Response, Server, StatusCode};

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
    /// renders the new frame immediately, and atomically persists `<project>.preview.json`.
    pub fn seek_frame(&self, frame: u64) -> Result<SessionSnapshot, UiError> {
        self.core.seek_frame(frame)
    }

    /// Human seek by timestamp in seconds: updates `PreviewState` (`last_updated_by = "ui"`),
    /// renders the new frame immediately, and atomically persists `<project>.preview.json`.
    pub fn seek_time(&self, time_sec: f64) -> Result<SessionSnapshot, UiError> {
        self.core.seek_time(time_sec)
    }

    /// Toggles `is_playing` in `PreviewState` (`last_updated_by = "ui"`) and persists atomically.
    pub fn toggle_play(&self) -> Result<SessionSnapshot, UiError> {
        self.core.toggle_play()
    }

    /// Adds a human-authored `TimelineMarker` using `update_project_locked` under `<project>.lock`.
    pub fn add_marker(
        &self,
        time_sec: f64,
        label: impl Into<String>,
        color: Option<String>,
        note: Option<String>,
    ) -> Result<String, UiError> {
        self.core.add_marker(time_sec, label.into(), color, note)
    }

    /// Removes a marker by ID using `update_project_locked` under `<project>.lock`.
    pub fn remove_marker(&self, id: &str) -> Result<bool, UiError> {
        self.core.remove_marker(id)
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

    fn seek_frame(&self, frame: u64) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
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
        self.emit_update(&snapshot);
        Ok(snapshot)
    }

    fn seek_time(&self, time_sec: f64) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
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
                time_sec.max(0.0)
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
        self.emit_update(&snapshot);
        Ok(snapshot)
    }

    fn toggle_play(&self) -> Result<SessionSnapshot, UiError> {
        let _op = self.op_mutex.lock().expect("op_mutex poisoned");
        let snapshot = with_project_lock(&self.project_path, || {
            let project = load_project(&self.project_path)?;
            let inspection = project.inspect();
            let hash = hash_file_bytes(&self.project_path);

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
        self.emit_update(&snapshot);
        Ok(snapshot)
    }

    fn add_marker(
        &self,
        time_sec: f64,
        label: String,
        color: Option<String>,
        note: Option<String>,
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
        self.emit_update(&snapshot);
        Ok(marker_id)
    }

    fn remove_marker(&self, id: &str) -> Result<bool, UiError> {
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
        if let Some(snapshot) = snapshot_opt {
            self.emit_update(&snapshot);
        }
        Ok(removed)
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
                                    core.seek_frame(frame)
                                } else if let Some(t) = req.time_sec {
                                    core.seek_time(t)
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
                                match core.add_marker(req.time_sec, req.label, req.color, req.note)
                                {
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

fn render_project_png_or_fallback(
    project: &TimelineProject,
    time_sec: f64,
    engines: &mut RenderEngines,
) -> (Vec<u8>, Option<String>) {
    let w = project.canvas.width.max(16);
    let h = project.canvas.height.max(16);

    if let Some(gpu) = engines.gpu.as_mut() {
        match render_frame_rgba(project, time_sec, gpu, &mut engines.text) {
            Ok((rgba, rw, rh)) => match encode_rgba_png(&rgba, rw, rh) {
                Ok(png) => return (png, None),
                Err(err) => {
                    let fallback = encode_fallback_png(w, h, &project.canvas.background_color);
                    return (fallback, Some(err.to_string()));
                }
            },
            Err(err) => {
                let fallback = encode_fallback_png(w, h, &project.canvas.background_color);
                return (fallback, Some(err.to_string()));
            }
        }
    }

    let fallback = encode_fallback_png(w, h, &project.canvas.background_color);
    (
        fallback,
        Some("GPU renderer unavailable; showing canvas placeholder".to_string()),
    )
}

fn encode_rgba_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, UiError> {
    let img: RgbaImage = image::ImageBuffer::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| UiError::Http(format!("invalid RGBA buffer size for {width}x{height}")))?;
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Png)?;
    Ok(buf.into_inner())
}

fn encode_fallback_png(width: u32, height: u32, hex_bg: &str) -> Vec<u8> {
    let [r, g, b, a] = parse_hex_rgba(hex_bg).unwrap_or([16, 20, 28, 255]);
    let img = RgbaImage::from_pixel(width, height, Rgba([r, g, b, a]));
    let mut buf = Cursor::new(Vec::new());
    let _ = img.write_to(&mut buf, ImageFormat::Png);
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
