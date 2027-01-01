//! Reads which files one part of the work changed, how many lines of each, and what they held.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use similar::{DiffTag, TextDiff};

use crate::checkpoint_store::difference::{Difference, PathChange, SnapshotPair};
use crate::checkpoint_store::snapshot_note::SnapshotNote;
use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::grant::Mask;
use crate::parts::{PartEdit, PartSnapshots};
use crate::rewind::differences::{FileDifference, differences_at};
use crate::rewind::masked_names::masked_failure;
use crate::rewind::work_diff::{MOST_COMPARED_LINES, compared_lines, text_of};
use crate::rewind_plan::not_covered::not_tracked;
use crate::rewind_plan::{PAIRS_AT_ONCE, PathToRestore, stored};
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::session_checkpoints::CheckpointSetup;
use crate::workspace_path::WorkspacePath;

/// How many pairs of snapshots one job reads the notes of. Each note names every file that its snapshot
/// leaves out.
pub(super) const PAIRS_OF_NOTES_AT_ONCE: usize = 10;

/// The files that a part of the work changed, from its first step to its last.
///
/// A file that is again as it was is not in it, and neither is one that only someone else changed
/// between two steps, a background job included. What the project ignores, such as a cache, is left
/// out unless the edit tool wrote it. A file over the size limit of the snapshots is in it whenever a
/// step changed it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartChanges {
    /// The first of the files, sorted by path.
    pub files: Vec<ChangedFile>,
    /// How many more there are.
    pub more: u64,
    /// Whether another file can have changed that no snapshot covers, as in a folder with a repository
    /// of its own. What the project ignores does not count.
    pub may_be_more: bool,
}

/// A file that a part of the work changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    /// Its path in the workspace. One outside it has the path that the edit tool was given.
    pub path: String,
    /// How many of its lines changed, or none when that can't be told, as for a picture, a very long
    /// file or one that no snapshot covers.
    pub lines: Option<ChangedLines>,
}

/// How many lines of a file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangedLines {
    /// The lines that are new.
    pub added: usize,
    /// The lines that are gone.
    pub removed: usize,
}

/// The files that a part of the work changed, with what they held before and after it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartDifferences {
    /// Which they are.
    pub changes: PartChanges,
    /// What those held that the store can tell of, sorted by path. `then` is before the part and `now`
    /// after it.
    pub held: Vec<FileDifference>,
}

/// What the part of the work with these `snapshots` changed. None when the process has no checkpoint
/// store, or the store no longer has one of them.
///
/// It only reads the store, so it can run beside the session, and dropping the future stops it. A
/// credential that the session's `sandbox` hides is hidden in the paths too.
pub async fn part_changes(
    snapshots: &PartSnapshots,
    checkpoints: &CheckpointSetup,
    sandbox: Option<&SessionSandbox>,
    clock: &impl Clock,
) -> Result<Option<PartChanges>, CheckpointFailure> {
    let mask = sandbox.map_or_else(Mask::default, |sandbox| sandbox.mask().clone());
    // Only the number of lines leaves here, so nothing in them has to be hidden.
    let masks = Masks {
        paths: &mask,
        texts: &Mask::default(),
    };
    masked_differences(snapshots, checkpoints.jobs(), masks, clock)
        .await
        .map(|read| read.map(|read| read.changes))
        .map_err(|failure| masked_failure(failure, &mask))
}

/// The same as [`part_changes`], with what the files held. A credential is hidden in that too.
pub async fn part_differences(
    snapshots: &PartSnapshots,
    checkpoints: &CheckpointSetup,
    sandbox: Option<&SessionSandbox>,
    clock: &impl Clock,
) -> Result<Option<PartDifferences>, CheckpointFailure> {
    let mask = sandbox.map_or_else(Mask::default, |sandbox| sandbox.mask().clone());
    let masks = Masks {
        paths: &mask,
        texts: &mask,
    };
    masked_differences(snapshots, checkpoints.jobs(), masks, clock)
        .await
        .map_err(|failure| masked_failure(failure, &mask))
}

/// What hides the credentials.
#[derive(Clone, Copy)]
struct Masks<'a> {
    /// Those in the paths of the files.
    paths: &'a Mask,
    /// Those in what the files hold.
    texts: &'a Mask,
}

async fn masked_differences(
    snapshots: &PartSnapshots,
    jobs: Option<&StoreJobs>,
    masks: Masks<'_>,
    clock: &impl Clock,
) -> Result<Option<PartDifferences>, CheckpointFailure> {
    let mut read = PartDifferences::default();
    let needs_the_store = snapshots.has_other_steps || !snapshots.around_steps.is_empty();
    let mut unseen: BTreeSet<String> = BTreeSet::new();
    if let Some(ends) = snapshots.ends.as_ref().filter(|_| needs_the_store) {
        let Some(jobs) = jobs else {
            return Ok(None);
        };
        let Some(compared) = compared(ends, &snapshots.around_steps, jobs, clock).await? else {
            return Ok(None);
        };
        let edited = compared.edited(&snapshots.edits);
        read = differences_between(&compared, &edited.seen, jobs, masks.texts, clock).await?;
        read.changes.may_be_more |= compared.leaves_out_more && snapshots.has_other_steps;
        unseen = edited.unseen;
    } else {
        unseen.extend(snapshots.edits.iter().map(|edit| edit.path.clone()));
    }
    let changes = &mut read.changes;
    let listed: BTreeSet<_> = changes.files.iter().map(|file| file.path.clone()).collect();
    let unseen = unseen.into_iter().filter(|path| !listed.contains(path));
    changes
        .files
        .extend(unseen.map(|path| ChangedFile { path, lines: None }));
    for file in &mut changes.files {
        file.path = masks.paths.text(&file.path);
    }
    changes.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Some(read))
}

/// What differs between the ends of a part, and what its steps changed.
struct Compared {
    ends: Difference,
    /// The paths that each step changed.
    by_steps: Vec<BTreeSet<WorkspacePath>>,
    /// The files over the size limit that a step changed.
    large: BTreeSet<WorkspacePath>,
    /// Whether the snapshots leave out something else that the project does not ignore.
    leaves_out_more: bool,
    /// Whether something can have changed in a place that a snapshot did not know.
    has_untold: bool,
}

/// The files that the edit tool wrote.
struct Edited {
    /// Those that a snapshot covers.
    seen: BTreeSet<WorkspacePath>,
    /// The paths of the others.
    unseen: BTreeSet<String>,
}

impl Compared {
    /// What differs between the `ends`, with no step so far.
    fn of_the_ends(ends: Difference) -> Compared {
        Compared {
            has_untold: !ends.untold.is_empty(),
            ends,
            by_steps: Vec::new(),
            large: BTreeSet::new(),
            leaves_out_more: false,
        }
    }

    /// Adds what the next step changed.
    fn add_step(&mut self, difference: Difference) {
        self.has_untold |= !difference.untold.is_empty();
        let paths = difference.changes.into_iter().map(|change| change.path);
        self.by_steps.push(paths.collect());
    }

    /// Adds what the snapshots `before` and `after` the step at `step` leave out. Those around no step
    /// are the ends, between which anyone can have changed a large file.
    fn add_left_out(&mut self, step: Option<usize>, before: &SnapshotNote, after: &SnapshotNote) {
        let told = step.map(|step| self.by_steps[step].iter().collect());
        let nothing = BTreeSet::new();
        let found = not_tracked(before, after, &nothing, &told.unwrap_or_default());
        if step.is_some() {
            let large = found.changed_large_files.iter();
            let large = large.filter_map(|path| WorkspacePath::new(path.as_str()));
            self.large.extend(large);
        }
        self.leaves_out_more |= found.more_paths > 0
            || !found.unreadable_files.is_empty()
            || !found.nested_repositories.is_empty();
    }

    /// The files that `edits` wrote. The path of an edit can be a link, and then the one file that
    /// changed around it is the one it wrote.
    fn edited(&self, edits: &[PartEdit]) -> Edited {
        let (mut seen, mut unseen) = (BTreeSet::new(), BTreeSet::new());
        for edit in edits {
            let changed = edit.around.map(|at| &self.by_steps[at]);
            let changed = changed.into_iter().flatten().collect::<Vec<_>>();
            let is_inside = Path::new(&edit.path).is_relative();
            let same = changed.iter().find(|path| path.to_string() == edit.path);
            match (same, changed.as_slice()) {
                (Some(path), _) => seen.extend([WorkspacePath::clone(path)]),
                (None, [path]) if is_inside => seen.extend([WorkspacePath::clone(path)]),
                (None, _) => unseen.extend([edit.path.clone()]),
            }
        }
        for path in self.by_steps.iter().flatten() {
            if unseen.remove(&path.to_string()) {
                seen.insert(path.clone());
            }
        }
        Edited { seen, unseen }
    }
}

/// Compares the `ends` of a part and the snapshots around each of its steps. None when the store no
/// longer has one of them.
async fn compared(
    ends: &SnapshotPair,
    around_steps: &[SnapshotPair],
    jobs: &StoreJobs,
    clock: &impl Clock,
) -> Result<Option<Compared>, CheckpointFailure> {
    let Some(Some(between)) = jobs.compare(std::slice::from_ref(ends), clock).await?.pop() else {
        return Ok(None);
    };
    let mut compared = Compared::of_the_ends(between);
    for some in around_steps.chunks(PAIRS_AT_ONCE) {
        for difference in jobs.compare(some, clock).await? {
            let Some(difference) = difference else {
                return Ok(None);
            };
            compared.add_step(difference);
        }
    }
    // Two snapshots can be the same though a folder that both leave out changed, so the ends are read
    // even when no step's differ.
    let steps = around_steps.iter().enumerate();
    let steps = steps.map(|(step, around)| (Some(step), around));
    let pairs: Vec<_> = steps.chain([(None, ends)]).collect();
    for some in pairs.chunks(PAIRS_OF_NOTES_AT_ONCE) {
        let ids = some
            .iter()
            .flat_map(|(_, pair)| [&pair.before, &pair.after]);
        let ids: Vec<String> = ids.cloned().collect();
        let notes = jobs.notes(&ids, clock).await?;
        for ((step, _), notes) in some.iter().zip(notes.chunks(2)) {
            let [Some(before), Some(after)] = notes else {
                return Ok(None);
            };
            compared.add_left_out(*step, before, after);
        }
    }
    Ok(Some(compared))
}

/// The changes that `compared` shows, with what `mask` knows hidden in what the files held. Those in
/// ignored files count only for the `edited` ones.
async fn differences_between(
    compared: &Compared,
    edited: &BTreeSet<WorkspacePath>,
    jobs: &StoreJobs,
    mask: &Mask,
    clock: &impl Clock,
) -> Result<PartDifferences, CheckpointFailure> {
    let by_steps: BTreeSet<&WorkspacePath> = compared.by_steps.iter().flatten().collect();
    let changed = compared.ends.changes.iter();
    let changed = changed.filter(|change| by_steps.contains(&change.path));
    let mut changed: BTreeMap<&WorkspacePath, Option<&PathChange>> =
        changed.map(|change| (&change.path, Some(change))).collect();
    for path in &compared.large {
        changed.entry(path).or_insert(None);
    }
    let paths: Vec<WorkspacePath> = changed.keys().copied().cloned().collect();
    let ignored = if paths.is_empty() {
        Vec::new()
    } else {
        jobs.are_ignored(&paths, clock).await?
    };
    let (mut readable, mut files) = (Vec::new(), Vec::new());
    for ((path, change), is_ignored) in changed.into_iter().zip(ignored) {
        if is_ignored && !edited.contains(path) {
            continue;
        }
        let held = change.map(|change| (stored(&change.before), stored(&change.after)));
        if let Some((Ok(then), Ok(now))) = held {
            readable.push(PathToRestore {
                path: path.clone(),
                now,
                then,
                stays: Vec::new(),
                beside_jobs: Vec::new(),
            });
        } else {
            files.push(ChangedFile {
                path: path.to_string(),
                lines: None,
            });
        }
    }
    // The lines are counted before anything is hidden, since a line can look the same once its credential is.
    let read = differences_at(&readable, jobs, &Mask::default(), clock).await?;
    let mut held = Vec::new();
    for file in read.files {
        // Comparing large files takes a while, and the session goes on between them.
        tokio::task::yield_now().await;
        let lines = changed_lines(&file);
        let file = file.hidden_by(mask);
        files.push(ChangedFile {
            path: file.path.clone(),
            lines,
        });
        held.push(file);
    }
    Ok(PartDifferences {
        changes: PartChanges {
            files,
            more: read.more,
            may_be_more: compared.has_untold,
        },
        held,
    })
}

/// How many lines of `file` changed, or none when it is no text or comparing it takes too long.
fn changed_lines(file: &FileDifference) -> Option<ChangedLines> {
    let (then, now) = (text_of(file.then.as_ref())?, text_of(file.now.as_ref())?);
    if compared_lines(then, now) > MOST_COMPARED_LINES {
        return None;
    }
    let diff = TextDiff::from_lines(then, now);
    let changed = diff.ops().iter().filter(|op| op.tag() != DiffTag::Equal);
    let none = ChangedLines {
        added: 0,
        removed: 0,
    };
    Some(changed.fold(none, |lines, op| ChangedLines {
        added: lines.added + op.new_range().len(),
        removed: lines.removed + op.old_range().len(),
    }))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;

    use super::*;
    use crate::checkpoint_store::difference::{AtPath, Untold};
    use crate::checkpoint_store::not_known::NotKnown;
    use crate::checkpoint_store::serve_job::StorePaths;
    use crate::checkpoint_store::snapshot_note::{FileModes, LeftOut, LeftOutReason};
    use crate::checkpoint_store::store_jobs::StorePlace;
    use crate::clock::ManualClock;
    use crate::grant::mask_for;
    use crate::rewind::differences::{FileContents, HeldFile};

    fn held(text: &str) -> HeldFile {
        HeldFile::File {
            mode: 0o644,
            contents: FileContents::Text(text.to_owned()),
        }
    }

    fn lines(then: Option<HeldFile>, now: Option<HeldFile>) -> Option<(usize, usize)> {
        let path = "dates.py".to_owned();
        let lines = changed_lines(&FileDifference { path, now, then })?;
        Some((lines.added, lines.removed))
    }

    #[test]
    fn the_changed_lines_of_a_text_are_counted() {
        let (old, new) = (held("a\nb\nc\n"), held("a\nB\nC\nc\n"));
        assert_eq!(lines(Some(old), Some(new)), Some((2, 1)));
        assert_eq!(lines(None, Some(held("a\nb\n"))), Some((2, 0)));
        assert_eq!(lines(Some(held("a\nb\n")), None), Some((0, 2)));
        let picture = HeldFile::File {
            mode: 0o644,
            contents: FileContents::NotText { bytes: 10 },
        };
        assert_eq!(lines(Some(picture), Some(held("a\n"))), None);
    }

    #[test]
    fn no_lines_are_counted_where_comparing_them_would_take_seconds() {
        let many = |start: &str, lines: usize| {
            let lines = (0..lines).map(|line| format!("{start} {line}\n"));
            Some(held(&lines.collect::<String>()))
        };
        let half = MOST_COMPARED_LINES / 2;
        assert_eq!(lines(many("a", half), many("b", half)), Some((half, half)));
        assert_eq!(lines(many("a", half + 1), many("b", half)), None);
    }

    #[test]
    fn a_place_that_one_snapshot_did_not_know_can_hold_more_changes() {
        let path = WorkspacePath::new("src").unwrap();
        let unknown = NotKnown::new([&path], []);
        let known = NotKnown::default();
        let told = Difference::default;
        let untold = || Difference {
            untold: Untold::new(unknown.clone(), &known, &known),
            ..Difference::default()
        };
        for (ends, steps, has_untold) in [
            (told(), vec![told()], false),
            (untold(), vec![told()], true),
            (told(), vec![untold(), told()], true),
            (told(), vec![told(), untold()], true),
        ] {
            let mut compared = Compared::of_the_ends(ends);
            for step in steps {
                compared.add_step(step);
            }
            assert_eq!(compared.has_untold, has_untold);
        }
    }

    #[test]
    fn what_a_snapshot_leaves_out_for_any_other_reason_than_an_ignore_rule_can_hold_more_changes() {
        let note = |left_out: &[LeftOutReason], unnamed| SnapshotNote {
            left_out: left_out
                .iter()
                .map(|reason| LeftOut {
                    path: WorkspacePath::new("vendor").unwrap(),
                    reason: reason.clone(),
                })
                .collect(),
            unnamed,
            not_known: NotKnown::default(),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes: FileModes::new(0o644),
            repository: None,
            outside_rules: None,
        };
        for (left_out, leaves_out_more) in [
            (note(&[], 0), false),
            (note(&[LeftOutReason::IgnoredFolder], 0), false),
            (note(&[LeftOutReason::Hidden], 0), false),
            (note(&[LeftOutReason::Unreadable], 0), true),
            (note(&[LeftOutReason::NestedRepository], 0), true),
            (note(&[], 1), true),
        ] {
            let mut compared = Compared::of_the_ends(Difference::default());
            compared.add_left_out(None, &left_out, &left_out);
            compared.add_left_out(None, &note(&[], 0), &note(&[], 0));
            assert_eq!(compared.leaves_out_more, leaves_out_more, "{left_out:?}");
        }
    }

    #[tokio::test]
    async fn a_line_where_only_a_credential_changed_is_counted_and_told_without_it() {
        let token = OsString::from("example/secret-value");
        let names = ["CI_TOKEN".to_owned()];
        let mask = mask_for(&names, &[(OsString::from("CI_TOKEN"), token)]);
        let store = std::env::temp_dir().join(format!("halter-part-{}", std::process::id()));
        fs::create_dir_all(&store).unwrap();
        let answer = ["example%2Fsecret-value\n", "example/secret-value\n"]
            .map(|text| format!("{{\"bytes\":{}}}\n{text}", text.len()));
        fs::write(store.join("contents"), answer.concat()).unwrap();
        let stand_in = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/stored_contents_stand_in.sh");
        let paths = StorePaths {
            git: "/nowhere/git".into(),
            store: store.clone(),
            workspace: "/nowhere/workspace".into(),
        };
        let jobs = StoreJobs::new(StorePlace::Outside(stand_in), paths);
        let path = WorkspacePath::new("settings.ini").unwrap();
        let file = |digit: &str| AtPath::File {
            contents: digit.repeat(40),
            mode: 0o644,
        };
        let change = Difference {
            changes: vec![PathChange {
                path: path.clone(),
                before: file("1"),
                after: file("2"),
            }],
            ..Difference::default()
        };
        let mut compared = Compared::of_the_ends(change.clone());
        compared.add_step(change);
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());

        let read = differences_between(&compared, &BTreeSet::new(), &jobs, &mask, &clock).await;

        fs::remove_dir_all(&store).unwrap();
        let read = read.unwrap();
        let counted = read.changes.files[0].lines;
        assert_eq!(
            counted,
            Some(ChangedLines {
                added: 1,
                removed: 1
            })
        );
        assert_eq!(text_of(read.held[0].then.as_ref()), Some("[CI_TOKEN]\n"));
        assert_eq!(text_of(read.held[0].now.as_ref()), Some("[CI_TOKEN]\n"));
    }

    #[tokio::test]
    async fn a_file_that_no_snapshot_covers_is_named_without_what_is_secret_in_its_path() {
        let names = ["CI_TOKEN".to_owned()];
        let token = OsString::from("example-secret-value");
        let mask = mask_for(&names, &[(OsString::from("CI_TOKEN"), token)]);
        let snapshots = PartSnapshots {
            edits: vec![PartEdit {
                path: "/tmp/example-secret-value.txt".to_owned(),
                around: None,
            }],
            ..PartSnapshots::default()
        };
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
        let masks = Masks {
            paths: &mask,
            texts: &mask,
        };
        let read = masked_differences(&snapshots, None, masks, &clock).await;
        let files = read.unwrap().unwrap().changes.files;
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "/tmp/[CI_TOKEN].txt");
        assert_eq!(files[0].lines, None);
    }
}
