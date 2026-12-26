pub mod session;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kumocut_render::RenderResult;
use kumocut_timeline::{ProjectPreset, TimelineProject, save_project, with_project_lock};
use serde_json::json;
use tauri::{DragDropEvent, Emitter, State, WindowEvent};

pub use session::{
    ClipPropsUpdate, DirectorAutoEditReq, ImportReport, ImportedItem, SessionSnapshot,
    SharedPreviewSession, UiError,
};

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
async fn sync_playhead(
    session: State<'_, Arc<SharedPreviewSession>>,
    time_sec: f64,
    is_playing: bool,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.sync_playhead_lightweight(time_sec, is_playing)
    })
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
async fn split_at_playhead(
    session: State<'_, Arc<SharedPreviewSession>>,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.split_at_playhead())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn trim_clip(
    session: State<'_, Arc<SharedPreviewSession>>,
    id: String,
    in_sec: f64,
    out_sec: f64,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.trim_clip(&id, in_sec, out_sec))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn move_item_time(
    session: State<'_, Arc<SharedPreviewSession>>,
    id: String,
    new_time_sec: f64,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.move_item_time(&id, new_time_sec))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_clip_audio(
    session: State<'_, Arc<SharedPreviewSession>>,
    id: String,
    volume: f32,
    mute: bool,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.update_clip_audio(&id, volume, mute))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_subtitle(
    session: State<'_, Arc<SharedPreviewSession>>,
    id: String,
    text: Option<String>,
    start_sec: Option<f64>,
    end_sec: Option<f64>,
    style: Option<String>,
    position: Option<String>,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.update_subtitle(&id, text, start_sec, end_sec, style, position)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_quick_subtitle(
    session: State<'_, Arc<SharedPreviewSession>>,
    start_sec: f64,
    end_sec: f64,
    text: String,
    style: Option<String>,
    position: Option<String>,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.add_quick_subtitle(start_sec, end_sec, text, style, position)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_quick_transition(
    session: State<'_, Arc<SharedPreviewSession>>,
    after_clip_index: usize,
    kind: String,
    duration_sec: f64,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.add_quick_transition(after_clip_index, kind, duration_sec)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_quick_effect(
    session: State<'_, Arc<SharedPreviewSession>>,
    kind: String,
    start_sec: f64,
    duration_sec: f64,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.add_quick_effect(kind, start_sec, duration_sec)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn apply_director_macro(
    session: State<'_, Arc<SharedPreviewSession>>,
    name: String,
    at_sec: Option<f64>,
    start_sec: Option<f64>,
    end_sec: Option<f64>,
    text: Option<String>,
    sender: Option<String>,
    character: Option<String>,
    role: Option<String>,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.apply_director_macro(
            name, at_sec, start_sec, end_sec, text, sender, character, role,
        )
    })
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
async fn get_cut_audit(
    session: State<'_, Arc<SharedPreviewSession>>,
) -> Result<serde_json::Value, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.audit_cut())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn director_auto_reframe(
    session: State<'_, Arc<SharedPreviewSession>>,
    sample_fps: Option<f64>,
    dynamic: Option<bool>,
) -> Result<serde_json::Value, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.run_auto_reframe(sample_fps.unwrap_or(3.0), dynamic.unwrap_or(true))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn director_auto_grade(
    session: State<'_, Arc<SharedPreviewSession>>,
    target_y: Option<f64>,
    soften_seams: Option<bool>,
) -> Result<serde_json::Value, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.run_auto_grade(target_y, soften_seams.unwrap_or(true))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn director_snap_beats(
    session: State<'_, Arc<SharedPreviewSession>>,
    max_shift: Option<f64>,
    prefer_bars: Option<bool>,
) -> Result<serde_json::Value, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.run_snap_beats(max_shift.unwrap_or(0.25), prefer_bars.unwrap_or(true))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn director_polish_cmd(
    session: State<'_, Arc<SharedPreviewSession>>,
    snap_beats: Option<bool>,
    auto_reframe: Option<bool>,
    auto_grade: Option<bool>,
) -> Result<serde_json::Value, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || {
        session.run_director_polish(
            snap_beats.unwrap_or(true),
            auto_reframe.unwrap_or(false),
            auto_grade.unwrap_or(true),
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn director_auto_edit_cmd(
    session: State<'_, Arc<SharedPreviewSession>>,
    req: DirectorAutoEditReq,
) -> Result<serde_json::Value, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.run_director_auto_edit(req))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_clip_props(
    session: State<'_, Arc<SharedPreviewSession>>,
    req: ClipPropsUpdate,
) -> Result<SessionSnapshot, String> {
    let session = Arc::clone(&session);
    tauri::async_runtime::spawn_blocking(move || session.update_clip_props(req))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn export_mp4(
    session: State<'_, Arc<SharedPreviewSession>>,
    output_path: Option<String>,
    target_lufs: Option<f64>,
    hw_accel: Option<bool>,
) -> Result<RenderResult, String> {
    let session = Arc::clone(&session);
    let out = output_path.map(PathBuf::from);
    let hw = hw_accel.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || session.export_mp4_with_lufs(out, target_lufs, hw))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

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

pub fn launch_web_studio(project_path: &Path) -> Result<(), UiError> {
    use std::io::Write;
    let _ = ensure_project_exists(project_path)?;
    let session = SharedPreviewSession::open(project_path)?;
    let url = session
        .ui_control_url()
        .ok_or_else(|| UiError::Http("failed to obtain control URL".to_string()))?;
    println!("UI_URL={url}/");
    let _ = std::io::stdout().flush();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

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
            sync_playhead,
            toggle_play,
            add_marker,
            remove_marker,
            import_media_paths,
            remove_item,
            split_at_playhead,
            trim_clip,
            move_item_time,
            update_clip_audio,
            update_subtitle,
            add_quick_subtitle,
            add_quick_transition,
            add_quick_effect,
            apply_director_macro,
            undo_project,
            redo_project,
            add_demo_clip,
            get_cut_audit,
            director_auto_reframe,
            director_auto_grade,
            director_snap_beats,
            director_polish_cmd,
            director_auto_edit_cmd,
            update_clip_props,
            export_mp4,
        ])
        .run(tauri::generate_context!())
        .map_err(|e| UiError::Tauri(e.to_string()))
}
