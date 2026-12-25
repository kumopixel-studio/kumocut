pub mod session;

use std::path::Path;
use std::sync::Arc;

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

/// Launches the Tauri v2 collaborative preview window for `project_path`.
pub fn launch_preview_window(project_path: &Path) -> Result<(), UiError> {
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
