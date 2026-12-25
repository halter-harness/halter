//! Tells what a rewind can't take back since no snapshot covers it, from the notes of two
//! snapshots.

use std::collections::BTreeSet;

use crate::checkpoint_store::not_known::NotKnown;
use crate::checkpoint_store::repository_state::RepositoryState;
use crate::checkpoint_store::snapshot_note::{LeftOut, LeftOutReason, SnapshotNote};
use crate::receipt::{NotTracked, RepositoryChange, RepositoryPlace};
use crate::workspace_path::WorkspacePath;

/// The most places that are named as not known yet. In a large workspace they can be thousands.
const NAMED_NOT_KNOWN: usize = 100;

/// What the snapshot `then` or the snapshot `now` leaves out, and the `untold` places, where
/// something can have changed in between without anyone knowing. Of the files over the size limit
/// only those that changed in between, and none that is `told` of elsewhere. Those that found the
/// store full, and those a note had no room to name, are counted.
pub(crate) fn not_tracked(
    then: &SnapshotNote,
    now: &SnapshotNote,
    untold: &BTreeSet<&WorkspacePath>,
    told: &BTreeSet<&WorkspacePath>,
) -> NotTracked {
    let in_either: BTreeSet<&LeftOut> = then.left_out.iter().chain(&now.left_out).collect();
    let mut found = NotTracked {
        more_paths: then.unnamed.max(now.unnamed),
        ..NotTracked::default()
    };
    let untold = NotKnown::new(untold.iter().copied(), told.iter().copied());
    let untold = untold.places();
    let named = untold.iter().take(NAMED_NOT_KNOWN);
    found.not_known = named.map(ToString::to_string).collect();
    found.more_paths += (untold.len() - found.not_known.len()) as u64;
    for entry in in_either {
        let list = match entry.reason {
            LeftOutReason::IgnoredFolder => &mut found.ignored_folders,
            LeftOutReason::Unreadable => &mut found.unreadable_files,
            LeftOutReason::NestedRepository => &mut found.nested_repositories,
            LeftOutReason::TooBig { .. } => {
                let is_same = then.left_out.binary_search(entry).is_ok()
                    && now.left_out.binary_search(entry).is_ok();
                // One that `then` did not know is as it was, or lies in an untold place.
                let is_new_to_us = then.not_known.holds(&entry.path);
                if is_same || is_new_to_us || told.contains(&entry.path) {
                    continue;
                }
                &mut found.changed_large_files
            }
            LeftOutReason::StoreFull => {
                found.more_paths += u64::from(!told.contains(&entry.path));
                continue;
            }
            LeftOutReason::IgnoredFile
            | LeftOutReason::Special
            | LeftOutReason::Hidden
            | LeftOutReason::GitName => continue,
        };
        let path = entry.path.to_string();
        // A large file that changed stands in both notes, each time with another size or time.
        if list.last() != Some(&path) {
            list.push(path);
        }
    }
    found
}

/// How the user's repository moved between two snapshots, or none when it did not or there was
/// none at either.
pub(crate) fn repository_change(
    then: Option<&RepositoryState>,
    now: Option<&RepositoryState>,
) -> Option<RepositoryChange> {
    let place = |state: Option<&RepositoryState>| RepositoryPlace {
        branch: state.and_then(|state| state.branch.clone()),
        commit: state.and_then(|state| state.commit.clone()),
    };
    let (before, after) = (place(then), place(now));
    let all = |state: Option<&RepositoryState>| state.map(|state| state.references.clone());
    let other = |state: Option<&RepositoryState>| state.map(|state| state.other_references.clone());
    // After a switch to another branch the two sets without the current one hold different
    // branches, so only the whole sets can be compared.
    let is_same_branch = before.branch == after.branch;
    let other_references_changed =
        all(then) != all(now) && (!is_same_branch || other(then) != other(now));
    let moved = before != after || other_references_changed || then.is_some() != now.is_some();
    moved.then_some(RepositoryChange {
        before,
        now: after,
        other_references_changed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkpoint_store::snapshot_note::FileModes;

    fn path(text: &str) -> WorkspacePath {
        WorkspacePath::new(text).unwrap()
    }

    fn note(left_out: &[(&str, LeftOutReason)]) -> SnapshotNote {
        let mut left_out: Vec<LeftOut> = left_out
            .iter()
            .map(|(name, reason)| LeftOut {
                path: path(name),
                reason: reason.clone(),
            })
            .collect();
        left_out.sort();
        SnapshotNote {
            left_out,
            unnamed: 0,
            not_known: NotKnown::default(),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes: FileModes::new(0o644),
            repository: None,
            outside_rules: None,
        }
    }

    fn too_big(modified: i64) -> LeftOutReason {
        LeftOutReason::TooBig {
            bytes: 12_000_000,
            modified,
        }
    }

    #[test]
    fn what_either_snapshot_leaves_out_is_told_once() {
        let then = note(&[
            ("build", LeftOutReason::IgnoredFolder),
            ("deleted.bin", too_big(1)),
            ("edited.bin", too_big(1)),
            ("node_modules", LeftOutReason::IgnoredFolder),
            ("same.bin", too_big(1)),
            ("shrank.bin", too_big(1)),
            ("vendor/lib", LeftOutReason::NestedRepository),
        ]);
        let now = note(&[
            (".env", LeftOutReason::Hidden),
            ("edited.bin", too_big(2)),
            ("locked", LeftOutReason::Unreadable),
            ("new.bin", too_big(2)),
            ("node_modules", LeftOutReason::IgnoredFolder),
            ("same.bin", too_big(1)),
            ("vendor/lib", LeftOutReason::NestedRepository),
        ]);
        let shrank = path("shrank.bin");
        let found = not_tracked(&then, &now, &BTreeSet::new(), &BTreeSet::from([&shrank]));
        assert_eq!(
            found,
            NotTracked {
                ignored_folders: vec!["build".to_owned(), "node_modules".to_owned()],
                changed_large_files: ["deleted.bin", "edited.bin", "new.bin"]
                    .map(str::to_owned)
                    .into(),
                unreadable_files: vec!["locked".to_owned()],
                nested_repositories: vec!["vendor/lib".to_owned()],
                outside_folders: Vec::new(),
                not_known: Vec::new(),
                more_paths: 0,
            }
        );
    }

    #[test]
    fn places_where_a_change_cannot_be_told_are_named_up_to_a_number() {
        let nothing = note(&[]);
        let found = |places: &[WorkspacePath], told: &WorkspacePath| {
            let places = places.iter().collect();
            not_tracked(&nothing, &nothing, &places, &BTreeSet::from([told]))
        };
        let (told, other) = (path("lib/told"), path("other"));
        let places = [path("src"), path("src/later"), told.clone()];
        assert_eq!(found(&places, &told).not_known, ["src"]);
        let many: Vec<_> = (100..203).map(|number| path(&number.to_string())).collect();
        let found = found(&many, &other);
        assert_eq!((found.not_known.len(), found.more_paths), (100, 3));
    }

    #[test]
    fn a_large_file_that_was_not_known_yet_is_no_changed_one() {
        let mut then = note(&[]);
        let now = note(&[("data/large.bin", too_big(1))]);
        let none = BTreeSet::new();
        let large = |then: &SnapshotNote| not_tracked(then, &now, &none, &none).changed_large_files;
        assert_eq!(large(&then), ["data/large.bin"]);
        then.not_known = NotKnown::new(&[path("data")], &[]);
        assert_eq!(large(&then), Vec::<String>::new());
    }

    #[test]
    fn paths_that_no_note_names_or_the_store_had_no_room_for_are_counted() {
        let mut then = note(&[("a", LeftOutReason::StoreFull)]);
        let mut now = note(&[
            ("a", LeftOutReason::StoreFull),
            ("b", LeftOutReason::StoreFull),
            ("told", LeftOutReason::StoreFull),
        ]);
        let told = path("told");
        let counted = |then: &SnapshotNote, now: &SnapshotNote| {
            not_tracked(then, now, &BTreeSet::new(), &BTreeSet::from([&told])).more_paths
        };
        assert_eq!(counted(&then, &now), 2);
        now.unnamed = 5;
        assert_eq!(counted(&then, &now), 7);
        then.unnamed = 9;
        assert_eq!(counted(&then, &now), 11);
    }

    fn state(branch: &str, commit: &str, references: &str, other: &str) -> RepositoryState {
        RepositoryState {
            branch: Some(branch.to_owned()),
            commit: Some(commit.to_owned()),
            index: None,
            references: references.to_owned(),
            other_references: other.to_owned(),
        }
    }

    #[test]
    fn a_repository_that_moved_is_told_with_both_places() {
        let then = state("main", "c1", "all-1", "others-1");
        let change = |now: &RepositoryState| repository_change(Some(&then), Some(now));
        let staged = RepositoryState {
            index: Some("another".to_owned()),
            ..then.clone()
        };
        assert_eq!(change(&then), None);
        assert_eq!(change(&staged), None);

        let committed = change(&state("main", "c2", "all-2", "others-1")).unwrap();
        assert_eq!(committed.before.commit.as_deref(), Some("c1"));
        assert_eq!(committed.now.commit.as_deref(), Some("c2"));
        assert!(!committed.other_references_changed);
        let and_deleted = change(&state("main", "c2", "all-3", "others-3")).unwrap();
        assert!(and_deleted.other_references_changed);
        let only_deleted = change(&state("main", "c1", "all-3", "others-3")).unwrap();
        assert!(only_deleted.other_references_changed);

        // A switch alone changes no reference, though the set without the current one differs.
        let switched = change(&state("two", "c1", "all-1", "others-4")).unwrap();
        assert_eq!(switched.now.branch.as_deref(), Some("two"));
        assert!(!switched.other_references_changed);
        let made = change(&state("new", "c1", "all-5", "others-5")).unwrap();
        assert!(made.other_references_changed);
    }

    #[test]
    fn a_repository_that_came_or_went_is_told() {
        let state = RepositoryState {
            branch: None,
            commit: None,
            ..state("", "", "none", "none")
        };
        assert_eq!(repository_change(None, None), None);
        for change in [
            repository_change(None, Some(&state)),
            repository_change(Some(&state), None),
        ] {
            assert_eq!(change.unwrap().now.commit, None);
        }
    }
}
