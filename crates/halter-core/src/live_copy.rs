//! The copy of a workspace that a running program keeps in the checkpoint store, so that a
//! checkpoint costs only what changed.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::Sender;
use tokio::sync::{Mutex, watch};

use crate::checkpoint_store::changed_files::ToSnapshot;
use crate::checkpoint_store::serve_job::CopyProgress;
use crate::checkpoint_store::snapshot::{SnapshotProgress, failure};
use crate::checkpoint_store::sorting::SnapshotLimits;
use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::checkpoints::{CheckpointFailure, KEPT_FREE};
use crate::clock::Clock;
use crate::grant::Mask;
use crate::rewind::masked_failure;
use crate::session::Event;
use crate::shared_watch::SharedWatch;
use crate::workspace_path::WorkspacePath;
use crate::workspace_watch::{Changes, WatchFailure, WorkspaceWatch};

/// How often a snapshot starts over because the ignore rules changed under it, or because the system
/// dropped reports of changes.
const TRIES: usize = 5;

/// How long snapshots wait at most for a copy that was whole to be so again, after the system
/// dropped reports of changes.
///
/// It drops them when a command changes tens of thousands of files at once. The copy then looks at
/// everything, which takes seconds. A snapshot on a part of it could only name the files that the
/// command made, and a rewind would not remove them.
const WHOLE_AGAIN_LIMIT: Duration = Duration::from_mins(1);

/// How long one waits for that while a person or the model looks on and can't stop the wait.
const SHORT_WAIT: Duration = Duration::from_secs(5);

/// How far the copy is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyStage {
    /// Nothing is copied yet.
    Starting,
    /// It goes on in the background.
    Copying,
    /// It waits, since the disk has less room than Halter leaves free.
    LowDisk {
        /// How many bytes are free.
        free: u64,
    },
    /// Every folder has been looked at.
    Whole,
    /// It stopped. The next snapshot has it try again.
    Failed(CheckpointFailure),
}

/// How far the copy is, for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyState {
    /// What it does now.
    pub stage: CopyStage,
    /// How many files it holds.
    pub files: u64,
    /// How many folders the system should let each user watch, when that is what is missing.
    pub watches_to_allow: Option<u64>,
}

/// How far the copy is, and what of it can be used.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Progress {
    stage: CopyStage,
    /// Whether a snapshot can go on top of it. It leaves out what is not copied yet.
    has_begun: bool,
    /// How many files it holds.
    files: u64,
    /// How many folders the system should let each user watch, as the last snapshot found.
    watches_to_allow: Option<u64>,
    /// Until when snapshots wait for it to be whole, by [`Clock::awake`]. It is there from when the
    /// system dropped reports of changes to a whole one until a snapshot is on a whole one again.
    whole_by: Option<Duration>,
}

const NOT_BEGUN: Progress = Progress {
    stage: CopyStage::Starting,
    has_begun: false,
    files: 0,
    watches_to_allow: None,
    whole_by: None,
};

/// What a snapshot is for, as far as it changes how it is taken.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SnapshotNeeds<'a> {
    /// The files that are in it even when the workspace is still being copied.
    pub(crate) wanted: &'a [WorkspacePath],
    /// How many bytes the disk has to have free.
    pub(crate) least_free: u64,
    /// How long it can wait for a copy that was whole to be so again.
    pub(crate) patience: Duration,
}

impl<'a> SnapshotNeeds<'a> {
    /// Those of one around a command or an edit, which the caller gives up on after `limit`.
    pub(crate) fn of_a_call(wanted: &'a [WorkspacePath], limit: Duration) -> SnapshotNeeds<'a> {
        SnapshotNeeds {
            wanted,
            least_free: KEPT_FREE,
            // The other half is for the snapshot, since one on a part of the copy is better than none.
            patience: WHOLE_AGAIN_LIMIT.min(limit / 2),
        }
    }

    /// Those of one after a background job, whose end is told only once it is taken.
    pub(crate) fn of_a_job() -> SnapshotNeeds<'static> {
        SnapshotNeeds {
            wanted: &[],
            least_free: KEPT_FREE,
            patience: SHORT_WAIT,
        }
    }

    /// Those of one around a rewind. It is taken on a disk that is nearly full too, since what the
    /// rewind takes back can be what filled it.
    pub(crate) fn of_a_rewind(wanted: &'a [WorkspacePath]) -> SnapshotNeeds<'a> {
        SnapshotNeeds {
            wanted,
            least_free: 0,
            patience: SHORT_WAIT,
        }
    }
}

/// The shortest time between two states of the copy that the user is told of.
const BETWEEN_STATES: Duration = Duration::from_millis(250);

/// Why there is no snapshot on the copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoSnapshot {
    /// Nobody can tell what changed in the workspace, now or ever, so the copy cannot be relied on.
    NotWatched,
    /// The copy was whole and starts over, since the system dropped reports of changes. After
    /// [`LiveCopy::is_whole_again`] the next try can hold all of them.
    StartsOver,
    /// It failed. The next one can succeed.
    Failed(CheckpointFailure),
}

/// The copy of one workspace, for as long as the program runs. Its clones are the same copy, so
/// all the program's sessions can share it.
#[derive(Clone)]
pub struct LiveCopy {
    /// What works on the store. Each session has its own, since they run in its sandbox.
    jobs: StoreJobs,
    shared: Arc<Copy>,
}

struct Copy {
    limits: SnapshotLimits,
    /// The running program's id, which no other one has.
    program: String,
    watch: SharedWatch,
    /// Held by whoever does the copying.
    turn: Mutex<()>,
    progress: watch::Sender<Progress>,
    /// What changed and is in no snapshot yet. Held while one is taken.
    not_taken: Mutex<NotTaken>,
}

#[derive(Default)]
struct NotTaken {
    changed: BTreeSet<WorkspacePath>,
    permissions: BTreeSet<WorkspacePath>,
    lost_track: bool,
    /// What changed since the last snapshot of each session that has one on this copy.
    since: HashMap<String, BTreeSet<WorkspacePath>>,
}

impl fmt::Debug for LiveCopy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("LiveCopy")
            .field(&self.shared.program)
            .finish()
    }
}

impl LiveCopy {
    /// A copy in the store that `jobs` works on, for the running program with the id `program`.
    /// Nothing happens before somebody asks for something.
    pub(crate) fn new(jobs: StoreJobs, program: String, limits: SnapshotLimits) -> LiveCopy {
        let paths = jobs.paths();
        let shared = Arc::new(Copy {
            watch: SharedWatch::new(
                paths.workspace.clone(),
                paths.store.clone(),
                program.clone(),
            ),
            limits,
            program,
            turn: Mutex::new(()),
            progress: watch::Sender::new(NOT_BEGUN),
            not_taken: Mutex::default(),
        });
        LiveCopy { jobs, shared }
    }

    /// The copy that `earlier` has, worked on by the jobs of this one, when both cover the same
    /// files of one workspace.
    pub(crate) fn shared_with(&self, earlier: &LiveCopy) -> Option<LiveCopy> {
        let is_the_same =
            self.jobs.cover_the_same(&earlier.jobs) && self.shared.limits == earlier.shared.limits;
        is_the_same.then(|| LiveCopy {
            jobs: self.jobs.clone(),
            shared: earlier.shared.clone(),
        })
    }

    /// Whether the copy can be relied on: whether the system tells what changes in the workspace.
    /// The first call starts to listen, and each waits until every folder is watched.
    pub(crate) async fn is_watched(&self) -> bool {
        match self.watch() {
            Ok(watch) => watch.is_watching().await.is_ok(),
            Err(_) => false,
        }
    }

    /// Copies the workspace, and goes on whenever a part of the copy is missing again. It returns
    /// only when nobody can tell what changes in the workspace.
    ///
    /// Several can call this at once, and one of them does the work. When its future is dropped,
    /// the next one goes on from the last group of files.
    pub(crate) async fn keep(&self) {
        let _turn = self.shared.turn.lock().await;
        let mut progress = self.shared.progress.subscribe();
        // What changes from here on is told, so the copy may look at the workspace.
        while self.is_watched().await {
            let is_wanted = |progress: &Progress| match progress.stage {
                CopyStage::Starting | CopyStage::Copying | CopyStage::LowDisk { .. } => true,
                CopyStage::Whole | CopyStage::Failed(_) => false,
            };
            let wanted = progress.wait_for(is_wanted).await;
            drop(wanted.expect("the sender lives as long as this"));
            let mut hear = |copied| self.now(|progress| progress.go_on(copied));
            let copying = self
                .jobs
                .copy(&self.shared.program, &self.shared.limits, &mut hear);
            if let Err(failure) = copying.await {
                self.now(|progress| progress.stage = CopyStage::Failed(failure));
            }
        }
    }

    /// Tells `client` how far the copy is, now and whenever that changes, but not more often than a
    /// person can read. Credentials that `mask` knows are hidden in it. Once nobody can tell any
    /// more what changes in the workspace, it says that there is no copy and returns. It returns at
    /// once when nobody ever could, and when the client has gone.
    pub(crate) async fn tell(&self, client: &Sender<Event>, clock: &impl Clock, mask: &Mask) {
        let Ok(watch) = self.watch() else {
            return;
        };
        if watch.is_watching().await.is_err() {
            return;
        }
        let mut progress = self.shared.progress.subscribe();
        progress.mark_changed();
        loop {
            tokio::select! {
                biased;
                () = watch.has_ended() => break,
                changed = progress.changed() => changed.expect("the sender lives as long as this"),
            }
            let state = progress.borrow_and_update().state(mask);
            if client
                .send(Event::WorkspaceCopy(Some(state)))
                .await
                .is_err()
            {
                return;
            }
            clock.sleep(BETWEEN_STATES).await;
        }
        // It fails when the client has gone.
        let _ = client.send(Event::WorkspaceCopy(None)).await;
    }

    /// Waits until the copy holds the whole workspace, or returns why it stopped before. One that
    /// had stopped or waited for room is asked to go on first, since the reason can be gone.
    /// Somebody has to call [`LiveCopy::keep`] meanwhile.
    pub(crate) async fn is_whole(&self) -> Result<(), CheckpointFailure> {
        self.now(|progress| {
            if let CopyStage::Failed(_) | CopyStage::LowDisk { .. } = progress.stage {
                progress.stage = CopyStage::Starting;
            }
        });
        self.until(|progress| progress.stage == CopyStage::Whole)
            .await
    }

    /// Waits until a snapshot can go on top of the copy, or returns why none can. That takes a
    /// moment after the start. A copy that stopped is asked to go on. Somebody has to call
    /// [`LiveCopy::keep`] meanwhile.
    pub(crate) async fn has_begun(&self) -> Result<(), CheckpointFailure> {
        self.now(|progress| {
            if let CopyStage::Failed(_) = progress.stage {
                progress.stage = CopyStage::Starting;
            }
        });
        self.until(|progress| progress.has_begun).await
    }

    async fn until(&self, is_there: impl Fn(&Progress) -> bool) -> Result<(), CheckpointFailure> {
        let mut progress = self.shared.progress.subscribe();
        let ended = |progress: &Progress| match &progress.stage {
            CopyStage::Failed(failure) => Some(failure.clone()),
            CopyStage::LowDisk { free } => Some(CheckpointFailure::LowDisk { free: *free }),
            CopyStage::Starting | CopyStage::Copying | CopyStage::Whole => None,
        };
        let there = progress.wait_for(|progress| is_there(progress) || ended(progress).is_some());
        let there = there.await.expect("the sender lives as long as this");
        if is_there(&there) {
            return Ok(());
        }
        ended(&there).map_or(Ok(()), Err)
    }

    /// Takes a snapshot for `session` of the workspace as it is now, with all that was finished
    /// before this call and for what it `needs`. It leaves out by name what is not copied yet,
    /// except for the wanted files. Returns its id. Somebody has to call [`LiveCopy::keep`]
    /// meanwhile.
    ///
    /// `progress` hears how far it is when thousands of files changed. When it fails or its future
    /// is dropped, the next one holds what this one would have. After one that took too long, that
    /// is once the copy holds the many files that changed.
    ///
    /// Until `patient_until`, by [`Clock::awake`], it leaves the wait for a copy that starts over to
    /// the caller, so that nobody else has to wait for it.
    pub(crate) async fn snapshot(
        &self,
        session: &str,
        needs: SnapshotNeeds<'_>,
        patient_until: Duration,
        clock: &impl Clock,
        progress: &mut (impl FnMut(SnapshotProgress) + Send),
    ) -> Result<String, NoSnapshot> {
        let watch = self.watch().map_err(|_| NoSnapshot::NotWatched)?;
        for _ in 0..TRIES {
            watch.is_watching().await?;
            self.has_begun().await?;
            self.jobs.expect_a_command(clock);
            let mut not_taken = self.shared.not_taken.lock().await;
            not_taken.add(watch.changes(clock).await?);
            self.look_at_the_limit(watch.watches_to_allow());
            let paths = ToSnapshot {
                changed: not_taken.changed.iter().cloned().collect(),
                permissions: not_taken.permissions.iter().cloned().collect(),
                wanted: needs.wanted.to_vec(),
                never_told: watch.not_watched(),
                since_last: not_taken
                    .since
                    .get(session)
                    .map(|paths| paths.iter().cloned().collect()),
                lost_track: not_taken.lost_track,
            };
            let jobs = &self.jobs;
            let program = &self.shared.program;
            let limits = &self.shared.limits;
            let whose = (session, program.as_str());
            let least_free = needs.least_free;
            let taken = jobs.snapshot_on_copy(whose, paths, limits, least_free, clock, progress);
            let taken = taken.await;
            if taken == Err(CheckpointFailure::TimedOut) {
                // The next try would take as long. The copy gets there group by group.
                not_taken.lost_track = true;
            }
            let taken = taken?;
            let Some(id) = taken else {
                // The copy looks at everything again.
                let lost_track = std::mem::take(&mut *not_taken).lost_track;
                self.now(|progress| progress.start_over(lost_track, clock.awake()));
                if self.time_to_be_whole(patient_until, clock).is_some() {
                    return Err(NoSnapshot::StartsOver);
                }
                continue;
            };
            not_taken.changed.clear();
            not_taken.permissions.clear();
            not_taken.since.insert(session.to_owned(), BTreeSet::new());
            self.shared.progress.send_if_modified(Progress::is_used);
            return Ok(id);
        }
        Err(failure("the copy of the workspace kept starting over").into())
    }

    /// Waits until a copy that was whole before the system dropped reports of changes is so again.
    /// It does not wait once the copy stops, after `patient_until` by [`Clock::awake`], or more than
    /// a minute after the copy started over. Somebody has to call [`LiveCopy::keep`] meanwhile.
    pub(crate) async fn is_whole_again(&self, patient_until: Duration, clock: &impl Clock) {
        let Some(left) = self.time_to_be_whole(patient_until, clock) else {
            return;
        };
        tokio::select! {
            biased;
            // Why it stopped is for the snapshot to tell, if it can't go on top of it either.
            _ = self.until(|progress| progress.stage == CopyStage::Whole) => (),
            () = clock.sleep(left) => (),
        }
    }

    /// Whether a patient snapshot waits in [`LiveCopy::is_whole_again`] now.
    pub(crate) fn is_awaited(&self, clock: &impl Clock) -> bool {
        self.shared.progress.borrow().stage != CopyStage::Whole
            && self.time_to_be_whole(Duration::MAX, clock).is_some()
    }

    /// How long a snapshot with patience until `patient_until` waits for the copy to be whole again.
    fn time_to_be_whole(&self, patient_until: Duration, clock: &impl Clock) -> Option<Duration> {
        let whole_by = self.shared.progress.borrow().whole_by?;
        let left = whole_by.min(patient_until).saturating_sub(clock.awake());
        (!left.is_zero()).then_some(left)
    }

    /// The watch that it goes by, for others who want to know what changes in the workspace.
    pub(crate) fn shared_watch(&self) -> &SharedWatch {
        &self.shared.watch
    }

    fn watch(&self) -> Result<&WorkspaceWatch, &WatchFailure> {
        self.shared.watch.started()
    }

    /// Notes how many folders the system should let each user watch, if that is what is missing. A command can make more folders
    /// than it lets this one watch at any time.
    fn look_at_the_limit(&self, watches_to_allow: Option<u64>) {
        self.shared.progress.send_if_modified(|progress| {
            let is_new = progress.watches_to_allow != watches_to_allow;
            progress.watches_to_allow = watches_to_allow;
            is_new
        });
    }

    fn now(&self, change: impl FnOnce(&mut Progress)) {
        self.shared.progress.send_modify(change);
    }
}

impl Progress {
    /// What the user is told of it, without the credentials that `mask` knows.
    fn state(&self, mask: &Mask) -> CopyState {
        let stage = match &self.stage {
            CopyStage::Failed(failure) => CopyStage::Failed(masked_failure(failure.clone(), mask)),
            CopyStage::Starting
            | CopyStage::Copying
            | CopyStage::LowDisk { .. }
            | CopyStage::Whole => self.stage.clone(),
        };
        CopyState {
            stage,
            files: self.files,
            watches_to_allow: self.watches_to_allow,
        }
    }

    /// Has the copy start over, `now` by [`Clock::awake`]. Whether the system `lost_track` of changes
    /// says why.
    fn start_over(&mut self, lost_track: bool, now: Duration) {
        let whole_by = if lost_track && self.stage == CopyStage::Whole {
            Some(now + WHOLE_AGAIN_LIMIT)
        } else {
            self.whole_by
        };
        *self = Progress {
            whole_by,
            ..NOT_BEGUN
        };
    }

    /// Notes that a snapshot went on top of it. Nobody has to hear of that, so it returns false.
    fn is_used(&mut self) -> bool {
        if self.stage == CopyStage::Whole {
            self.whole_by = None;
        }
        false
    }

    fn go_on(&mut self, copied: CopyProgress) {
        self.stage = match copied {
            CopyProgress::LowDisk { free } => CopyStage::LowDisk { free },
            CopyProgress::Copied(group) => {
                self.has_begun = group.has_begun;
                self.files += group.files as u64;
                if group.is_whole {
                    CopyStage::Whole
                } else {
                    CopyStage::Copying
                }
            }
        };
    }
}

impl NotTaken {
    fn add(&mut self, changes: Changes) {
        for paths in self.since.values_mut() {
            paths.extend(changes.changed.iter().cloned());
        }
        self.changed.extend(changes.changed);
        self.permissions.extend(changes.permissions);
        self.lost_track |= changes.lost_track;
    }
}

impl From<CheckpointFailure> for NoSnapshot {
    fn from(failure: CheckpointFailure) -> NoSnapshot {
        NoSnapshot::Failed(failure)
    }
}

impl From<WatchFailure> for NoSnapshot {
    fn from(why: WatchFailure) -> NoSnapshot {
        match why {
            WatchFailure::NothingReported | WatchFailure::Failed { .. } => NoSnapshot::NotWatched,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use jiff::Timestamp;
    use tokio::sync::mpsc;

    use super::*;
    use crate::checkpoint_store::serve_job::StorePaths;
    use crate::checkpoint_store::store_jobs::StorePlace;
    use crate::clock::ManualClock;
    use crate::grant::mask_for;

    #[tokio::test]
    async fn a_client_hears_why_the_copy_stopped_and_what_helps_and_no_credential() {
        let folder = format!("halter-live-copy-{}", std::process::id());
        let folder = std::env::temp_dir().canonicalize().unwrap().join(folder);
        for part in ["work", "store"] {
            fs::create_dir_all(folder.join(part)).unwrap();
        }
        let paths = StorePaths {
            git: "/no/git".into(),
            store: folder.join("store"),
            workspace: folder.join("work"),
        };
        let jobs = StoreJobs::new(StorePlace::Outside("/no/halter".into()), paths);
        let copy = LiveCopy::new(jobs, "run-1".to_owned(), SnapshotLimits::DEFAULT);
        copy.now(|progress| progress.stage = CopyStage::Whole);
        let value = ("CI_TOKEN".into(), "tok-123456789".into());
        let mask = mask_for(&["CI_TOKEN".to_owned()], &[value]);
        let (client, mut events) = mpsc::channel(1);
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let state = |stage, watches_to_allow| CopyState {
            stage,
            files: 0,
            watches_to_allow,
        };
        let failed = |name: &str| {
            CopyStage::Failed(CheckpointFailure::GitFailed {
                problem: format!("{name}/a cannot be read"),
            })
        };
        let hear = async {
            let mut next = async || match events.recv().await {
                Some(Event::WorkspaceCopy(state)) => state,
                other => panic!("the client heard {other:?}"),
            };
            assert_eq!(next().await, Some(state(CopyStage::Whole, None)));
            // A snapshot found it while the copy stayed whole.
            copy.look_at_the_limit(Some(9));
            clock.advance_through_sleep(BETWEEN_STATES).await;
            assert_eq!(next().await, Some(state(CopyStage::Whole, Some(9))));
            copy.look_at_the_limit(None);
            copy.now(|progress| progress.stage = failed("tok-123456789"));
            clock.advance_through_sleep(BETWEEN_STATES).await;
            assert_eq!(next().await, Some(state(failed("[CI_TOKEN]"), None)));
        };
        tokio::select! {
            () = hear => {}
            () = copy.tell(&client, &clock, &mask) => panic!("the copy is told of no more"),
        }
        drop(copy);
        fs::remove_dir_all(folder).unwrap();
    }
}
