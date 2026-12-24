//! Tells what changed in a stretch whose snapshots did not know a place, from the later snapshots
//! that did.
//!
//! A program's snapshots know nothing of a folder before its copy got there. Its watch tells of
//! each change meanwhile, so what nobody told of was then already as a later snapshot found it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::checkpoint_store::difference::{AtPath, Difference, PathChange, SnapshotPair, Untold};
use crate::checkpoint_store::not_known::NotKnown;
use crate::rewind_plan::Changes;
use crate::rewind_plan::disk_history::{DiskHistory, Stretch};
use crate::workspace_path::WorkspacePath;

/// The pairs to compare beside those of the stretches: for each one that ended with less known than
/// it began with, its beginning and the snapshot of now.
pub(super) fn pairs_to_now(history: &DiskHistory, changes: &Changes) -> Vec<SnapshotPair> {
    let stretches = history.stretches.iter();
    let forgot = stretches.filter(|stretch| {
        let found = changes.get(&stretch.between);
        found.is_some_and(|found| found.untold.forgotten.is_some())
    });
    forgot.map(|stretch| to_now(stretch, history)).collect()
}

fn to_now(stretch: &Stretch, history: &DiskHistory) -> SnapshotPair {
    SnapshotPair {
        before: stretch.between.before.clone(),
        after: history.overall.after.clone(),
    }
}

/// What is known of a path after the stretch that is looked at.
struct Later {
    /// What was there just before its next change.
    next: AtPath,
    /// What is there now.
    now: AtPath,
}

/// Adds to `changes` what the later snapshots know of each stretch, and takes away what is no
/// longer untold then.
///
/// `changes` holds each stretch, the whole history and [`pairs_to_now`]. A pair that it does not
/// hold leaves its stretch as it is.
pub(super) fn add_what_later_ones_know(history: &DiskHistory, changes: &mut Changes) {
    let mut later: BTreeMap<WorkspacePath, Later> = BTreeMap::new();
    // Where something changed after the stretch, before anyone knew the place.
    let mut changed_unknown = NotKnown::default();
    let mut came_back = HashMap::new();
    for stretch in history.stretches.iter().rev() {
        let to_now = changes.get(&to_now(stretch, history)).cloned();
        let Some(found) = changes.get_mut(&stretch.between) else {
            continue;
        };
        if let Some(to_now) = to_now.filter(|_| found.untold.forgotten.is_some()) {
            let back = add_forgotten(found, &to_now, &later, &changed_unknown);
            came_back.insert(stretch.between.clone(), back);
        }
        for change in &found.changes {
            let next = change.before.clone();
            let entry = later.entry(change.path.clone());
            let later = entry.or_insert_with(|| Later {
                next: next.clone(),
                now: change.after.clone(),
            });
            later.next = next;
        }
        changed_unknown = changed_unknown.or(&found.untold.changed_unknown);
    }
    correct_modes(history, &came_back, changes);
    let Some(overall) = changes.get_mut(&history.overall) else {
        return;
    };
    let first_not_known = &overall.not_known_before;
    overall.untold.changed_unknown = changed_unknown.and(first_not_known);
    let known: BTreeSet<_> = overall.changes.iter().map(|it| it.path.clone()).collect();
    let more = later.into_iter().filter(|(path, later)| {
        first_not_known.holds(path) && !known.contains(path) && differ(&later.next, &later.now)
    });
    overall.changes.extend(more.map(|(path, later)| PathChange {
        path,
        before: later.next,
        after: later.now,
    }));
    overall
        .changes
        .sort_by(|one, other| one.path.cmp(&other.path));
}

/// Gives the paths that `came_back` in each stretch the permission bits that they had before it. What
/// they have now can be other ones, since git tells no change of most bits.
fn correct_modes(
    history: &DiskHistory,
    came_back: &HashMap<SnapshotPair, BTreeSet<WorkspacePath>>,
    changes: &mut Changes,
) {
    let mut last_left: HashMap<WorkspacePath, AtPath> = HashMap::new();
    for stretch in &history.stretches {
        let Some(found) = changes.get_mut(&stretch.between) else {
            continue;
        };
        let back = came_back.get(&stretch.between);
        for change in &mut found.changes {
            let last = last_left.insert(change.path.clone(), change.after.clone());
            if let Some(last) = last
                && back.is_some_and(|back| back.contains(&change.path))
                && !differ(&last, &change.before)
            {
                change.before = last;
            }
        }
    }
}

/// Adds to the changes `found` in one stretch those in what its end no longer knew. `to_now` is
/// what changed from its beginning until now, of which `later` holds what came after it. What
/// changed in `changed_unknown` too stays untold, since nobody can tell the two apart.
///
/// Returns the paths that later came back to what they held before the stretch.
fn add_forgotten(
    found: &mut Difference,
    to_now: &Difference,
    later: &BTreeMap<WorkspacePath, Later>,
    changed_unknown: &NotKnown,
) -> BTreeSet<WorkspacePath> {
    let is_told = |path: &WorkspacePath| {
        found.untold.has_forgotten(path) && !to_now.untold.has_forgotten(path)
    };
    let mut more = Vec::new();
    for change in to_now.changes.iter().filter(|change| is_told(&change.path)) {
        let after = later.get(&change.path);
        let after = after.map_or(&change.after, |later| &later.next);
        more.push((&change.path, &change.before, after));
    }
    let since: BTreeSet<_> = to_now.changes.iter().map(|change| &change.path).collect();
    // These came back to what they were before the stretch.
    let back = later
        .iter()
        .filter(|(path, _)| !since.contains(path) && is_told(path));
    let back: Vec<_> = back
        .map(|(path, later)| (path, &later.now, &later.next))
        .collect();
    let came_back = back.iter().map(|(path, _, _)| (*path).clone()).collect();
    more.extend(back);
    let more = more
        .into_iter()
        .filter(|(_, before, after)| differ(before, after));
    let more: Vec<_> = more
        .map(|(path, before, after)| PathChange {
            path: path.clone(),
            before: before.clone(),
            after: after.clone(),
        })
        .collect();
    let forgotten: BTreeSet<_> = found.untold.places().cloned().collect();
    let was_forgotten = |place: &&WorkspacePath| {
        let holds_one = |path: &WorkspacePath| path == *place || path.is_in(place);
        found.untold.has_forgotten(place) || forgotten.iter().any(holds_one)
    };
    let places = changed_unknown.places().iter().filter(was_forgotten);
    let for_good = NotKnown::new(places, changed_unknown.known());
    found.untold = Untold {
        changed_unknown: found.untold.changed_unknown.or(&for_good),
        forgotten: to_now.untold.forgotten.clone(),
    };
    found.changes.extend(more);
    found
        .changes
        .sort_by(|one, other| one.path.cmp(&other.path));
    came_back
}

/// Whether git tells the two apart, which it does not for most permission bits.
fn differ(one: &AtPath, other: &AtPath) -> bool {
    let can_execute = |mode: &u32| mode & 0o100 != 0;
    match (one, other) {
        (
            AtPath::File { contents, mode },
            AtPath::File {
                contents: other,
                mode: other_mode,
            },
        ) => contents != other || can_execute(mode) != can_execute(other_mode),
        _ => one != other,
    }
}
