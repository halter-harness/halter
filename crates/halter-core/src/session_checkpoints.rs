//! The checkpoints a session's process takes of its workspace: one when it starts, and one just
//! before and just after every call and every background job that can change a file.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::fmt;
use std::future::pending;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::mpsc::{self, Sender};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinSet;

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::difference::{Difference, PathChange, SnapshotPair, Untold};
use crate::checkpoint_store::not_known::NotKnown;
use crate::checkpoint_store::snapshot::SnapshotProgress;
use crate::checkpoint_store::snapshot_note::SnapshotNote;
use crate::checkpoint_store::sorting::SnapshotLimits;
use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::checkpoints::{CheckpointFailure, Checkpoints, CheckpointsOff};
use crate::clock::Clock;
use crate::event::FIRST_VERSION_WITH_CHECKPOINTS;
use crate::grant::Mask;
use crate::live_copy::{LiveCopy, NoSnapshot, SnapshotNeeds};
use crate::policy::CheckpointSettings;
use crate::rewind::{masked_failure, masked_summary};
use crate::rewind_plan::PAIRS_AT_ONCE;
use crate::session::Event;
use crate::shared_watch::SharedWatch;
use crate::workspace_path::WorkspacePath;

const MEBIBYTE: u64 = 1024 * 1024;

/// How long after a session's start its first command waits for the copy of the workspace. A small
/// one is whole by then, and most commands come later than that anyway. A large one goes on being
/// copied, and the command's snapshot leaves out by name what is still missing.
const WAIT_FOR_THE_COPY: Duration = Duration::from_millis(500);

/// Whether a session's process takes checkpoints of the workspace, settled before it starts.
#[derive(Debug, Clone)]
pub enum CheckpointSetup {
    /// It takes them, into this store.
    On(Box<CheckpointStore>),
    /// It takes none, for this reason.
    Off(CheckpointsOff),
}

/// A project's checkpoint store, opened and ready for snapshots.
#[derive(Debug, Clone)]
pub struct CheckpointStore {
    jobs: StoreJobs,
    copy: LiveCopy,
    name: String,
    git_version: String,
    limits: SnapshotLimits,
    keep_days: u32,
}

impl CheckpointStore {
    /// Opens the store that `jobs` works on, or makes it in its folder, which exists. `name` is
    /// the folder's name, for the record, `program` is the id of the running program, which no
    /// other one has, and `settings` say what the store keeps.
    pub async fn open(
        jobs: StoreJobs,
        name: String,
        program: String,
        settings: &CheckpointSettings,
        clock: &impl Clock,
    ) -> Result<CheckpointStore, StoreError> {
        let git_version = jobs.open(clock).await?;
        let own = SnapshotLimits::DEFAULT;
        let limits = SnapshotLimits {
            file_bytes: u64::from(settings.max_file_mb) * MEBIBYTE,
            ignored_file_bytes: own.ignored_file_bytes.filter(|_| settings.ignored_files),
            ..own
        };
        Ok(CheckpointStore {
            copy: LiveCopy::new(jobs.clone(), program, limits),
            jobs,
            name,
            git_version,
            limits,
            keep_days: settings.keep_days,
        })
    }

    /// Has this store go on with the copy of the workspace that `earlier` has, when both cover the
    /// same files of one workspace. Otherwise it makes a copy of its own, and this returns false.
    pub fn share_the_copy_of(&mut self, earlier: &CheckpointStore) -> bool {
        let shared = self.copy.shared_with(&earlier.copy);
        let is_the_same = shared.is_some();
        self.copy = shared.unwrap_or_else(|| self.copy.clone());
        is_the_same
    }
}

impl CheckpointSetup {
    /// What the record says of it.
    pub(crate) fn recorded(&self) -> Checkpoints {
        match self {
            CheckpointSetup::On(store) => Checkpoints::On {
                store: store.name.clone(),
                git_version: store.git_version.clone(),
            },
            CheckpointSetup::Off(reason) => Checkpoints::Off {
                reason: reason.clone(),
            },
        }
    }

    /// The setup of a session whose record is of the format `version`. A format with no place for
    /// checkpoints gets none, and unless that was the user's choice anyway, the session asks
    /// before files are lost.
    #[must_use]
    pub fn for_a_record_of(self, version: u32) -> CheckpointSetup {
        if version >= FIRST_VERSION_WITH_CHECKPOINTS {
            return self;
        }
        match self {
            CheckpointSetup::On(_) => CheckpointSetup::Off(CheckpointsOff::StoreFailed {
                problem: "the session's record has no place for checkpoints".to_owned(),
            }),
            CheckpointSetup::Off(reason) => CheckpointSetup::Off(reason),
        }
    }

    /// Takes one snapshot of `session`'s workspace, in a process that runs nothing of the session.
    /// Returns its id, or none when the process takes no checkpoints.
    pub(crate) async fn take_one(
        &self,
        session: &str,
        clock: &impl Clock,
    ) -> Option<Result<String, CheckpointFailure>> {
        let store = match self {
            CheckpointSetup::On(store) => store,
            CheckpointSetup::Off(_) => return None,
        };
        // Nobody hears how far it is.
        let (events, _) = mpsc::channel(1);
        Some(tokio::select! {
            taken = store.first_snapshot(session, clock, &events) => taken,
            never = store.keep_the_copy() => match never {},
        })
    }

    /// What works on the store, or none when the process takes no checkpoints.
    pub(crate) fn jobs(&self) -> Option<&StoreJobs> {
        match self {
            CheckpointSetup::On(store) => Some(&store.jobs),
            CheckpointSetup::Off(_) => None,
        }
    }

    /// Whether the user switched checkpoints off themselves, and so knows that nothing is undone.
    fn is_the_users_choice(&self) -> bool {
        match self {
            CheckpointSetup::Off(CheckpointsOff::Flag | CheckpointsOff::Policy) => true,
            CheckpointSetup::On(_) | CheckpointSetup::Off(_) => false,
        }
    }

    /// The watch over the workspace that the checkpoints go by, or none when the process takes none.
    pub(crate) fn shared_watch(&self) -> Option<&SharedWatch> {
        match self {
            CheckpointSetup::On(store) => Some(store.copy.shared_watch()),
            CheckpointSetup::Off(_) => None,
        }
    }

    /// The git program that keeps the store, when it takes checkpoints.
    pub(crate) fn git_program(&self) -> Option<&Path> {
        match self {
            CheckpointSetup::On(store) => Some(store.jobs.git()),
            CheckpointSetup::Off(_) => None,
        }
    }

    /// The store, when it takes checkpoints.
    fn into_store(self) -> Option<CheckpointStore> {
        match self {
            CheckpointSetup::On(store) => Some(*store),
            CheckpointSetup::Off(_) => None,
        }
    }
}

/// Two snapshots, compared.
pub(crate) struct Compared {
    /// The paths that differ.
    pub(crate) changes: Vec<PathChange>,
    /// Where a change can't be told.
    pub(crate) untold: Untold,
    /// The note of the earlier one.
    pub(crate) before: SnapshotNote,
    /// The note of the later one.
    pub(crate) after: SnapshotNote,
}

/// Takes the snapshots of one session, one after the other. Its clones share all they know, so a
/// background job can take one beside the session.
#[derive(Clone)]
pub(crate) struct Snapshots {
    store: CheckpointStore,
    session: String,
    /// Held while a snapshot is taken, so that the newest one is also the last one that began.
    turn: Arc<tokio::sync::Mutex<()>>,
    known: Arc<Mutex<Known>>,
    /// The snapshot the client is told of the store from, or why there is none. Setting it tells.
    told: watch::Sender<Option<Result<String, CheckpointFailure>>>,
    /// The client, which hears how far a long snapshot is.
    events: Sender<Event>,
}

/// What the snapshots of a session have shown so far.
#[derive(Debug, Default)]
struct Known {
    /// Why no more snapshots are taken, once the workspace turned out to be too large.
    ended: Option<CheckpointFailure>,
    /// The id of the last snapshot taken since the client was last told of the store.
    untold: Option<String>,
    /// The id of the last snapshot.
    newest: Option<String>,
}

impl fmt::Debug for Snapshots {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshots")
            .field("known", &self.known)
            .finish_non_exhaustive()
    }
}

/// The checkpoints of one session while its process runs.
///
/// Dropping it stops everything it runs in the background.
pub(crate) struct SessionCheckpoints {
    /// None when the process takes no checkpoints from its start.
    snapshots: Option<Snapshots>,
    /// Whether a person is asked before a command loses files that no checkpoint can bring back.
    pub(crate) asks_before_loss: bool,
    started: Timestamp,
    /// How the first snapshot ended, until somebody has asked.
    first: Option<oneshot::Receiver<Result<String, CheckpointFailure>>>,
    /// Holds the task that copies the workspace, the one that takes the first snapshot and then
    /// tidies the store, and the one that tells the client of the store. Dropping the set stops
    /// them.
    background: JoinSet<()>,
}

impl SessionCheckpoints {
    /// Starts to copy `session`'s workspace in the background, and has the first snapshot and the
    /// tidying of the store follow. The first copy of a project stores every file, so it begins
    /// while the model works on its first reply.
    pub(crate) fn start<C: Clock + Clone + 'static>(
        setup: CheckpointSetup,
        session: String,
        clock: &C,
        events: Sender<Event>,
    ) -> SessionCheckpoints {
        let asks_before_loss = !setup.is_the_users_choice();
        let snapshots = setup.into_store().map(|store| Snapshots {
            store,
            session,
            turn: Arc::default(),
            known: Arc::default(),
            told: watch::channel(None).0,
            events,
        });
        let mut background = JoinSet::new();
        let first = snapshots.clone().map(|snapshots| {
            let (ended, first) = oneshot::channel();
            let clock = clock.clone();
            let Snapshots {
                store,
                session,
                told,
                events,
                ..
            } = snapshots;
            let copying = store.clone();
            background.spawn(async move { match copying.keep_the_copy().await {} });
            background.spawn(async move {
                let taken = store.first_snapshot(&session, &clock, &events).await;
                // Before the next snapshot can end, since that one is told of in its place.
                told.send_replace(Some(taken.clone()));
                // The session may have ended meanwhile, and then nobody asks.
                let _ = ended.send(taken);
                // Old snapshots that could not be dropped, or a store left unpacked, cost only
                // space, and the next session tries again.
                let _ = store.jobs.tidy(store.keep_days, &clock).await;
                // The same snapshot, in a store that is smaller now.
                told.send_modify(|_| {});
            });
            first
        });
        SessionCheckpoints {
            snapshots,
            asks_before_loss,
            started: clock.now(),
            first,
            background,
        }
    }

    /// Tells the client what the store holds from now on: after the first snapshot, after the
    /// tidying, and each time [`SessionCheckpoints::tell_newest`] is called. It also tells how far
    /// the copy of the workspace is. It looks at the store
    /// in the background, so nothing waits for it, and skips what is out of date by its turn.
    /// Credentials that `mask` knows are hidden in the names it tells.
    pub(crate) fn keep_telling<C: Clock + Clone + 'static>(&mut self, clock: &C, mask: Mask) {
        let Some(Snapshots {
            store,
            told,
            events,
            ..
        }) = &self.snapshots
        else {
            return;
        };
        let (store, clock, events) = (store.clone(), clock.clone(), events.clone());
        let copy = store.copy.clone();
        let (copy_clock, copy_events, copy_mask) = (clock.clone(), events.clone(), mask.clone());
        self.background
            .spawn(async move { copy.tell(&copy_events, &copy_clock, &copy_mask).await });
        let mut told = told.subscribe();
        // What was set before this counts too.
        told.mark_changed();
        self.background.spawn(async move {
            while told.changed().await.is_ok() {
                let newest = told.borrow_and_update().clone();
                if let Some(newest) = newest {
                    store.tell(newest, &mask, &clock, &events).await;
                }
            }
        });
    }

    /// Has the client told that the last snapshot could not be taken. [`Snapshots::take`] does so
    /// itself, but not when its future is dropped because the snapshot's time ran out.
    pub(crate) fn tell_of_failure(&self, failure: CheckpointFailure) {
        if let Some(snapshots) = &self.snapshots {
            snapshots.tell_of_failure(failure);
        }
    }

    /// Has the client told of the store as the last snapshot left it, if one was taken since it
    /// was last told.
    pub(crate) fn tell_newest(&self) {
        if let Some(snapshots) = &self.snapshots {
            snapshots.tell_newest();
        }
    }

    /// Whether the process takes checkpoints, as far as it is known. The first snapshot can still
    /// find the workspace too large.
    pub(crate) fn are_on(&self) -> bool {
        self.snapshots.is_some()
    }

    /// Waits until snapshots can be taken, and returns why the first one could not be, once that is
    /// known and the first time this is asked. For a project whose copy takes longer than
    /// [`WAIT_FOR_THE_COPY`] it waits no longer than until the copy has begun. When the workspace
    /// is over the store's limit, no snapshot is taken from then on.
    ///
    /// Dropping the future loses nothing: the snapshot goes on, and the next caller waits for it.
    pub(crate) async fn first_failure(&mut self, clock: &impl Clock) -> Option<CheckpointFailure> {
        let first = self.first.as_mut()?;
        let copy = &self.snapshots.as_ref()?.store.copy;
        let waited = clock.now().duration_since(self.started);
        let left = WAIT_FOR_THE_COPY.saturating_sub(waited.unsigned_abs());
        let is_usable = async {
            clock.sleep(left).await;
            // Without one, the first snapshot is of the whole workspace, and no other can be taken
            // before it.
            if !copy.is_watched().await || copy.has_begun().await.is_err() {
                pending::<()>().await;
            }
        };
        let ended = tokio::select! {
            biased;
            ended = first => ended,
            () = is_usable => return None,
        };
        self.first = None;
        // The sender goes away unused only when the task panicked, which the task's own message
        // reports. The next snapshot then stands in for the first.
        let failure = ended.ok()?.err()?;
        if let Some(snapshots) = &self.snapshots {
            snapshots.end_when_too_large(&failure).await;
        }
        Some(failure)
    }

    /// What takes the snapshots, or none when the process takes no checkpoints.
    pub(crate) fn snapshots(&self) -> Option<&Snapshots> {
        self.snapshots.as_ref()
    }

    /// The snapshot for the line of a call that starts now, when `taken` was taken for it. A job
    /// that has ended since took a later one, which is as good for the call. The line about that
    /// job can be in the record already, and no line names an older snapshot than those above it.
    pub(crate) fn newest_before(&self, taken: Option<String>) -> Option<String> {
        let newest = self.snapshots.as_ref().and_then(Snapshots::newest);
        taken.map(|taken| newest.unwrap_or(taken))
    }

    /// Why no more snapshots are taken, or none while they are, or were never to be.
    pub(crate) fn ended(&self) -> Option<CheckpointFailure> {
        self.snapshots.as_ref()?.known().ended.clone()
    }

    /// What works on the store, or none when the process takes no checkpoints. The snapshots in
    /// it can still be read once no more are taken.
    pub(crate) fn jobs(&self) -> Option<&StoreJobs> {
        self.snapshots().map(|snapshots| &snapshots.store.jobs)
    }

    /// What changed in the workspace between two snapshots, or none when the store no longer has
    /// both.
    ///
    /// Dropping the future stops the comparison.
    pub(crate) async fn compare(
        &self,
        between: SnapshotPair,
        clock: &impl Clock,
    ) -> Result<Option<Compared>, CheckpointFailure> {
        let Some(jobs) = self.jobs() else {
            return Ok(None);
        };
        let ids = [between.before.clone(), between.after.clone()];
        let mut changes = jobs.compare(&[between], clock).await?;
        let mut notes = jobs.notes(&ids, clock).await?;
        let (after, before) = (notes.pop().flatten(), notes.pop().flatten());
        Ok(changes
            .pop()
            .flatten()
            .zip(before.zip(after))
            .map(|(difference, (before, after))| Compared {
                changes: difference.changes,
                untold: difference.untold,
                before,
                after,
            }))
    }

    /// The paths that changed between the two snapshots of each of `around`, by the number it comes
    /// with. A pair that the store can't compare any more is left out, and so are the pairs from a
    /// comparison that fails on. One is left out too when no change is known and there can be
    /// one that nobody could tell.
    ///
    /// Dropping the future stops the comparison.
    pub(crate) async fn changed_in(
        &self,
        around: Vec<(u64, SnapshotPair)>,
        clock: &impl Clock,
    ) -> BTreeMap<u64, Vec<WorkspacePath>> {
        let mut changed = BTreeMap::new();
        let Some(jobs) = self.jobs() else {
            return changed;
        };
        for some in around.chunks(PAIRS_AT_ONCE) {
            let pairs: Vec<SnapshotPair> = some.iter().map(|(_, pair)| pair.clone()).collect();
            let Ok(compared) = jobs.compare(&pairs, clock).await else {
                return changed;
            };
            let numbers = some.iter().map(|(number, _)| *number);
            for (number, differences) in numbers.zip(compared) {
                let Some(Difference {
                    changes, untold, ..
                }) = differences
                else {
                    continue;
                };
                if !changes.is_empty() || untold.is_empty() {
                    let paths = changes.into_iter().map(|change| change.path);
                    changed.insert(number, paths.collect());
                }
            }
        }
        changed
    }

    /// Where nobody had looked yet when the snapshot `id` was taken, or none when that can't be
    /// told.
    ///
    /// Dropping the future stops the look.
    pub(crate) async fn not_known(&self, id: &str, clock: &impl Clock) -> Option<NotKnown> {
        let jobs = self.jobs()?;
        let notes = jobs.notes(&[id.to_owned()], clock).await.ok()?;
        Some(notes.into_iter().next()??.not_known)
    }

    /// Takes a snapshot as [`Snapshots::take`] does, or returns none when the process takes no
    /// checkpoints. [`SessionCheckpoints::first_failure`] has returned before this is called.
    pub(crate) async fn take(
        &self,
        needs: SnapshotNeeds<'_>,
        clock: &impl Clock,
    ) -> Option<Result<String, CheckpointFailure>> {
        self.snapshots.as_ref()?.take(needs, clock).await
    }
}

impl Snapshots {
    /// Takes a snapshot of the workspace as it is now and returns its id, or none when no more are
    /// taken. It waits for one that is being taken. The wanted files that it `needs` are in it even when
    /// the workspace is still being copied. When the workspace is over the limit on a snapshot of the
    /// whole of it and nobody can tell what changes in it, no snapshot is taken from then on.
    ///
    /// Dropping the future stops the snapshot.
    pub(crate) async fn take(
        &self,
        needs: SnapshotNeeds<'_>,
        clock: &impl Clock,
    ) -> Option<Result<String, CheckpointFailure>> {
        let patient_until = clock.awake().saturating_add(needs.patience);
        let store = &self.store;
        let (taken, _turn) = loop {
            // Others can have their turn meanwhile.
            store.copy.is_whole_again(patient_until, clock).await;
            let turn = self.turn.lock().await;
            if self.known().ended.is_some() {
                return None;
            }
            let taken = store.snapshot(&self.session, needs, patient_until, clock, &self.events);
            if let Some(taken) = taken.await {
                break (taken, turn);
            }
        };
        match &taken {
            Ok(snapshot) => {
                {
                    let mut known = self.known();
                    known.untold = Some(snapshot.clone());
                    known.newest = Some(snapshot.clone());
                }
                if matches!(&*self.told.borrow(), Some(Err(_))) {
                    self.tell_newest();
                }
            }
            Err(failure) => {
                self.tell_of_failure(failure.clone());
                self.end_when_too_large(failure).await;
            }
        }
        Some(taken)
    }

    /// Whether a snapshot waits for a copy that was whole to be so again.
    pub(crate) fn wait_for_the_copy(&self, clock: &impl Clock) -> bool {
        self.store.copy.is_awaited(clock)
    }

    /// The setup of another session that takes its snapshots into the same store.
    pub(crate) fn setup(&self) -> CheckpointSetup {
        CheckpointSetup::On(Box::new(self.store.clone()))
    }

    /// The id of the last snapshot that [`Snapshots::take`] took, or none when it took none.
    pub(crate) fn newest(&self) -> Option<String> {
        self.known().newest.clone()
    }

    fn tell_of_failure(&self, failure: CheckpointFailure) {
        self.known().untold = None;
        self.told.send_replace(Some(Err(failure)));
    }

    fn tell_newest(&self) {
        let untold = self.known().untold.take();
        if let Some(snapshot) = untold {
            self.told.send_replace(Some(Ok(snapshot)));
        }
    }

    async fn end_when_too_large(&self, failure: &CheckpointFailure) {
        // The copy has no such limit, so while it is watched a later snapshot on it can succeed.
        if matches!(failure, CheckpointFailure::OverLimit { .. })
            && !self.store.copy.is_watched().await
        {
            self.known().ended = Some(failure.clone());
        }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        // No code that holds the lock can panic, so what a poisoned one guards is still sound.
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl CheckpointStore {
    /// Tells the client what the store holds after the snapshot `taken`, or why there is none.
    async fn tell(
        &self,
        taken: Result<String, CheckpointFailure>,
        mask: &Mask,
        clock: &impl Clock,
        events: &Sender<Event>,
    ) {
        let told = match taken {
            // The snapshots are none the worse when the store can't be looked at.
            Ok(snapshot) => Ok(self.jobs.summary(&snapshot, clock).await.ok().flatten()),
            Err(failure) => Err(masked_failure(failure, mask)),
        };
        // It fails when the client has gone.
        let _ = events
            .send(Event::CheckpointStore(told.map(|store| {
                store.map(|store| Box::new(masked_summary(store, mask)))
            })))
            .await;
    }

    /// Keeps the copy of the workspace going, for the snapshots to go on top of.
    async fn keep_the_copy(&self) -> Infallible {
        self.copy.keep().await;
        // Nobody can tell what changes in the workspace, so each snapshot is of the whole of it.
        pending().await
    }

    /// Takes a snapshot for `session` once all the workspace is copied. Somebody has to call
    /// [`CheckpointStore::keep_the_copy`] meanwhile.
    async fn first_snapshot(
        &self,
        session: &str,
        clock: &impl Clock,
        events: &Sender<Event>,
    ) -> Result<String, CheckpointFailure> {
        let needs = SnapshotNeeds::of_a_call(&[], Duration::MAX);
        loop {
            if self.copy.is_watched().await {
                self.copy.is_whole().await?;
            }
            let patient_until = clock.awake().saturating_add(needs.patience);
            let taken = self.snapshot(session, needs, patient_until, clock, events);
            if let Some(taken) = taken.await {
                return taken;
            }
        }
    }

    /// Takes a snapshot on the copy, or one of the whole workspace when nobody can tell what
    /// changes in it. Returns none when the copy starts over and there is time to wait for it, as
    /// [`NoSnapshot::StartsOver`] says.
    async fn snapshot(
        &self,
        session: &str,
        needs: SnapshotNeeds<'_>,
        patient_until: Duration,
        clock: &impl Clock,
        events: &Sender<Event>,
    ) -> Option<Result<String, CheckpointFailure>> {
        let mut progress = |done: SnapshotProgress| {
            // A client that is behind misses this number and hears the next one.
            let _ = events.try_send(Event::CheckpointProgress(done));
        };
        let taken = self
            .copy
            .snapshot(session, needs, patient_until, clock, &mut progress)
            .await;
        match taken {
            Ok(snapshot) => return Some(Ok(snapshot)),
            Err(NoSnapshot::Failed(failure)) => return Some(Err(failure)),
            Err(NoSnapshot::StartsOver) => return None,
            Err(NoSnapshot::NotWatched) => {}
        }
        let taken = self
            .jobs
            .snapshot(session, &self.limits, clock, &mut progress);
        Some(taken.await)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::pin::pin;

    use super::*;
    use crate::checkpoint_store::serve_job::StorePaths;
    use crate::checkpoint_store::store_jobs::StorePlace;
    use crate::clock::ManualClock;

    /// The jobs of a store for `workspace` that is never asked for anything.
    fn jobs(workspace: &str) -> StoreJobs {
        let paths = StorePaths {
            git: "/no/git".into(),
            store: "/no/store".into(),
            workspace: workspace.into(),
        };
        StoreJobs::new(StorePlace::Outside("/no/halter".into()), paths)
    }

    fn store(jobs: StoreJobs, limits: SnapshotLimits) -> CheckpointStore {
        CheckpointStore {
            copy: LiveCopy::new(jobs.clone(), "run-1".to_owned(), limits),
            jobs,
            name: "work-1".to_owned(),
            git_version: "2.43.0".to_owned(),
            limits,
            keep_days: 1,
        }
    }

    fn snapshots(jobs: StoreJobs) -> Snapshots {
        Snapshots {
            store: store(jobs, SnapshotLimits::DEFAULT),
            session: "s1".to_owned(),
            turn: Arc::default(),
            known: Arc::default(),
            told: watch::channel(None).0,
            events: mpsc::channel(1).0,
        }
    }

    /// Checkpoints whose last snapshot was `newest`, in a store that is never asked for anything.
    fn checkpoints(newest: &str) -> SessionCheckpoints {
        let snapshots = snapshots(jobs("/no/workspace"));
        snapshots.known().newest = Some(newest.to_owned());
        SessionCheckpoints {
            snapshots: Some(snapshots),
            asks_before_loss: true,
            started: Timestamp::UNIX_EPOCH,
            first: None,
            background: JoinSet::new(),
        }
    }

    #[test]
    fn a_session_shares_a_copy_only_when_it_covers_the_same_files() {
        let limits = SnapshotLimits::DEFAULT;
        let earlier = store(jobs("/no/workspace"), limits);
        let shares = |jobs, limits| store(jobs, limits).share_the_copy_of(&earlier);
        assert!(shares(jobs("/no/workspace"), limits));
        assert!(!shares(jobs("/no/other"), limits));
        let hidden = vec![WorkspacePath::new("key").unwrap()];
        assert!(!shares(jobs("/no/workspace").hiding(hidden), limits));
        let smaller = SnapshotLimits {
            file_bytes: 1,
            ..limits
        };
        assert!(!shares(jobs("/no/workspace"), smaller));
    }

    async fn within_3_seconds<T>(step: impl Future<Output = T>) -> T {
        let ended = tokio::time::timeout(Duration::from_secs(3), step).await;
        ended.expect("the step ends within 3 seconds")
    }

    #[tokio::test]
    async fn a_snapshot_that_waits_for_the_whole_copy_lets_others_have_their_turn() {
        let name = format!("halter-turns-{}", std::process::id());
        let scratch = std::env::temp_dir().join(name);
        // A killed run with the same process id leaves one behind.
        let _ = fs::remove_dir_all(&scratch);
        let answers = scratch.join("store/answers");
        fs::create_dir_all(&answers).unwrap();
        let scratch = scratch.canonicalize().unwrap();
        fs::create_dir(scratch.join("workspace")).unwrap();
        fs::write(scratch.join("workspace/state.txt"), "start\n").unwrap();
        // The first copy is whole at once, and the next one never.
        let copy = r#"
            is_whole=true
            [ -f again ] && is_whole=false
            touch again
            echo '{"progress":{"copied":{"files":1,"read":1,"has_begun":true,"is_whole":'$is_whole'}}}'
            $is_whole || exec sleep 100
            echo '{"answer":{"Ok":null}}'"#;
        fs::write(answers.join("copy"), copy).unwrap();
        let timed_out = r#"echo '{"answer":{"Err":{"kind":"timed_out"}}}'"#;
        fs::write(answers.join("1"), timed_out).unwrap();
        fs::write(answers.join("2"), r#"echo '{"answer":{"Ok":null}}'"#).unwrap();
        let stand_in =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store_stand_in.sh");
        let paths = StorePaths {
            git: "/no/git".into(),
            store: scratch.join("store"),
            workspace: scratch.join("workspace"),
        };
        let snapshots = snapshots(StoreJobs::new(StorePlace::Outside(stand_in), paths));
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let take = |limit| snapshots.take(SnapshotNeeds::of_a_call(&[], limit), &clock);
        let minute = Duration::from_mins(1);

        // Each step has its own limit, since a snapshot starts several programs and a busy machine
        // starts each of them slowly.
        let work = async {
            assert_eq!(
                within_3_seconds(take(Duration::MAX)).await,
                Some(Err(CheckpointFailure::TimedOut))
            );
            let mut patient = pin!(take(Duration::MAX));
            let hurried = async {
                within_3_seconds(clock.sleep_begins(minute)).await;
                let half = Duration::from_secs(10);
                let hurried =
                    async { tokio::join!(take(half * 2), clock.advance_through_sleep(half)).0 };
                let taken = within_3_seconds(hurried).await;
                assert_eq!(taken, Some(Ok("snapshot 3".to_owned())));
                clock.advance(half * 5);
            };
            tokio::select! {
                biased;
                _ = &mut patient => panic!("it waits for a minute of the clock"),
                () = hurried => {}
            }
            let taken = within_3_seconds(patient).await;
            assert_eq!(taken, Some(Ok("snapshot 4".to_owned())));
        };
        tokio::select! {
            () = work => {}
            _ = snapshots.store.keep_the_copy() => unreachable!("it never returns"),
        }
        fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn a_call_begins_with_the_snapshot_a_job_took_after_its_own() {
        let taken = || Some("before the call".to_owned());
        let after_the_job = checkpoints("after the job");
        let newest = after_the_job.newest_before(taken());
        assert_eq!(newest.as_deref(), Some("after the job"));
        // A call whose own snapshot failed has none, so nobody takes it for one that has.
        assert_eq!(after_the_job.newest_before(None), None);
    }
}
