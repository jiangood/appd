//! Finds the App a typed name means: its Key, else the best `FuzzyMatch`
//! of its Key, as the app's command palette ranks.

use engine::{FuzzyMatch, Key};

/// Something that can be named on the command line.
pub trait Named {
    fn key(&self) -> &Key;
}

impl Named for engine::App {
    fn key(&self) -> &Key {
        &self.key
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Unresolved<'a, T> {
    NoMatch,
    /// Equally good matches, in the candidates' order.
    Ambiguous(Vec<&'a T>),
}

pub fn resolve<'a, T: Named>(query: &str, candidates: &'a [T]) -> Result<&'a T, Unresolved<'a, T>> {
    if let Some(exact) = candidates.iter().find(|candidate| candidate.key().as_str().eq_ignore_ascii_case(query)) {
        return Ok(exact);
    }
    let scored: Vec<(i64, &T)> = candidates
        .iter()
        .filter_map(|candidate| Some((FuzzyMatch::score(query, candidate.key().as_str())?, candidate)))
        .collect();
    let Some(best) = scored.iter().map(|(score, _)| *score).max() else { return Err(Unresolved::NoMatch) };
    only(scored.into_iter().filter(|(score, _)| *score == best).map(|(_, candidate)| candidate).collect())
}

fn only<T>(mut matches: Vec<&T>) -> Result<&T, Unresolved<'_, T>> {
    if matches.len() == 1 { Ok(matches.remove(0)) } else { Err(Unresolved::Ambiguous(matches)) }
}

/// What to tell the user when `query` names no App or several.
pub fn describe<T: Named>(unresolved: &Unresolved<T>, query: &str, noun: &str, candidates: &[T]) -> String {
    match unresolved {
        Unresolved::NoMatch if candidates.is_empty() => {
            format!("No {noun} matches “{query}”: there are no {noun}s yet.")
        }
        Unresolved::NoMatch => {
            let keys: Vec<&str> = candidates.iter().map(|candidate| candidate.key().as_str()).collect();
            format!("No {noun} matches “{query}”. {noun}s: {}.", keys.join(", "))
        }
        Unresolved::Ambiguous(matches) => {
            let keys: Vec<&str> = matches.iter().map(|candidate| candidate.key().as_str()).collect();
            format!("“{query}” matches more than one {noun}: {}. Use its full name.", keys.join(", "))
        }
    }
}

/// The App `query` names, or the message saying why there is none.
pub fn app<'a>(apps: &'a [engine::App], query: &str) -> Result<&'a engine::App, String> {
    resolve(query, apps).map_err(|unresolved| describe(&unresolved, query, "App", apps))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    struct Item(Key);

    impl Named for Item {
        fn key(&self) -> &Key {
            &self.0
        }
    }

    fn items(keys: &[&str]) -> Vec<Item> {
        keys.iter().map(|key| Item(Key::new(*key).unwrap())).collect()
    }

    fn resolved<'a>(query: &str, candidates: &'a [Item]) -> Option<&'a str> {
        resolve(query, candidates).ok().map(|item| item.0.as_str())
    }

    #[test]
    fn a_key_wins_over_any_other_match() {
        let candidates = items(&["web-admin", "web"]);
        assert_eq!(resolved("web", &candidates), Some("web"));
        assert_eq!(resolved("WEB", &candidates), Some("web"));
    }

    #[test]
    fn then_the_best_fuzzy_match_of_the_key() {
        let candidates = items(&["acme-shop", "blog"]);
        assert_eq!(resolved("ashop", &candidates), Some("acme-shop"));
        // A prefix beats letters scattered through another key.
        assert_eq!(resolved("api", &items(&["rapid", "api-gateway"])), Some("api-gateway"));
    }

    #[test]
    fn equally_good_matches_are_ambiguous() {
        let candidates = items(&["shop-one", "shop-two", "blog"]);
        let Err(Unresolved::Ambiguous(matches)) = resolve("shop", &candidates) else { panic!("ambiguous") };
        assert_eq!(matches, [&candidates[0], &candidates[1]]);
    }

    #[test]
    fn nothing_found_is_no_match() {
        assert_eq!(resolve("zzz", &items(&["web"])), Err(Unresolved::NoMatch));
        assert_eq!(resolve("web", &items(&[])), Err(Unresolved::NoMatch));
    }

    #[test]
    fn describes_what_went_wrong_with_the_keys_to_use() {
        let candidates = items(&["db", "web"]);
        assert_eq!(describe(&Unresolved::NoMatch, "zzz", "App", &candidates), "No App matches “zzz”. Apps: db, web.");
        assert_eq!(
            describe(&Unresolved::Ambiguous(candidates.iter().collect()), "x", "App", &candidates),
            "“x” matches more than one App: db, web. Use its full name."
        );
        assert_eq!(
            describe(&Unresolved::NoMatch, "zzz", "App", &items(&[])),
            "No App matches “zzz”: there are no Apps yet."
        );
    }
}
