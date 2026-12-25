//! How the app reaches this machine's core (`engine::Targets`).
//! This machine is the shared core that every window of the app drives too
//! (`remote::shared`, on a named pipe on Windows): this executable started
//! with `--daemon <storage root>`, if it isn't running yet.

use std::path::{Path, PathBuf};

use engine::Launcher;
use engine::remote::{Client, shared};

/// Runs this executable as the shared core of the storage root after it
/// (`main.rs`), not as the app.
pub const DAEMON_ARGUMENT: &str = "--daemon";

pub fn launcher(storage_root: &Path) -> Launcher {
    let storage_root = storage_root.to_path_buf();
    Box::new(move || {
        let mut daemon = std::process::Command::new(executable());
        daemon.arg(DAEMON_ARGUMENT).arg(&storage_root);
        shared::link(&storage_root, Client::App, daemon)
    })
}

/// This app's executable.
fn executable() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| "appd".into())
}
