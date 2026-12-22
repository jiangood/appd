//! Remote file management for LAN access: browse folders, upload files and
//! folders, extract zip archives and delete entries on the host. It is a
//! small FTP-like view over the same connection the rest of the remote UI
//! uses; transfers are streamed in chunks so large build outputs don't sit
//! in memory.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use engine::AppdError;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::ipc::Channel;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use walkdir::WalkDir;

use crate::AppState;
use crate::bridge::{CommandError, CommandResult};

/// How much of an uploaded file travels in one RPC call. Large enough to
/// keep the round trips down and small enough to stay out of the way.
const CHUNK_SIZE: usize = 1024 * 1024;

// MARK: Types

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FilePlaceKind {
    Home,
    Drive,
    Service,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FilePlace {
    pub label: String,
    pub path: String,
    pub kind: FilePlaceKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DirListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FileEntry>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExtractSummary {
    pub files: u64,
    pub directories: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExtractProgress {
    pub files: u64,
    pub total_files: u64,
    pub bytes: u64,
    pub current: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExtractStart {
    pub job_id: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExtractPoll {
    pub files: u64,
    pub total_files: u64,
    pub bytes: u64,
    pub current: String,
    pub is_done: bool,
    pub summary: Option<ExtractSummary>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UploadProgress {
    /// The file being sent, relative to the upload target.
    pub label: String,
    /// Zero-based index of that file among the files being uploaded.
    pub file_index: u32,
    pub file_count: u32,
    pub uploaded_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UploadSummary {
    pub files: u32,
    pub bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UploadStart {
    pub upload_id: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UploadedFile {
    pub path: String,
    pub bytes: u64,
}

// MARK: Host filesystem

pub(crate) fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        if let Some(rest) = text.strip_prefix(r"\\?\")
            && rest.as_bytes().get(1) == Some(&b':')
        {
            return rest.to_string();
        }
    }
    text.into_owned()
}

fn io_reason(error: &io::Error) -> String {
    let text = error.to_string();
    let text = match text.rfind(" (os error ") {
        Some(index) => &text[..index],
        None => &text,
    };
    text.trim_end_matches('.').to_string()
}

fn failure(action: &str, path: &Path, reason: impl Into<String>) -> CommandError {
    let shown = display_path(path);
    let reason = reason.into();
    let reason = reason.trim_end_matches(['.', ' ']).to_string();
    CommandError::new(
        AppdError::PersistenceFailed { path: shown.clone(), reason: reason.clone() },
        format!("Couldn’t {action} {shown}: {reason}."),
    )
}

fn io_failure(action: &str, path: &Path, error: io::Error) -> CommandError {
    failure(action, path, io_reason(&error))
}

fn modified_ms(metadata: &std::fs::Metadata) -> Option<u64> {
    metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|elapsed| elapsed.as_millis() as u64)
}

fn home_folder() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).filter(|path| path.is_dir())
}

/// This machine's shortcuts: its home folder, drives and the Services'
/// working directories. Returned to the remote file view.
pub fn places(state: &AppState) -> Vec<FilePlace> {
    let mut places = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |label: String, path: &Path, kind: FilePlaceKind| {
        let shown = display_path(path);
        if seen.insert(shown.clone()) {
            places.push(FilePlace { label, path: shown, kind });
        }
    };
    if let Some(home) = home_folder() {
        push("Home".into(), &home, FilePlaceKind::Home);
    }
    #[cfg(windows)]
    for letter in b'A'..=b'Z' {
        let drive = format!("{}:\\", letter as char);
        let path = Path::new(&drive);
        if path.is_dir() {
            push(format!("{}:", letter as char), path, FilePlaceKind::Drive);
        }
    }
    #[cfg(not(windows))]
    if Path::new("/").is_dir() {
        push("/".into(), Path::new("/"), FilePlaceKind::Drive);
    }
    if let Ok(core) = state.core() {
        for project in core.library.projects() {
            for service in &project.services {
                let folder = project.working_directory(service);
                if folder.is_dir() {
                    push(format!("{} · {}", project.name, service.key), &folder, FilePlaceKind::Service);
                }
            }
        }
    }
    places
}

pub fn list_dir(path: &str) -> CommandResult<DirListing> {
    if path.trim().is_empty() {
        return Err(failure("open", Path::new(path), "Enter a folder path."));
    }
    let raw = Path::new(path);
    let dir = std::fs::canonicalize(raw).map_err(|error| io_failure("open", raw, error))?;
    let metadata = std::fs::metadata(&dir).map_err(|error| io_failure("open", raw, error))?;
    if !metadata.is_dir() {
        return Err(failure("open", raw, "It isn’t a folder."));
    }
    let read_dir = std::fs::read_dir(&dir).map_err(|error| io_failure("open", raw, error))?;
    let mut entries = Vec::new();
    for entry in read_dir {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.contains(".appd-upload-") {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else { continue };
        let is_dir = metadata.is_dir();
        entries.push(FileEntry {
            name,
            path: display_path(&path),
            is_dir,
            size: if is_dir { 0 } else { metadata.len() },
            modified_ms: modified_ms(&metadata),
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(DirListing { path: display_path(&dir), parent: dir.parent().map(display_path), entries })
}

pub fn make_dir(path: &str) -> CommandResult {
    if path.trim().is_empty() {
        return Err(failure("create", Path::new(path), "Enter a folder name."));
    }
    let raw = Path::new(path);
    std::fs::create_dir(raw).map_err(|error| io_failure("create the folder", raw, error))
}

fn is_root(path: &Path) -> bool {
    path.components().all(|component| matches!(component, Component::Prefix(_) | Component::RootDir))
}

pub fn remove_path(path: &str) -> CommandResult {
    if path.trim().is_empty() {
        return Err(failure("delete", Path::new(path), "No file or folder was given."));
    }
    let raw = Path::new(path);
    let resolved = std::fs::canonicalize(raw).map_err(|error| io_failure("delete", raw, error))?;
    if is_root(&resolved) {
        return Err(failure("delete", raw, "appd won’t remove a drive or the root folder."));
    }
    let metadata = std::fs::metadata(&resolved).map_err(|error| io_failure("delete", raw, error))?;
    if metadata.is_dir() {
        std::fs::remove_dir_all(&resolved).map_err(|error| io_failure("delete", raw, error))
    } else {
        std::fs::remove_file(&resolved).map_err(|error| io_failure("delete", raw, error))
    }
}

pub async fn extract_zip(path: &str) -> CommandResult<ExtractSummary> {
    if path.trim().is_empty() {
        return Err(failure("extract", Path::new(path), "No archive was given."));
    }
    let raw = PathBuf::from(path);
    let archive = tokio::task::spawn_blocking(move || extract_zip_sync(&raw))
        .await
        .map_err(|error| failure("extract", Path::new(path), error.to_string()))??;
    Ok(archive)
}

fn extract_zip_sync(zip_path: &Path) -> CommandResult<ExtractSummary> {
    let state = Arc::new(Mutex::new(ExtractJobState::default()));
    extract_zip_with_progress(zip_path, &state)
}

fn update_job(state: &Arc<Mutex<ExtractJobState>>, change: impl FnOnce(&mut ExtractJobState)) {
    let mut job = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    change(&mut job);
}

fn extract_zip_with_progress(zip_path: &Path, state: &Arc<Mutex<ExtractJobState>>) -> CommandResult<ExtractSummary> {
    let canonical = std::fs::canonicalize(zip_path).map_err(|error| io_failure("open the archive", zip_path, error))?;
    let dest = canonical
        .parent()
        .ok_or_else(|| failure("extract", zip_path, "The archive has no folder to extract into."))?
        .to_path_buf();
    let file = std::fs::File::open(&canonical).map_err(|error| io_failure("open the archive", zip_path, error))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| failure("read the archive", zip_path, error.to_string()))?;

    // Check every name before writing anything, so an unsafe archive leaves
    // the destination untouched.
    let mut planned = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let entry =
            archive.by_index_raw(index).map_err(|error| failure("read the archive", zip_path, error.to_string()))?;
        let name = entry.name().map(|name| name.into_owned()).unwrap_or_default();
        let relative = entry.enclosed_name().ok_or_else(|| {
            failure("extract the archive", zip_path, format!("The entry “{name}” has an unsafe path"))
        })?;
        if relative.as_os_str().is_empty() {
            continue;
        }
        planned.push((index, relative, entry.is_dir(), entry.unix_mode()));
    }
    let total_files = planned.iter().filter(|(_, _, is_dir, _)| !is_dir).count() as u64;
    update_job(state, |job| job.total_files = total_files);

    let mut summary = ExtractSummary { files: 0, directories: 0, bytes: 0 };
    let mut buffer = vec![0u8; CHUNK_SIZE];
    for (index, relative, is_dir, mode) in planned {
        let target = dest.join(&relative);
        if target == canonical {
            return Err(failure("extract the archive", zip_path, "The archive contains a file with its own name."));
        }
        if is_dir {
            std::fs::create_dir_all(&target)
                .map_err(|error| io_failure("create a folder while extracting", &target, error))?;
            summary.directories += 1;
            continue;
        }
        update_job(state, |job| job.current = relative.to_string_lossy().into_owned());
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| io_failure("create a folder while extracting", parent, error))?;
        }
        if target.is_dir() {
            return Err(failure(
                "extract the archive",
                &target,
                "A folder with that name is in the way; remove it first.",
            ));
        }
        let mut entry =
            archive.by_index(index).map_err(|error| failure("read the archive", zip_path, error.to_string()))?;
        let mut output =
            std::fs::File::create(&target).map_err(|error| io_failure("write an extracted file", &target, error))?;
        loop {
            let read =
                entry.read(&mut buffer).map_err(|error| failure("read the archive", zip_path, error.to_string()))?;
            if read == 0 {
                break;
            }
            output.write_all(&buffer[..read]).map_err(|error| io_failure("write an extracted file", &target, error))?;
            summary.bytes += read as u64;
            let bytes = summary.bytes;
            update_job(state, |job| job.bytes = bytes);
        }
        output.flush().map_err(|error| io_failure("write an extracted file", &target, error))?;
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            let permissions = std::fs::Permissions::from_mode(mode & 0o777);
            let _ = std::fs::set_permissions(&target, permissions);
        }
        #[cfg(not(unix))]
        let _ = mode;
        summary.files += 1;
        let files = summary.files;
        update_job(state, |job| job.files = files);
    }
    Ok(summary)
}

// MARK: Uploads (host side)

struct ActiveUpload {
    file: tokio::fs::File,
    temp: PathBuf,
    target: PathBuf,
    owner: u64,
    bytes: u64,
}

#[derive(Default)]
struct ExtractJobState {
    files: u64,
    total_files: u64,
    bytes: u64,
    current: String,
    result: Option<CommandResult<ExtractSummary>>,
}

struct ExtractJob {
    owner: u64,
    state: Arc<Mutex<ExtractJobState>>,
}

#[derive(Default)]
pub struct FileTransfers {
    uploads: HashMap<u64, ActiveUpload>,
    extracts: HashMap<u64, ExtractJob>,
    next_id: u64,
}

/// Starts extracting `path` on a blocking thread. The caller polls
/// [`extract_poll`] for progress and the result.
pub async fn extract_start(
    transfers: &tokio::sync::Mutex<FileTransfers>,
    owner: u64,
    path: String,
) -> CommandResult<ExtractStart> {
    if path.trim().is_empty() {
        return Err(failure("extract", Path::new(&path), "No archive was given."));
    }
    let raw = PathBuf::from(&path);
    let state = Arc::new(Mutex::new(ExtractJobState::default()));
    let job_id = {
        let mut tasks = transfers.lock().await;
        tasks.next_id += 1;
        let job_id = tasks.next_id;
        tasks.extracts.insert(job_id, ExtractJob { owner, state: state.clone() });
        job_id
    };
    tokio::task::spawn_blocking(move || {
        let result = extract_zip_with_progress(&raw, &state);
        let mut job = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        job.result = Some(result);
    });
    Ok(ExtractStart { job_id })
}

pub async fn extract_poll(transfers: &tokio::sync::Mutex<FileTransfers>, job_id: u64) -> CommandResult<ExtractPoll> {
    let state = {
        let tasks = transfers.lock().await;
        let Some(job) = tasks.extracts.get(&job_id) else {
            return Err(upload_state_error("The extraction is no longer in progress."));
        };
        job.state.clone()
    };
    let (result, progress) = {
        let job = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let result = job.result.clone();
        let progress = ExtractPoll {
            files: job.files,
            total_files: job.total_files,
            bytes: job.bytes,
            current: job.current.clone(),
            is_done: result.is_some(),
            summary: match &result {
                Some(Ok(summary)) => Some(*summary),
                _ => None,
            },
        };
        (result, progress)
    };
    if let Some(result) = result {
        let mut tasks = transfers.lock().await;
        tasks.extracts.remove(&job_id);
        return match result {
            Ok(_) => Ok(progress),
            Err(error) => Err(error),
        };
    }
    Ok(progress)
}

/// Splits a relative path sent by a client into safe components: no root,
/// no drive and no `..`.
fn safe_relative(relative: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for part in relative.split(['/', '\\']) {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        path.push(part);
    }
    (!path.as_os_str().is_empty()).then_some(path)
}

fn upload_failure(path: &Path, reason: impl Into<String>) -> CommandError {
    failure("upload to", path, reason)
}

fn upload_state_error(message: &str) -> CommandError {
    CommandError::new(AppdError::TargetUnavailable("upload".into()), message)
}

pub async fn upload_begin(
    transfers: &tokio::sync::Mutex<FileTransfers>,
    owner: u64,
    directory: &str,
    relative: &str,
) -> CommandResult<UploadStart> {
    let directory_path = Path::new(directory);
    if directory.trim().is_empty() {
        return Err(upload_failure(directory_path, "No target folder was given."));
    }
    let Some(relative) = safe_relative(relative) else {
        return Err(upload_failure(directory_path, "The file name isn’t safe."));
    };
    if !directory_path.is_dir() {
        return Err(upload_failure(directory_path, "The target folder doesn’t exist."));
    }
    let target = directory_path.join(&relative);
    if target.is_dir() {
        return Err(upload_failure(&target, "There is already a folder with that name."));
    }
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|error| io_failure("create a folder", parent, error))?;
    }
    let mut state = transfers.lock().await;
    state.next_id += 1;
    let upload_id = state.next_id;
    let file_name = target.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let temp = target.with_file_name(format!(".{file_name}.appd-upload-{}-{upload_id}", std::process::id()));
    let file =
        tokio::fs::File::create(&temp).await.map_err(|error| io_failure("start uploading to", &target, error))?;
    state.uploads.insert(upload_id, ActiveUpload { file, temp, target, owner, bytes: 0 });
    Ok(UploadStart { upload_id })
}

pub async fn upload_chunk(transfers: &tokio::sync::Mutex<FileTransfers>, upload_id: u64, data: &str) -> CommandResult {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| upload_state_error("The uploaded data couldn’t be read."))?;
    let mut state = transfers.lock().await;
    let Some(upload) = state.uploads.get_mut(&upload_id) else {
        return Err(upload_state_error("The upload is no longer in progress."));
    };
    upload.file.write_all(&bytes).await.map_err(|error| io_failure("write an uploaded file", &upload.target, error))?;
    upload.bytes += bytes.len() as u64;
    Ok(())
}

pub async fn upload_finish(
    transfers: &tokio::sync::Mutex<FileTransfers>,
    upload_id: u64,
) -> CommandResult<UploadedFile> {
    let upload = {
        let mut state = transfers.lock().await;
        state.uploads.remove(&upload_id)
    };
    let Some(ActiveUpload { mut file, temp, target, bytes, .. }) = upload else {
        return Err(upload_state_error("The upload is no longer in progress."));
    };
    if let Err(error) = file.flush().await {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(io_failure("finish uploading to", &target, error));
    }
    drop(file);
    if let Err(error) = tokio::fs::rename(&temp, &target).await {
        // Windows can refuse to rename over a file in some states; replacing
        // it explicitly is the fallback.
        let mut moved = false;
        if target.is_file() && tokio::fs::remove_file(&target).await.is_ok() {
            moved = tokio::fs::rename(&temp, &target).await.is_ok();
        }
        if !moved {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(io_failure("finish uploading to", &target, error));
        }
    }
    Ok(UploadedFile { path: display_path(&target), bytes })
}

pub async fn upload_abort(transfers: &tokio::sync::Mutex<FileTransfers>, upload_id: u64) -> CommandResult {
    let upload = {
        let mut state = transfers.lock().await;
        state.uploads.remove(&upload_id)
    };
    if let Some(upload) = upload {
        drop(upload.file);
        let _ = tokio::fs::remove_file(&upload.temp).await;
    }
    Ok(())
}

/// Removes the in-progress uploads of a client that went away, so a lost
/// connection doesn't leave temporary files behind.
pub async fn drop_connection(transfers: &tokio::sync::Mutex<FileTransfers>, owner: u64) {
    let removed: Vec<ActiveUpload> = {
        let mut state = transfers.lock().await;
        let ids: Vec<u64> =
            state.uploads.iter().filter(|(_, upload)| upload.owner == owner).map(|(id, _)| *id).collect();
        let removed = ids.into_iter().filter_map(|id| state.uploads.remove(&id)).collect();
        let jobs: Vec<u64> = state.extracts.iter().filter(|(_, job)| job.owner == owner).map(|(id, _)| *id).collect();
        for id in jobs {
            state.extracts.remove(&id);
        }
        removed
    };
    for upload in removed {
        drop(upload.file);
        let _ = tokio::fs::remove_file(&upload.temp).await;
    }
}

// MARK: Client uploads

struct PlannedFile {
    local: PathBuf,
    relative: String,
    size: u64,
}

fn plan_uploads(paths: &[String]) -> CommandResult<(Vec<PlannedFile>, u64)> {
    let mut files = Vec::new();
    for raw in paths {
        let local = PathBuf::from(raw);
        let metadata = std::fs::metadata(&local).map_err(|error| io_failure("read", &local, error))?;
        if metadata.is_dir() {
            let Some(root) = local.file_name() else {
                return Err(failure("upload", &local, "The folder has no name."));
            };
            for entry in WalkDir::new(&local).follow_links(false) {
                let entry = entry.map_err(|error| {
                    let path = error.path().map(Path::to_path_buf).unwrap_or_else(|| local.clone());
                    failure("read", &path, error.to_string())
                })?;
                if !entry.file_type().is_file() {
                    continue;
                }
                let relative_to_root = entry.path().strip_prefix(&local).unwrap_or(entry.path());
                let mut relative = PathBuf::from(root);
                relative.push(relative_to_root);
                let size = entry.metadata().map_err(|error| failure("read", entry.path(), error.to_string()))?.len();
                files.push(PlannedFile { local: entry.path().to_path_buf(), relative: posix_path(&relative), size });
            }
        } else if metadata.is_file() {
            let Some(relative) = local.file_name().map(|name| name.to_string_lossy().into_owned()) else {
                return Err(failure("upload", &local, "The file has no name."));
            };
            files.push(PlannedFile { local, relative, size: metadata.len() });
        } else {
            return Err(failure("upload", &local, "It isn’t a regular file or folder."));
        }
    }
    files.sort_by(|a, b| a.relative.cmp(&b.relative));
    let total = files.iter().fold(0u64, |sum, file| sum.saturating_add(file.size));
    Ok((files, total))
}

fn posix_path(path: &Path) -> String {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn send_progress(
    progress: &Channel<UploadProgress>,
    file: &PlannedFile,
    file_index: u32,
    file_count: u32,
    uploaded_bytes: u64,
    total_bytes: u64,
) {
    let _ = progress.send(UploadProgress {
        label: file.relative.clone(),
        file_index,
        file_count,
        uploaded_bytes,
        total_bytes,
    });
}

/// Uploads local files and folders to the active server's `target_dir`.
/// Runs on the client; the selected paths are on this computer.
#[tauri::command]
#[specta::specta]
pub async fn upload_paths(
    state: tauri::State<'_, AppState>,
    paths: Vec<String>,
    target_dir: String,
    on_progress: Channel<UploadProgress>,
) -> CommandResult<UploadSummary> {
    let conn = match crate::lan::connection(&state).await {
        Some(Ok(conn)) => conn,
        Some(Err(error)) => return Err(error),
        None => {
            return Err(CommandError::new(
                AppdError::TargetUnavailable("no active server".into()),
                "Choose a server under Settings › Remote before uploading files.",
            ));
        }
    };
    let (files, total_bytes) = plan_uploads(&paths)?;
    if files.is_empty() {
        return Err(CommandError::new(
            AppdError::PersistenceFailed { path: paths.join(", "), reason: "no files".into() },
            "There are no files to upload in what you chose.",
        ));
    }
    let file_count = u32::try_from(files.len()).unwrap_or(u32::MAX);
    let mut uploaded_bytes = 0u64;
    let mut buffer = vec![0u8; CHUNK_SIZE];
    for (index, file) in files.iter().enumerate() {
        let file_index = index as u32;
        send_progress(&on_progress, file, file_index, file_count, uploaded_bytes, total_bytes);
        let start: UploadStart = conn
            .call("fs_upload_begin", serde_json::json!({ "directory": target_dir, "relative": file.relative }))
            .await?;
        let transfer = async {
            let mut reader =
                tokio::fs::File::open(&file.local).await.map_err(|error| io_failure("read", &file.local, error))?;
            let mut sent = 0u64;
            loop {
                let read = reader.read(&mut buffer).await.map_err(|error| io_failure("read", &file.local, error))?;
                if read == 0 {
                    break;
                }
                let data = base64::engine::general_purpose::STANDARD.encode(&buffer[..read]);
                let _: serde_json::Value = conn
                    .call("fs_upload_chunk", serde_json::json!({ "upload_id": start.upload_id, "data": data }))
                    .await?;
                sent += read as u64;
                send_progress(&on_progress, file, file_index, file_count, uploaded_bytes + sent, total_bytes);
            }
            let finished: UploadedFile =
                conn.call("fs_upload_finish", serde_json::json!({ "upload_id": start.upload_id })).await?;
            Ok::<UploadedFile, CommandError>(finished)
        }
        .await;
        match transfer {
            Ok(finished) => uploaded_bytes += finished.bytes,
            Err(error) => {
                let _ = conn
                    .call::<serde_json::Value>("fs_upload_abort", serde_json::json!({ "upload_id": start.upload_id }))
                    .await;
                return Err(error);
            }
        }
    }
    send_progress(
        &on_progress,
        files.last().expect("files is not empty"),
        file_count.saturating_sub(1),
        file_count,
        uploaded_bytes,
        total_bytes,
    );
    Ok(UploadSummary { files: file_count, bytes: uploaded_bytes })
}

// MARK: Tauri commands

/// Folders the remote file view starts from: home, drives and Services.
#[tauri::command]
#[specta::specta]
pub async fn fs_places(state: tauri::State<'_, AppState>) -> CommandResult<Vec<FilePlace>> {
    if let Some(result) = crate::lan::call(&state, "fs_places", serde_json::json!({})).await {
        return result;
    }
    Ok(places(&state))
}

#[tauri::command]
#[specta::specta]
pub async fn fs_list(state: tauri::State<'_, AppState>, path: String) -> CommandResult<DirListing> {
    if let Some(result) = crate::lan::call(&state, "fs_list", serde_json::json!({ "path": path })).await {
        return result;
    }
    list_dir(&path)
}

#[tauri::command]
#[specta::specta]
pub async fn fs_mkdir(state: tauri::State<'_, AppState>, path: String) -> CommandResult {
    if let Some(result) = crate::lan::call(&state, "fs_mkdir", serde_json::json!({ "path": path })).await {
        return result;
    }
    make_dir(&path)
}

#[tauri::command]
#[specta::specta]
pub async fn fs_remove(state: tauri::State<'_, AppState>, path: String) -> CommandResult {
    if let Some(result) = crate::lan::call(&state, "fs_remove", serde_json::json!({ "path": path })).await {
        return result;
    }
    remove_path(&path)
}

#[tauri::command]
#[specta::specta]
pub async fn fs_extract_zip(
    state: tauri::State<'_, AppState>,
    path: String,
    on_progress: Channel<ExtractProgress>,
) -> CommandResult<ExtractSummary> {
    if let Some(connection) = crate::lan::connection(&state).await {
        let conn = connection?;
        let start: ExtractStart = conn.call("fs_extract_start", serde_json::json!({ "path": path })).await?;
        loop {
            let poll: ExtractPoll = conn.call("fs_extract_poll", serde_json::json!({ "job_id": start.job_id })).await?;
            let _ = on_progress.send(ExtractProgress {
                files: poll.files,
                total_files: poll.total_files,
                bytes: poll.bytes,
                current: poll.current,
            });
            if poll.is_done {
                return Ok(poll.summary.unwrap_or(ExtractSummary {
                    files: poll.files,
                    directories: 0,
                    bytes: poll.bytes,
                }));
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }
    let summary = extract_zip(&path).await?;
    let _ = on_progress.send(ExtractProgress {
        files: summary.files,
        total_files: summary.files,
        bytes: summary.bytes,
        current: String::new(),
    });
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("appd-files-{name}-{}", engine::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lists_folders_first_and_resolves_parents() {
        let dir = temp_dir("list");
        std::fs::create_dir(dir.join("sub")).unwrap();
        std::fs::write(dir.join("b.txt"), "hello").unwrap();
        std::fs::write(dir.join("A.txt"), "hi").unwrap();
        std::fs::write(dir.join(".partial.appd-upload-1-1"), "in progress").unwrap();
        let listing = list_dir(&dir.to_string_lossy()).unwrap();
        assert_eq!(listing.entries.len(), 3);
        assert!(listing.entries[0].is_dir);
        assert_eq!(listing.entries[0].name, "sub");
        assert_eq!(listing.entries[1].name, "A.txt");
        assert_eq!(listing.entries[2].name, "b.txt");
        assert_eq!(listing.entries[2].size, 5);
        assert!(listing.parent.is_some());
        assert_eq!(std::fs::canonicalize(&listing.path).unwrap(), std::fs::canonicalize(&dir).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn makes_and_removes_folders_and_files() {
        let dir = temp_dir("ops");
        let folder = dir.join("new");
        make_dir(&folder.to_string_lossy()).unwrap();
        assert!(folder.is_dir());
        let file = folder.join("x.txt");
        std::fs::write(&file, "x").unwrap();
        remove_path(&file.to_string_lossy()).unwrap();
        assert!(!file.exists());
        remove_path(&folder.to_string_lossy()).unwrap();
        assert!(!folder.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn refuses_to_remove_a_drive_or_root() {
        #[cfg(windows)]
        let root = r"C:\";
        #[cfg(not(windows))]
        let root = "/";
        let error = remove_path(root).unwrap_err();
        assert!(error.message.contains("root"), "{}", error.message);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn extracts_zip_into_its_folder_and_overwrites_files() {
        let dir = temp_dir("zip");
        let archive_path = dir.join("bundle.zip");
        {
            let file = std::fs::File::create(&archive_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .unix_permissions(0o644);
            writer.add_directory("server/", options).unwrap();
            writer.start_file("server/hello.txt", options).unwrap();
            writer.write_all(b"from zip\n").unwrap();
            writer.start_file("readme.txt", options).unwrap();
            writer.write_all(b"top\n").unwrap();
            writer.finish().unwrap();
        }
        let summary = extract_zip(&archive_path.to_string_lossy()).await.unwrap();
        assert_eq!(summary.files, 2);
        assert!(summary.directories >= 1);
        assert_eq!(summary.bytes, 13);
        assert_eq!(std::fs::read_to_string(dir.join("server/hello.txt")).unwrap(), "from zip\n");
        assert_eq!(std::fs::read_to_string(dir.join("readme.txt")).unwrap(), "top\n");
        // Extracting again replaces the files instead of failing.
        std::fs::write(dir.join("readme.txt"), "old").unwrap();
        extract_zip(&archive_path.to_string_lossy()).await.unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("readme.txt")).unwrap(), "top\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn plans_folder_uploads_with_their_folder_name() {
        let dir = temp_dir("plan");
        let folder = dir.join("dist");
        std::fs::create_dir_all(folder.join("server/sub")).unwrap();
        std::fs::write(folder.join("server/a.txt"), "a").unwrap();
        std::fs::write(folder.join("server/sub/b.txt"), "bb").unwrap();
        let (files, total) = plan_uploads(&[folder.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(total, 3);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].relative, "dist/server/a.txt");
        assert_eq!(files[1].relative, "dist/server/sub/b.txt");
        let (files, total) = plan_uploads(&[folder.join("server/a.txt").to_string_lossy().into_owned()]).unwrap();
        assert_eq!(total, 1);
        assert_eq!(files[0].relative, "a.txt");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reports_extraction_progress_and_removes_the_job_when_done() {
        let dir = temp_dir("job");
        let archive_path = dir.join("bundle.zip");
        {
            let file = std::fs::File::create(&archive_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .unix_permissions(0o644);
            writer.start_file("a.txt", options).unwrap();
            writer.write_all(b"a").unwrap();
            writer.start_file("b.txt", options).unwrap();
            writer.write_all(b"bb").unwrap();
            writer.finish().unwrap();
        }
        let transfers = tokio::sync::Mutex::new(FileTransfers::default());
        let start = extract_start(&transfers, 4, archive_path.to_string_lossy().into_owned()).await.unwrap();
        let summary = loop {
            match extract_poll(&transfers, start.job_id).await {
                Ok(poll) => {
                    assert!(poll.total_files == 0 || poll.total_files == 2);
                    if poll.is_done {
                        assert_eq!(poll.total_files, 2);
                        break poll.summary.expect("finished extraction has a summary");
                    }
                }
                Err(error) => panic!("extraction failed: {}", error.message),
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        };
        assert_eq!(summary.files, 2);
        assert_eq!(summary.bytes, 3);
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "bb");
        assert!(extract_poll(&transfers, start.job_id).await.is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn safe_relative_rejects_escapes() {
        assert_eq!(
            safe_relative("server/runtime/python.exe"),
            Some(PathBuf::from("server").join("runtime").join("python.exe"))
        );
        assert_eq!(safe_relative("a\\b.txt"), Some(PathBuf::from("a").join("b.txt")));
        assert_eq!(safe_relative("../secret"), None);
        assert_eq!(safe_relative("a/../../b"), None);
        assert_eq!(safe_relative("/abs"), None);
        assert_eq!(safe_relative(""), None);
        assert_eq!(safe_relative("."), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn uploads_in_chunks_and_replaces_the_target() {
        let dir = temp_dir("upload");
        let target = dir.join("big.bin");
        std::fs::write(&target, b"old contents").unwrap();
        let transfers = tokio::sync::Mutex::new(FileTransfers::default());
        let start = upload_begin(&transfers, 7, &dir.to_string_lossy(), "big.bin").await.unwrap();
        let part = base64::engine::general_purpose::STANDARD.encode(b"new ");
        upload_chunk(&transfers, start.upload_id, &part).await.unwrap();
        let part = base64::engine::general_purpose::STANDARD.encode(b"contents");
        upload_chunk(&transfers, start.upload_id, &part).await.unwrap();
        let finished = upload_finish(&transfers, start.upload_id).await.unwrap();
        assert_eq!(finished.bytes, 12);
        assert_eq!(std::fs::read(&target).unwrap(), b"new contents");
        // A new nested folder is created by begin.
        let start = upload_begin(&transfers, 8, &dir.to_string_lossy(), "sub/child.txt").await.unwrap();
        let part = base64::engine::general_purpose::STANDARD.encode(b"child");
        upload_chunk(&transfers, start.upload_id, &part).await.unwrap();
        upload_finish(&transfers, start.upload_id).await.unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("sub/child.txt")).unwrap(), "child");
        // Aborting removes the temporary file.
        let start = upload_begin(&transfers, 9, &dir.to_string_lossy(), "gone.txt").await.unwrap();
        drop_connection(&transfers, 9).await;
        upload_chunk(&transfers, start.upload_id, &part).await.unwrap_err();
        assert!(!dir.join("gone.txt").exists());
        assert!(
            std::fs::read_dir(&dir).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("appd-upload"))
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn rejects_unknown_uploads() {
        let transfers = tokio::sync::Mutex::new(FileTransfers::default());
        let error = upload_chunk(&transfers, 99, "aGk=").await.unwrap_err();
        assert!(error.message.contains("no longer in progress"));
        let error = upload_finish(&transfers, 99).await.unwrap_err();
        assert!(error.message.contains("no longer in progress"));
    }
}
