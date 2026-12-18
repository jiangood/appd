//! The system's file pickers, for the editors: a folder to scan or a
//! Service's working directory, and the Project files of Import and Export.
//! Each returns `None` when the user cancels.

use std::path::{Path, PathBuf};

use engine::Id;
use tauri::WebviewWindow;
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder, FilePath};
use tokio::sync::oneshot;

use crate::AppState;
use crate::bridge::CommandResult;

const PROJECT_FILE_TYPES: &[&str] = &["yaml", "yml"];

/// A folder, starting in `start` when it exists.
#[tauri::command]
#[specta::specta]
pub async fn choose_folder(window: WebviewWindow, start: Option<String>) -> Option<String> {
    choose(window, "Choose a Folder", start).await
}

/// A Service's absolute working directory, starting in `start` when it exists.
#[tauri::command]
#[specta::specta]
pub async fn choose_working_directory(window: WebviewWindow, start: Option<String>) -> Option<String> {
    choose(window, "Choose the Working Directory", start).await
}

async fn choose(window: WebviewWindow, title: &str, start: Option<String>) -> Option<String> {
    let mut dialog = picker(&window).set_title(title);
    if let Some(start) = start.filter(|start| Path::new(start).is_dir()) {
        dialog = dialog.set_directory(start);
    }
    let folder = pick(|send| dialog.pick_folder(send)).await?;
    Some(folder.to_string_lossy().into_owned())
}

/// A Project file to import.
#[tauri::command]
#[specta::specta]
pub async fn choose_project_file(window: WebviewWindow) -> Option<String> {
    let dialog = picker(&window).set_title("Import Project").add_filter("Project file (YAML)", PROJECT_FILE_TYPES);
    let file = pick(|send| dialog.pick_file(send)).await?;
    Some(file.to_string_lossy().into_owned())
}

/// Where to save the Project's file, named after it.
#[tauri::command]
#[specta::specta]
pub async fn choose_export_file(
    window: WebviewWindow,
    state: tauri::State<'_, AppState>,
    project_id: Id,
) -> CommandResult<Option<String>> {
    let project = state.core()?.library.project(project_id)?;
    let dialog = picker(&window)
        .set_title(format!("Export {}", project.name))
        .set_file_name(format!("{}.yaml", project.name))
        .add_filter("Project file (YAML)", PROJECT_FILE_TYPES);
    let file = pick(|send| dialog.save_file(send)).await;
    Ok(file.map(|file| file.to_string_lossy().into_owned()))
}

fn picker(window: &WebviewWindow) -> FileDialogBuilder<tauri::Wry> {
    window.dialog().file().set_parent(window)
}

/// Opens the dialog, which calls back once it closes, and waits for its answer.
async fn pick(open: impl FnOnce(Box<dyn FnOnce(Option<FilePath>) + Send>)) -> Option<PathBuf> {
    let (sender, receiver) = oneshot::channel();
    open(Box::new(move |path| {
        let _ = sender.send(path);
    }));
    receiver.await.ok().flatten()?.into_path().ok()
}
