//! The editors' changes that take more than one library call: removing an
//! App (stopped first, logs removed after), and saving the whole Environment
//! editor.
//!
//! Also what a folder picker shows of a folder (`list_directory`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::{expand_tilde, home_directory};
use crate::{AppLibrary, AppdError, Id, Origin, ProfileChanges, Targets, VariableInput};

/// One Environment Profile as the Environment editor saves it; `profile_id`
/// is `None` for a new one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileInput {
    pub profile_id: Option<Id>,
    pub name: String,
    pub variables: Vec<VariableInput>,
}

/// Stops the App, then removes it and its logs.
pub async fn remove_app(library: &AppLibrary, targets: &Targets, app_id: Id, origin: Origin) -> Result<(), AppdError> {
    let app = library.app(app_id)?;
    targets.stop(app_id, origin).await?;
    library.remove_app(app_id, origin)?;
    targets.remove_logs(&app.execution_target, app_id).await?;
    Ok(())
}

/// Saves the Environment editor: the global variables, its Profiles (added,
/// edited, removed), then which one is active (an index into `profiles`, or none).
pub fn save_environment(
    library: &AppLibrary,
    variables: Vec<VariableInput>,
    profiles: Vec<ProfileInput>,
    active: Option<u32>,
    origin: Origin,
) -> Result<(), AppdError> {
    let existing = library.profiles();
    library.edit_variables(variables, origin)?;
    let kept: HashSet<Id> = profiles.iter().filter_map(|profile| profile.profile_id).collect();
    for profile in existing.iter().filter(|profile| !kept.contains(&profile.id)) {
        library.remove_profile(profile.id, origin)?;
    }
    let mut active_id = None;
    for (index, edit) in profiles.into_iter().enumerate() {
        let id = match edit.profile_id {
            Some(id) => {
                let changes = ProfileChanges { name: Some(edit.name), variables: Some(edit.variables) };
                library.edit_profile(id, changes, origin)?.id
            }
            None => library.add_profile(&edit.name, edit.variables, origin)?.id,
        };
        if active == Some(index as u32) {
            active_id = Some(id);
        }
    }
    library.set_active_profile(active_id, origin)
}

// MARK: Folders

/// A folder as a picker shows it: where it is, its parent, and what it holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct DirectoryListing {
    /// Absolute and standardized.
    pub path: String,
    /// `None` at the root.
    pub parent: Option<String>,
    /// The user's home folder, where a picker starts.
    pub home: String,
    /// Folders first, then files; each sorted by name, ignoring case.
    pub entries: Vec<DirectoryEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct DirectoryEntry {
    pub name: String,
    pub is_directory: bool,
}

/// What the folder at `path` (the home folder when `None`; `~` is expanded)
/// holds: its folders, and with `include_files` its files too. Names
/// starting with a dot are left out unless `show_hidden`.
pub fn list_directory(
    path: Option<&str>,
    show_hidden: bool,
    include_files: bool,
) -> Result<DirectoryListing, AppdError> {
    let home = home_directory();
    let raw = path.map(str::trim).filter(|path| !path.is_empty());
    let folder = match raw {
        Some(raw) => PathBuf::from(expand_tilde(raw)),
        None => home.clone(),
    };
    let shown = folder.display().to_string();
    if !folder.is_absolute() {
        return Err(AppdError::InvalidPath(raw.unwrap_or_default().to_string()));
    }
    let folder = crate::paths::standardize(&folder);
    let unreadable = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => AppdError::FolderMissing(shown.clone()),
        _ => AppdError::FolderUnreadable { path: shown.clone(), reason: reason(&error) },
    };
    if !folder.is_dir() {
        return Err(AppdError::FolderMissing(shown));
    }
    let mut entries: Vec<DirectoryEntry> = std::fs::read_dir(&folder)
        .map_err(unreadable)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !show_hidden && name.starts_with('.') {
                return None;
            }
            // A link to a folder is one to open.
            let is_directory = entry.path().is_dir();
            (is_directory || include_files).then_some(DirectoryEntry { name, is_directory })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_directory.cmp(&a.is_directory).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(DirectoryListing {
        path: folder.display().to_string(),
        parent: folder.parent().map(|parent| parent.display().to_string()),
        home: home.display().to_string(),
        entries,
    })
}

/// The system's reason, without Rust's "(os error 13)".
fn reason(error: &std::io::Error) -> String {
    let text = error.to_string();
    match text.find(" (os error") {
        Some(end) => text[..end].to_string(),
        None => text,
    }
}

/// Whether `path` is a folder.
pub fn folder_exists(path: &str) -> bool {
    Path::new(&expand_tilde(path)).is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_folders_first_and_hides_dot_names() {
        let root = tempfile::tempdir().unwrap();
        for folder in ["web", "Api", ".git"] {
            std::fs::create_dir(root.path().join(folder)).unwrap();
        }
        std::fs::write(root.path().join("notes.txt"), "hi").unwrap();
        let path = root.path().to_str().unwrap();

        let names = |listing: DirectoryListing| listing.entries.into_iter().map(|entry| entry.name).collect::<Vec<_>>();
        assert_eq!(names(list_directory(Some(path), false, false).unwrap()), ["Api", "web"]);
        assert_eq!(names(list_directory(Some(path), true, true).unwrap()), [".git", "Api", "web", "notes.txt"]);

        let listing = list_directory(Some(&format!("{path}/web/..")), false, false).unwrap();
        assert_eq!(listing.path, crate::paths::standardize(root.path()).display().to_string());
        assert!(listing.parent.is_some());
    }

    #[test]
    fn says_why_a_folder_cant_be_listed() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("gone");
        assert!(matches!(list_directory(missing.to_str(), false, false), Err(AppdError::FolderMissing(_))));
        assert!(matches!(list_directory(Some("relative/path"), false, false), Err(AppdError::InvalidPath(_))));
        assert!(list_directory(None, false, false).is_ok(), "starts at home");

        #[cfg(unix)]
        if !is_root() {
            use std::os::unix::fs::PermissionsExt;
            let locked = root.path().join("locked");
            std::fs::create_dir(&locked).unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            let error = list_directory(locked.to_str(), false, false).unwrap_err();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(
                matches!(&error, AppdError::FolderUnreadable { reason, .. } if reason == "Permission denied"),
                "{error:?}"
            );
        }
    }

    #[cfg(unix)]
    fn is_root() -> bool {
        std::process::Command::new("id")
            .arg("-u")
            .output()
            .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).trim() == "0")
    }
}
