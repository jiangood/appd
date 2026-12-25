//! The Dependency graph of the Apps. Dependencies are validated when edited,
//! so the graph never has a cycle.

use std::collections::HashSet;

use crate::{App, Id, Key};

/// The Apps that depend directly on `app_id`.
pub(crate) fn dependents(apps: &[App], app_id: Id) -> Vec<&App> {
    apps.iter().filter(|app| app.dependencies.contains(&app_id)).collect()
}

/// The cycle that making `app_id` depend on `dependency_id` would close, as
/// Keys from `app_id` back to itself (e.g. `api → worker → api`), or `None`
/// if the Dependency is allowed.
pub(crate) fn dependency_cycle(apps: &[App], app_id: Id, dependency_id: Id) -> Option<Vec<Key>> {
    let app = apps.iter().find(|app| app.id == app_id)?;
    if app_id == dependency_id {
        return Some(vec![app.key.clone(), app.key.clone()]);
    }
    fn path(apps: &[App], id: Id, target: Id, visited: &mut HashSet<Id>) -> Option<Vec<Key>> {
        if !visited.insert(id) {
            return None;
        }
        let current = apps.iter().find(|app| app.id == id)?;
        if id == target {
            return Some(vec![current.key.clone()]);
        }
        for &next in &current.dependencies {
            if let Some(rest) = path(apps, next, target, visited) {
                let mut keys = vec![current.key.clone()];
                keys.extend(rest);
                return Some(keys);
            }
        }
        None
    }
    let rest = path(apps, dependency_id, app_id, &mut HashSet::new())?;
    let mut cycle = vec![app.key.clone()];
    cycle.extend(rest);
    Some(cycle)
}

/// `app_ids` and every App they depend on, directly or not: what starting
/// them may start.
pub(crate) fn with_dependencies(apps: &[App], app_ids: &[Id]) -> HashSet<Id> {
    let mut found = HashSet::new();
    let mut next = app_ids.to_vec();
    while let Some(id) = next.pop() {
        if !found.contains(&id)
            && let Some(app) = apps.iter().find(|app| app.id == id)
        {
            found.insert(id);
            next.extend(&app.dependencies);
        }
    }
    found
}

/// `app_ids` ordered so that every App comes after its Dependencies among
/// them; otherwise in the library's order.
pub(crate) fn dependency_order(apps: &[App], app_ids: &[Id]) -> Vec<Id> {
    let included: HashSet<Id> = app_ids.iter().copied().collect();
    let mut ordered = Vec::new();
    let mut placed = HashSet::new();
    fn place(apps: &[App], id: Id, included: &HashSet<Id>, placed: &mut HashSet<Id>, ordered: &mut Vec<Id>) {
        if !included.contains(&id) || placed.contains(&id) {
            return;
        }
        let Some(app) = apps.iter().find(|app| app.id == id) else { return };
        placed.insert(id);
        for &dependency in &app.dependencies {
            place(apps, dependency, included, placed, ordered);
        }
        ordered.push(id);
    }
    for app in apps {
        place(apps, app.id, &included, &mut placed, &mut ordered);
    }
    ordered
}
