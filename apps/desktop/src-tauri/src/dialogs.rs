//! The system's file pickers, for the editors: a folder to scan or a
//! App's working directory.
//! Each returns `None` when the user cancels.

use std::path::{Path, PathBuf};

use tauri::WebviewWindow;
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder, FilePath};
use tokio::sync::oneshot;

/// A folder, starting in `start` when it exists.
#[tauri::command]
#[specta::specta]
pub async fn choose_folder(window: WebviewWindow, start: Option<String>) -> Option<String> {
    choose(window, "Choose a Folder", start).await
}

/// An App's absolute working directory, starting in `start` when it exists.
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

/// A `config.json` to import.
#[tauri::command]
#[specta::specta]
pub async fn choose_config_file(window: WebviewWindow) -> Option<String> {
    let dialog = picker(&window).set_title("Import Configuration").add_filter("Configuration (JSON)", &["json"]);
    let file = pick(|send| dialog.pick_file(send)).await?;
    Some(file.to_string_lossy().into_owned())
}

/// Where to save `config.json`.
#[tauri::command]
#[specta::specta]
pub async fn choose_export_config_file(window: WebviewWindow) -> Option<String> {
    let dialog = picker(&window)
        .set_title("Export Configuration")
        .set_file_name("config.json")
        .add_filter("Configuration (JSON)", &["json"]);
    let file = pick(|send| dialog.save_file(send)).await?;
    Some(file.to_string_lossy().into_owned())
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
