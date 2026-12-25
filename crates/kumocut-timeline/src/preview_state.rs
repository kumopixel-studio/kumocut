use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::history::push_undo_snapshot;
use crate::model::{TIMELINE_SCHEMA_VERSION, TimelineProject};
use crate::ops::{TimelineError, load_project, save_project};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const LOCK_STALE_AGE: Duration = Duration::from_secs(5);
const LOCK_MAX_ATTEMPTS: usize = 600;
const LOCK_RETRY_SLEEP: Duration = Duration::from_millis(10);
const RENAME_MAX_ATTEMPTS: usize = 40;
const RENAME_RETRY_SLEEP: Duration = Duration::from_millis(10);

thread_local! {
    static ACTIVE_PROJECT_LOCKS: RefCell<HashMap<PathBuf, usize>> = RefCell::new(HashMap::new());
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewState {
    pub schema_version: u32,
    pub project_path: String,
    pub revision: u64,
    pub playhead_sec: f64,
    pub playhead_frame: u64,
    pub is_playing: bool,
    pub fps: f64,
    pub last_updated_by: String,
    pub last_updated_at_ms: u64,
    pub render_dirty: bool,
    #[serde(default)]
    pub preview_image_path: Option<String>,
    #[serde(default)]
    pub ui_control_url: Option<String>,
}

impl PreviewState {
    pub fn new(project_path: &Path, fps: f64) -> Self {
        Self {
            schema_version: TIMELINE_SCHEMA_VERSION,
            project_path: project_path.to_string_lossy().to_string(),
            revision: 0,
            playhead_sec: 0.0,
            playhead_frame: 0,
            is_playing: false,
            fps: if fps > 0.0 { fps } else { 30.0 },
            last_updated_by: "cli".to_string(),
            last_updated_at_ms: now_epoch_ms(),
            render_dirty: true,
            preview_image_path: None,
            ui_control_url: None,
        }
    }
}

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn preview_state_path(project_path: &Path) -> PathBuf {
    let mut name: OsString = project_path.as_os_str().to_os_string();
    name.push(".preview.json");
    PathBuf::from(name)
}

pub fn project_lock_path(project_path: &Path) -> PathBuf {
    let mut name: OsString = project_path.as_os_str().to_os_string();
    name.push(".lock");
    PathBuf::from(name)
}

fn canonical_lock_key(lock_path: &Path) -> io::Result<PathBuf> {
    let parent = match lock_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => std::env::current_dir()?,
    };
    fs::create_dir_all(&parent)?;
    let canon_parent = fs::canonicalize(&parent).unwrap_or(parent);
    Ok(match lock_path.file_name() {
        Some(name) => canon_parent.join(name),
        None => lock_path.to_path_buf(),
    })
}

pub(crate) struct ProjectLockGuard {
    lock_key: PathBuf,
    lock_path: PathBuf,
    owns_file: bool,
}

impl Drop for ProjectLockGuard {
    fn drop(&mut self) {
        let should_remove = ACTIVE_PROJECT_LOCKS.with(|locks| {
            let mut map = locks.borrow_mut();
            if let Some(count) = map.get_mut(&self.lock_key) {
                if *count > 1 {
                    *count -= 1;
                    return false;
                }
                map.remove(&self.lock_key);
                return self.owns_file;
            }
            self.owns_file
        });

        if should_remove {
            let _ = fs::remove_file(&self.lock_path);
        }
    }
}

pub(crate) fn acquire_project_lock(project_path: &Path) -> Result<ProjectLockGuard, TimelineError> {
    let lock_path = project_lock_path(project_path);
    let lock_key = canonical_lock_key(&lock_path)?;

    let reentered = ACTIVE_PROJECT_LOCKS.with(|locks| {
        let mut map = locks.borrow_mut();
        if let Some(count) = map.get_mut(&lock_key) {
            *count += 1;
            true
        } else {
            false
        }
    });

    if reentered {
        return Ok(ProjectLockGuard {
            lock_key,
            lock_path,
            owns_file: false,
        });
    }

    for attempt in 0..LOCK_MAX_ATTEMPTS {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(mut file) => {
                let _ = writeln!(file, "pid={}", std::process::id());
                ACTIVE_PROJECT_LOCKS.with(|locks| {
                    locks.borrow_mut().insert(lock_key.clone(), 1);
                });
                return Ok(ProjectLockGuard {
                    lock_key,
                    lock_path,
                    owns_file: true,
                });
            }
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::PermissionDenied
                ) =>
            {
                if err.kind() == io::ErrorKind::AlreadyExists
                    && let Ok(meta) = fs::metadata(&lock_path)
                    && let Ok(modified) = meta.modified()
                    && let Ok(age) = SystemTime::now().duration_since(modified)
                    && age > LOCK_STALE_AGE
                {
                    let _ = fs::remove_file(&lock_path);
                    continue;
                }
                if attempt + 1 >= LOCK_MAX_ATTEMPTS {
                    return Err(TimelineError::Io(io::Error::new(
                        if err.kind() == io::ErrorKind::AlreadyExists {
                            io::ErrorKind::TimedOut
                        } else {
                            err.kind()
                        },
                        format!(
                            "timed out waiting for project lock {}: {err}",
                            lock_path.display()
                        ),
                    )));
                }
                thread::sleep(LOCK_RETRY_SLEEP);
            }
            Err(err) => return Err(TimelineError::Io(err)),
        }
    }

    Err(TimelineError::Io(io::Error::new(
        io::ErrorKind::TimedOut,
        format!("timed out waiting for project lock {}", lock_path.display()),
    )))
}

/// Executes `f` while holding the re-entrant inter-process `<project>.lock` lockfile.
///
/// Nested calls on the same thread to `with_project_lock`, `save_project`,
/// `save_preview_state`, `touch_preview_state`, `push_undo_snapshot`, `undo`,
/// or `redo` for the same project path re-enter safely without deadlocking.
pub fn with_project_lock<F, R>(project_path: &Path, f: F) -> Result<R, TimelineError>
where
    F: FnOnce() -> Result<R, TimelineError>,
{
    let _guard = acquire_project_lock(project_path)?;
    f()
}

/// Atomically performs a full read-modify-write cycle on a project under `<project>.lock`:
/// loads `TimelineProject`, runs `f(&mut project)`, and if mutated pushes an undo snapshot,
/// saves the project, and touches `PreviewState` (`render_dirty = true`).
pub fn update_project_locked<F, R>(
    project_path: &Path,
    actor: &str,
    f: F,
) -> Result<(TimelineProject, PreviewState, R), TimelineError>
where
    F: FnOnce(&mut TimelineProject) -> Result<R, TimelineError>,
{
    with_project_lock(project_path, || {
        let mut project = load_project(project_path)?;
        let before = project.clone();
        let outcome = f(&mut project)?;
        let preview = if project != before {
            push_undo_snapshot(project_path, &before)?;
            save_project(project_path, &project)?;
            touch_preview_state(project_path, actor)?
        } else {
            load_or_init_preview_state(project_path, project.canvas.fps)?
        };
        Ok((project, preview, outcome))
    })
}

/// Atomically performs a read-modify-write cycle on `PreviewState` under `<project>.lock`,
/// incrementing `revision` and updating `last_updated_by` / `last_updated_at_ms`.
pub fn mutate_preview_state_locked<F>(
    project_path: &Path,
    actor: &str,
    f: F,
) -> Result<PreviewState, TimelineError>
where
    F: FnOnce(&mut PreviewState) -> Result<(), TimelineError>,
{
    with_project_lock(project_path, || {
        let mut state = match load_preview_state(project_path)? {
            Some(existing) => existing,
            None => {
                let fps = load_project(project_path)
                    .map(|p| p.canvas.fps)
                    .unwrap_or(30.0);
                PreviewState::new(project_path, fps)
            }
        };
        f(&mut state)?;
        state.revision = state.revision.saturating_add(1);
        state.last_updated_by = actor.to_string();
        state.last_updated_at_ms = now_epoch_ms();
        save_preview_state_unlocked(project_path, &state)?;
        Ok(state)
    })
}

pub(crate) fn atomic_write_file(target_path: &Path, contents: &[u8]) -> Result<(), TimelineError> {
    if let Some(parent) = target_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("kumocut");
    let temp_name = format!(".{file_name}.{pid}.{seq}.tmp");
    let temp_path = match target_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(temp_name),
        _ => PathBuf::from(temp_name),
    };

    let write_res = (|| -> io::Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)?;
        f.write_all(contents)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&temp_path);
        return Err(TimelineError::Io(err));
    }

    let mut last_err = None;
    for attempt in 0..RENAME_MAX_ATTEMPTS {
        match fs::rename(&temp_path, target_path) {
            Ok(()) => return Ok(()),
            Err(err)
                if err.kind() == io::ErrorKind::PermissionDenied
                    && attempt + 1 < RENAME_MAX_ATTEMPTS =>
            {
                last_err = Some(err);
                thread::sleep(RENAME_RETRY_SLEEP);
            }
            Err(err) => {
                let _ = fs::remove_file(&temp_path);
                return Err(TimelineError::Io(err));
            }
        }
    }

    let _ = fs::remove_file(&temp_path);
    Err(TimelineError::Io(last_err.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("failed to rename temp file to {}", target_path.display()),
        )
    })))
}

pub fn load_preview_state(project_path: &Path) -> Result<Option<PreviewState>, TimelineError> {
    let spath = preview_state_path(project_path);
    if !spath.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(spath)?;
    let state = serde_json::from_str(&raw)?;
    Ok(Some(state))
}

pub fn load_or_init_preview_state(
    project_path: &Path,
    fps: f64,
) -> Result<PreviewState, TimelineError> {
    if let Some(existing) = load_preview_state(project_path)? {
        return Ok(existing);
    }
    let inferred_fps = if fps > 0.0 {
        fps
    } else {
        load_project(project_path)
            .map(|p| p.canvas.fps)
            .unwrap_or(30.0)
    };
    Ok(PreviewState::new(project_path, inferred_fps))
}

pub fn save_preview_state(project_path: &Path, state: &PreviewState) -> Result<(), TimelineError> {
    let _guard = acquire_project_lock(project_path)?;
    save_preview_state_unlocked(project_path, state)
}

fn save_preview_state_unlocked(
    project_path: &Path,
    state: &PreviewState,
) -> Result<(), TimelineError> {
    let spath = preview_state_path(project_path);
    let json = serde_json::to_string_pretty(state)?;
    atomic_write_file(&spath, json.as_bytes())
}

pub fn touch_preview_state(
    project_path: &Path,
    actor: &str,
) -> Result<PreviewState, TimelineError> {
    mutate_preview_state_locked(project_path, actor, |state| {
        state.render_dirty = true;
        Ok(())
    })
}
