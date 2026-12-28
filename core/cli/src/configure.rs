//! `add`, `edit` and `remove`: change the one `config.json` through the
//! library, tell a running shared core, and remove an App the way the
//! desktop does: stop it first, then delete its configuration and logs.

use engine::{AppChanges, AppdError, Key, NewApp, Origin, RunRegistry, StopPolicy};

use crate::arguments::{AddArgs, EditArgs};
use crate::context::Context;
use crate::resolve;

pub fn add(context: &Context, args: AddArgs) -> Result<(), String> {
    let library = context.library()?;
    let key = Key::new(args.key.trim()).map_err(|error| error.message())?;
    let dependency_keys = args
        .depends_on
        .iter()
        .map(|key| Key::new(key.trim()).map_err(|error| error.message()))
        .collect::<Result<Vec<_>, _>>()?;
    let new = NewApp {
        key: key.clone(),
        working_directory: args.working_directory,
        command_line: args.command,
        port: args.port,
        manual: args.manual,
        dependency_keys,
        run_before: args.run_before,
        restart_time: args.restart_time,
    };
    let app = library.add_app(new, Vec::new(), Vec::new(), Origin::Cli).map_err(|error| error.message())?;
    context.announce_library_saved(library)?;
    context.terminal().print(&format!("Added {}.", app.key));
    Ok(())
}

pub fn edit(context: &Context, args: EditArgs) -> Result<(), String> {
    let library = context.library()?;
    let apps = library.apps();
    let app = resolve::app(&apps, &args.key)?.clone();
    let mut changes = AppChanges::default();
    let mut changed = false;
    if let Some(key) = args.new_key {
        changes.key = Some(Key::new(key.trim()).map_err(|error| error.message())?);
        changed = true;
    }
    if let Some(working_directory) = args.working_directory {
        changes.working_directory = Some(working_directory);
        changed = true;
    }
    if let Some(command_line) = args.command {
        changes.command_line = Some(command_line);
        changed = true;
    }
    if let Some(port) = args.port {
        changes.port = Some(port);
        changed = true;
    }
    if let Some(dependency_keys) = args.depends_on {
        let mut ids = Vec::new();
        for raw in dependency_keys {
            let key = Key::new(raw.trim()).map_err(|error| error.message())?;
            let dependency = apps
                .iter()
                .find(|app| app.key == key)
                .ok_or_else(|| AppdError::DependencyNotFound(key.clone()).message())?;
            if !ids.contains(&dependency.id) {
                ids.push(dependency.id);
            }
        }
        changes.dependencies = Some(ids);
        changed = true;
    }
    if let Some(manual) = args.manual {
        changes.manual = Some(manual);
        changed = true;
    }
    if let Some(run_before) = args.run_before {
        changes.run_before = Some(run_before);
        changed = true;
    }
    if let Some(restart_time) = args.restart_time {
        changes.restart_time = Some(restart_time);
        changed = true;
    }
    if !changed {
        return Err("Nothing to change. Pass an option such as --command or --no-port.".into());
    }
    let updated = library.edit_app(app.id, changes, Origin::Cli).map_err(|error| error.message())?;
    context.announce_library_saved(library)?;
    context.terminal().print(&format!("Updated {}.", updated.key));
    Ok(())
}

pub fn remove(context: &Context, query: &str) -> Result<(), String> {
    let library = context.library()?;
    let apps = library.apps();
    let app = resolve::app(&apps, query)?.clone();
    let key = app.key.clone();
    if let Some(remote) = context.connect_existing()? {
        let runtime = context.runtime()?;
        runtime
            .block_on(async {
                remote.set_library(library.snapshot()).await?;
                remote.stop(app.id, Origin::Cli).await?;
                Ok::<(), AppdError>(())
            })
            .map_err(|error| error.message())?;
        library.remove_app(app.id, Origin::Cli).map_err(|error| error.message())?;
        runtime
            .block_on(async {
                remote.remove_logs(app.id).await?;
                remote.set_library(library.snapshot()).await?;
                remote.announce_library_saved(Origin::Cli).await?;
                Ok::<(), AppdError>(())
            })
            .map_err(|error| error.message())?;
    } else {
        let storage_root = context.storage_root();
        let orphans: Vec<_> =
            RunRegistry::new(storage_root).orphans().into_iter().filter(|orphan| orphan.app_id == app.id).collect();
        if !orphans.is_empty() {
            context.runtime()?.block_on(RunRegistry::new(storage_root).stop_orphans(&orphans, StopPolicy::default()));
        }
        library.remove_app(app.id, Origin::Cli).map_err(|error| error.message())?;
        engine::LogStore::new(storage_root).remove_logs(app.id);
    }
    context.terminal().print(&format!("Removed {key}."));
    Ok(())
}
