//! The system's file pickers, for the editors: a Project's folder, a
//! Service's working directory, and the Project files of Import and Export.
//! Each returns `None` when the user cancels.

use std::path::{Component, Path, PathBuf};

use localhost_core::{ExecutionTarget, Id};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::WebviewWindow;
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder, FilePath};
use tokio::sync::oneshot;

use crate::AppState;
use crate::bridge::CommandResult;

const PROJECT_FILE_TYPES: &[&str] = &["yaml", "yml"];

/// A Project's folder: the Execution Target it runs on, and its path there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFolder {
    pub target: ExecutionTarget,
    pub path: String,
}

impl ProjectFolder {
    /// The folder the picker returned, on this machine.
    fn picked(picked: &str) -> ProjectFolder {
        ProjectFolder { target: ExecutionTarget::ThisMachine, path: picked.to_string() }
    }

    /// Whether this app can see the folder, e.g. to open it.
    pub fn exists(&self) -> bool {
        self.local_path().is_some_and(|path| path.is_dir())
    }

    /// Where this app sees it: only a folder on this machine.
    pub fn local_path(&self) -> Option<PathBuf> {
        self.target.is_this_machine().then(|| PathBuf::from(&self.path))
    }
}

/// A Project's folder, starting in `start` when it exists.
#[tauri::command]
#[specta::specta]
pub async fn choose_folder(window: WebviewWindow, start: Option<String>) -> Option<ProjectFolder> {
    let mut dialog = picker(&window).set_title("Choose a Folder");
    if let Some(start) = start.filter(|start| Path::new(start).is_dir()) {
        dialog = dialog.set_directory(start);
    }
    let folder = pick(|send| dialog.pick_folder(send)).await?;
    Some(ProjectFolder::picked(&folder.to_string_lossy()))
}

/// A folder for a Service's working directory, relative to the Project's
/// folder, e.g. `web` or `../shared`. `None` if it isn't where the Project
/// runs, or is on another drive.
#[tauri::command]
#[specta::specta]
pub async fn choose_working_directory(window: WebviewWindow, project: ProjectFolder) -> Option<String> {
    let mut dialog = picker(&window).set_title("Choose the Working Directory");
    if let Some(start) = project.local_path() {
        dialog = dialog.set_directory(start);
    }
    let folder = pick(|send| dialog.pick_folder(send)).await?;
    let picked = ProjectFolder::picked(&folder.to_string_lossy());
    if picked.target != project.target {
        return None;
    }
    relative_path(Path::new(&picked.path), Path::new(&project.path))
}

/// A Project file to import.
#[tauri::command]
#[specta::specta]
pub async fn choose_project_file(window: WebviewWindow) -> Option<String> {
    let dialog = picker(&window).set_title("Import Project").add_filter("Project file (YAML)", PROJECT_FILE_TYPES);
    let file = pick(|send| dialog.pick_file(send)).await?;
    Some(file.to_string_lossy().into_owned())
}

/// Where to save the Project's file, named after its Key.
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
        .set_file_name(format!("{}.yaml", project.key))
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

/// `path` relative to `base`, e.g. `web` or `../shared`; `.` for `base`
/// itself. `None` on another Windows drive or share, which no relative path reaches.
pub(crate) fn relative_path(path: &Path, base: &Path) -> Option<String> {
    let prefix = |path: &Path| match path.components().next() {
        Some(Component::Prefix(prefix)) => Some(prefix.as_os_str().to_string_lossy().to_lowercase()),
        _ => None,
    };
    if prefix(path) != prefix(base) {
        return None;
    }
    let components = |path: &Path| -> Vec<String> {
        let mut parts: Vec<String> = Vec::new();
        for component in path.components() {
            match component {
                Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
                Component::ParentDir => {
                    parts.pop();
                }
                _ => {}
            }
        }
        parts
    };
    let (target, root) = (components(path), components(base));
    let common = target.iter().zip(&root).take_while(|(a, b)| a == b).count();
    let parts: Vec<String> =
        std::iter::repeat_n("..".to_string(), root.len() - common).chain(target[common..].iter().cloned()).collect();
    Some(if parts.is_empty() { ".".into() } else { parts.join("/") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_folder_runs_on_this_machine() {
        assert_eq!(
            ProjectFolder::picked(r"C:\Users\me\shop"),
            ProjectFolder { target: ExecutionTarget::ThisMachine, path: r"C:\Users\me\shop".into() }
        );
    }

    #[test]
    fn makes_folders_relative_to_the_project() {
        let project = Path::new("/home/me/shop");
        let relative = |path: &str| relative_path(Path::new(path), project);
        assert_eq!(relative("/home/me/shop").as_deref(), Some("."));
        assert_eq!(relative("/home/me/shop/apps/web").as_deref(), Some("apps/web"));
        assert_eq!(relative("/home/me/shared").as_deref(), Some("../shared"));
        assert_eq!(
            relative_path(Path::new("/home/me/shop/./web/"), Path::new("/home/me/shop/")).as_deref(),
            Some("web")
        );
    }

    #[test]
    #[cfg(windows)]
    fn makes_folders_relative_to_a_project_on_the_same_drive_only() {
        let project = Path::new(r"C:\Code\shop");
        assert_eq!(relative_path(Path::new(r"C:\Code\shop\web"), project).as_deref(), Some("web"));
        assert_eq!(relative_path(Path::new(r"c:\Code\shared"), project).as_deref(), Some("../shared"));
        assert_eq!(relative_path(Path::new(r"D:\shop\web"), project), None);
    }
}
