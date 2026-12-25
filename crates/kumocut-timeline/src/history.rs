use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::TimelineProject;
use crate::ops::{TimelineError, load_project, save_project};

pub const MAX_HISTORY_ENTRIES: usize = 50;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryStore {
    #[serde(default)]
    pub undo_stack: Vec<TimelineProject>,
    #[serde(default)]
    pub redo_stack: Vec<TimelineProject>,
}

pub fn history_path(project_path: &Path) -> PathBuf {
    let mut name: OsString = project_path.as_os_str().to_os_string();
    name.push(".history.json");
    PathBuf::from(name)
}

fn load_history(project_path: &Path) -> Result<HistoryStore, TimelineError> {
    let hpath = history_path(project_path);
    if !hpath.exists() {
        return Ok(HistoryStore::default());
    }
    let raw = fs::read_to_string(hpath)?;
    let store = serde_json::from_str(&raw)?;
    Ok(store)
}

fn save_history(project_path: &Path, store: &HistoryStore) -> Result<(), TimelineError> {
    let hpath = history_path(project_path);
    if let Some(parent) = hpath.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(store)?;
    fs::write(hpath, json)?;
    Ok(())
}

pub fn push_undo_snapshot(
    project_path: &Path,
    before_state: &TimelineProject,
) -> Result<(), TimelineError> {
    let mut store = load_history(project_path)?;
    store.undo_stack.push(before_state.clone());
    if store.undo_stack.len() > MAX_HISTORY_ENTRIES {
        let excess = store.undo_stack.len() - MAX_HISTORY_ENTRIES;
        store.undo_stack.drain(0..excess);
    }
    store.redo_stack.clear();
    save_history(project_path, &store)
}

pub fn undo(project_path: &Path) -> Result<TimelineProject, TimelineError> {
    let current = load_project(project_path)?;
    let mut store = load_history(project_path)?;
    let previous = store.undo_stack.pop().ok_or(TimelineError::NothingToUndo)?;
    store.redo_stack.push(current);
    if store.redo_stack.len() > MAX_HISTORY_ENTRIES {
        let excess = store.redo_stack.len() - MAX_HISTORY_ENTRIES;
        store.redo_stack.drain(0..excess);
    }
    save_project(project_path, &previous)?;
    save_history(project_path, &store)?;
    Ok(previous)
}

pub fn redo(project_path: &Path) -> Result<TimelineProject, TimelineError> {
    let current = load_project(project_path)?;
    let mut store = load_history(project_path)?;
    let next = store.redo_stack.pop().ok_or(TimelineError::NothingToRedo)?;
    store.undo_stack.push(current);
    if store.undo_stack.len() > MAX_HISTORY_ENTRIES {
        let excess = store.undo_stack.len() - MAX_HISTORY_ENTRIES;
        store.undo_stack.drain(0..excess);
    }
    save_project(project_path, &next)?;
    save_history(project_path, &store)?;
    Ok(next)
}
