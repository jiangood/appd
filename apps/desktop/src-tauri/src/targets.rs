//! How the app reaches each Execution Target (`engine::Targets`).
//! This machine is the shared core that every window of the app drives too
//! (`remote::shared`, on a named pipe on Windows): this executable started
//! with `--daemon <storage root>`, if it isn't running yet.

use std::path::{Path, PathBuf};

use engine::remote::{Client, shared};
use engine::{ExecutionTarget, Launcher, Link};

/// Runs this executable as the shared core of the storage root after it
/// (`main.rs`), not as the app.
pub const DAEMON_ARGUMENT: &str = "--daemon";

pub fn launcher(storage_root: &Path) -> Launcher {
    let storage_root = storage_root.to_path_buf();
    Box::new(move |target| match target {
        ExecutionTarget::ThisMachine => {
            let mut daemon = std::process::Command::new(executable());
            daemon.arg(DAEMON_ARGUMENT).arg(&storage_root);
            shared::link(&storage_root, Client::App, daemon)
        }
        ExecutionTarget::Wsl { .. } => Link::Unavailable("WSL Apps aren't supported in this build".into()),
    })
}

/// This app's executable.
fn executable() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| "appd".into())
}

#[cfg(all(test, unix))]
mod tests {
    use engine::{AppLibrary, AppRunState, Key, NewApp, Origin, Targets};

    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wsl_app_says_where_it_can_run() {
        let root = std::env::temp_dir().join(format!("appd-targets-{}", engine::Id::new()));
        std::fs::create_dir_all(&root).unwrap();
        let library = std::sync::Arc::new(AppLibrary::open(&root).unwrap());
        let wsl = ExecutionTarget::Wsl { distro: "Ubuntu".into() };
        let mut new = NewApp::new(Key::new("web").unwrap(), "sleep 30");
        new.working_directory = root.to_string_lossy().into_owned();
        let app = library.add_app_on(wsl, new, vec![], vec![], Origin::Cli).unwrap();
        let targets = Targets::open(library, &root, Default::default(), launcher(&root));

        let error = targets.start(app.id, None, Origin::MainWindow).await.unwrap_err();
        assert_eq!(error.message(), "appd can’t reach the WSL distro: WSL Apps aren't supported in this build.");
        assert_eq!(targets.status(app.id).state, AppRunState::Stopped);
        let _ = std::fs::remove_dir_all(root);
    }
}
