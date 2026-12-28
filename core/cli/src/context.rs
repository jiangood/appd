//! What the commands share: the storage root, the terminal, the opened
//! configuration and the connection to the shared core, each made when a
//! command first needs it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};

use engine::remote::{Client, Remote, shared};
use engine::{AppLibrary, AppdError, Origin, default_storage_root};

use crate::terminal::Terminal;

pub struct Context {
    storage_root: PathBuf,
    terminal: Terminal,
    library: OnceLock<Result<Arc<AppLibrary>, AppdError>>,
    runtime: OnceLock<Result<tokio::runtime::Runtime, String>>,
    remote: Mutex<Option<Remote>>,
}

impl Context {
    pub fn new() -> Context {
        let storage_root = std::env::var_os("APPD_STORAGE_ROOT")
            .filter(|root| !root.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(default_storage_root);
        Context::at(storage_root)
    }

    fn at(storage_root: PathBuf) -> Context {
        Context {
            storage_root,
            terminal: Terminal::new(),
            library: OnceLock::new(),
            runtime: OnceLock::new(),
            remote: Mutex::new(None),
        }
    }

    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    pub fn storage_root(&self) -> &Path {
        &self.storage_root
    }

    pub fn config_path(&self) -> PathBuf {
        engine::config_path(&self.storage_root)
    }

    /// Loads `config.json` once. Unreadable files are reported the first time.
    pub fn library(&self) -> Result<&Arc<AppLibrary>, String> {
        let library = self.library.get_or_init(|| {
            let library = AppLibrary::open(&self.storage_root)?;
            for file in library.unreadable_files() {
                let moved = file.moved_to.as_ref().map(|path| format!(" It was moved to {path}.")).unwrap_or_default();
                self.terminal.error(&format!("Couldn't read {}: {}{moved}", file.path, file.error.message()));
            }
            Ok(Arc::new(library))
        });
        match library {
            Ok(library) => Ok(library),
            Err(error) => Err(error.message()),
        }
    }

    pub fn runtime(&self) -> Result<&tokio::runtime::Runtime, String> {
        let runtime = self.runtime.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(|error| format!("Couldn't start: {error}"))
        });
        match runtime {
            Ok(runtime) => Ok(runtime),
            Err(error) => Err(error.clone()),
        }
    }

    /// The running shared core, if there is one. Starting a core is left to
    /// commands that change something.
    pub fn connect_existing(&self) -> Result<Option<Remote>, String> {
        if let Some(remote) = self.cached_remote() {
            return Ok(Some(remote));
        }
        let runtime = self.runtime()?;
        let storage_root = self.storage_root.clone();
        let result = runtime.block_on(shared::connect(&storage_root, Client::Cli, None));
        match result {
            Ok(remote) => {
                self.store_remote(&remote);
                Ok(Some(remote))
            }
            // No core yet: read-only commands show Apps as Stopped.
            Err(AppdError::CoreUnavailable(_)) => Ok(None),
            Err(error) => Err(error.message()),
        }
    }

    /// Connects to the shared core, starting it in the background if none
    /// is running.
    pub fn connect(&self) -> Result<Remote, String> {
        self.connect_as(Client::Cli)
    }

    /// Connects as `client`: a CLI command, or the persistent `appd serve`
    /// host that keeps the core and its Runs alive.
    pub fn connect_as(&self, client: Client) -> Result<Remote, String> {
        if let Some(remote) = self.cached_remote() {
            return Ok(remote);
        }
        let runtime = self.runtime()?;
        let storage_root = self.storage_root.clone();
        let result = runtime.block_on(async move {
            let executable = std::env::current_exe()
                .map_err(|error| AppdError::CoreUnavailable(format!("Couldn't find appd: {error}")))?;
            let mut daemon = Command::new(executable);
            daemon.arg("daemon").arg(&storage_root);
            shared::connect(&storage_root, client, Some(daemon)).await
        });
        match result {
            Ok(remote) => {
                self.store_remote(&remote);
                Ok(remote)
            }
            Err(error) => Err(error.message()),
        }
    }

    fn cached_remote(&self) -> Option<Remote> {
        let remote = self.remote.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        remote.as_ref().filter(|remote| remote.is_connected()).cloned()
    }

    fn store_remote(&self, connected: &Remote) {
        let mut remote = self.remote.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *remote = Some(connected.clone());
    }

    /// Pushes the saved configuration to the running core and tells its
    /// other clients (an open desktop window) to read it again.
    pub fn announce_library_saved(&self, library: &Arc<AppLibrary>) -> Result<(), String> {
        let Some(remote) = self.connect_existing()? else {
            return Ok(());
        };
        let runtime = self.runtime()?;
        let snapshot = library.snapshot();
        runtime
            .block_on(async {
                remote.set_library(snapshot).await?;
                remote.announce_library_saved(Origin::Cli).await
            })
            .map_err(|error| error.message())
    }

    /// A one-line reason a Run Failed, from the core's typed error or its
    /// shell's ending.
    pub fn failure_reason(status: &engine::AppStatus) -> Option<String> {
        let run = status.run.as_ref()?;
        run.failure
            .as_ref()
            .map(AppdError::message)
            .or_else(|| run.termination.map(|termination| termination.summary()))
    }
}
