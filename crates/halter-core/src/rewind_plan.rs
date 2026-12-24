//! Works out which files a rewind puts back, from the record and the checkpoint store. It
//! changes nothing.
//!
//! A rewind takes back what Halter's calls changed after its target and nothing else. The
//! snapshots around each call tell the two apart: what differs across a call is the call's, and
//! what differs between two calls is someone else's.

mod disk_history;
pub(crate) mod not_covered;
pub mod other_calls;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::iter::successors;

use crate::checkpoint_store::difference::{AtPath, PathChange, SnapshotPair};
use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::event::Line;
use crate::receipt::{
    FilesUntouched, LeftAloneReason, NotTracked, RepositoryChange, RestoreAction, RestoredPath,
};
use crate::rewind_plan::disk_history::{DiskHistory, Span, Whose};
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
    /// Whether to put back what changed while a command was cut off as well.
    pub include_interrupted: bool,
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
/// - A path that only others changed is in neither list.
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
    let mut plan = sort_out(&history, others, &changes, request.include_interrupted);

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

    let restored = plan.restore.iter().map(|path| &path.path);
    let told = restored.chain(plan.left_alone.iter().map(|(path, _)| path));
    (plan.not_tracked, plan.repository) =
        not_covered_between(&history.overall, &told.collect(), jobs, clock).await?;
    Ok(plan)
}

/// What the snapshots of `pair` don't cover, without the paths that are `told` of elsewhere, and
/// how the user's repository moved between the two.
async fn not_covered_between(
    pair: &SnapshotPair,
    told: &BTreeSet<&WorkspacePath>,
    jobs: &StoreJobs,
    clock: &impl Clock,
) -> Result<(NotTracked, Option<RepositoryChange>), FilesUntouched> {
    let ids = [pair.before.clone(), pair.after.clone()];
    let notes = jobs.notes(&ids, clock).await.map_err(store_failed)?;
    let [Some(then), Some(now)] = &notes[..] else {
        return Err(FilesUntouched::SnapshotGone);
    };
    let repository = repository_change(then.repository.as_ref(), now.repository.as_ref());
    Ok((not_tracked(then, now, told), repository))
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
    let latest =
        disk_history::latest_snapshot(lines, target).ok_or(FilesUntouched::SnapshotGone)?;
    let history = DiskHistory::since(lines, target, latest);
    let changes = compare_all(&history, &[], jobs, clock).await?;
    let plan = sort_out(&history, &[], &changes, true);
    let put_back = plan.restore.into_iter().map(|path| path.path);
    let left = plan.left_alone.into_iter().map(|(path, _)| path);
    let mut paths: Vec<WorkspacePath> = put_back.chain(left).collect();
    paths.sort();
    let told = paths.iter().collect();
    // The paths are worth telling without what the snapshots don't cover.
    let not_covered = not_covered_between(&history.overall, &told, jobs, clock).await;
    let not_covered_unread = not_covered.is_err();
    let (not_tracked, repository) = not_covered.unwrap_or_default();
    Ok(ChangedBySession {
        paths,
        not_tracked,
        repository,
        not_covered_unread,
        calls_without_checkpoint: plan.calls_without_checkpoint,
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
    for pairs in pairs_to_compare(history, others).chunks(PAIRS_AT_ONCE) {
        let compared = jobs.compare(pairs, clock).await.map_err(store_failed)?;
        let compared = pairs.iter().cloned().zip(compared);
        changes.extend(compared.filter_map(|(pair, changed)| Some((pair, changed?))));
    }
    if own_pairs(history).any(|pair| !changes.contains_key(pair)) {
        return Err(FilesUntouched::SnapshotGone);
    }
    Ok(changes)
}

/// What differs between two snapshots, for each pair that was compared.
type Changes = HashMap<SnapshotPair, Vec<PathChange>>;

/// The changes between a pair of snapshots. Two that are the same one are never compared.
fn changed_in<'a>(changes: &'a Changes, pair: &SnapshotPair) -> &'a [PathChange] {
    changes.get(pair).map_or(&[], Vec::as_slice)
}

/// Every pair of different snapshots that the rule needs, each once.
fn pairs_to_compare(history: &DiskHistory, others: &[OtherCall]) -> Vec<SnapshotPair> {
    let beside = calls_beside(history, others).filter_map(|call| match &call.changed {
        OtherChanges::Between(pair) => Some(pair),
        OtherChanges::CutOff | OtherChanges::NotKnown => None,
    });
    let pairs: HashSet<SnapshotPair> = own_pairs(history)
        .chain(beside.filter(|pair| pair.before != pair.after))
        .cloned()
        .collect();
    pairs.into_iter().collect()
}

/// The pairs of different snapshots of the session itself.
fn own_pairs(history: &DiskHistory) -> impl Iterator<Item = &SnapshotPair> {
    let stretches = history.stretches.iter().map(|stretch| &stretch.between);
    stretches
        .chain([&history.overall])
        .filter(|pair| pair.before != pair.after)
}

/// The calls of other sessions that ran while one of the session's own ran. What any other call
/// changed lies in a stretch that is someone else's anyway.
fn calls_beside<'a>(
    history: &DiskHistory,
    others: &'a [OtherCall],
) -> impl Iterator<Item = &'a OtherCall> {
    let own: Vec<Span> = history
        .stretches
        .iter()
        .filter_map(|stretch| match stretch.whose {
            Whose::Session(span) | Whose::CutOff(span) => Some(span),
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

/// Puts every path the session changed on the list of those to put back or of those to leave.
fn sort_out(
    history: &DiskHistory,
    others: &[OtherCall],
    changes: &Changes,
    include_interrupted: bool,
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
            .filter(|story| story.by_session || story.cut_off)
        else {
            continue;
        };
        let cut_off = story.cut_off && !include_interrupted;
        let stays = story.stays.take();
        let stays = stays.or(cut_off.then_some(LeftAloneReason::CutOff));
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
                });
            }
            (Some(reason), Ok(_), Ok(_)) => plan.left_alone.push((path, reason)),
            (_, Err(NotHeld), _) | (_, _, Err(NotHeld)) => {
                plan.left_alone
                    .push((path, LeftAloneReason::CoverageChanged));
            }
        }
    }
    plan.emptied_folders = emptied_folders(&plan.restore, overall);
    plan
}

/// What every stretch and every call beside them says about each path that changed in it.
fn stories<'a>(
    history: &DiskHistory,
    others: &[OtherCall],
    changes: &'a Changes,
) -> HashMap<&'a WorkspacePath, PathStory> {
    let mut stories: HashMap<&WorkspacePath, PathStory> = HashMap::new();
    for stretch in &history.stretches {
        let beside = match stretch.whose {
            Whose::Session(span) | Whose::CutOff(span) => unknown_beside(span, others, changes),
            Whose::Others => Unknown::default(),
        };
        for change in changed_in(changes, &stretch.between) {
            let story = stories.entry(&change.path).or_default();
            story.cut_off |= beside.cut_off;
            if let Some(session_id) = &beside.session_id {
                story.stays.get_or_insert(LeftAloneReason::OtherSession {
                    session_id: session_id.clone(),
                });
            }
            match stretch.whose {
                Whose::Session(_) => {
                    story.by_session = true;
                    story.follow_mode(change);
                }
                Whose::CutOff(_) => {
                    story.cut_off = true;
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
    for call in calls_beside(history, others) {
        let OtherChanges::Between(pair) = &call.changed else {
            continue;
        };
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
struct NotHeld;

/// The file or link a snapshot holds at a path, or none when it says that nothing is there.
fn stored(at: &AtPath) -> Result<Option<Stored>, NotHeld> {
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
    use crate::rewind_plan::disk_history::Stretch;

    /// What a made-up snapshot holds: contents by path, with `?` for a path it does not cover.
    /// Permission bits other than 0644 come after the contents, as in `1 600`.
    type Files = &'static [(&'static str, &'static str)];

    /// Something a made-up session did, each with the snapshots before and after it.
    enum Did {
        Call(&'static str, &'static str),
        CutOffCall(&'static str, &'static str),
        Check(&'static str, &'static str),
        CallWithNoSnapshotAfter(&'static str),
        CallWithNoSnapshot,
        CallThatCannotWrite,
        CallThatNeverEnded(&'static str),
        CheckThatNeverEnded(&'static str),
        Rewind(u64, &'static str, &'static str),
        CutOffRewind(u64, &'static str, &'static str),
        RewindWithNoSnapshotAfter(u64, &'static str),
        RewindOfTheConversation(u64),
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

    /// A record in which each thing the session did has two lines, after a line 0 that stands
    /// for all that came before.
    fn record(did: &[Did]) -> Vec<Line> {
        let started = |before: Option<&str>| {
            json!({"type": "tool_call_started", "call_id": "c", "name": "shell", "input": {},
                "before_sha256": null, "after_sha256": null, "workspace_before": before})
        };
        let finished = |after: Option<&str>, late: bool| {
            json!({"type": "tool_call_finished", "call_id": "c", "status": "completed",
                "output": "", "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0, "workspace_after": after, "closed_late": late})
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
        let prompt = json!({"type": "prompt_started", "prompt": 1, "text": "Go"});
        let entries = did.iter().flat_map(|did| match *did {
            Did::Call(before, after) => [started(Some(before)), finished(Some(after), false)],
            Did::CutOffCall(before, after) => [started(Some(before)), finished(Some(after), true)],
            Did::Check(before, after) => [
                json!({"type": "check_started", "command": "make test",
                    "workspace_before": before}),
                json!({"type": "check_finished", "status": "completed", "output": "",
                    "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0,
                    "workspace_after": after}),
            ],
            Did::CallWithNoSnapshotAfter(before) => [started(Some(before)), finished(None, false)],
            Did::CallWithNoSnapshot => [started(None), finished(None, false)],
            Did::CallThatCannotWrite => {
                let mut started = started(None);
                started["cannot_write_workspace"] = json!(true);
                [started, finished(None, false)]
            }
            Did::CallThatNeverEnded(before) => [started(Some(before)), prompt.clone()],
            Did::CheckThatNeverEnded(before) => [
                json!({"type": "check_started", "command": "make test",
                    "workspace_before": before}),
                prompt.clone(),
            ],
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

    /// The changes between two made-up snapshots.
    fn compare(before: Files, after: Files) -> Vec<PathChange> {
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
        let contents = |at: &AtPath| match at {
            AtPath::File { contents, .. } => Some(contents.clone()),
            _ => None,
        };
        let paths: BTreeSet<_> = before.keys().chain(after.keys()).collect();
        paths
            .into_iter()
            .filter(|path| before.get(*path) != after.get(*path))
            .map(|path| PathChange {
                path: WorkspacePath::new(*path).unwrap(),
                before: said(before.get(path)),
                after: said(after.get(path)),
            })
            // The store tells no change of permission bits alone.
            .filter(|change| {
                let same = contents(&change.before) == contents(&change.after);
                !same || contents(&change.before).is_none()
            })
            .collect()
    }

    /// A made-up session, with what each of its snapshots holds.
    struct Story {
        disk: &'static [(&'static str, Files)],
        did: Vec<Did>,
        target: u64,
        include_interrupted: bool,
        others: Vec<OtherCall>,
    }

    impl Story {
        fn new(disk: &'static [(&'static str, Files)], did: Vec<Did>) -> Story {
            Story {
                disk,
                did,
                target: 0,
                include_interrupted: false,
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
            let changes = pairs_to_compare(&history, &self.others)
                .into_iter()
                .map(|pair| {
                    let changed = compare(files(&pair.before), files(&pair.after));
                    (pair, changed)
                })
                .collect();
            sort_out(&history, &self.others, &changes, self.include_interrupted)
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
            story.include_interrupted = true;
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

    // Halter died as the check ran, and the next process ran it again or did something else.
    #[test]
    fn what_a_cut_off_check_changed_ends_with_the_next_first_snapshot() {
        let pair = |before: &str, after: &str| SnapshotPair {
            before: before.to_owned(),
            after: after.to_owned(),
        };
        let cut_off = Whose::CutOff(Span {
            began: at(2),
            began_by: at(3),
            ended: at(4),
        });
        for again in [Did::Check("c", "d"), Did::Call("c", "d")] {
            let did = vec![Did::Call("a", "b"), Did::CheckThatNeverEnded("b"), again];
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
    fn a_run_of_the_check_names_the_latest_snapshot() {
        let lines = record(&[Did::Call("a", "b"), Did::Check("c", "d")]);
        assert_eq!(disk_history::latest_snapshot(&lines, 0), Some("d"));
        // Killed while the check ran.
        assert_eq!(disk_history::latest_snapshot(&lines[..4], 0), Some("c"));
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
        let changes = Changes::from([(pair, vec![gone])]);
        let plan = sort_out(&history, &[], &changes, false);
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
            story.include_interrupted = include_interrupted;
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
        story.include_interrupted = true;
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
