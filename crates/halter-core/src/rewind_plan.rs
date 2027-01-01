//! Works out which files a rewind puts back, from the record and the checkpoint store. It
//! changes nothing.
//!
//! A rewind takes back what Halter's calls changed after its target and nothing else. The
//! snapshots around each call tell the two apart: what differs across a call is the call's, and
//! what differs between two calls is someone else's. While a background job ran, a change between
//! two calls may be the job's or anyone else's, so it is put back only when that is asked for.

mod disk_history;
mod later_known;
pub(crate) mod not_covered;
pub mod other_calls;

pub(crate) use disk_history::{ends_inside_a_change, latest_snapshot, snapshot_at_the_start};

use std::collections::{BTreeSet, HashMap, HashSet};
use std::iter::successors;

use crate::checkpoint_store::difference::{AtPath, Difference, PathChange, SnapshotPair};
use crate::checkpoint_store::not_known::NotKnown;
use crate::checkpoint_store::snapshot_note::SnapshotNote;
use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::event::Line;
use crate::receipt::{
    FilesUntouched, LeftAloneReason, NotTracked, RepositoryChange, RestoreAction, RestoredPath,
};
use crate::rewind_plan::disk_history::{DiskHistory, Span, Stretch, Whose};
use crate::rewind_plan::later_known::{add_what_later_ones_know, pairs_to_now};
use crate::rewind_plan::not_covered::{not_tracked, repository_change};
use crate::rewind_plan::other_calls::{OtherCall, OtherChanges};
use crate::workspace_path::WorkspacePath;

/// What a rewind is to take back.
#[derive(Debug, Clone, Copy)]
pub struct RewindRequest<'a> {
    /// The session's record, up to where the rewind begins.
    pub lines: &'a [Line],
    /// The `seq` of the line to go back to.
    pub target: u64,
    /// The snapshot of the workspace as it is now.
    pub now: &'a str,
    /// Which changes to put back that may not be the session's.
    pub include: Include,
}

/// Which changes a rewind puts back besides those that are the session's for certain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Include {
    /// What changed while a command was cut off.
    pub interrupted: bool,
    /// What changed between two calls while a background job ran.
    pub job_changes: bool,
}

/// What a rewind will do to the files, and what it will not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RewindPlan {
    /// The paths to put back, sorted by path.
    pub restore: Vec<PathToRestore>,
    /// The folders that held nothing at the target and that the rewind may leave empty, the
    /// deeper ones first.
    pub emptied_folders: Vec<WorkspacePath>,
    /// The paths Halter changed that stay as they are, sorted by path.
    pub left_alone: Vec<(WorkspacePath, LeftAloneReason)>,
    /// What no snapshot covers. The folders outside the workspace are not in it.
    pub not_tracked: NotTracked,
    /// How the user's own repository moved since the target, or none when it did not.
    pub repository: Option<RepositoryChange>,
    /// How many calls since the target ran without a snapshot on both sides. What they changed
    /// counts as someone else's.
    pub calls_without_checkpoint: u32,
}

/// One path to put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathToRestore {
    /// The path.
    pub path: WorkspacePath,
    /// What is there now, or none when nothing is.
    pub now: Option<Stored>,
    /// What was there at the target, or none when nothing was.
    pub then: Option<Stored>,
    /// Paths that have to stay and that the disk may take for this one, when it is to be
    /// removed.
    pub stays: Vec<WorkspacePath>,
    /// The background jobs that ran while it changed, by number.
    pub beside_jobs: Vec<u32>,
}

impl PathToRestore {
    /// The path's entry in the receipt, once it is put back.
    pub fn put_back(&self) -> RestoredPath {
        RestoredPath {
            path: self.path.to_string(),
            action: match (&self.now, &self.then) {
                (_, None) => RestoreAction::Removed,
                (None, Some(_)) => RestoreAction::BroughtBack,
                (Some(_), Some(_)) => RestoreAction::ContentsPutBack,
            },
            beside_jobs: self.beside_jobs.clone(),
        }
    }
}

/// A file or a link as the store holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stored {
    /// A file.
    File {
        /// The id of its contents in the store.
        contents: String,
        /// Its permission bits.
        mode: u32,
    },
    /// A symbolic link.
    Link {
        /// The id of its target in the store.
        target: String,
    },
}

/// Works out what the rewind in `request` does to the files, with the snapshots in the store of
/// `jobs`. `others` are the calls that other sessions made in the workspace since the target.
///
/// - A path is put back when only the session's calls and rewinds changed it since the target,
///   and every snapshot on the way covers it. It gets what the first snapshot after the target
///   holds, so what the user changed before the next call stays.
/// - A path the session changed is left alone, with the reason, when anyone else changed it
///   too, when a snapshot on the way does not cover it, and when it changed while a command was
///   cut off, unless the request includes those.
/// - A path that changed between two calls while a background job of the session ran is left alone
///   too, unless the request includes those. Then it counts as one that the session changed.
/// - A path that only others changed is in neither list.
/// - What a snapshot did not know yet was as the next one that knew it finds it, unless it changed
///   in between. A path that did is left alone, since nobody can tell what was there or who changed
///   it. So is a new file that a command may have moved from such a place.
///
/// What another session changed can be unknown, since its call was cut off or a snapshot of it is
/// missing. Everything that changed in a call of this session beside it is then left alone too.
///
/// Fails when the store no longer has a snapshot of this session it needs, or can't be read. No
/// part of the plan can then be trusted, so no file may be touched.
pub async fn plan_rewind(
    request: &RewindRequest<'_>,
    others: &[OtherCall],
    jobs: &StoreJobs,
    clock: &impl Clock,
) -> Result<RewindPlan, FilesUntouched> {
    let history = DiskHistory::since(request.lines, request.target, request.now);
    let changes = compare_all(&history, others, jobs, clock).await?;
    let mut plan = sort_out(&history, others, &changes, request.include);

    let removed: Vec<WorkspacePath> = plan
        .restore
        .iter()
        .filter(|path| path.then.is_none())
        .map(|path| path.path.clone())
        .collect();
    if !removed.is_empty() {
        let alike = jobs.names_alike(request.now, &removed, clock).await;
        let mut alike = alike.map_err(store_failed)?.into_iter();
        for path in plan.restore.iter_mut().filter(|path| path.then.is_none()) {
            path.stays = alike.next().unwrap_or_default();
        }
    }

    let ends = Ends::of(&history, jobs, clock).await?;
    let restored = plan.restore.iter().map(|path| &path.path);
    let told = restored.chain(plan.left_alone.iter().map(|(path, _)| path));
    (plan.not_tracked, plan.repository) =
        ends.not_covered(&untold_places(&history, &changes), &told.collect());
    Ok(plan)
}

/// What the first and the last snapshot of a history say of themselves.
struct Ends {
    /// The note of the first one. What it did not know is told as the first later one that knew it
    /// does.
    then: SnapshotNote,
    now: SnapshotNote,
}

impl Ends {
    async fn of(
        history: &DiskHistory,
        jobs: &StoreJobs,
        clock: &impl Clock,
    ) -> Result<Ends, FilesUntouched> {
        let pair = &history.overall;
        let ids = [pair.before.clone(), pair.after.clone()];
        let mut notes = jobs.notes(&ids, clock).await.map_err(store_failed)?;
        let (Some(Some(now)), Some(Some(mut then))) = (notes.pop(), notes.pop()) else {
            return Err(FilesUntouched::SnapshotGone);
        };
        let later = history
            .stretches
            .iter()
            .map(|stretch| &stretch.between.after);
        let later: Vec<String> = later.cloned().collect();
        let mut later = later.chunks(NOTES_AT_ONCE);
        while !then.not_known.is_empty()
            && let Some(ids) = later.next()
        {
            let notes = jobs.notes(ids, clock).await.map_err(store_failed)?;
            for note in notes.into_iter().flatten() {
                then.learn(note);
            }
        }
        Ok(Ends { then, now })
    }

    /// What the two don't cover and the `untold` places, without the paths that are `told` of
    /// elsewhere, and how the user's repository moved between the two.
    fn not_covered(
        &self,
        untold: &BTreeSet<&WorkspacePath>,
        told: &BTreeSet<&WorkspacePath>,
    ) -> (NotTracked, Option<RepositoryChange>) {
        let (then, now) = (&self.then, &self.now);
        let repository = repository_change(then.repository.as_ref(), now.repository.as_ref());
        (not_tracked(then, now, untold, told), repository)
    }
}

/// How many notes one job reads. Each names every file that its snapshot leaves out.
const NOTES_AT_ONCE: usize = 20;

/// Where a call or a rewind of the session can have changed something without anyone knowing.
fn untold_places<'a>(history: &DiskHistory, changes: &'a Changes) -> BTreeSet<&'a WorkspacePath> {
    let found = own_stretches(history).filter_map(|stretch| changes.get(&stretch.between));
    found.flat_map(|found| found.untold.places()).collect()
}

/// How many pairs of snapshots one job compares, so that a session of thousands of calls stays
/// within a job's time limit.
pub(crate) const PAIRS_AT_ONCE: usize = 200;

fn store_failed(failure: CheckpointFailure) -> FilesUntouched {
    FilesUntouched::StoreFailed { failure }
}

/// The paths that a session's calls and rewinds changed, as its snapshots tell.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangedBySession {
    /// The paths that the session's last snapshot holds other than its first one after the
    /// line, sorted by path. Someone else may have changed them too.
    pub(crate) paths: Vec<WorkspacePath>,
    /// Those that changed between two calls while a background job ran, so a job or anyone else
    /// changed them, sorted by path. None of them is in `paths`.
    pub(crate) beside_jobs: Vec<WorkspacePath>,
    /// How many calls ran without a snapshot on both sides, so their changes are not in `paths`.
    pub(crate) calls_without_checkpoint: u32,
    /// What the snapshots don't cover. The folders outside the workspace are not in it.
    pub(crate) not_tracked: NotTracked,
    /// How the user's own repository moved, or none when it did not.
    pub(crate) repository: Option<RepositoryChange>,
    /// Whether the last two are empty because the snapshots could not tell them.
    pub(crate) not_covered_unread: bool,
}

/// Works out which paths the session of `lines` changed after the line `target`, from the
/// snapshots its record names. It takes none of its own, and fails when the record names none.
pub(crate) async fn changed_by_session(
    lines: &[Line],
    target: u64,
    jobs: &StoreJobs,
    clock: &impl Clock,
) -> Result<ChangedBySession, FilesUntouched> {
    let latest = latest_snapshot(lines, target).ok_or(FilesUntouched::SnapshotGone)?;
    let history = DiskHistory::since(lines, target, latest);
    let changes = compare_all(&history, &[], jobs, clock).await?;
    let include = Include {
        interrupted: true,
        job_changes: false,
    };
    let mut plan = sort_out(&history, &[], &changes, include);
    let beside = plan.left_alone.extract_if(.., |(_, reason)| {
        matches!(reason, LeftAloneReason::ChangedBesideJobs { .. })
    });
    let beside_jobs: Vec<WorkspacePath> = beside.map(|(path, _)| path).collect();
    let put_back = plan.restore.into_iter().map(|path| path.path);
    let left = plan.left_alone.into_iter().map(|(path, _)| path);
    let mut paths: Vec<WorkspacePath> = put_back.chain(left).collect();
    paths.sort();
    let told = paths.iter().chain(&beside_jobs).collect();
    // The paths are worth telling without what the snapshots don't cover.
    let untold = untold_places(&history, &changes);
    let ends = Ends::of(&history, jobs, clock).await;
    let not_covered = ends.map(|ends| ends.not_covered(&untold, &told));
    let not_covered_unread = not_covered.is_err();
    let (not_tracked, repository) = not_covered.unwrap_or_default();
    Ok(ChangedBySession {
        paths,
        beside_jobs,
        not_tracked,
        repository,
        not_covered_unread,
        calls_without_checkpoint: plan.calls_without_checkpoint,
    })
}

/// The paths that changed during the calls, jobs and rewinds of the session of `lines` after the
/// line `target`, as far as its snapshots tell, sorted. One that changed back is among them. Fails
/// when the record names no snapshot and when the store can't be read.
pub(crate) async fn touched_by_session(
    lines: &[Line],
    target: u64,
    jobs: &StoreJobs,
    clock: &impl Clock,
) -> Result<Vec<WorkspacePath>, FilesUntouched> {
    let latest =
        disk_history::latest_snapshot(lines, target).ok_or(FilesUntouched::SnapshotGone)?;
    let history = DiskHistory::since(lines, target, latest);
    let own: Vec<SnapshotPair> = own_stretches(&history)
        .map(|stretch| stretch.between.clone())
        .collect();
    let mut changes = Changes::new();
    compare_more(&mut changes, &own, jobs, clock).await?;
    let paths = changes.into_values().flat_map(|found| found.changes);
    let paths: BTreeSet<_> = paths.map(|change| change.path).collect();
    Ok(paths.into_iter().collect())
}

/// The stretches in which a call, a job or a rewind of the session ran.
fn own_stretches(history: &DiskHistory) -> impl Iterator<Item = &Stretch> {
    let stretches = history.stretches.iter();
    stretches.filter(|stretch| match stretch.whose {
        Whose::Session(_) | Whose::Rewind(_) | Whose::CutOff(_) | Whose::BesideJobs(_) => true,
        Whose::Others => false,
    })
}

/// Compares every pair the rule needs. A pair of another session that the store no longer has is
/// left out, and one of the session's own makes it fail.
async fn compare_all(
    history: &DiskHistory,
    others: &[OtherCall],
    jobs: &StoreJobs,
    clock: &impl Clock,
) -> Result<Changes, FilesUntouched> {
    let mut changes = Changes::new();
    compare_more(
        &mut changes,
        &pairs_to_compare(history, others),
        jobs,
        clock,
    )
    .await?;
    // Nothing is put back from one that is the same twice.
    let mut needed = own_pairs(history).filter(|pair| pair.before != pair.after);
    if needed.any(|pair| !changes.contains_key(pair)) {
        return Err(FilesUntouched::SnapshotGone);
    }
    let to_now = pairs_to_now(history, &changes);
    compare_more(&mut changes, &to_now, jobs, clock).await?;
    add_what_later_ones_know(history, &mut changes);
    Ok(changes)
}

/// Adds the `pairs` that it does not hold yet to `changes`, except those that the store no longer
/// has.
async fn compare_more(
    changes: &mut Changes,
    pairs: &[SnapshotPair],
    jobs: &StoreJobs,
    clock: &impl Clock,
) -> Result<(), FilesUntouched> {
    let new = pairs.iter().filter(|pair| !changes.contains_key(pair));
    let new: Vec<SnapshotPair> = new.cloned().collect();
    for pairs in new.chunks(PAIRS_AT_ONCE) {
        let compared = jobs.compare(pairs, clock).await.map_err(store_failed)?;
        let compared = pairs.iter().cloned().zip(compared);
        changes.extend(compared.filter_map(|(pair, changed)| Some((pair, changed?))));
    }
    Ok(())
}

/// What differs between two snapshots, for each pair that was compared.
type Changes = HashMap<SnapshotPair, Difference>;

/// The changes between a pair of snapshots.
fn changed_in<'a>(changes: &'a Changes, pair: &SnapshotPair) -> &'a [PathChange] {
    changes.get(pair).map_or(&[], |found| &found.changes)
}

/// The new files that can be all that is left of one that was where nobody had looked: a call of
/// the session can have moved or copied it. Nothing could put it back there, so removing them would
/// lose it. A rewind moves nothing, and what the first snapshot of the history knew is in the store.
fn may_be_all_that_is_left<'a>(
    history: &DiskHistory,
    changes: &'a Changes,
) -> BTreeSet<&'a WorkspacePath> {
    let own = history.stretches.iter().filter(|it| match it.whose {
        Whose::Session(_) | Whose::CutOff(_) | Whose::BesideJobs(_) => true,
        Whose::Rewind(_) | Whose::Others => false,
    });
    let own: Vec<_> = own
        .filter_map(|it| Some((it, changes.get(&it.between)?)))
        .collect();
    let new_files = |found: &'a Difference| {
        let changes = found.changes.iter();
        changes.filter(|change| change.before == AtPath::Nothing)
    };
    let overall = changes.get(&history.overall);
    let never_known = overall.map_or_default(|overall| overall.not_known_before.clone());
    let mut kept = BTreeSet::new();
    // Where something can have gone. A copy can come first, and the original can go in a later call.
    let mut gone = NotKnown::default();
    for (stretch, found) in own.iter().rev() {
        let gone_here = found.untold.changed_unknown.and(&never_known);
        let gone_since = gone.or(&gone_here);
        // What the call began with is in the store, so a file that it made from that is no loss. Nor
        // is one that holds what the model wrote.
        let can_be_from_there = !gone_since.and(&found.not_known_before).is_empty();
        if can_be_from_there && !(stretch.is_edit && stretch.jobs.is_empty()) {
            kept.extend(new_files(found).map(|change| &change.path));
        }
        // After one that was cut off, anything that is not copied yet counts as changed. That tells
        // nothing of the calls before it.
        if !matches!(stretch.whose, Whose::CutOff(_)) {
            gone = gone_since;
        }
    }
    // A kept file can have been moved on since.
    let mut contents_kept = HashSet::new();
    for (_, found) in own {
        let mut is_one_gone = false;
        for change in found.changes.iter().filter(|it| kept.contains(&it.path)) {
            is_one_gone |= change.after == AtPath::Nothing;
            contents_kept.extend(contents_of(&change.before));
        }
        for change in new_files(found) {
            let contents = contents_of(&change.after);
            if is_one_gone || contents.is_some_and(|it| contents_kept.contains(it)) {
                kept.insert(&change.path);
            }
        }
        let of_kept = found.changes.iter().filter(|it| kept.contains(&it.path));
        contents_kept.extend(of_kept.filter_map(|change| contents_of(&change.after)));
    }
    kept
}

/// Whether `path` can have changed between a pair of snapshots without anyone knowing.
fn is_untold(path: &WorkspacePath, changes: &Changes, pair: &SnapshotPair) -> bool {
    changes
        .get(pair)
        .is_some_and(|found| found.untold.holds(path))
}

/// Every pair of snapshots that the rule needs, each once.
fn pairs_to_compare(history: &DiskHistory, others: &[OtherCall]) -> Vec<SnapshotPair> {
    let beside = calls_beside(history, others).filter_map(|call| match &call.changed {
        OtherChanges::Between(pair) => Some(pair),
        OtherChanges::CutOff | OtherChanges::NotKnown => None,
    });
    let pairs: HashSet<SnapshotPair> = own_pairs(history).chain(beside).cloned().collect();
    pairs.into_iter().collect()
}

/// The pairs of snapshots of the session itself.
fn own_pairs(history: &DiskHistory) -> impl Iterator<Item = &SnapshotPair> {
    let stretches = history.stretches.iter().map(|stretch| &stretch.between);
    stretches.chain([&history.overall])
}

/// The calls of other sessions that ran while one of the session's own calls or jobs ran. What any
/// other call changed lies in a stretch that is someone else's anyway.
fn calls_beside<'a>(
    history: &DiskHistory,
    others: &'a [OtherCall],
) -> impl Iterator<Item = &'a OtherCall> {
    let own: Vec<Span> = history
        .stretches
        .iter()
        .filter_map(|stretch| match stretch.whose {
            Whose::Session(span)
            | Whose::Rewind(span)
            | Whose::CutOff(span)
            | Whose::BesideJobs(span) => Some(span),
            Whose::Others => None,
        })
        .collect();
    others
        .iter()
        .filter(move |call| own.iter().any(|span| span.overlaps(call.span)))
}

/// What is known about one path from every stretch in which it changed.
#[derive(Debug, Default)]
struct PathStory {
    /// A call or a rewind of the session changed it.
    by_session: bool,
    /// It changed while a call or a rewind was cut off.
    cut_off: bool,
    /// It changed between two calls while a background job ran.
    by_a_job_or_others: bool,
    /// The jobs that ran while it changed, in a call or between two.
    beside_jobs: BTreeSet<u32>,
    /// Why it stays as it is whatever the session did to it.
    stays: Option<LeftAloneReason>,
    /// Its permission bits just before the session first changed it.
    first_mode: Option<u32>,
    /// Its permission bits as the session last left them.
    own_mode: Option<u32>,
    /// The permission bits someone else gave it last, in between or before.
    their_mode: Option<u32>,
}

impl PathStory {
    /// Follows the permission bits through one change of the session's own. The store tells no
    /// change of these bits alone, so one that lies between two changes shows only here.
    fn follow_mode(&mut self, change: &PathChange) {
        let before = mode_of(&change.before);
        self.first_mode = self.first_mode.or(before);
        self.see_mode(before);
        self.own_mode = mode_of(&change.after);
    }

    /// Takes in the permission bits found where the session's last change should have left them.
    fn see_mode(&mut self, found: Option<u32>) {
        if let (Some(own), Some(found)) = (self.own_mode, found)
            && own != found
        {
            self.their_mode = Some(found);
        }
    }

    /// The permission bits to put back at the end of the story, when the target had `then` and
    /// the path has `now`: the target's, unless someone else has set others since.
    fn mode_to_put_back(&mut self, then: u32, now: Option<u32>) -> u32 {
        self.see_mode(now);
        self.their_mode.or(self.first_mode).unwrap_or(then)
    }
}

fn mode_of(at: &AtPath) -> Option<u32> {
    match at {
        AtPath::File { mode, .. } => Some(*mode),
        AtPath::Link { .. } | AtPath::Nothing | AtPath::Repository | AtPath::NotCovered => None,
    }
}

/// The id of what a file holds.
fn contents_of(at: &AtPath) -> Option<&str> {
    match at {
        AtPath::File { contents, .. } => Some(contents),
        AtPath::Link { .. } | AtPath::Nothing | AtPath::Repository | AtPath::NotCovered => None,
    }
}

/// Puts every path the session changed on the list of those to put back or of those to leave.
fn sort_out(
    history: &DiskHistory,
    others: &[OtherCall],
    changes: &Changes,
    include: Include,
) -> RewindPlan {
    let mut stories = stories(history, others, changes);
    let overall = changed_in(changes, &history.overall);
    let mut plan = RewindPlan {
        calls_without_checkpoint: history.calls_without_checkpoint,
        ..RewindPlan::default()
    };
    for change in overall {
        let Some(mut story) = stories
            .remove(&change.path)
            .filter(|story| story.by_session || story.cut_off || story.by_a_job_or_others)
        else {
            if may_be_the_sessions(&change.path, history, changes) {
                let path = change.path.clone();
                plan.left_alone
                    .push((path, LeftAloneReason::CoverageChanged));
            }
            continue;
        };
        let beside_jobs: Vec<u32> = std::mem::take(&mut story.beside_jobs).into_iter().collect();
        let stays = if let Some(reason) = story.stays.take() {
            Some(reason)
        } else if story.cut_off && !include.interrupted {
            Some(LeftAloneReason::CutOff)
        } else if story.by_a_job_or_others && !include.job_changes {
            let jobs = beside_jobs.clone();
            Some(LeftAloneReason::ChangedBesideJobs { jobs })
        } else {
            None
        };
        let path = change.path.clone();
        match (stays, stored(&change.before), stored(&change.after)) {
            (None, Ok(mut then), Ok(now)) => {
                if let Some(Stored::File { mode, .. }) = &mut then {
                    *mode = story.mode_to_put_back(*mode, mode_of(&change.after));
                }
                plan.restore.push(PathToRestore {
                    path,
                    now,
                    then,
                    stays: Vec::new(),
                    beside_jobs,
                });
            }
            (Some(reason), Ok(_), Ok(_)) => plan.left_alone.push((path, reason)),
            (_, Err(NotHeld), _) | (_, _, Err(NotHeld)) => {
                plan.left_alone
                    .push((path, LeftAloneReason::CoverageChanged));
            }
        }
    }
    // The session changed these where the first snapshot, or the last, did not know them.
    let unsure = stories.into_iter().filter(|(path, story)| {
        let is_the_sessions = story.by_session || story.cut_off || story.by_a_job_or_others;
        is_the_sessions && is_untold(path, changes, &history.overall)
    });
    plan.left_alone
        .extend(unsure.map(|(path, _)| (path.clone(), LeftAloneReason::CoverageChanged)));
    plan.left_alone.sort_by(|one, other| one.0.cmp(&other.0));
    plan.emptied_folders = emptied_folders(&plan.restore, overall);
    plan
}

/// Whether a call or a rewind of the session ran while the state of `path` was not known, so that
/// it can have changed the path without anyone seeing it.
fn may_be_the_sessions(path: &WorkspacePath, history: &DiskHistory, changes: &Changes) -> bool {
    history.stretches.iter().any(|stretch| match stretch.whose {
        Whose::Session(_) | Whose::Rewind(_) | Whose::CutOff(_) | Whose::BesideJobs(_) => {
            is_untold(path, changes, &stretch.between)
        }
        Whose::Others => false,
    })
}

/// What every stretch and every call beside them says about each path that changed in it.
fn stories<'a>(
    history: &DiskHistory,
    others: &[OtherCall],
    changes: &'a Changes,
) -> HashMap<&'a WorkspacePath, PathStory> {
    let mut stories: HashMap<&WorkspacePath, PathStory> = HashMap::new();
    let may_be_all_that_is_left = may_be_all_that_is_left(history, changes);
    for stretch in &history.stretches {
        let beside = match stretch.whose {
            Whose::Session(span)
            | Whose::Rewind(span)
            | Whose::CutOff(span)
            | Whose::BesideJobs(span) => unknown_beside(span, others, changes),
            Whose::Others => Unknown::default(),
        };
        for change in changed_in(changes, &stretch.between) {
            let story = stories.entry(&change.path).or_default();
            story.beside_jobs.extend(&stretch.jobs);
            story.cut_off |= beside.cut_off;
            if let Some(session_id) = &beside.session_id {
                story.stays.get_or_insert(LeftAloneReason::OtherSession {
                    session_id: session_id.clone(),
                });
            }
            match stretch.whose {
                Whose::Session(_) | Whose::Rewind(_) => {
                    story.by_session = true;
                    story.follow_mode(change);
                }
                Whose::CutOff(_) => {
                    story.cut_off = true;
                    story.follow_mode(change);
                }
                Whose::BesideJobs(_) => {
                    story.by_a_job_or_others = true;
                    story.follow_mode(change);
                }
                Whose::Others => {
                    story
                        .stays
                        .get_or_insert(LeftAloneReason::ChangedOutsideHalter);
                }
            }
            if stored(&change.before).is_err() || stored(&change.after).is_err() {
                story.stays = Some(LeftAloneReason::CoverageChanged);
            }
        }
    }
    for (path, story) in &mut stories {
        // Someone else can have changed it at a time when nobody looked.
        let mut unseen = history.stretches.iter();
        if unseen.any(|stretch| is_untold(path, changes, &stretch.between))
            || may_be_all_that_is_left.contains(path)
        {
            story.stays = Some(LeftAloneReason::CoverageChanged);
        }
    }
    for call in calls_beside(history, others) {
        let OtherChanges::Between(pair) = &call.changed else {
            continue;
        };
        for (path, story) in &mut stories {
            if is_untold(path, changes, pair) {
                story
                    .stays
                    .get_or_insert_with(|| LeftAloneReason::OtherSession {
                        session_id: call.session_id.clone(),
                    });
            }
        }
        for change in changed_in(changes, pair) {
            let story = stories.entry(&change.path).or_default();
            if story.stays != Some(LeftAloneReason::CoverageChanged) {
                story.stays = Some(LeftAloneReason::OtherSession {
                    session_id: call.session_id.clone(),
                });
            }
        }
    }
    stories
}

/// What other sessions did during a call of the session without anyone knowing to which paths.
#[derive(Debug, Default)]
struct Unknown {
    /// A call was cut off.
    cut_off: bool,
    /// The session of a call that no two snapshots tell about.
    session_id: Option<String>,
}

fn unknown_beside(span: Span, others: &[OtherCall], changes: &Changes) -> Unknown {
    let mut found = Unknown::default();
    for call in others.iter().filter(|call| call.span.overlaps(span)) {
        let is_known = match &call.changed {
            OtherChanges::Between(pair) => pair.before == pair.after || changes.contains_key(pair),
            OtherChanges::CutOff => {
                found.cut_off = true;
                continue;
            }
            OtherChanges::NotKnown => false,
        };
        if !is_known {
            found.session_id = Some(call.session_id.clone());
        }
    }
    found
}

/// The snapshot says something is or may be at the path and does not hold it.
pub(crate) struct NotHeld;

/// The file or link a snapshot holds at a path, or none when it says that nothing is there.
pub(crate) fn stored(at: &AtPath) -> Result<Option<Stored>, NotHeld> {
    match at {
        AtPath::File { contents, mode } => Ok(Some(Stored::File {
            contents: contents.clone(),
            mode: *mode,
        })),
        AtPath::Link { target } => Ok(Some(Stored::Link {
            target: target.clone(),
        })),
        AtPath::Nothing => Ok(None),
        AtPath::Repository | AtPath::NotCovered => Err(NotHeld),
    }
}

/// The folders of the paths to remove in which the first snapshot after the target held
/// nothing, the deeper ones first.
///
/// `overall` is what changed since. A folder with a file that did not change is not empty, so
/// it stays although it may be listed here.
fn emptied_folders(restore: &[PathToRestore], overall: &[PathChange]) -> Vec<WorkspacePath> {
    let folders_of = |path: &WorkspacePath| successors(path.folder(), WorkspacePath::folder);
    let held_then: HashSet<WorkspacePath> = overall
        .iter()
        .filter(|change| change.before != AtPath::Nothing)
        .flat_map(|change| folders_of(&change.path).chain([change.path.clone()]))
        .collect();
    let emptied: BTreeSet<WorkspacePath> = restore
        .iter()
        .filter(|path| path.then.is_none())
        .flat_map(|path| folders_of(&path.path))
        .filter(|folder| !held_then.contains(folder))
        .collect();
    emptied.into_iter().rev().collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use jiff::{SignedDuration, Timestamp};
    use serde_json::{Value, json};

    use super::*;
    use crate::checkpoint_store::difference::Untold;
    use crate::checkpoint_store::not_known::NotKnown;
    use crate::rewind_plan::disk_history::{RunEnd, Stretch};

    /// What a made-up snapshot holds: contents by path, with `?` for a path it does not cover.
    /// Permission bits other than 0644 come after the contents, as in `1 600`. A path with `-` was
    /// not known, and neither was anything below it. One with `*` changed since the snapshot
    /// before, which did not know it.
    type Files = &'static [(&'static str, &'static str)];

    /// Something a made-up session did, each with the snapshots before and after it.
    enum Did {
        Call(&'static str, &'static str),
        Edit(&'static str, &'static str),
        CutOffCall(&'static str, &'static str),
        Check(&'static str, &'static str),
        CallWithNoSnapshotAfter(&'static str),
        CallWithNoSnapshot,
        CallThatCannotWrite,
        CallThatNeverEnded(&'static str),
        CheckThatNeverEnded(&'static str),
        /// These two lines of a helper.
        Helper([Value; 2]),
        Rewind(u64, &'static str, &'static str),
        CutOffRewind(u64, &'static str, &'static str),
        RewindWithNoSnapshotAfter(u64, &'static str),
        RewindOfTheConversation(u64),
        /// A job starts, with the snapshot before it.
        JobStarts(u32, Option<&'static str>),
        /// A job ends, with the snapshot after it.
        JobEnds(u32, Option<&'static str>),
        /// A job turns out not to have started.
        JobFailsToStart(u32),
        /// The call that has begun asks about the hosts its command was refused.
        AsksAboutHosts,
        /// The call that has begun ends.
        CallEnds(Option<&'static str>),
        /// A process that takes the session over writes that a job was cut off.
        JobWasCutOff(u32, Option<&'static str>),
    }

    const RECEIPT: &str = r#"{"restored": [], "more_restored": 0, "left_alone": [],
        "more_left_alone": 0, "not_tracked": {"ignored_folders": [], "changed_large_files": [],
        "unreadable_files": [], "nested_repositories": [], "outside_folders": []},
        "repository": null, "outside": [], "network_known": true,
        "calls_without_checkpoint": 0, "files_untouched": null}"#;

    /// When the line `seq` was written: one line a second.
    fn at(seq: u64) -> Timestamp {
        Timestamp::UNIX_EPOCH + SignedDuration::from_secs(i64::try_from(seq).unwrap())
    }

    fn helper(role: &str, before: Option<&str>) -> Value {
        let mut line = json!({"type": "helper_started", "helper": 1, "role": role, "model": "m",
            "record": "helpers/1/record.jsonl"});
        if let Some(before) = before {
            line["workspace_before"] = json!(before);
        }
        line
    }

    fn inspected(after: &str, not_put_back: &[&str]) -> Value {
        json!({"type": "inspected", "helper": 1, "points": [], "findings": [], "dropped": [],
            "put_back": [], "not_put_back": not_put_back, "repository_moved": false,
            "workspace_after": after})
    }

    fn resumed() -> Value {
        json!({"type": "session_resumed", "bytes_cut": 0, "calls_in_doubt": [],
            "halter": {"version": "0.0.1", "commit": "2", "dirty": false},
            "limits": {"max_turns": 1, "max_seconds": 1, "max_cost_usd": null}})
    }

    fn check_started(before: &str) -> Value {
        json!({"type": "check_started", "command": "make test", "workspace_before": before})
    }

    /// A line that changes nothing on the disk.
    fn prompt() -> Value {
        json!({"type": "prompt_started", "prompt": 1, "text": "Go"})
    }

    impl Did {
        fn inspection(before: &str, after: &str) -> Did {
            Did::Helper([helper("inspector", Some(before)), inspected(after, &[])])
        }

        /// One that changed a file that could not be put back.
        fn inspection_that_left_a_change(before: &str, after: &str) -> Did {
            Did::Helper([helper("inspector", Some(before)), inspected(after, &["x"])])
        }

        fn inspection_that_never_ended(before: &str) -> Did {
            Did::Helper([helper("inspector", Some(before)), prompt()])
        }

        /// One whose last line comes later.
        fn inspection_starts(before: &str) -> Did {
            Did::Helper([prompt(), helper("inspector", Some(before))])
        }

        fn inspection_ends(after: &str) -> Did {
            Did::Helper([inspected(after, &[]), prompt()])
        }

        /// An explorer runs, which has no snapshots.
        fn explorer() -> Did {
            Did::Helper([helper("explorer", None), prompt()])
        }
    }

    /// A record in which each thing the session did has two lines, after a line 0 that stands
    /// for all that came before.
    fn record(did: &[Did]) -> Vec<Line> {
        let started = |before: Option<&str>| {
            json!({"type": "tool_call_started", "call_id": "c", "name": "shell", "input": {},
                "before_sha256": null, "after_sha256": null, "workspace_before": before,
                "settled_by": "nothing_to_decide"})
        };
        let finished = |after: Option<&str>, late: bool| {
            json!({"type": "tool_call_finished", "call_id": "c", "status": "completed",
                "output": "", "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0,
                "workspace_after": after, "closed_late": late})
        };
        let rewind = |target: u64, kind: &str, before: Option<&str>, after: Option<&str>, late| {
            let receipt: Value = serde_json::from_str(RECEIPT).unwrap();
            [
                json!({"type": "rewind_started", "target": target, "kind": kind,
                    "include_interrupted": false, "workspace_before": before}),
                json!({"type": "rewound", "target": target, "kind": kind, "receipt": receipt,
                    "message": null, "workspace_after": after, "closed_late": late}),
            ]
        };
        let both = "files_and_conversation";
        let (prompt, resumed) = (prompt(), resumed());
        let mut job_call = started(None);
        job_call["name"] = json!("job");
        job_call["cannot_write_workspace"] = json!(true);
        let named = |mut line: Value, name: &str, snapshot: Option<&str>| {
            if let Some(snapshot) = snapshot {
                line[name] = json!(snapshot);
            }
            line
        };
        let job_started = |job: u32, before: Option<&str>| {
            let line = json!({"type": "job_started", "job": job, "call_id": "c",
                "command": "make", "ports": [], "output_file": "outputs/job.txt"});
            named(line, "workspace_before", before)
        };
        let job_ended = |job: u32, ending: &str, after: Option<&str>| {
            let line = json!({"type": "job_ended", "job": job, "ending": ending,
                "ran_ms": 1, "output_bytes": 0});
            named(line, "workspace_after", after)
        };
        let entries = did.iter().flat_map(|did| match *did {
            Did::Call(before, after) => [started(Some(before)), finished(Some(after), false)],
            Did::Edit(before, after) => {
                let mut started = started(Some(before));
                started["name"] = json!("edit");
                [started, finished(Some(after), false)]
            }
            Did::CutOffCall(before, after) => [started(Some(before)), finished(Some(after), true)],
            Did::Check(before, after) => [
                check_started(before),
                json!({"type": "check_finished", "status": "completed", "output": "",
                    "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0,
                    "workspace_after": after}),
            ],
            Did::Helper(ref lines) => lines.clone(),
            Did::CallWithNoSnapshotAfter(before) => [started(Some(before)), finished(None, false)],
            Did::CallWithNoSnapshot => [started(None), finished(None, false)],
            Did::CallThatCannotWrite => {
                let mut started = started(None);
                started["cannot_write_workspace"] = json!(true);
                [started, finished(None, false)]
            }
            Did::CallThatNeverEnded(before) => [started(Some(before)), prompt.clone()],
            Did::CheckThatNeverEnded(before) => [check_started(before), prompt.clone()],
            Did::Rewind(target, before, after) => {
                rewind(target, both, Some(before), Some(after), false)
            }
            Did::CutOffRewind(target, before, after) => {
                rewind(target, both, Some(before), Some(after), true)
            }
            Did::RewindWithNoSnapshotAfter(target, before) => {
                rewind(target, both, Some(before), None, false)
            }
            Did::RewindOfTheConversation(target) => {
                rewind(target, "conversation", None, None, false)
            }
            Did::JobStarts(job, before) => [job_call.clone(), job_started(job, before)],
            Did::JobEnds(job, after) => [prompt.clone(), job_ended(job, "stopped_by_model", after)],
            Did::JobFailsToStart(job) => {
                let mut ended = job_ended(job, "failed_to_start", None);
                ended["reason"] = json!("no bash");
                [prompt.clone(), ended]
            }
            Did::AsksAboutHosts => [
                prompt.clone(),
                json!({"type": "approval_requested", "call_id": "c", "input_sha256": "00",
                    "question": {"kind": "hosts", "hosts": ["a.example"]}}),
            ],
            Did::CallEnds(after) => [prompt.clone(), finished(after, false)],
            Did::JobWasCutOff(job, after) => [resumed.clone(), job_ended(job, "cut_off", after)],
        });
        let lines = std::iter::once(prompt.clone()).chain(entries).zip(0..);
        lines
            .map(|(entry, seq): (Value, u64)| Line {
                seq,
                parent: seq.checked_sub(1),
                ts: at(seq),
                entry: serde_json::from_value(entry).unwrap(),
            })
            .collect()
    }

    /// The paths that a made-up snapshot `says` this of.
    fn paths_said(files: Files, says: &str) -> NotKnown {
        let paths = files.iter().filter(|(_, said)| *said == says);
        let paths: Vec<_> = paths
            .map(|(path, _)| WorkspacePath::new(*path).unwrap())
            .collect();
        NotKnown::new(&paths, &[])
    }

    /// The changes between two made-up snapshots.
    fn compare(before: Files, after: Files) -> Difference {
        let is_one = std::ptr::eq(before, after);
        let not_known_before = paths_said(before, "-");
        let changed_unknown = paths_said(if is_one { &[] } else { after }, "*");
        let changed_unknown = changed_unknown.and(&not_known_before);
        let (not_known, later) = (paths_said(before, "-"), paths_said(after, "-"));
        let untold = Untold::new(changed_unknown.clone(), &not_known, &later);
        let not_known = not_known.or(&later).or(&changed_unknown);

        let held = |files: Files| files.iter().copied().collect::<BTreeMap<_, _>>();
        let (before, after) = (held(before), held(after));
        let said = |contents: Option<&&str>| match contents {
            None => AtPath::Nothing,
            Some(&"?") => AtPath::NotCovered,
            Some(said) => {
                let (contents, mode) = said.split_once(' ').unwrap_or((said, "644"));
                AtPath::File {
                    contents: contents.to_owned(),
                    mode: u32::from_str_radix(mode, 8).unwrap(),
                }
            }
        };
        let as_git_sees_it = |at: &AtPath| match at {
            AtPath::File { contents, mode } => Some((contents.clone(), mode & 0o100)),
            _ => None,
        };
        let paths: BTreeSet<_> = before.keys().chain(after.keys()).collect();
        let changes = paths
            .into_iter()
            .filter(|path| before.get(*path) != after.get(*path))
            .filter(|path| !not_known.holds(&WorkspacePath::new(**path).unwrap()))
            .map(|path| PathChange {
                path: WorkspacePath::new(*path).unwrap(),
                before: said(before.get(path)),
                after: said(after.get(path)),
            })
            // Of the permission bits it tells only whether the owner can run the file.
            .filter(|change| {
                let same = as_git_sees_it(&change.before) == as_git_sees_it(&change.after);
                !same || as_git_sees_it(&change.before).is_none()
            })
            .collect();
        Difference {
            changes,
            untold,
            not_known_before,
        }
    }

    /// A made-up session, with what each of its snapshots holds.
    struct Story {
        disk: &'static [(&'static str, Files)],
        did: Vec<Did>,
        target: u64,
        include: Include,
        others: Vec<OtherCall>,
    }

    impl Story {
        fn new(disk: &'static [(&'static str, Files)], did: Vec<Did>) -> Story {
            Story {
                disk,
                did,
                target: 0,
                include: Include::default(),
                others: Vec::new(),
            }
        }

        /// The plan of a rewind that begins with the snapshot `now`.
        fn plan(&self, now: &str) -> RewindPlan {
            let history = DiskHistory::since(&record(&self.did), self.target, now);
            let files = |id: &str| {
                let found = self.disk.iter().find(|(name, _)| *name == id);
                found
                    .unwrap_or_else(|| panic!("there is no snapshot {id}"))
                    .1
            };
            let made_up = |pair: SnapshotPair| {
                let difference = compare(files(&pair.before), files(&pair.after));
                (pair, difference)
            };
            let pairs = pairs_to_compare(&history, &self.others).into_iter();
            let mut changes: Changes = pairs.map(made_up).collect();
            let to_now = pairs_to_now(&history, &changes);
            changes.extend(to_now.into_iter().map(made_up));
            add_what_later_ones_know(&history, &mut changes);
            sort_out(&history, &self.others, &changes, self.include)
        }
    }

    /// What the plan puts back: each path with what is there now and what it gets.
    fn restored(plan: &RewindPlan) -> Vec<(String, String, String)> {
        let contents = |stored: &Option<Stored>| match stored {
            None => "nothing".to_owned(),
            Some(Stored::File { contents, .. }) => contents.clone(),
            Some(Stored::Link { target }) => target.clone(),
        };
        let paths = plan.restore.iter();
        paths
            .map(|path| {
                let (now, then) = (contents(&path.now), contents(&path.then));
                (path.path.to_string(), now, then)
            })
            .collect()
    }

    fn put_back(path: &str, now: &str, then: &str) -> (String, String, String) {
        (path.to_owned(), now.to_owned(), then.to_owned())
    }

    fn left_alone(plan: &RewindPlan) -> Vec<(String, LeftAloneReason)> {
        let paths = plan.left_alone.iter();
        paths
            .map(|(path, reason)| (path.to_string(), reason.clone()))
            .collect()
    }

    fn left(path: &str, reason: LeftAloneReason) -> (String, LeftAloneReason) {
        (path.to_owned(), reason)
    }

    #[test]
    fn what_was_not_known_yet_was_as_a_later_snapshot_finds_it() {
        // The first call runs before anyone has looked at `src`, which the look then finds as the
        // second call begins.
        let story = Story::new(
            &[
                ("a", &[("src", "-"), ("top", "1")]),
                ("b", &[("src", "-"), ("top", "2")]),
                ("c", &[("src/one", "1"), ("src/two", "1"), ("top", "2")]),
                ("d", &[("new", "1"), ("src/one", "3"), ("top", "2")]),
            ],
            vec![Did::Call("a", "b"), Did::Call("c", "d")],
        );
        let plan = story.plan("d");
        assert_eq!(
            restored(&plan),
            [
                put_back("new", "1", "nothing"),
                put_back("src/one", "3", "1"),
                put_back("src/two", "nothing", "1"),
                put_back("top", "2", "1"),
            ]
        );
        assert_eq!(left_alone(&plan), []);
    }

    #[test]
    fn what_later_calls_changed_there_and_back_needs_nothing_and_a_new_permission_does() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src", "-"), ("top", "1")]),
            ("b", &[("src", "-"), ("top", "1")]),
            ("c", &[("src/one", "1 644"), ("src/two", "1"), ("top", "1")]),
            ("d", &[("src/one", "1 755"), ("src/two", "2"), ("top", "1")]),
            ("e", &[("src/one", "1 755"), ("src/two", "1"), ("top", "1")]),
        ];
        let did = [("a", "b"), ("c", "d"), ("d", "e")];
        let did = did.map(|(before, after)| Did::Call(before, after));
        let plan = Story::new(disk, did.into()).plan("e");
        assert_eq!(restored(&plan), [put_back("src/one", "1", "1")]);
        assert_eq!(left_alone(&plan), []);
    }

    #[test]
    fn what_changed_before_anyone_knew_it_is_left_alone() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src", "-"), ("top", "1")]),
            ("b", &[("src", "-"), ("src/one", "*"), ("top", "2")]),
            ("c", &[("src/one", "2"), ("src/two", "1"), ("top", "2")]),
            ("d", &[("src/one", "3"), ("src/two", "3"), ("top", "2")]),
        ];
        let mut story = Story::new(disk, vec![Did::Call("a", "b"), Did::Call("c", "d")]);
        let plan = story.plan("d");
        let known = [put_back("src/two", "3", "1"), put_back("top", "2", "1")];
        assert_eq!(restored(&plan), known);
        let changed = left("src/one", LeftAloneReason::CoverageChanged);
        assert_eq!(left_alone(&plan), [changed]);
        // A rewind to the point between the calls knows all of it.
        story.target = 2;
        let plan = story.plan("d");
        let both = [put_back("src/one", "3", "2"), put_back("src/two", "3", "1")];
        assert_eq!(restored(&plan), both);
        assert_eq!(left_alone(&plan), []);
    }

    #[test]
    fn a_file_that_may_have_been_moved_from_where_nobody_looked_is_not_removed() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src", "-"), ("top", "1")]),
            ("moved", &[("lib/one", "1"), ("src/one", "*"), ("top", "2")]),
            ("later", &[("lib/one", "1"), ("new", "2"), ("top", "2")]),
        ];
        let story = Story::new(
            disk,
            vec![Did::Call("a", "moved"), Did::Call("moved", "later")],
        );
        let plan = story.plan("later");
        // The second call began with everything known.
        assert_eq!(
            restored(&plan),
            [put_back("new", "2", "nothing"), put_back("top", "2", "1")]
        );
        let both = ["lib/one", "src/one"];
        let both = both.map(|path| left(path, LeftAloneReason::CoverageChanged));
        assert_eq!(left_alone(&plan), both);
    }

    #[test]
    fn a_file_that_a_call_saved_from_where_nobody_looked_is_not_removed_after_later_calls() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src", "-"), ("top", "1")]),
            ("copied", &[("lib/one", "1"), ("src", "-"), ("top", "1")]),
            ("cut", &[("lib/one", "1"), ("src/one", "*"), ("top", "1")]),
            ("moved", &[("lib/two", "1"), ("top", "1")]),
            ("other", &[("lib/two", "1"), ("new", "2"), ("top", "1")]),
            ("edited", &[("lib/four", "3"), ("new", "2"), ("top", "1")]),
        ];
        let did = [
            ("a", "copied"),
            ("copied", "cut"),
            ("cut", "moved"),
            ("moved", "other"),
            ("other", "edited"),
        ];
        let did = did.map(|(before, after)| Did::Call(before, after));
        let story = Story::new(disk, did.into());
        for (now, kept) in [
            ("cut", "lib/one"),
            ("moved", "lib/two"),
            ("other", "lib/two"),
            ("edited", "lib/four"),
        ] {
            let plan = story.plan(now);
            let left = left_alone(&plan);
            let left: Vec<_> = left.iter().map(|(path, _)| path.as_str()).collect();
            assert_eq!(left, [kept, "src/one"], "{now}");
            let new = [put_back("new", "2", "nothing")];
            let is_there = ["other", "edited"].contains(&now);
            assert_eq!(restored(&plan), new[..usize::from(is_there)], "{now}");
        }
    }

    #[test]
    fn a_copy_of_a_file_that_is_not_removed_is_not_removed_either() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src", "-"), ("top", "1")]),
            ("moved", &[("lib/one", "1"), ("src/one", "*"), ("top", "1")]),
            ("later", &[("lib/one", "1"), ("lib/two", "1"), ("top", "1")]),
        ];
        let did = vec![Did::Call("a", "moved"), Did::Call("moved", "later")];
        let plan = Story::new(disk, did).plan("later");
        assert_eq!(restored(&plan), []);
        let all = ["lib/one", "lib/two", "src/one"];
        let all = all.map(|path| left(path, LeftAloneReason::CoverageChanged));
        assert_eq!(left_alone(&plan), all);
    }

    #[test]
    fn what_a_cut_off_call_changed_is_named_also_when_the_last_snapshot_does_not_know_it() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src/one", "1"), ("top", "1")]),
            ("b", &[("src/one", "2"), ("top", "2")]),
            ("lost", &[("src", "-"), ("top", "2")]),
        ];
        let plan = Story::new(disk, vec![Did::CutOffCall("a", "b")]).plan("lost");
        assert_eq!(restored(&plan), []);
        let both = [
            left("src/one", LeftAloneReason::CoverageChanged),
            left("top", LeftAloneReason::CutOff),
        ];
        assert_eq!(left_alone(&plan), both);
    }

    #[test]
    fn a_new_file_is_removed_when_what_was_there_before_it_is_in_the_store() {
        // Another program takes the snapshots from `again` on, and its copy has no `src` yet.
        let disk: &[(&str, Files)] = &[
            ("a", &[("src/one", "1"), ("top", "1")]),
            ("b", &[("new", "2"), ("src/one", "1"), ("top", "1")]),
            ("again", &[("new", "2"), ("src", "-"), ("top", "1")]),
            (
                "gone",
                &[("late", "3"), ("new", "2"), ("src/one", "*"), ("top", "1")],
            ),
        ];
        let did = vec![Did::Call("a", "b"), Did::Call("again", "gone")];
        let plan = Story::new(disk, did).plan("gone");
        let both = [
            put_back("late", "3", "nothing"),
            put_back("new", "2", "nothing"),
        ];
        assert_eq!(restored(&plan), both);
        let unsure = left("src/one", LeftAloneReason::CoverageChanged);
        assert_eq!(left_alone(&plan), [unsure]);
    }

    #[test]
    fn a_new_file_that_the_edit_tool_wrote_is_removed_whatever_was_not_known() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src", "-"), ("top", "1")]),
            ("b", &[("new", "2"), ("src", "-"), ("top", "1")]),
            ("c", &[("new", "2"), ("src/one", "*"), ("top", "1")]),
        ];
        let plan = |first| Story::new(disk, vec![first, Did::Call("b", "c")]).plan("c");
        let written = plan(Did::Edit("a", "b"));
        assert_eq!(restored(&written), [put_back("new", "2", "nothing")]);
        assert_eq!(left_alone(&written), []);
        let made = plan(Did::Call("a", "b"));
        assert_eq!(restored(&made), []);
        let kept = left("new", LeftAloneReason::CoverageChanged);
        assert_eq!(left_alone(&made), [kept]);
    }

    #[test]
    fn a_call_that_was_cut_off_keeps_only_its_own_new_files() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src", "-"), ("top", "1")]),
            ("b", &[("new", "2"), ("src", "-"), ("top", "1")]),
            ("cut", &[("late", "3"), ("new", "2"), ("src/one", "*")]),
        ];
        let did = vec![Did::Call("a", "b"), Did::CutOffCall("b", "cut")];
        let mut story = Story::new(disk, did);
        story.include.interrupted = true;
        let plan = story.plan("cut");
        let known = [
            put_back("new", "2", "nothing"),
            put_back("top", "nothing", "1"),
        ];
        assert_eq!(restored(&plan), known);
        let late = left("late", LeftAloneReason::CoverageChanged);
        assert_eq!(left_alone(&plan), [late]);
    }

    #[test]
    fn a_file_that_is_back_to_what_it_was_is_not_named_though_its_state_was_not_known_between() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("lib/x", "1"), ("src", "-"), ("top", "1")]),
            ("b", &[("lib/x", "2"), ("src", "-"), ("top", "1")]),
            ("lost", &[("lib", "-"), ("src", "-"), ("top", "1")]),
            ("told", &[("lib/x", "*"), ("src", "-"), ("top", "2")]),
            ("now", &[("lib/x", "1"), ("src/one", "1"), ("top", "2")]),
        ];
        let did = vec![Did::Call("a", "b"), Did::Call("lost", "told")];
        let plan = Story::new(disk, did).plan("now");
        assert_eq!(restored(&plan), [put_back("top", "2", "1")]);
        assert_eq!(left_alone(&plan), []);
    }

    #[test]
    fn a_private_file_stays_private_when_later_snapshots_tell_what_it_held() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("p", "1 600")]),
            ("b", &[("p", "2 600")]),
            ("lost", &[("p", "-")]),
            ("c", &[("p", "3 600")]),
            ("d", &[("p", "2 644")]),
        ];
        let did = vec![
            Did::Call("a", "b"),
            Did::Call("b", "lost"),
            Did::Call("c", "d"),
        ];
        let plan = Story::new(disk, did).plan("d");
        assert_eq!(restored(&plan), [put_back("p", "2", "1")]);
        let Some(Stored::File { mode, .. }) = &plan.restore[0].then else {
            panic!("a file is put back");
        };
        assert_eq!(*mode, 0o600);
    }

    #[test]
    fn what_changed_before_a_snapshot_that_two_lines_name_is_not_the_sessions() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src", "-"), ("src/one", "*"), ("top", "1")]),
            ("b", &[("src/one", "2"), ("top", "1")]),
            ("c", &[("src/one", "3"), ("top", "1")]),
        ];
        let did = vec![
            Did::JobEnds(1, Some("a")),
            Did::Call("a", "a"),
            Did::Call("b", "c"),
        ];
        let plan = Story::new(disk, did).plan("c");
        assert_eq!(restored(&plan), [put_back("src/one", "3", "2")]);
        assert_eq!(left_alone(&plan), []);
    }

    #[test]
    fn what_a_rewind_brought_back_while_somewhere_was_not_known_goes_away_when_it_is_undone() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("gone", "1"), ("top", "1")]),
            ("b", &[("src", "-"), ("top", "2")]),
            ("back", &[("gone", "1"), ("src", "-"), ("top", "1")]),
        ];
        let did = vec![Did::Call("a", "b"), Did::Rewind(0, "b", "back")];
        let mut undo = Story::new(disk, did);
        undo.target = 2;
        assert_eq!(
            restored(&undo.plan("back")),
            [put_back("gone", "1", "nothing"), put_back("top", "1", "2")]
        );
    }

    #[test]
    fn what_changed_between_two_programs_is_told_once_the_later_one_knows_it() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src/one", "1"), ("src/two", "1"), ("top", "1")]),
            ("b", &[("src/one", "2"), ("src/two", "1"), ("top", "2")]),
            ("lost", &[("src", "-"), ("top", "2")]),
            ("c", &[("src/one", "3"), ("src/two", "3"), ("top", "2")]),
            ("same", &[("src/one", "2"), ("src/two", "1"), ("top", "2")]),
            ("told", &[("src/one", "*"), ("top", "2")]),
            ("d", &[("src/one", "4"), ("src/two", "1"), ("top", "2")]),
            ("back", &[("src/one", "2"), ("src/two", "1"), ("top", "2")]),
        ];
        let did = |calls: &[(&'static str, &'static str)]| {
            let calls = calls.iter().map(|(before, after)| Did::Call(before, after));
            Story::new(disk, calls.collect())
        };
        let outside = |path| left(path, LeftAloneReason::ChangedOutsideHalter);
        // The user changed both in between, and only one of them is the session's too.
        let plan = did(&[("a", "b"), ("lost", "lost")]).plan("c");
        assert_eq!(restored(&plan), [put_back("top", "2", "1")]);
        assert_eq!(left_alone(&plan), [outside("src/one")]);
        // Nobody did.
        let plan = did(&[("a", "b"), ("lost", "lost")]).plan("same");
        let both = [put_back("src/one", "2", "1"), put_back("top", "2", "1")];
        assert_eq!(restored(&plan), both);
        // The user did, and a later call changed one back to what it was before.
        let plan = did(&[("a", "b"), ("lost", "lost"), ("d", "back")]).plan("back");
        assert_eq!(restored(&plan), [put_back("top", "2", "1")]);
        assert_eq!(left_alone(&plan), [outside("src/one")]);
        // It changed again before the later program knew it.
        let plan = did(&[("a", "b"), ("lost", "told")]).plan("same");
        assert_eq!(restored(&plan), [put_back("top", "2", "1")]);
        let changed = left("src/one", LeftAloneReason::CoverageChanged);
        assert_eq!(left_alone(&plan), [changed]);
        // The later program never got there.
        let plan = did(&[("a", "b")]).plan("lost");
        assert_eq!(restored(&plan), [put_back("top", "2", "1")]);
        let changed = left("src/one", LeftAloneReason::CoverageChanged);
        assert_eq!(left_alone(&plan), [changed]);
    }

    #[test]
    fn what_the_user_changed_later_is_not_a_calls_though_its_snapshot_lost_the_place() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src/one", "1"), ("src/two", "1"), ("top", "1")]),
            ("lost", &[("src", "-"), ("top", "1")]),
            ("b", &[("src/one", "1"), ("src/two", "2"), ("top", "1")]),
            ("c", &[("src/one", "3"), ("src/two", "2"), ("top", "2")]),
        ];
        let did = vec![Did::Call("a", "lost"), Did::Call("lost", "b")];
        let plan = Story::new(disk, did).plan("c");
        assert_eq!(restored(&plan), [put_back("src/two", "2", "1")]);
        assert_eq!(left_alone(&plan), []);
    }

    #[test]
    fn a_change_the_call_may_have_begun_is_named_when_a_larger_place_was_lost_later() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src/sub/one", "1"), ("top", "1")]),
            ("b", &[("src/sub", "-"), ("top", "1")]),
            ("c", &[("src", "-"), ("top", "1")]),
            ("d", &[("src", "*"), ("src/sub/one", "1"), ("top", "1")]),
            ("e", &[("src/sub/one", "2"), ("top", "1")]),
        ];
        let plan = Story::new(
            disk,
            vec![
                Did::Call("a", "b"),
                Did::CallWithNoSnapshotAfter("c"),
                Did::CallWithNoSnapshotAfter("d"),
            ],
        )
        .plan("e");
        assert_eq!(restored(&plan), []);
        assert_eq!(
            left_alone(&plan),
            [left("src/sub/one", LeftAloneReason::CoverageChanged)]
        );
    }

    #[test]
    fn a_call_is_not_named_for_what_changed_later_when_now_knows_nothing_of_it_either() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src/one", "1"), ("top", "1")]),
            ("b", &[("src", "-"), ("top", "1")]),
            ("c", &[("src/one", "1"), ("top", "1")]),
            ("d", &[("src/one", "2"), ("top", "1")]),
            ("e", &[("src", "-"), ("top", "1")]),
        ];
        let did = vec![
            Did::Call("a", "b"),
            Did::CallWithNoSnapshotAfter("c"),
            Did::CallWithNoSnapshotAfter("d"),
        ];
        let plan = Story::new(disk, did).plan("e");
        assert_eq!(restored(&plan), []);
        assert_eq!(left_alone(&plan), []);
    }

    #[test]
    fn a_call_is_not_named_for_a_place_it_knew_that_was_lost_later() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("lib/one", "1"), ("src/one", "1")]),
            ("b", &[("lib/one", "1"), ("src", "-")]),
            ("c", &[("lib", "-"), ("src/one", "1")]),
            ("d", &[("lib", "*"), ("lib/one", "1"), ("src/one", "1")]),
            ("e", &[("lib/one", "2"), ("src/one", "1")]),
        ];
        let plan = Story::new(
            disk,
            vec![
                Did::Call("a", "b"),
                Did::CallWithNoSnapshotAfter("c"),
                Did::CallWithNoSnapshotAfter("d"),
            ],
        )
        .plan("e");
        assert_eq!(restored(&plan), []);
        assert_eq!(left_alone(&plan), []);
    }

    #[test]
    fn what_another_session_did_not_know_during_its_call_stays_when_it_changed() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src/one", "1"), ("top", "1")]),
            ("b", &[("src/one", "2"), ("top", "2")]),
            ("theirs", &[("src", "-"), ("top", "1")]),
            ("told", &[("src/one", "*"), ("top", "1")]),
        ];
        let after = |after: &str| Story {
            others: vec![OtherCall {
                session_id: "s-2".to_owned(),
                changed: OtherChanges::Between(SnapshotPair {
                    before: "theirs".to_owned(),
                    after: after.to_owned(),
                }),
                span: Span {
                    began: at(1),
                    began_by: at(1),
                    ended: at(2),
                },
            }],
            ..Story::new(disk, vec![Did::Call("a", "b")])
        };
        let theirs = LeftAloneReason::OtherSession {
            session_id: "s-2".to_owned(),
        };
        let plan = after("told").plan("b");
        assert_eq!(restored(&plan), [put_back("top", "2", "1")]);
        assert_eq!(left_alone(&plan), [left("src/one", theirs)]);
        assert_eq!(left_alone(&after("a").plan("b")), []);
    }

    #[test]
    fn what_only_the_session_changed_goes_back_and_the_rest_stays() {
        let story = Story::new(
            &[
                (
                    "a",
                    &[("dates", "1"), ("notes", "1"), ("old", "1"), ("user", "1")],
                ),
                (
                    "b",
                    &[("dates", "2"), ("new", "2"), ("notes", "1"), ("user", "1")],
                ),
                // Between the calls the user changes two files, one of which a call changes too.
                (
                    "c",
                    &[("dates", "2"), ("new", "2"), ("notes", "u"), ("user", "u")],
                ),
                (
                    "d",
                    &[("dates", "3"), ("new", "2"), ("notes", "4"), ("user", "u")],
                ),
                // And makes one more, after the last call.
                (
                    "e",
                    &[
                        ("dates", "3"),
                        ("mine", "u"),
                        ("new", "2"),
                        ("notes", "4"),
                        ("user", "u"),
                    ],
                ),
            ],
            vec![Did::Call("a", "b"), Did::Call("c", "d")],
        );
        let plan = story.plan("e");
        assert_eq!(
            restored(&plan),
            [
                put_back("dates", "3", "1"),
                put_back("new", "2", "nothing"),
                put_back("old", "nothing", "1"),
            ]
        );
        let actions: Vec<_> = plan
            .restore
            .iter()
            .map(|path| path.put_back().action)
            .collect();
        assert_eq!(
            actions,
            [
                RestoreAction::ContentsPutBack,
                RestoreAction::Removed,
                RestoreAction::BroughtBack,
            ]
        );
        assert_eq!(
            left_alone(&plan),
            [left("notes", LeftAloneReason::ChangedOutsideHalter)]
        );
        assert_eq!(plan.calls_without_checkpoint, 0);
    }

    #[test]
    fn a_path_that_is_as_it_was_is_not_mentioned() {
        let story = Story::new(
            &[
                ("a", &[("x", "1")]),
                ("b", &[("x", "2"), ("y", "2")]),
                ("c", &[("x", "1")]),
            ],
            vec![Did::Call("a", "b"), Did::Call("b", "c")],
        );
        assert_eq!(story.plan("c"), RewindPlan::default());
    }

    #[test]
    fn a_rewind_back_to_the_second_call_keeps_what_the_first_did() {
        let mut story = Story::new(
            &[
                ("a", &[("x", "1")]),
                ("b", &[("x", "2")]),
                ("c", &[("x", "3")]),
            ],
            vec![Did::Call("a", "b"), Did::Call("b", "c")],
        );
        story.target = 2;
        assert_eq!(restored(&story.plan("c")), [put_back("x", "3", "2")]);
        // With no call since, there is nothing to put back.
        story.target = 4;
        assert_eq!(story.plan("c"), RewindPlan::default());
        // What the user changed before the next call stays.
        let mut story = Story::new(
            &[
                ("a", &[("x", "1")]),
                ("b", &[("x", "2")]),
                ("c", &[("x", "u")]),
                ("d", &[("x", "3")]),
            ],
            vec![Did::Call("a", "b"), Did::Call("c", "d")],
        );
        story.target = 2;
        assert_eq!(restored(&story.plan("d")), [put_back("x", "3", "u")]);
    }

    #[test]
    fn a_rewind_is_undone_and_crossed_like_a_call() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("x", "1")]),
            ("b", &[("x", "2"), ("y", "2")]),
            ("c", &[("x", "2"), ("y", "2"), ("z", "3")]),
        ];
        let did = || vec![Did::Call("a", "b"), Did::Rewind(0, "b", "a")];
        // Back to the last line of the branch the rewind left.
        let mut undo = Story::new(disk, did());
        undo.target = 2;
        assert_eq!(
            restored(&undo.plan("a")),
            [put_back("x", "1", "2"), put_back("y", "nothing", "2")]
        );
        let mut calls = did();
        calls.push(Did::Rewind(2, "a", "b"));
        calls.push(Did::Call("b", "c"));
        let crossed = Story::new(disk, calls);
        assert_eq!(
            restored(&crossed.plan("c")),
            [
                put_back("x", "2", "1"),
                put_back("y", "2", "nothing"),
                put_back("z", "3", "nothing"),
            ]
        );
    }

    #[test]
    fn what_changed_while_something_was_cut_off_goes_back_only_when_asked() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("x", "1"), ("y", "1")]),
            ("b", &[("x", "2"), ("y", "1")]),
            ("c", &[("x", "2"), ("y", "3")]),
        ];
        let after = |did: Did| Story::new(disk, vec![did, Did::Call("b", "c")]);
        for mut story in [
            after(Did::CutOffCall("a", "b")),
            after(Did::CutOffRewind(0, "a", "b")),
        ] {
            let plan = story.plan("c");
            assert_eq!(restored(&plan), [put_back("y", "3", "1")]);
            assert_eq!(left_alone(&plan), [left("x", LeftAloneReason::CutOff)]);
            story.include.interrupted = true;
            let plan = story.plan("c");
            let both = [put_back("x", "2", "1"), put_back("y", "3", "1")];
            assert_eq!(restored(&plan), both);
            assert_eq!(left_alone(&plan), []);
        }
    }

    #[test]
    fn changes_of_a_call_without_both_snapshots_count_as_someone_elses() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("x", "1"), ("y", "1")]),
            ("b", &[("x", "2"), ("y", "1")]),
            ("c", &[("x", "3"), ("y", "3")]),
        ];
        for first in [Did::CallWithNoSnapshotAfter("a"), Did::CutOffCall("a", "a")] {
            let without = u32::from(matches!(first, Did::CallWithNoSnapshotAfter(_)));
            let did = vec![first, Did::CallWithNoSnapshot, Did::Call("b", "c")];
            let plan = Story::new(disk, did).plan("c");
            assert_eq!(restored(&plan), [put_back("y", "3", "1")]);
            let reason = LeftAloneReason::ChangedOutsideHalter;
            assert_eq!(left_alone(&plan), [left("x", reason)]);
            assert_eq!(plan.calls_without_checkpoint, 1 + without);
        }
        // A rewind is no call, whether it needs no snapshot or could not take its last one.
        for rewind in [
            Did::RewindOfTheConversation(0),
            Did::RewindWithNoSnapshotAfter(0, "b"),
        ] {
            let plan = Story::new(disk, vec![Did::Call("a", "b"), rewind]).plan("b");
            assert_eq!(restored(&plan), [put_back("x", "2", "1")]);
            assert_eq!(plan.calls_without_checkpoint, 0);
        }
    }

    #[test]
    fn what_a_run_of_the_check_changed_is_put_back_and_what_came_before_it_is_the_users() {
        let story = Story::new(
            &[
                ("a", &[("x", "1"), ("made", "1")]),
                ("b", &[("x", "u"), ("made", "1")]),
                ("c", &[("x", "u"), ("made", "2")]),
                ("d", &[("x", "u"), ("made", "2"), ("y", "3")]),
            ],
            vec![
                Did::Call("a", "a"),
                Did::Check("b", "c"),
                Did::Call("c", "d"),
            ],
        );
        let plan = story.plan("d");
        assert_eq!(
            restored(&plan),
            [put_back("made", "2", "1"), put_back("y", "3", "nothing")]
        );
        assert_eq!(left_alone(&plan), []);
        assert_eq!(plan.calls_without_checkpoint, 0);
    }

    #[test]
    fn what_an_inspection_left_changed_is_someone_elses_and_its_snapshots_split_the_time() {
        let story = Story::new(
            &[
                ("a", &[("x", "1"), ("notes", "1")]),
                ("b", &[("x", "2"), ("notes", "1")]),
                ("c", &[("x", "2"), ("notes", "u")]),
                ("d", &[("x", "3"), ("notes", "u")]),
            ],
            vec![
                Did::Call("a", "b"),
                Did::inspection("b", "c"),
                Did::Call("c", "d"),
            ],
        );
        let plan = story.plan("d");
        assert_eq!(restored(&plan), [put_back("x", "3", "1")]);
        assert_eq!(plan.calls_without_checkpoint, 0);
    }

    #[test]
    fn what_an_inspection_changed_for_good_goes_back_only_with_what_was_interrupted() {
        let mut story = Story::new(
            &[("a", &[("x", "1")]), ("b", &[("x", "2")])],
            vec![Did::inspection_that_left_a_change("a", "b")],
        );
        assert_eq!(
            left_alone(&story.plan("b")),
            [left("x", LeftAloneReason::CutOff)]
        );
        story.include.interrupted = true;
        assert_eq!(restored(&story.plan("b")), [put_back("x", "2", "1")]);
    }

    #[test]
    fn what_a_job_changed_that_ended_during_an_inspection_is_still_beside_the_job() {
        let story = Story::new(
            &[("a", &[("x", "1")]), ("b", &[("x", "2")])],
            vec![
                Did::JobStarts(1, Some("a")),
                Did::inspection_starts("a"),
                Did::JobEnds(1, Some("b")),
                Did::inspection_ends("b"),
            ],
        );
        assert_eq!(left_alone(&story.plan("b")), [left("x", beside(&[1]))]);
    }

    #[test]
    fn an_explorer_is_no_part_of_what_happened_to_the_disk() {
        let history = DiskHistory::since(&record(&[Did::explorer()]), 0, "a");
        assert_eq!((history.unfinished, history.without_both), (None, vec![]));
        let did = [Did::CallThatNeverEnded("a"), Did::explorer()];
        assert!(ends_inside_a_change(&record(&did)));
    }

    // Halter died as the check ran, and the next process ran it again or did something else.
    #[test]
    fn what_a_cut_off_check_or_inspection_changed_ends_with_the_next_first_snapshot() {
        let pair = |before: &str, after: &str| SnapshotPair {
            before: before.to_owned(),
            after: after.to_owned(),
        };
        let cut_off = Whose::CutOff(Span {
            began: at(2),
            began_by: at(3),
            ended: at(4),
        });
        for (cut_short, again) in [
            (Did::CheckThatNeverEnded("b"), Did::Check("c", "d")),
            (Did::CheckThatNeverEnded("b"), Did::Call("c", "d")),
            (Did::inspection_that_never_ended("b"), Did::Call("c", "d")),
        ] {
            let did = vec![Did::Call("a", "b"), cut_short, again];
            let history = DiskHistory::since(&record(&did), 0, "d");
            let changed = |stretch: &&Stretch| stretch.between.before != stretch.between.after;
            let changed: Vec<&Stretch> = history.stretches.iter().filter(changed).collect();
            assert_eq!(changed[1].between, pair("b", "c"));
            assert_eq!(changed[1].whose, cut_off);
            assert_eq!(changed[2].between, pair("c", "d"));
            assert!(matches!(changed[2].whose, Whose::Session(_)));
            assert_eq!(history.calls_without_checkpoint, 0);
            assert_eq!(history.unfinished, None);
        }
        // Neither a call that can't write nor a rewind of the conversation alone ends it.
        for between in [Did::CallThatCannotWrite, Did::RewindOfTheConversation(0)] {
            let did = [Did::CheckThatNeverEnded("a"), between];
            let history = DiskHistory::since(&record(&did), 0, "b");
            assert_eq!(history.unfinished, Some(at(0)));
            assert_eq!(history.calls_without_checkpoint, 0);
        }
    }

    #[test]
    fn an_inspection_names_the_latest_snapshot() {
        let lines = record(&[Did::Call("a", "b"), Did::inspection("c", "d")]);
        assert_eq!(latest_snapshot(&lines, 0), Some("d"));
        // Killed while it ran.
        assert_eq!(latest_snapshot(&lines[..4], 0), Some("c"));
        assert!(ends_inside_a_change(&lines[..4]));
        assert!(!ends_inside_a_change(&lines));
    }

    #[test]
    fn a_run_of_the_check_names_the_latest_snapshot() {
        let lines = record(&[Did::Call("a", "b"), Did::Check("c", "d")]);
        assert_eq!(latest_snapshot(&lines, 0), Some("d"));
        // Killed while the check ran.
        assert_eq!(latest_snapshot(&lines[..4], 0), Some("c"));
    }

    #[test]
    fn a_call_that_cannot_write_is_not_counted_and_holds_no_file_back() {
        let disk: &[(&str, Files)] = &[("a", &[("x", "1")]), ("b", &[("x", "2")])];
        let did = vec![Did::Call("a", "b"), Did::CallThatCannotWrite];
        let plan = Story::new(disk, did).plan("b");
        assert_eq!(restored(&plan), [put_back("x", "2", "1")]);
        assert_eq!(plan.calls_without_checkpoint, 0);

        let history = DiskHistory::since(&record(&[Did::CallThatCannotWrite]), 0, "a");
        assert_eq!(history.without_both, []);
        let running = &record(&[Did::CallThatCannotWrite])[..2];
        assert_eq!(DiskHistory::since(running, 0, "a").unfinished, None);
    }

    /// Four snapshots in which one more path has changed each time.
    const ONE_MORE_EACH_TIME: &[(&str, Files)] = &[
        ("a", &[("x", "1"), ("y", "1"), ("z", "1")]),
        ("b", &[("x", "2"), ("y", "1"), ("z", "1")]),
        ("c", &[("x", "2"), ("y", "2"), ("z", "1")]),
        ("d", &[("x", "2"), ("y", "2"), ("z", "2")]),
    ];

    fn beside(jobs: &[u32]) -> LeftAloneReason {
        LeftAloneReason::ChangedBesideJobs {
            jobs: jobs.to_vec(),
        }
    }

    /// The jobs that ran while each path changed that the plan puts back.
    fn restored_beside(plan: &RewindPlan) -> Vec<(String, Vec<u32>)> {
        let paths = plan.restore.iter().map(PathToRestore::put_back);
        paths.map(|path| (path.path, path.beside_jobs)).collect()
    }

    #[test]
    fn what_changed_between_calls_while_a_job_ran_goes_back_only_when_asked() {
        // x changes before the call, y in it and z after it.
        let mut story = Story::new(
            ONE_MORE_EACH_TIME,
            vec![
                Did::JobStarts(1, Some("a")),
                Did::Call("b", "c"),
                Did::JobEnds(1, Some("d")),
            ],
        );
        let plan = story.plan("d");
        assert_eq!(restored(&plan), [put_back("y", "2", "1")]);
        assert_eq!(restored_beside(&plan), [("y".to_owned(), vec![1])]);
        let both = [left("x", beside(&[1])), left("z", beside(&[1]))];
        assert_eq!(left_alone(&plan), both);

        story.include.job_changes = true;
        let plan = story.plan("d");
        let all = ["x", "y", "z"].map(|path| put_back(path, "2", "1"));
        assert_eq!(restored(&plan), all);
        assert_eq!(left_alone(&plan), []);
    }

    #[test]
    fn what_a_job_may_have_changed_where_nobody_had_looked_stays() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("src/one", "1"), ("top", "1")]),
            ("lost", &[("src", "-"), ("top", "1")]),
            ("told", &[("src/one", "*"), ("src/two", "-"), ("top", "1")]),
            ("c", &[("src/one", "2"), ("top", "1")]),
        ];
        let not_known_after = vec![
            Did::JobStarts(1, Some("a")),
            Did::JobEnds(1, Some("lost")),
            Did::Call("told", "told"),
        ];
        let not_known_before = vec![
            Did::JobStarts(1, Some("lost")),
            Did::JobEnds(1, Some("told")),
        ];
        for did in [not_known_after, not_known_before] {
            let mut story = Story::new(disk, did);
            story.include.job_changes = true;
            let plan = story.plan("c");
            assert_eq!(restored(&plan), []);
            let changed = left("src/one", LeftAloneReason::CoverageChanged);
            assert_eq!(left_alone(&plan), [changed]);
        }
    }

    #[test]
    fn what_changed_when_no_job_ran_is_still_someone_elses() {
        // x changes before the job, y while it runs and z after it.
        let mut story = Story::new(
            ONE_MORE_EACH_TIME,
            vec![
                Did::Call("a", "a"),
                Did::JobStarts(1, Some("b")),
                Did::JobEnds(1, Some("c")),
                Did::Call("d", "d"),
            ],
        );
        story.include.job_changes = true;
        let plan = story.plan("d");
        assert_eq!(restored(&plan), [put_back("y", "2", "1")]);
        // Nobody else's changes are named, since the session never touched those paths.
        assert_eq!(left_alone(&plan), []);
    }

    #[test]
    fn a_job_with_no_snapshot_on_one_side_takes_no_blame_for_what_came_before_or_after_it() {
        for did in [
            vec![Did::JobStarts(1, Some("a")), Did::JobEnds(1, None)],
            vec![Did::JobStarts(1, None), Did::JobEnds(1, Some("b"))],
            vec![Did::JobStarts(1, Some("a")), Did::JobFailsToStart(1)],
        ] {
            let did: Vec<Did> = std::iter::once(Did::Call("a", "a")).chain(did).collect();
            let mut story = Story::new(ONE_MORE_EACH_TIME, did);
            story.include.job_changes = true;
            let plan = story.plan("b");
            assert_eq!((restored(&plan), left_alone(&plan)), (vec![], vec![]));
        }
    }

    #[test]
    fn every_job_that_ran_at_some_moment_of_a_change_is_named() {
        let story = Story::new(
            ONE_MORE_EACH_TIME,
            vec![
                Did::JobStarts(1, Some("a")),
                Did::JobStarts(2, Some("b")),
                Did::JobEnds(1, Some("c")),
            ],
        );
        let plan = story.plan("d");
        assert_eq!(
            left_alone(&plan),
            [
                left("x", beside(&[1])),
                left("y", beside(&[1, 2])),
                left("z", beside(&[2])),
            ]
        );
    }

    #[test]
    fn a_job_that_ended_while_its_call_asked_about_hosts_keeps_its_last_changes() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("x", "1"), ("y", "1")]),
            ("after the call", &[("x", "2"), ("y", "1")]),
            ("after the job", &[("x", "3"), ("y", "1")]),
            ("now", &[("x", "3"), ("y", "2")]),
        ];
        let mut story = Story::new(
            disk,
            vec![
                Did::JobStarts(1, Some("a")),
                Did::CallThatNeverEnded("a"),
                Did::AsksAboutHosts,
                Did::JobEnds(1, Some("after the job")),
                Did::CallEnds(Some("after the call")),
            ],
        );
        let plan = story.plan("now");
        assert_eq!(restored(&plan), []);
        // The user changed `y` alone, after the job had ended.
        let beside = LeftAloneReason::ChangedBesideJobs { jobs: vec![1] };
        assert_eq!(left_alone(&plan), [left("x", beside)]);
        story.include.job_changes = true;
        assert_eq!(restored(&story.plan("now")), [put_back("x", "3", "1")]);

        // Without its last line the call goes on until now, and holds the job's end.
        story.did.pop();
        story.include = Include::default();
        let cut_off = left_alone(&story.plan("now"));
        let whole = LeftAloneReason::CutOff;
        assert_eq!(cut_off, [left("x", whole.clone()), left("y", whole)]);
        // So does one that a later process closed.
        story.did.push(Did::JobWasCutOff(2, None));
        story.did.push(Did::CallEnds(Some("now")));
        let closed = restored(&story.plan("now"));
        assert_eq!(closed, [put_back("x", "3", "1"), put_back("y", "2", "1")]);
    }

    #[test]
    fn nothing_is_beside_a_job_that_ended_in_a_call_without_a_second_snapshot() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("x", "1")]),
            ("job", &[("x", "1")]),
            ("b", &[("x", "2")]),
            ("c", &[("x", "3")]),
        ];
        let story = Story::new(
            disk,
            vec![
                Did::JobStarts(1, Some("a")),
                Did::CallThatNeverEnded("a"),
                Did::JobEnds(1, Some("job")),
                Did::CallEnds(None),
                Did::Call("b", "c"),
            ],
        );
        let plan = story.plan("c");
        assert_eq!(restored(&plan), []);
        assert_eq!(
            left_alone(&plan),
            [left("x", LeftAloneReason::ChangedOutsideHalter)]
        );
    }

    #[test]
    fn a_job_that_was_running_at_the_target_counts_too() {
        let mut story = Story::new(
            ONE_MORE_EACH_TIME,
            vec![
                Did::JobStarts(1, Some("a")),
                Did::Call("a", "b"),
                Did::Call("c", "d"),
            ],
        );
        story.target = 4;
        let plan = story.plan("d");
        assert_eq!(restored(&plan), [put_back("z", "2", "1")]);
        assert_eq!(restored_beside(&plan), [("z".to_owned(), vec![1])]);
        // Nothing before the call has a snapshot after the target.
        assert_eq!(left_alone(&plan), []);
        story.target = 2;
        let plan = story.plan("d");
        assert_eq!(left_alone(&plan), [left("y", beside(&[1]))]);

        // Someone changed the file after the target and before its first call, which has the first
        // snapshot that counts.
        let disk: &[(&str, Files)] = &[
            ("a", &[("x", "1")]),
            ("c", &[("x", "2")]),
            ("d", &[("x", "3")]),
        ];
        let mut story = Story::new(
            disk,
            vec![
                Did::JobStarts(1, Some("a")),
                Did::JobEnds(1, Some("a")),
                Did::Call("c", "d"),
            ],
        );
        story.target = 4;
        assert_eq!(restored(&story.plan("d")), [put_back("x", "3", "2")]);
    }

    #[test]
    fn the_snapshot_of_a_job_that_ends_in_a_call_splits_nothing() {
        let mut lines = record(&[
            Did::JobStarts(1, Some("a")),
            Did::Call("b", "d"),
            Did::JobEnds(1, Some("c")),
        ]);
        // The job's end comes just before the line that ends the call.
        let ended = lines.remove(6);
        lines.insert(4, ended);
        for (line, seq) in lines.iter_mut().zip(0..) {
            line.seq = seq;
        }
        let history = DiskHistory::since(&lines, 0, "d");
        let pairs = history.stretches.iter().map(|stretch| {
            let SnapshotPair { before, after } = &stretch.between;
            (before.as_str(), after.as_str(), stretch.jobs.clone())
        });
        assert_eq!(
            pairs.collect::<Vec<_>>(),
            [("a", "b", vec![1]), ("b", "d", vec![1]), ("d", "d", vec![])]
        );
        assert_eq!(history.job_runs[0].after.as_deref(), Some("c"));
    }

    #[test]
    fn a_change_beside_a_job_and_a_cut_off_call_needs_both_to_be_included() {
        let mut story = Story::new(
            &[
                ("a", &[("x", "1")]),
                ("b", &[("x", "2")]),
                ("c", &[("x", "3")]),
            ],
            vec![
                Did::JobStarts(1, Some("a")),
                Did::CutOffCall("b", "c"),
                Did::JobEnds(1, Some("c")),
            ],
        );
        assert_eq!(
            left_alone(&story.plan("c")),
            [left("x", LeftAloneReason::CutOff)]
        );
        story.include.interrupted = true;
        assert_eq!(left_alone(&story.plan("c")), [left("x", beside(&[1]))]);
        story.include.job_changes = true;
        assert_eq!(restored(&story.plan("c")), [put_back("x", "3", "1")]);
    }

    #[test]
    fn a_job_that_starts_ends_what_a_cut_off_check_changed() {
        let story = Story::new(
            ONE_MORE_EACH_TIME,
            vec![
                Did::CheckThatNeverEnded("a"),
                Did::JobStarts(1, Some("b")),
                Did::JobEnds(1, Some("c")),
            ],
        );
        assert_eq!(
            left_alone(&story.plan("c")),
            [left("x", LeftAloneReason::CutOff), left("y", beside(&[1]))]
        );
    }

    #[test]
    fn another_session_beside_a_job_holds_its_files_back() {
        let other = OtherCall {
            session_id: "other".to_owned(),
            changed: OtherChanges::Between(SnapshotPair {
                before: "a".to_owned(),
                after: "b".to_owned(),
            }),
            span: Span {
                began: at(3),
                began_by: at(3),
                ended: at(3),
            },
        };
        let mut story = Story::new(
            ONE_MORE_EACH_TIME,
            vec![Did::JobStarts(1, Some("a")), Did::JobEnds(1, Some("c"))],
        );
        story.include.job_changes = true;
        story.others = vec![other];
        let plan = story.plan("c");
        assert_eq!(restored(&plan), [put_back("y", "2", "1")]);
        let session_id = "other".to_owned();
        assert_eq!(
            left_alone(&plan),
            [left("x", LeftAloneReason::OtherSession { session_id })]
        );
    }

    #[test]
    fn a_job_runs_until_its_end_or_until_its_process_is_gone() {
        let runs = |did: &[Did]| {
            let history = DiskHistory::since(&record(did), 0, "z");
            let runs = history.job_runs.into_iter();
            runs.map(|run| (run.before, run.after, run.span.ended, run.end))
                .collect::<Vec<_>>()
        };
        let id = |name: &str| Some(name.to_owned());
        assert_eq!(
            runs(&[Did::JobStarts(1, Some("a")), Did::JobEnds(1, Some("b"))]),
            [(id("a"), id("b"), at(4), RunEnd::Seen)]
        );
        assert_eq!(
            runs(&[Did::JobStarts(1, Some("a")), Did::CallThatCannotWrite]),
            [(id("a"), None, at(4), RunEnd::NotSeen)]
        );
        // The line before the one of the process that took over is the last sign of it.
        assert_eq!(
            runs(&[
                Did::JobStarts(1, None),
                Did::CallThatCannotWrite,
                Did::JobWasCutOff(1, Some("b"))
            ]),
            [(None, id("b"), at(4), RunEnd::CutOff)]
        );
        assert_eq!(
            runs(&[Did::JobStarts(1, None), Did::JobFailsToStart(1)]),
            []
        );
    }

    #[test]
    fn a_job_names_the_latest_snapshot() {
        let lines = record(&[Did::JobStarts(1, Some("a")), Did::JobEnds(1, Some("b"))]);
        assert_eq!(disk_history::latest_snapshot(&lines, 0), Some("b"));
        assert_eq!(disk_history::latest_snapshot(&lines[..3], 0), Some("a"));
    }

    #[test]
    fn the_first_snapshot_shows_the_start_unless_something_could_write_without_one() {
        let start = |did: &[Did]| snapshot_at_the_start(&record(did), "now");
        let [found, today] = ["a", "now"].map(|snapshot| Some(snapshot.to_owned()));
        assert_eq!(start(&[Did::Call("a", "b"), Did::Edit("c", "d")]), found);
        assert_eq!(start(&[Did::JobStarts(1, Some("a"))]), found);
        assert_eq!(start(&[Did::CallThatNeverEnded("a")]), found);
        assert_eq!(start(&[Did::CallThatCannotWrite]), today);
        assert_eq!(start(&[]), today);
        assert_eq!(start(&[Did::CallWithNoSnapshot, Did::Call("a", "b")]), None);
        assert_eq!(start(&[Did::JobStarts(1, None), Did::Call("a", "b")]), None);
    }

    #[test]
    fn a_path_that_moved_in_or_out_of_coverage_is_left_alone() {
        let story = Story::new(
            &[
                ("a", &[("big", "1"), ("grows", "1"), ("x", "1")]),
                // One file grows past the limit. A folder is no longer ignored.
                (
                    "b",
                    &[("big", "?"), ("build/o", "2"), ("grows", "?"), ("x", "2")],
                ),
                // It shrinks back under the limit.
                (
                    "c",
                    &[("big", "3"), ("build/o", "2"), ("grows", "?"), ("x", "2")],
                ),
                ("before", &[("build/o", "?")]),
            ],
            vec![Did::Call("a", "b"), Did::Call("b", "c")],
        );
        let plan = story.plan("c");
        assert_eq!(
            restored(&plan),
            [put_back("build/o", "2", "nothing"), put_back("x", "2", "1")]
        );
        assert_eq!(
            left_alone(&plan),
            [
                left("big", LeftAloneReason::CoverageChanged),
                left("grows", LeftAloneReason::CoverageChanged),
            ]
        );
        let story = Story::new(story.disk, vec![Did::Call("before", "c")]);
        let left_out = left_alone(&story.plan("c"));
        assert!(left_out.contains(&left("build/o", LeftAloneReason::CoverageChanged)));
    }

    #[test]
    fn a_nested_repository_is_never_put_back() {
        let pair = SnapshotPair {
            before: "a".to_owned(),
            after: "b".to_owned(),
        };
        let gone = PathChange {
            path: WorkspacePath::new("vendor/lib").unwrap(),
            before: AtPath::Repository,
            after: AtPath::Nothing,
        };
        let history = DiskHistory::since(&record(&[Did::Call("a", "b")]), 0, "b");
        let changes = Changes::from([(
            pair,
            Difference {
                changes: vec![gone],
                ..Difference::default()
            },
        )]);
        let plan = sort_out(&history, &[], &changes, Include::default());
        assert_eq!(plan.restore, []);
        assert_eq!(
            left_alone(&plan),
            [left("vendor/lib", LeftAloneReason::CoverageChanged)]
        );
    }

    #[test]
    fn what_another_session_changed_beside_a_call_is_left_alone() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("x", "1"), ("y", "1")]),
            ("b", &[("x", "2"), ("y", "2")]),
            ("other", &[("x", "1"), ("y", "2")]),
        ];
        let call = |began, ended| OtherCall {
            session_id: "s-2".to_owned(),
            changed: OtherChanges::Between(SnapshotPair {
                before: "a".to_owned(),
                after: "other".to_owned(),
            }),
            span: Span {
                began: at(began),
                began_by: at(began),
                ended: at(ended),
            },
        };
        let plan = |call: OtherCall| {
            let mut story = Story::new(disk, vec![Did::CallWithNoSnapshot, Did::Call("a", "b")]);
            story.others.push(call);
            story.plan("b")
        };
        let by_other = LeftAloneReason::OtherSession {
            session_id: "s-2".to_owned(),
        };
        // The session's call ran from after line 2 to line 4.
        for beside in [call(1, 2), call(3, 3), call(4, 9)] {
            let plan = plan(beside);
            assert_eq!(restored(&plan), [put_back("x", "2", "1")]);
            assert_eq!(left_alone(&plan), [left("y", by_other.clone())]);
        }
        for apart in [call(0, 1), call(5, 9)] {
            assert_eq!(plan(apart).left_alone, []);
        }
    }

    #[test]
    fn beside_a_call_of_which_nothing_is_known_everything_is_left_alone() {
        let disk: &[(&str, Files)] = &[
            ("a", &[("x", "1"), ("y", "1")]),
            ("b", &[("x", "2"), ("y", "1")]),
            ("c", &[("x", "2"), ("y", "2")]),
        ];
        let plan = |changed: &OtherChanges, include_interrupted| {
            // The first call ran from after line 0 to line 2 and the second from there to line 4.
            let mut story = Story::new(disk, vec![Did::Call("a", "b"), Did::Call("b", "c")]);
            story.include.interrupted = include_interrupted;
            story.others.push(OtherCall {
                session_id: "s-2".to_owned(),
                changed: changed.clone(),
                span: Span {
                    began: at(3),
                    began_by: at(3),
                    ended: at(9),
                },
            });
            story.plan("c")
        };
        let x = put_back("x", "2", "1");
        let session_id = "s-2".to_owned();
        let by_other = LeftAloneReason::OtherSession { session_id };
        for include_interrupted in [false, true] {
            let plan = plan(&OtherChanges::NotKnown, include_interrupted);
            assert_eq!(restored(&plan), std::slice::from_ref(&x));
            assert_eq!(left_alone(&plan), [left("y", by_other.clone())]);
        }
        let left_out = plan(&OtherChanges::CutOff, false);
        assert_eq!(restored(&left_out), std::slice::from_ref(&x));
        assert_eq!(left_alone(&left_out), [left("y", LeftAloneReason::CutOff)]);
        let included = plan(&OtherChanges::CutOff, true);
        assert_eq!(restored(&included), [x, put_back("y", "2", "1")]);
    }

    #[test]
    fn a_call_that_never_ended_is_cut_off_until_now() {
        let disk: &[(&str, Files)] = &[("a", &[("x", "1")]), ("now", &[("x", "2")])];
        let mut story = Story::new(disk, vec![Did::CallThatNeverEnded("a")]);
        let plan = story.plan("now");
        assert_eq!(left_alone(&plan), [left("x", LeftAloneReason::CutOff)]);
        assert_eq!(plan.calls_without_checkpoint, 0);
        story.include.interrupted = true;
        assert_eq!(restored(&story.plan("now")), [put_back("x", "2", "1")]);
    }

    #[test]
    fn permission_bits_someone_else_set_are_kept() {
        let mode = |disk: &'static [(&'static str, Files)], did: Vec<Did>, now: &str| {
            let plan = Story::new(disk, did).plan(now);
            match &plan.restore[..] {
                [
                    PathToRestore {
                        then: Some(Stored::File { mode, .. }),
                        ..
                    },
                ] => *mode,
                other => panic!("one file is put back: {other:?}"),
            }
        };
        let two_calls = || vec![Did::Call("a", "b"), Did::Call("c", "d")];
        let after = mode(
            &[
                ("a", &[("x", "1")]),
                ("b", &[("x", "2")]),
                ("now", &[("x", "2 600")]),
            ],
            vec![Did::Call("a", "b")],
            "now",
        );
        assert_eq!(after, 0o600);
        let between = mode(
            &[
                ("a", &[("x", "1")]),
                ("b", &[("x", "2")]),
                ("c", &[("x", "2 600")]),
                ("d", &[("x", "3 600")]),
            ],
            two_calls(),
            "d",
        );
        assert_eq!(between, 0o600);
        let before = mode(
            &[
                ("a", &[("x", "1"), ("y", "1")]),
                ("b", &[("x", "1"), ("y", "1")]),
                ("c", &[("x", "1 600"), ("y", "1")]),
                ("d", &[("y", "1")]),
            ],
            two_calls(),
            "d",
        );
        assert_eq!(before, 0o600);
        // Bits the session itself changed with the contents go back.
        let own = mode(
            &[("a", &[("x", "1 600")]), ("b", &[("x", "2")])],
            vec![Did::Call("a", "b")],
            "b",
        );
        assert_eq!(own, 0o600);
    }

    #[test]
    fn folders_that_the_rewind_empties_are_named_deepest_first() {
        let story = Story::new(
            &[
                (
                    "a",
                    &[("deleted/by/user", "1"), ("file", "1"), ("moved/old", "1")],
                ),
                (
                    "b",
                    &[
                        ("deleted/by/user", "1"),
                        ("deleted/by/halter", "2"),
                        ("file/in/folder", "2"),
                        ("moved/new", "2"),
                        ("new/deep/one", "2"),
                        ("new/two", "2"),
                    ],
                ),
                (
                    "c",
                    &[
                        ("deleted/by/halter", "2"),
                        ("file/in/folder", "2"),
                        ("moved/new", "2"),
                        ("new/deep/one", "2"),
                        ("new/two", "2"),
                    ],
                ),
            ],
            vec![Did::Call("a", "b")],
        );
        let plan = story.plan("c");
        let folders: Vec<_> = plan
            .emptied_folders
            .iter()
            .map(ToString::to_string)
            .collect();
        // `file` was a file at the target, and the other two held something.
        assert_eq!(folders, ["new/deep", "new", "file/in"]);
    }
}
