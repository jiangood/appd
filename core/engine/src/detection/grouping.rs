//! Shaping Suggestions before they are saved: several Suggestions merged into
//! one, and which Suggestions an already added App covers when a folder is
//! scanned again.
//!
//! All of it reads command lines; nothing here changes how an App runs.

use super::{AppSuggestion, suggestion_key};

/// Several Suggestions as one, for the review step's Merge.
///
/// It takes the first one's name and command line, for the user to edit:
/// appd doesn't invent a way to run unrelated commands together.
///
/// The working directory is the first one's. The Port is kept only when
/// exactly one of them has a Port; with several, none is (no single port
/// says when they are all up). `None` when there is nothing to merge.
pub fn merge_suggestions(suggestions: &[AppSuggestion]) -> Option<AppSuggestion> {
    let first = suggestions.first()?;
    if suggestions.len() == 1 {
        return Some(first.clone());
    }
    let names: Vec<&str> = suggestions.iter().map(|s| s.name.as_str()).collect();
    let detail = format!("Merged · {}", names.join(", "));
    Some(grouped(suggestions, first.name.clone(), first.command_line.clone(), detail))
}

fn grouped(parts: &[AppSuggestion], name: String, command_line: String, detail: String) -> AppSuggestion {
    let with_port: Vec<&AppSuggestion> = parts.iter().filter(|part| part.port.is_some()).collect();
    let port = match with_port.as_slice() {
        [only] => only.port,
        _ => None,
    };
    let found_in = union(parts.iter().map(|part| vec![part.found_in.clone()])).join(", ");
    AppSuggestion {
        key: suggestion_key(&name),
        name,
        working_directory: parts[0].working_directory.clone(),
        command_line,
        port,
        is_recommended: true,
        found_in,
        detail,
    }
}

/// Every item once, in first-seen order.
fn union(lists: impl IntoIterator<Item = Vec<String>>) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for item in lists.into_iter().flatten() {
        if !all.contains(&item) {
            all.push(item);
        }
    }
    all
}
