//! `appd`: the core without a UI. It reads the same storage as the
//! desktop app, drives the shared core it uses, edits the same one
//! `config.json`, and can serve the desktop app's LAN clients headlessly.

mod arguments;
mod configure;
mod context;
mod detached;
mod hold;
mod lifecycle;
mod logs;
mod ls;
mod resolve;
mod serve;
mod service;
mod signals;
mod terminal;

use std::process::ExitCode;

use crate::arguments::Command;
use crate::context::Context;

fn main() -> ExitCode {
    let context = Context::new();
    let command = match arguments::parse(std::env::args_os().skip(1)) {
        Ok(command) => command,
        Err(problem) => {
            context.terminal().error(&format!("{problem}\nRun `appd --help` for usage."));
            return ExitCode::from(2);
        }
    };
    match run(command, &context) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            context.terminal().error(&message);
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command, context: &Context) -> Result<(), String> {
    match command {
        Command::Help => context.terminal().print(arguments::USAGE),
        Command::Info => {
            context.terminal().print(&format!("appd {}", engine::VERSION));
            context.terminal().print(&format!("Storage: {}", context.storage_root().display()));
            context.terminal().print(&format!("Config: {}", context.config_path().display()));
        }
        Command::Ls { app, json, stats, watch } => ls::run(context, app.as_deref(), json, stats, watch)?,
        Command::Logs { app, follow, lines, clear } => logs::run(context, &app, follow, lines, clear)?,
        Command::Start { apps } => lifecycle::start(context, &apps)?,
        Command::Stop { apps } => lifecycle::stop(context, &apps)?,
        Command::Restart { apps } => lifecycle::restart(context, &apps)?,
        Command::Add(args) => configure::add(context, args)?,
        Command::Edit(args) => configure::edit(context, args)?,
        Command::Remove { app } => configure::remove(context, &app)?,
        Command::Serve(args) => serve::run(context, args)?,
        Command::Service { action, user, serve } => service::run(context, action, user, serve)?,
        Command::Daemon { storage_root } => engine::remote::shared::run(std::path::Path::new(&storage_root))?,
        Command::Hold { apps } => hold::run(context, &apps)?,
    }
    Ok(())
}
