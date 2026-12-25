//! `appd logs <app>`: the output of an App's latest Run, from its log
//! file, whichever session ran it.

use engine::{App, AppLibrary, LogStore, OutputChannel, default_storage_root};

use crate::resolve;
use crate::terminal::Terminal;

pub fn run(library: &AppLibrary, query: &str, terminal: &Terminal) -> Result<(), String> {
    let apps = library.apps();
    let app = resolve::app(&apps, query)?;
    let store = LogStore::new(&default_storage_root());
    let lines = store.stored_lines(app.id);
    if lines.is_empty() {
        terminal.error(&format!("No logs yet for {}.", app.key));
    }
    for output in &lines {
        let text = terminal.output(&output.text);
        let text = if output.channel == OutputChannel::Appd { terminal.dim(&text) } else { text };
        terminal.print(&text);
    }
    Ok(())
}

/// The width of the widest Key among `apps`, to align their lines.
pub fn prefix_width<'a>(apps: impl IntoIterator<Item = &'a App>) -> usize {
    apps.into_iter().map(|app| app.key.as_str().chars().count()).max().unwrap_or(0)
}
