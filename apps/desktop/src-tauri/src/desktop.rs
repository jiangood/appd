//! Open in Browser, File Manager and Terminal. App-level only: the core
//! knows the folders and the URL, not the apps that open them.
//!
//! On Linux, URLs and folders go to `xdg-open`. The terminal is `$TERMINAL`,
//! else `xdg-terminal-exec`, else the first well-known one installed.
//! macOS (development builds only) uses `open`.
//!
//! On Windows, URLs and folders go to Explorer, and the terminal is Windows
//! Terminal (a console window without it).

use std::path::Path;
use std::process::Stdio;

use localhost_core::{ExecutionTarget, Id, LocalhostError, RunEnvironment};
use serde::Deserialize;
use specta::Type;

use crate::bridge::{CommandError, CommandResult};
use crate::dialogs::ProjectFolder;
use crate::{AppState, Core};

/// A folder an action opens.
#[derive(Clone, Copy, Debug, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Folder {
    /// The Project's root folder.
    #[serde(rename_all = "camelCase")]
    Project { project_id: Id },
    /// The Service's working directory.
    #[serde(rename_all = "camelCase")]
    Service { service_id: Id },
}

#[derive(Clone, Copy, Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum FolderApp {
    FileManager,
    Terminal,
}

/// Opens the Service's URL (see `Service::url_to_open`) in the browser.
#[tauri::command]
#[specta::specta]
pub fn open_service_url(state: tauri::State<'_, AppState>, service_id: Id) -> CommandResult {
    open_url_of(state.core()?, service_id)
}

/// Open in Browser, for the window and the tray alike.
pub fn open_url_of(core: &Core, service_id: Id) -> CommandResult {
    let (_, service) = core.library.service(service_id)?;
    let run = core.targets.status(service_id).run;
    let Some(url) = service.url_to_open(run.as_ref()) else { return Ok(()) };
    spawn(opener(), &[url.as_str()], None)
}

/// Opens a URL printed in a log. Only web addresses: anything else could
/// open a file or an app.
#[tauri::command]
#[specta::specta]
pub fn open_url(url: String) -> CommandResult {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(LocalhostError::InvalidUrl(url).into());
    }
    spawn(opener(), &[url.as_str()], None)
}

#[tauri::command]
#[specta::specta]
pub async fn open_folder(state: tauri::State<'_, AppState>, folder: Folder, app: FolderApp) -> CommandResult {
    let core = state.core()?;
    let folder = match folder {
        Folder::Project { project_id } => {
            let project = core.library.project(project_id)?;
            ProjectFolder { target: project.execution_target, path: project.path }
        }
        Folder::Service { service_id } => {
            let (project, service) = core.library.service(service_id)?;
            let path = match &project.execution_target {
                ExecutionTarget::ThisMachine => project.working_directory(&service).to_string_lossy().into_owned(),
                ExecutionTarget::Wsl { .. } => {
                    return Err(LocalhostError::TargetUnavailable(
                        "WSL Projects aren't supported in this build".into(),
                    )
                    .into());
                }
            };
            ProjectFolder { target: project.execution_target, path }
        }
    };
    let Some(path) = folder.local_path() else {
        return Err(LocalhostError::TargetUnavailable("WSL Projects aren't supported in this build".into()).into());
    };
    if !path.is_dir() {
        return Err(LocalhostError::WorkingDirectoryMissing(folder.path).into());
    }
    match app {
        FolderApp::FileManager => open_in_file_manager(&path),
        FolderApp::Terminal => open_terminal(&folder, &path),
    }
}

pub fn open_in_file_manager(folder: &Path) -> CommandResult {
    spawn(opener(), &[&folder.to_string_lossy()], None)
}

fn opener() -> &'static str {
    if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer.exe"
    } else {
        "xdg-open"
    }
}

/// Terminals with the option that opens them in a folder. All of them also
/// start in their own working directory, which `spawn` sets.
#[cfg(not(windows))]
const TERMINALS: &[(&str, &[&str])] = &[
    ("xdg-terminal-exec", &[]),
    ("ptyxis", &["--new-window", "--working-directory"]),
    ("gnome-terminal", &["--working-directory"]),
    ("kgx", &["--working-directory"]),
    ("konsole", &["--workdir"]),
    ("xfce4-terminal", &["--working-directory"]),
    ("tilix", &["--working-directory"]),
    ("kitty", &["--directory"]),
    ("alacritty", &["--working-directory"]),
    ("wezterm", &["start", "--cwd"]),
    ("foot", &["--working-directory"]),
    ("x-terminal-emulator", &[]),
    ("xterm", &[]),
];

#[cfg(windows)]
fn open_terminal(_folder: &ProjectFolder, path: &Path) -> CommandResult {
    if is_installed("wt.exe") {
        return spawn("wt.exe", &["new-tab", "--startingDirectory", &path.to_string_lossy()], None);
    }
    // No Windows Terminal: `start` gives the shell a console window of its own.
    windows::spawn_through_cmd(&format!("start \"\" {}", windows::cmd_quoted(&["cmd.exe"])), Some(path))
}

#[cfg(not(windows))]
fn open_terminal(folder: &ProjectFolder, _: &Path) -> CommandResult {
    let folder = Path::new(&folder.path);
    if cfg!(target_os = "macos") {
        return spawn("open", &["-a", "Terminal", &folder.to_string_lossy()], None);
    }
    let folder_argument = folder.to_string_lossy();
    if let Some(terminal) = std::env::var("TERMINAL").ok().filter(|terminal| !terminal.trim().is_empty()) {
        let mut words = terminal.split_whitespace();
        let program = words.next().unwrap_or_default();
        return spawn(program, &words.collect::<Vec<_>>(), Some(folder));
    }
    let Some((program, options)) = TERMINALS.iter().find(|(program, _)| is_installed(program)) else {
        return Err(CommandError::new(
            LocalhostError::CommandNotFound,
            "No terminal app was found. Set $TERMINAL to the one you use.",
        ));
    };
    let mut arguments = options.to_vec();
    if !options.is_empty() {
        arguments.push(&folder_argument);
    }
    spawn(program, &arguments, Some(folder))
}

/// Starts `program` without waiting for it; its exit is collected later.
/// It gets the environment a Service would, without an AppImage's paths.
fn spawn(program: &str, arguments: &[&str], folder: Option<&Path>) -> CommandResult {
    let mut command = std::process::Command::new(program);
    command.args(arguments).env_clear().envs(RunEnvironment::current());
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(folder) = folder {
        command.current_dir(folder);
    }
    let mut child = command.spawn().map_err(|error| launch_failed(program, &error))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn launch_failed(program: &str, error: &std::io::Error) -> CommandError {
    CommandError::new(
        LocalhostError::LaunchFailed { errno: error.raw_os_error().unwrap_or(0) },
        format!("{program} could not be started: {error}."),
    )
}

fn is_installed(program: &str) -> bool {
    // Windows Terminal's `wt.exe` is an app alias, which `is_file` can't follow.
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|folder| std::fs::symlink_metadata(folder.join(program)).is_ok())
    })
}

#[cfg(windows)]
mod windows {
    use std::path::Path;
    use std::process::Stdio;

    use localhost_core::RunEnvironment;
    use tokio::process::Command;

    use super::launch_failed;
    use crate::bridge::CommandResult;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// `cmd.exe /c <line>`, without a window of its own, and its name.
    pub(super) fn cmd(line: &str) -> (String, Command) {
        let mut command = Command::new("cmd.exe");
        // `/s`: the outer quotes are removed, and the line kept as it is.
        command.raw_arg(format!("/d /s /c \"{line}\"")).creation_flags(CREATE_NO_WINDOW);
        ("cmd.exe".into(), command)
    }

    /// Runs `line` through `cmd.exe`, in `folder` if any, without waiting for it.
    pub(super) fn spawn_through_cmd(line: &str, folder: Option<&Path>) -> CommandResult {
        let (shell, mut command) = cmd(line);
        command.env_clear().envs(RunEnvironment::current());
        if let Some(folder) = folder {
            command.current_dir(folder);
        }
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = command.spawn().map_err(|error| launch_failed(&shell, &error))?;
        tauri::async_runtime::spawn(async move {
            let _ = child.wait().await;
        });
        Ok(())
    }

    /// The arguments in double quotes, for `cmd.exe`.
    pub(super) fn cmd_quoted(arguments: &[&str]) -> String {
        arguments.iter().map(|argument| format!("\"{}\"", argument.replace('"', "\"\""))).collect::<Vec<_>>().join(" ")
    }
}
