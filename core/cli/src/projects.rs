//! `appd projects`: every Project, in the app's sidebar order.

use engine::ProjectLibrary;

use crate::terminal::Terminal;

pub fn run(library: &ProjectLibrary, terminal: &Terminal) {
    let projects = library.projects();
    if projects.is_empty() {
        terminal.error("No Projects yet. Add one in appd.");
        return;
    }
    let header = ["NAME", "SERVICES"].map(String::from).to_vec();
    let rows = projects.iter().map(|project| vec![project.name.to_string(), project.services.len().to_string()]);
    terminal.table(&std::iter::once(header).chain(rows).collect::<Vec<_>>());
}
