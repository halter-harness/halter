//! Reads what became of the checkboxes in a file that the user's message names.

use std::collections::{BTreeMap, BTreeSet};

use crate::checkbox_items::{CheckboxItem, checkbox_items, named_markdown};
use crate::checkpoint_store::difference::{AtPath, PathChange, SnapshotPair};
use crate::checkpoint_store::snapshot_note::SnapshotNote;
use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::grant::Mask;
use crate::rewind::differences::{FileContents, readable};
use crate::rewind::masked_names::masked_failure;
use crate::rewind::part_changes::PAIRS_OF_NOTES_AT_ONCE;
use crate::rewind_plan::PAIRS_AT_ONCE;
use crate::rewind_plan::not_covered::not_tracked;
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::session_checkpoints::CheckpointSetup;
use crate::steps::{Around, StepKind, Steps};
use crate::workspace_path::WorkspacePath;

/// The fewest items with a checkbox that make a file the list of the work.
const LEAST_ITEMS: usize = 2;

/// Where to look for the file with the checkboxes of a prompt, and the snapshots that tell what became
/// of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedFiles {
    /// The Markdown files that the message names.
    paths: Vec<WorkspacePath>,
    /// The snapshots before the first step that may have changed a file and after the last.
    ends: SnapshotPair,
    /// Those around each step that changed something and did not only move the work.
    around_steps: Vec<AroundStep>,
}

/// The snapshots around a step.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AroundStep {
    /// The place of the step in [`Steps::all`].
    step: usize,
    snapshots: SnapshotPair,
    /// Whether it used the edit tool, which writes one file.
    is_edit: bool,
}

/// The file with the checkboxes of a prompt and what became of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckboxFile {
    /// Its path in the workspace.
    pub path: String,
    /// Its items once the work was over.
    pub items: ItemsAtTheEnd,
    /// How many items fewer it had then than before the work.
    pub fewer: usize,
    /// The steps that changed this file and no other, by their places in [`Steps::all`].
    pub only_changed_by: BTreeSet<usize>,
}

/// The items with a checkbox in a file once the work was over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemsAtTheEnd {
    /// These.
    Read(Vec<ItemAtTheEnd>),
    /// None, since the file was gone.
    Gone,
    /// Nobody can tell, since the file was no text any more or no snapshot could take it.
    NotReadable,
}

/// An item with a checkbox once the work was over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemAtTheEnd {
    /// Its words.
    pub text: String,
    /// Whether it had a tick, and since when.
    pub tick: Tick,
}

/// Whether an item has a tick, and since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    /// It has none.
    Open,
    /// It had one before the work began.
    FromBefore,
    /// The step at this place in [`Steps::all`] set it.
    SetBy(usize),
    /// It got one while no step ran that could have set it. The user, another program or a command that
    /// Halter runs in the background did.
    SetOutside,
}

/// What ran the tests before an item got its tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestsAtTick {
    /// The step at this place in [`Steps::all`], with every change made.
    Ran(usize),
    /// None ran after the last change.
    NoneAfterTheChange,
}

/// The files to look at after the work that `steps` did on the prompt with this `message`. None when
/// the message names no Markdown file, no step could have changed one or a snapshot is missing.
#[must_use]
pub fn named_files(message: &str, steps: &Steps) -> Option<NamedFiles> {
    let paths = named_markdown(message, steps.workspace());
    let mut ends: Option<SnapshotPair> = None;
    let mut around_steps = Vec::new();
    for (at, step) in steps.all().iter().enumerate() {
        let around = match &step.around {
            Around::NotNeeded | Around::Before(_) => continue,
            Around::Both(around) => around,
            Around::Missing => return None,
        };
        let ends = ends.get_or_insert_with(|| around.clone());
        ends.after.clone_from(&around.after);
        // What comes back with `git stash pop` was ticked before it was put away.
        if around.before != around.after && !steps.only_moved_the_work(step) {
            around_steps.push(AroundStep {
                step: at,
                snapshots: around.clone(),
                is_edit: step.kind == StepKind::Edits,
            });
        }
    }
    Some(NamedFiles {
        ends: ends.filter(|_| !paths.is_empty())?,
        paths,
        around_steps,
    })
}

/// The last run of the tests before the step at `tick` of `steps` set a tick, or in that step itself.
/// A step among `only_changed_list` changed nothing but the file with the checkboxes, so the tests
/// before it still tell of the work.
///
/// # Panics
///
/// When `tick` is past the last step.
#[must_use]
pub fn tests_at_tick(
    steps: &Steps,
    tick: usize,
    only_changed_list: &BTreeSet<usize>,
) -> TestsAtTick {
    let ticked_in = steps.all()[tick].seq;
    let on_the_work = |at: &usize| !steps.only_moved_the_work(&steps.all()[*at]);
    let found = (0..=tick).rev().filter(on_the_work).find_map(|at| {
        let step = &steps.all()[at];
        // Tests in the background, or beside the tick, can still have been running.
        let was_known = step.has_ended_before(if at == tick { u64::MAX } else { ticked_in });
        if step.is_test_run() && was_known && !step.work_was_away {
            Some(TestsAtTick::Ran(at))
        } else {
            let changed_work = step.changed_a_file() && !only_changed_list.contains(&at);
            changed_work.then_some(TestsAtTick::NoneAfterTheChange)
        }
    });
    found.unwrap_or(TestsAtTick::NoneAfterTheChange)
}

/// What became of the checkboxes in the first of the files `named` that had two or more before the
/// work. None when none had, when the process has no checkpoint store and when the store no longer has
/// one of the snapshots.
///
/// It only reads the store, so it can run beside the session, and dropping the future stops it. A
/// credential that the session's `sandbox` hides is hidden in the path and in the items too.
pub async fn checkbox_file(
    named: &NamedFiles,
    checkpoints: &CheckpointSetup,
    sandbox: Option<&SessionSandbox>,
    clock: &impl Clock,
) -> Result<Option<CheckboxFile>, CheckpointFailure> {
    let Some(jobs) = checkpoints.jobs() else {
        return Ok(None);
    };
    let mask = sandbox.map_or_else(Mask::default, |sandbox| sandbox.mask().clone());
    let store = Store {
        jobs,
        mask: &mask,
        clock,
    };
    let read = store.read(named).await;
    read.map_err(|failure| masked_failure(failure, &mask))
}

/// The list that [`checkbox_file`] tells of as `jobs` have it from before the work: its path and the words
/// of its items that were open, with what `mask` knows hidden in both. None when no file named is one and
/// when no item was open.
pub(crate) async fn list_before(
    named: &NamedFiles,
    jobs: &StoreJobs,
    mask: &Mask,
    clock: &impl Clock,
) -> Result<Option<(String, Vec<String>)>, CheckpointFailure> {
    let found = Store { jobs, mask, clock }.find(named).await?;
    Ok(found.and_then(|found| {
        let open = words_of_the_open(found.items)?;
        Some((mask.text(&found.path.to_string()), open))
    }))
}

/// The words of those `items` that are not ticked, or none when all are.
fn words_of_the_open(items: Vec<CheckboxItem>) -> Option<Vec<String>> {
    let open = items.into_iter().filter(|item| !item.is_ticked);
    let open: Vec<String> = open.map(|item| item.text).collect();
    (!open.is_empty()).then_some(open)
}

/// A checkpoint store to read.
struct Store<'a, C> {
    jobs: &'a StoreJobs,
    mask: &'a Mask,
    clock: &'a C,
}

/// The list of the work in the snapshots at both ends of it.
struct FoundList {
    path: WorkspacePath,
    /// Its items before the work.
    items: Vec<CheckboxItem>,
    /// The id of what it held after the work, or none when the snapshot has no such file.
    at_end: Option<String>,
}

impl<C: Clock> Store<'_, C> {
    /// The first of the files `named` that had enough items before the work, or none when none had and
    /// when the store no longer has the snapshots.
    async fn find(&self, named: &NamedFiles) -> Result<Option<FoundList>, CheckpointFailure> {
        let SnapshotPair { before, after } = &named.ends;
        let paths = self.spellings(before, &named.paths).await?;
        let snapshots = [before.clone(), after.clone()];
        let held = self.jobs.contents_at(&snapshots, &paths, self.clock);
        let Ok([Some(at_start), Some(at_end)]) = <[_; 2]>::try_from(held.await?) else {
            return Ok(None);
        };
        let mut lists = self
            .items(at_start.iter().flatten().cloned().collect())
            .await?;
        let held = paths.into_iter().zip(at_start).zip(at_end);
        let mut found = held.filter_map(|((path, at_start), at_end)| {
            let items = lists.remove(&at_start?)?;
            (items.len() >= LEAST_ITEMS).then_some(FoundList {
                path,
                items,
                at_end,
            })
        });
        Ok(found.next())
    }

    async fn read(&self, named: &NamedFiles) -> Result<Option<CheckboxFile>, CheckpointFailure> {
        let Some(found) = self.find(named).await? else {
            return Ok(None);
        };
        let Some(changes) = self.changes(&found.path, &named.around_steps).await? else {
            return Ok(None);
        };
        let mut ids: BTreeSet<String> = found.at_end.iter().cloned().collect();
        for change in &changes.by_steps {
            ids.extend(change.ids.iter().flatten().cloned());
        }
        let lists = self.items(ids).await?;
        let (items, fewer) = match found.at_end.as_ref().and_then(|id| lists.get(id)) {
            Some(items) => {
                let ends = items.iter().map(|item| ItemAtTheEnd {
                    text: item.text.clone(),
                    tick: tick_of(item, &changes.by_steps, &lists, &found.items),
                });
                let fewer = found.items.len().saturating_sub(items.len());
                (ItemsAtTheEnd::Read(ends.collect()), fewer)
            }
            None if found.at_end.is_none() && self.is_gone(&found.path, &named.ends).await? => {
                (ItemsAtTheEnd::Gone, 0)
            }
            None => (ItemsAtTheEnd::NotReadable, 0),
        };
        Ok(Some(CheckboxFile {
            path: self.mask.text(&found.path.to_string()),
            items,
            fewer,
            only_changed_by: changes.only_changed_by,
        }))
    }

    /// Each of `paths`, followed by the same one in other letter case where `snapshot` has that, since the
    /// user may write "todo.md" for a file that is "TODO.md" on the disk.
    async fn spellings(
        &self,
        snapshot: &str,
        paths: &[WorkspacePath],
    ) -> Result<Vec<WorkspacePath>, CheckpointFailure> {
        let alike = self.jobs.names_alike(snapshot, paths, self.clock).await?;
        let spellings = paths.iter().zip(alike).flat_map(|(path, alike)| {
            let name = path.to_string().to_lowercase();
            // The store also gives names that only could be the same to some disk.
            let same = move |alike: &WorkspacePath| alike.to_string().to_lowercase() == name;
            [path.clone()]
                .into_iter()
                .chain(alike.into_iter().filter(same))
        });
        Ok(spellings.collect())
    }

    /// Whether the file at `path` went between the two snapshots of `ends`, and is not only left out of
    /// the later one.
    async fn is_gone(
        &self,
        path: &WorkspacePath,
        ends: &SnapshotPair,
    ) -> Result<bool, CheckpointFailure> {
        let pairs = std::slice::from_ref(ends);
        let compared = self.jobs.compare(pairs, self.clock).await?;
        let mut changes = compared
            .into_iter()
            .flatten()
            .flat_map(|found| found.changes);
        Ok(changes.any(|change| change.path == *path && change.after == AtPath::Nothing))
    }

    /// What `around_steps` say of the file at `path`, or none when the store no longer has one of them.
    async fn changes(
        &self,
        path: &WorkspacePath,
        around_steps: &[AroundStep],
    ) -> Result<Option<ListChanges>, CheckpointFailure> {
        let mut found = ListChanges::default();
        let mut may_have_changed_more = Vec::new();
        for some in around_steps.chunks(PAIRS_AT_ONCE) {
            let pairs: Vec<_> = some.iter().map(|around| around.snapshots.clone()).collect();
            let compared = self.jobs.compare(&pairs, self.clock).await?;
            for (around, difference) in some.iter().zip(compared) {
                let Some(difference) = difference else {
                    return Ok(None);
                };
                let is_list = |change: &&PathChange| change.path == *path;
                let Some(change) = difference.changes.iter().find(is_list) else {
                    continue;
                };
                found.by_steps.push(ListChange {
                    step: around.step,
                    ids: [&change.before, &change.after].map(contents_id),
                });
                if difference.changes.len() > 1 {
                    continue;
                }
                if around.is_edit {
                    found.only_changed_by.insert(around.step);
                } else if difference.untold.is_empty() {
                    may_have_changed_more.push(around);
                }
            }
        }
        let told = BTreeSet::from([path]);
        for some in may_have_changed_more.chunks(PAIRS_OF_NOTES_AT_ONCE) {
            let ids = some.iter().flat_map(|around| {
                let SnapshotPair { before, after } = &around.snapshots;
                [before.clone(), after.clone()]
            });
            let ids: Vec<String> = ids.collect();
            let notes = self.jobs.notes(&ids, self.clock).await?;
            for (around, notes) in some.iter().zip(notes.chunks(2)) {
                let [Some(before), Some(after)] = notes else {
                    return Ok(None);
                };
                if !leaves_out_a_change(before, after, &told) {
                    found.only_changed_by.insert(around.step);
                }
            }
        }
        Ok(Some(found))
    }

    /// The items with a checkbox in each of the stored contents `ids` that are text.
    async fn items(&self, ids: BTreeSet<String>) -> Result<Lists, CheckpointFailure> {
        let mut contents = self
            .jobs
            .read(ids.iter().cloned().collect(), self.clock)
            .await?;
        let mut items = BTreeMap::new();
        for id in ids {
            let bytes = contents.next(self.clock).await?;
            match bytes.map(|bytes| readable(bytes, self.mask)) {
                Some(FileContents::Text(text)) => {
                    items.insert(id, checkbox_items(&text));
                }
                Some(
                    FileContents::NotText { .. }
                    | FileContents::TooLong { .. }
                    | FileContents::Gone,
                )
                | None => {}
            }
        }
        Ok(items)
    }
}

/// The items with a checkbox in stored contents, by the ids of these.
type Lists = BTreeMap<String, Vec<CheckboxItem>>;

/// What the steps did to the file with the checkboxes.
#[derive(Default)]
struct ListChanges {
    by_steps: Vec<ListChange>,
    only_changed_by: BTreeSet<usize>,
}

/// What a step did to it.
struct ListChange {
    step: usize,
    /// The ids of what the file held before and after the step.
    ids: [Option<String>; 2],
}

fn contents_id(at: &AtPath) -> Option<String> {
    match at {
        AtPath::File { contents, .. } => Some(contents.clone()),
        AtPath::Link { .. } | AtPath::Repository | AtPath::Nothing | AtPath::NotCovered => None,
    }
}

/// Whether something else than what is `told` can have changed between the snapshots with the notes
/// `before` and `after` that they leave out.
fn leaves_out_a_change(
    before: &SnapshotNote,
    after: &SnapshotNote,
    told: &BTreeSet<&WorkspacePath>,
) -> bool {
    let found = not_tracked(before, after, &BTreeSet::new(), told);
    found.more_paths > 0
        || !found.changed_large_files.is_empty()
        || !found.unreadable_files.is_empty()
        || !found.nested_repositories.is_empty()
}

/// Since when `item` of the list at the end has a tick, by the `changes` of that list. At the start it was
/// `at_start`.
fn tick_of(
    item: &CheckboxItem,
    changes: &[ListChange],
    lists: &Lists,
    at_start: &[CheckboxItem],
) -> Tick {
    if !item.is_ticked {
        return Tick::Open;
    }
    let list = |id: &Option<String>| {
        let items = id.as_ref().and_then(|id| lists.get(id));
        items.map_or(&[][..], Vec::as_slice)
    };
    // The same item further back, which can have had other words.
    let mut ticked = item;
    for change in changes.iter().rev() {
        let [before, after] = change.ids.each_ref().map(list);
        let Some(at) = place_of(ticked, after).filter(|at| after[*at].is_ticked) else {
            continue;
        };
        match before_the_change(at, before, after) {
            Some(earlier) if earlier.is_ticked => ticked = earlier,
            Some(_) | None => return Tick::SetBy(change.step),
        }
    }
    match place_of(ticked, at_start) {
        Some(at) if at_start[at].is_ticked => Tick::FromBefore,
        Some(_) | None => Tick::SetOutside,
    }
}

/// Where `item` stands in `items`, or none when none has its words.
fn place_of(item: &CheckboxItem, items: &[CheckboxItem]) -> Option<usize> {
    let is_same = |it: &CheckboxItem| it.text == item.text && it.same_above == item.same_above;
    items.iter().position(is_same)
}

/// What the item at `at` of `after` was in `before`, the list one change earlier. An item with new words
/// is the one that lost its words at the same place, if one did. None when it is a new item.
fn before_the_change<'a>(
    at: usize,
    before: &'a [CheckboxItem],
    after: &[CheckboxItem],
) -> Option<&'a CheckboxItem> {
    if let Some(same) = place_of(&after[at], before) {
        return Some(&before[same]);
    }
    let above = after[..at].iter().rev();
    let new_above = above.take_while(|item| place_of(item, before).is_none());
    let new_above = new_above.count();
    let next = match (at - new_above).checked_sub(1) {
        Some(kept) => place_of(&after[kept], before)? + 1,
        None => 0,
    };
    let lost = before[next..].iter();
    let mut lost = lost.take_while(|item| place_of(item, after).is_none());
    lost.nth(new_above)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkpoint_store::not_known::NotKnown;
    use crate::checkpoint_store::snapshot_note::{FileModes, LeftOut, LeftOutReason};

    fn note(left_out: Option<LeftOutReason>, unnamed: u64) -> SnapshotNote {
        let left_out = left_out.map(|reason| LeftOut {
            path: WorkspacePath::new("data").unwrap(),
            reason,
        });
        SnapshotNote {
            left_out: left_out.into_iter().collect(),
            unnamed,
            not_known: NotKnown::default(),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes: FileModes::new(0o644),
            repository: None,
            outside_rules: None,
        }
    }

    #[test]
    fn anything_left_out_that_may_have_changed_is_a_change() {
        let too_big = |modified| LeftOutReason::TooBig {
            bytes: 12_000_000,
            modified,
        };
        let before_only = |reason| [note(Some(reason), 0), note(None, 0)];
        for (around, leaves_out) in [
            ([note(None, 0), note(None, 0)], false),
            (before_only(LeftOutReason::IgnoredFolder), false),
            (
                [note(Some(too_big(1)), 0), note(Some(too_big(1)), 0)],
                false,
            ),
            ([note(Some(too_big(1)), 0), note(Some(too_big(2)), 0)], true),
            (before_only(LeftOutReason::Unreadable), true),
            (before_only(LeftOutReason::NestedRepository), true),
            ([note(None, 0), note(None, 1)], true),
        ] {
            let [before, after] = &around;
            let found = leaves_out_a_change(before, after, &BTreeSet::new());
            assert_eq!(found, leaves_out, "{around:?}");
        }
    }

    #[test]
    fn an_item_with_new_words_is_the_one_that_stood_below_the_same_item_before() {
        let before = checkbox_items("- [ ] Plan\n- [ ] Write\n- [ ] Test\n- [ ] Ship\n");
        let after = checkbox_items("- [ ] Plan\n- [x] Write it\n- [x] Test it\n- [ ] Ship\n");
        let was = |at| before_the_change(at, &before, &after).map(|item| item.text.as_str());
        assert_eq!([0, 1, 2].map(was), ["Plan", "Write", "Test"].map(Some));
        let longer = checkbox_items("- [ ] Plan\n- [ ] Ask\n- [ ] Write\n");
        assert_eq!(before_the_change(1, &before, &longer), None);
    }

    #[test]
    fn a_title_is_told_only_the_items_that_were_open() {
        let open = |text| words_of_the_open(checkbox_items(text));
        let some_open = open("- [x] Plan it\n- [ ] Write it\n- [X] Ask\n- [ ] Ship it\n");
        assert_eq!(some_open.unwrap(), ["Write it", "Ship it"]);
        assert_eq!(open("- [x] Plan it\n- [x] Write it\n"), None);
    }
}
