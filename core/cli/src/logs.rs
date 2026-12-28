//! `appd logs <app> [--follow|-f] [--lines|-n N] [--clear]`: the output of an
//! App's latest Run from its log file, or followed from the shared core's
//! log stream. `--clear` empties only the in-memory buffer.

use std::collections::HashSet;

use engine::{LogStore, OutputChannel, OutputLine};

use crate::context::Context;
use crate::resolve;
use crate::signals::Signals;
use crate::terminal::Terminal;

pub fn run(context: &Context, query: &str, follow: bool, lines: Option<usize>, clear: bool) -> Result<(), String> {
    let library = context.library()?;
    let apps = library.apps();
    let app = resolve::app(&apps, query)?.clone();

    if clear {
        if let Some(remote) = context.connect_existing()? {
            context.runtime()?.block_on(remote.clear_buffer(app.id)).map_err(|error| error.message())?;
        } else {
            LogStore::new(context.storage_root()).clear_buffer(app.id);
        }
        if !follow && lines.is_none() {
            return Ok(());
        }
    }

    if follow {
        let Some(remote) = context.connect_existing()? else {
            return Err("The shared core isn't running, so there is nothing to follow.".into());
        };
        let runtime = context.runtime()?;
        return runtime.block_on(async {
            let (buffered, mut receiver) =
                remote.subscribe_to_apps(HashSet::from([app.id])).await.map_err(|error| error.message())?;
            let mut signals = Signals::new().map_err(|error| format!("Couldn't watch for Ctrl-C: {error}"))?;
            let skip = tail_start(buffered.len(), lines);
            for line in buffered.into_iter().skip(skip) {
                print_line(context.terminal(), &line.line);
            }
            loop {
                tokio::select! {
                    _ = signals.next() => break,
                    line = receiver.recv() => match line {
                        Some(line) => print_line(context.terminal(), &line.line),
                        None => break,
                    },
                }
            }
            Ok(())
        });
    }

    let stored = LogStore::new(context.storage_root()).stored_lines(app.id);
    let skip = tail_start(stored.len(), lines);
    let selected: Vec<&OutputLine> = stored.iter().skip(skip).collect();
    if selected.is_empty() {
        context.terminal().error(&format!("No logs yet for {}.", app.key));
        return Ok(());
    }
    for output in selected {
        print_line(context.terminal(), output);
    }
    Ok(())
}

fn tail_start(total: usize, lines: Option<usize>) -> usize {
    match lines {
        Some(limit) => total.saturating_sub(limit),
        None => 0,
    }
}

fn print_line(terminal: &Terminal, output: &OutputLine) {
    let text = terminal.output(&output.text);
    let text = if output.channel == OutputChannel::Appd { terminal.dim(&text) } else { text };
    terminal.print(&text);
}
