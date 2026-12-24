//! The places of a workspace that a snapshot knows nothing of, since nobody had looked there yet.

use std::collections::BTreeSet;
use std::iter;

use serde::{Deserialize, Serialize};

use crate::workspace_path::WorkspacePath;

/// Where nobody had looked yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotKnown {
    /// The files and folders, sorted, with none in another. What is there may have changed at any
    /// time.
    #[serde(default, rename = "not_known", skip_serializing_if = "Vec::is_empty")]
    places: Vec<WorkspacePath>,
    /// The paths in those folders that somebody did look at, such as a file just before an edit,
    /// sorted, with none in another. All that is below each is known too.
    #[serde(default, rename = "known_there", skip_serializing_if = "Vec::is_empty")]
    known: Vec<WorkspacePath>,
}

impl NotKnown {
    /// Nobody had looked at `places` or below them, except at the paths `known` and below those.
    pub fn new<'a>(
        places: impl IntoIterator<Item = &'a WorkspacePath>,
        known: impl IntoIterator<Item = &'a WorkspacePath>,
    ) -> NotKnown {
        let mut known = outermost(known);
        let mut places = outermost(places);
        places.retain(|place| lies_at_or_in(place, &known).is_none());
        known.retain(|path| lies_at_or_in(path, &places).is_some());
        NotKnown { places, known }
    }

    /// The files and folders, sorted, with none in another.
    pub fn places(&self) -> &[WorkspacePath] {
        &self.places
    }

    /// The paths in the places that are known all the same, sorted, with none in another.
    pub fn known(&self) -> &[WorkspacePath] {
        &self.known
    }

    /// Whether everything is known.
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// Whether nobody had looked at `path`.
    pub fn holds(&self, path: &WorkspacePath) -> bool {
        lies_at_or_in(path, &self.places).is_some() && lies_at_or_in(path, &self.known).is_none()
    }

    /// What this or `other` does not know.
    pub(crate) fn or(&self, other: &NotKnown) -> NotKnown {
        let known = self.known.iter().chain(&other.known);
        let places = || self.places.iter().chain(&other.places);
        // What one knows as a whole can hold a place that the other doesn't know.
        let is_whole = |path: &WorkspacePath| {
            let path = std::slice::from_ref(path);
            !places().any(|place| lies_at_or_in(place, path).is_some())
        };
        let known = known.filter(|path| !self.holds(path) && !other.holds(path) && is_whole(path));
        NotKnown::new(places(), known)
    }

    /// What neither this nor `other` knows.
    pub(crate) fn and(&self, other: &NotKnown) -> NotKnown {
        let lie_in = |places: &[WorkspacePath], those: &[WorkspacePath]| -> Vec<WorkspacePath> {
            let inside = places
                .iter()
                .filter(|place| lies_at_or_in(place, those).is_some());
            inside.cloned().collect()
        };
        let places = [
            lie_in(&self.places, &other.places),
            lie_in(&other.places, &self.places),
        ];
        let known = self.known.iter().chain(&other.known);
        NotKnown::new(places.iter().flatten(), known)
    }
}

/// The one of `places` that `path` is or lies in, or none. They are sorted, and none lies in
/// another.
pub(crate) fn lies_at_or_in<'a>(
    path: &WorkspacePath,
    places: &'a [WorkspacePath],
) -> Option<&'a WorkspacePath> {
    iter::successors(Some(path.clone()), WorkspacePath::folder)
        .find_map(|path| places.binary_search(&path).ok().map(|at| &places[at]))
}

/// Those of `paths` that lie in no other one, sorted.
fn outermost<'a>(paths: impl IntoIterator<Item = &'a WorkspacePath>) -> Vec<WorkspacePath> {
    let all: BTreeSet<&WorkspacePath> = paths.into_iter().collect();
    let mut outermost: Vec<WorkspacePath> = Vec::new();
    for path in all {
        // What sorts between a folder and a path in it can be a name of its own, such as `a-b`
        // between `a` and `a/b`.
        if lies_at_or_in(path, &outermost).is_none() {
            outermost.push(path.clone());
        }
    }
    outermost
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<WorkspacePath> {
        let paths = names.iter().map(|name| WorkspacePath::new(*name).unwrap());
        paths.collect()
    }

    fn not_known(places: &[&str], known: &[&str]) -> NotKnown {
        NotKnown::new(&paths(places), &paths(known))
    }

    #[test]
    fn a_known_path_in_a_place_not_known_is_known_with_all_below_it() {
        let not_known = not_known(&["src", "web/a"], &["src/lib/a.rs"]);
        for path in paths(&["src", "src/lib", "src/lib/b.rs", "web/a/x"]) {
            assert!(not_known.holds(&path), "{path}");
        }
        for path in paths(&["src/lib/a.rs", "src/lib/a.rs/x", "web", "src-old", "a"]) {
            assert!(!not_known.holds(&path), "{path}");
        }
    }

    #[test]
    fn only_what_says_something_is_kept() {
        let found = not_known(&["a/b", "a", "a-b", "z/new"], &["a/x/y", "a/x", "b", "z"]);
        assert_eq!(found, not_known(&["a", "a-b"], &["a/x"]));
        assert_eq!(found.places(), paths(&["a", "a-b"]));
        assert_eq!(found.known(), paths(&["a/x"]));
    }

    #[test]
    fn of_two_only_what_both_know_is_known() {
        let one = not_known(&["a", "b/c"], &["a/both", "a/one", "b/c/one"]);
        let other = not_known(&["a", "b"], &["a/both", "a/other", "b/other"]);
        let either = not_known(&["a", "b"], &["a/both", "b/other"]);
        assert_eq!(one.or(&other), either);
        assert_eq!(other.or(&one), either);
        assert_eq!(one.or(&NotKnown::default()), one);
        let deeper = not_known(&["b/c/one/deep"], &[]);
        assert_eq!(
            one.or(&deeper),
            not_known(&["a", "b/c"], &["a/both", "a/one"])
        );
        assert_eq!(deeper.or(&one), one.or(&deeper));
    }

    #[test]
    fn of_two_what_either_knows_is_known() {
        let one = not_known(&["a", "b/c", "d"], &["a/one", "b/c/one"]);
        let other = not_known(&["a/x", "b", "e"], &["b/other", "b/c/x"]);
        let neither = not_known(&["a/x", "b/c"], &["b/c/one", "b/c/x"]);
        assert_eq!(one.and(&other), neither);
        assert_eq!(other.and(&one), neither);
        assert_eq!(one.and(&NotKnown::default()), NotKnown::default());
    }
}
