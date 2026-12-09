//! Where appd keeps its data, for Settings › Storage: the folder holding
//! Projects, logs and Runs. The Project folders themselves are never touched.

use localhost_core::LocalhostError;

use crate::AppState;
use crate::bridge::CommandResult;
use crate::desktop::open_in_file_manager;

/// The folder this session reads and writes; `LOCALHOST_STORAGE_ROOT` moves it.
#[tauri::command]
#[specta::specta]
pub fn storage_folder(state: tauri::State<'_, AppState>) -> String {
    state.storage_root.to_string_lossy().into_owned()
}

/// Opens that folder in File Explorer, creating it if nothing has been saved yet.
#[tauri::command]
#[specta::specta]
pub fn open_storage_folder(state: tauri::State<'_, AppState>) -> CommandResult {
    let folder = &state.storage_root;
    if !folder.is_dir() {
        std::fs::create_dir_all(folder).map_err(|error| LocalhostError::PersistenceFailed {
            path: folder.display().to_string(),
            reason: error.to_string(),
        })?;
    }
    open_in_file_manager(folder)
}
