//! `appd`: the core without a UI. It reads the same storage as the
//! app, so it lists the same Apps and runs them in the foreground,
//! through the core it shares with the app (`appd daemon`).

mod apps;
mod arguments;
mod detached;
mod hold;
mod lifecycle;
mod logs;
mod ps;
mod resolve;
mod signals;
mod stats;
mod status;
mod terminal;
mod up;

use std::process::ExitCode;

use engine::{AppLibrary, default_storage_root};

use crate::arguments::Command;
use crate::terminal::Terminal;

fn main() -> ExitCode {
    let terminal = Terminal::new();
    let command = match arguments::parse(std::env::args_os().skip(1)) {
        Ok(command) => command,
        Err(problem) => {
            terminal.error(&format!("{problem}\nRun `appd --help` for usage."));
            return ExitCode::from(2);
        }
    };
    match run(command, &terminal) {
        Ok(code) => code,
        Err(message) => {
            terminal.error(&message);
            ExitCode::FAILURE
        }
    }
}

/// Runs a command; `Err` is the message to print before failing.
fn run(command: Command, terminal: &Terminal) -> Result<ExitCode, String> {
    let open = || -> Result<AppLibrary, String> {
        let library = AppLibrary::open(&default_storage_root()).map_err(|error| error.message())?;
        for file in library.unreadable_files() {
            let moved = file.moved_to.as_ref().map(|path| format!(" It was moved to {path}.")).unwrap_or_default();
            terminal.error(&format!("Couldn't read {}: {}{moved}", file.path, file.error.message()));
        }
        Ok(library)
    };
    match command {
        Command::Help => terminal.print(arguments::USAGE),
        Command::Version => terminal.print(&format!("appd {}", engine::VERSION)),
        Command::Apps => apps::run(&open()?, terminal),
        Command::Ps { app, all } => ps::run(&open()?, app.as_deref(), all, terminal)?,
        Command::Status { app } => status::run(&open()?, app.as_deref(), terminal)?,
        Command::Stats { apps, no_stream } => stats::run(&open()?, &apps, no_stream, terminal)?,
        Command::Logs { app } => logs::run(&open()?, &app, terminal)?,
        Command::Start { apps } => lifecycle::start(&open()?, &apps, terminal)?,
        Command::Stop { apps } => lifecycle::stop(&open()?, &apps, terminal)?,
        Command::Restart { apps } => lifecycle::restart(&open()?, &apps, terminal)?,
        Command::Up { apps } => return up::run(open()?, &apps, terminal),
        Command::Down { app } => lifecycle::down(&open()?, app.as_deref(), terminal)?,
        Command::Daemon { storage_root } => engine::remote::shared::run(storage_root.as_ref())?,
        Command::Hold { apps } => return hold::run(open()?, &apps),
    }
    Ok(ExitCode::SUCCESS)
}
