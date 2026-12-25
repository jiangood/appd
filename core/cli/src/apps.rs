//! `appd apps`: every App, in the app's sidebar order.

use engine::AppLibrary;

use crate::terminal::Terminal;

pub fn run(library: &AppLibrary, terminal: &Terminal) {
    let apps = library.apps();
    if apps.is_empty() {
        terminal.error("No Apps yet. Add one in appd.");
        return;
    }
    let header = ["KEY", "COMMAND"].map(String::from).to_vec();
    let rows = apps.iter().map(|app| vec![app.key.to_string(), app.command_line.clone()]);
    terminal.table(&std::iter::once(header).chain(rows).collect::<Vec<_>>());
}
