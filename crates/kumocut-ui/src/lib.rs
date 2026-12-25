pub mod session;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kumocut_render::RenderResult;
use kumocut_timeline::{ProjectPreset, TimelineProject, save_project, with_project_lock};
use serde_json::json;
use tauri::{DragDropEvent, Emitter, State, WindowEvent};

pub use session::{ImportReport, ImportedItem, SessionSnapshot, SharedPreviewSession, UiError};

#[tauri::command]
async fn get_session_snapshot(
    session: State<'_, Arc<SharedPreviewSession>>,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.snapshot())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_preview_frame_png_base64(
    session: State<'_, Arc<SharedPreviewSession>>,
) -> Result<String, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.preview_png_base64())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn seek_frame(
    session: State<'_, Arc<SharedPreviewSession>>,
    frame: u64,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.seek_frame(frame))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn seek_time(
    session: State<'_, Arc<SharedPreviewSession>>,
    time_sec: f64,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.seek_time(time_sec))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn toggle_play(
    session: State<'_, Arc<SharedPreviewSession>>,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.toggle_play())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_marker(
    session: State<'_, Arc<SharedPreviewSession>>,
    time_sec: f64,
    label: String,
    color: Option<String>,
    note: Option<String>,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.add_marker(time_sec, label, color, note)?;
        Ok::<_, UiError>(session.snapshot())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn remove_marker(
    session: State<'_, Arc<SharedPreviewSession>>,
    id: String,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.remove_marker(&id)?;
        Ok::<_, UiError>(session.snapshot())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn import_media_paths(
    session: State<'_, Arc<SharedPreviewSession>>,
    paths: Vec<String>,
    target: Option<String>,
) -> Result<ImportReport, String> {
    let session = Arc::clone(&session);
    let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    tauri::async_runtime::spawn_blocking(move || {
        session.import_media_paths(&path_bufs, target.as_deref(), false)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn remove_item(
    session: State<'_, Arc<SharedPreviewSession>>,
    id: String,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.remove_item(&id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn undo_project(
    session: State<'_, Arc<SharedPreviewSession>>,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.undo())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn redo_project(
    session: State<'_, Arc<SharedPreviewSession>>,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.redo())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_demo_clip(
    session: State<'_, Arc<SharedPreviewSession>>,
) -> Result<ImportReport, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.add_demo_clip())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn export_mp4(
    session: State<'_, Arc<SharedPreviewSession>>,
    output_path: Option<String>,
) -> Result<RenderResult, String> {
    let session = Arc::clone(&session);
    let out = output_path.map(PathBuf::from);
    tauri::async_runtime::spawn_blocking(move || session.export_mp4(out))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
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
    let session_for_events = Arc::clone(&session);

    tauri::Builder::default()
        .manage(session)
        .setup(move |app| {
            let app_handle = app.handle().clone();
            session_for_setup.set_on_update(move |snapshot| {
                let _ = app_handle.emit("preview-updated", snapshot);
            });
            Ok(())
        })
        .on_window_event(move |window, event| {
            if let WindowEvent::DragDrop(dd_event) = event {
                match dd_event {
                    DragDropEvent::Enter { paths, .. } => {
                        let _ = window.emit(
                            "drag-hover",
                            json!({ "active": true, "count": paths.len() }),
                        );
                    }
                    DragDropEvent::Over { .. } => {}
                    DragDropEvent::Leave => {
                        let _ = window.emit("drag-hover", json!({ "active": false, "count": 0 }));
                    }
                    DragDropEvent::Drop { paths, .. } => {
                        let _ = window.emit("drag-hover", json!({ "active": false, "count": 0 }));
                        let dropped = paths.clone();
                        let win = window.clone();
                        let sess = Arc::clone(&session_for_events);
                        tauri::async_runtime::spawn_blocking(move || {
                            match sess.import_media_paths(&dropped, None, true) {
                                Ok(report) => {
                                    let _ = win.emit("import-result", report);
                                }
                                Err(err) => {
                                    let _ = win.emit(
                                        "import-result",
                                        json!({
                                            "imported": [],
                                            "errors": [err.to_string()],
                                            "snapshot": sess.snapshot()
                                        }),
                                    );
                                }
                            }
                        });
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_session_snapshot,
            get_preview_frame_png_base64,
            seek_frame,
            seek_time,
            toggle_play,
            add_marker,
            remove_marker,
            import_media_paths,
            remove_item,
            undo_project,
            redo_project,
            add_demo_clip,
            export_mp4,
        ])
        .run(tauri::generate_context!())
        .map_err(|e| UiError::Tauri(e.to_string()))
}
