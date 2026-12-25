pub mod session;

use std::path::Path;
use std::sync::Arc;

use kumocut_timeline::{ProjectPreset, TimelineProject, save_project, with_project_lock};
use tauri::{Emitter, State};

pub use session::{SessionSnapshot, SharedPreviewSession, UiError};

#[tauri::command]
fn get_session_snapshot(session: State<'_, Arc<SharedPreviewSession>>) -> SessionSnapshot {
    session.snapshot()
}

#[tauri::command]
fn get_preview_frame_png_base64(session: State<'_, Arc<SharedPreviewSession>>) -> String {
    session.preview_png_base64()
}

#[tauri::command]
fn seek_frame(
    session: State<'_, Arc<SharedPreviewSession>>,
    frame: u64,
) -> Result<SessionSnapshot, String> {
    session.seek_frame(frame).map_err(|e| e.to_string())
}

#[tauri::command]
fn seek_time(
    session: State<'_, Arc<SharedPreviewSession>>,
    time_sec: f64,
) -> Result<SessionSnapshot, String> {
    session.seek_time(time_sec).map_err(|e| e.to_string())
}

#[tauri::command]
fn toggle_play(session: State<'_, Arc<SharedPreviewSession>>) -> Result<SessionSnapshot, String> {
    session.toggle_play().map_err(|e| e.to_string())
}

#[tauri::command]
fn add_marker(
    session: State<'_, Arc<SharedPreviewSession>>,
    time_sec: f64,
    label: String,
    color: Option<String>,
    note: Option<String>,
) -> Result<SessionSnapshot, String> {
    session
        .add_marker(time_sec, label, color, note)
        .map_err(|e| e.to_string())?;
    Ok(session.snapshot())
}

#[tauri::command]
fn remove_marker(
    session: State<'_, Arc<SharedPreviewSession>>,
    id: String,
) -> Result<SessionSnapshot, String> {
    session.remove_marker(&id).map_err(|e| e.to_string())?;
    Ok(session.snapshot())
}

/// Ensures a timeline project exists at `project_path`, creating a fresh default
/// `short-drama-9x16` project under `<project>.lock` if it does not.
/// Returns `Ok(true)` if a new project was created, or `Ok(false)` if it already existed.
pub fn ensure_project_exists(project_path: &Path) -> Result<bool, UiError> {
    let created = with_project_lock(project_path, || {
        if project_path.exists() {
            return Ok(false);
        }
        let stem = project_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("kumocut-workspace");
        let name = stem.strip_suffix(".timeline").unwrap_or(stem);
        let name = if name.trim().is_empty() {
            "kumocut-workspace"
        } else {
            name
        };
        let project = TimelineProject::new_with_preset(name, ProjectPreset::ShortDrama9x16);
        save_project(project_path, &project)?;
        Ok(true)
    })?;
    Ok(created)
}

/// Launches the Tauri v2 collaborative preview window for `project_path`.
pub fn launch_preview_window(project_path: &Path) -> Result<(), UiError> {
    let created = ensure_project_exists(project_path)?;
    if created {
        eprintln!(
            "kumocut-ui: created new project at {}",
            project_path.display()
        );
    } else {
        eprintln!("kumocut-ui: opening project {}", project_path.display());
    }

    let session = Arc::new(SharedPreviewSession::open(project_path)?);
    let session_for_setup = Arc::clone(&session);

    tauri::Builder::default()
        .manage(session)
        .setup(move |app| {
            let app_handle = app.handle().clone();
            session_for_setup.set_on_update(move |snapshot| {
                let _ = app_handle.emit("preview-updated", snapshot);
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_session_snapshot,
            get_preview_frame_png_base64,
            seek_frame,
            seek_time,
            toggle_play,
            add_marker,
            remove_marker,
        ])
        .run(tauri::generate_context!())
        .map_err(|e| UiError::Tauri(e.to_string()))
}
