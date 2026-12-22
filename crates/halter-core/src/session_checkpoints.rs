//! The checkpoints a session's process takes of its workspace: one when it starts, and one just
//! before and just after every call that can change a file.

use tokio::sync::mpsc::{self, Sender};
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::difference::{PathChange, SnapshotPair};
use crate::checkpoint_store::snapshot::SnapshotProgress;
use crate::checkpoint_store::snapshot_note::SnapshotNote;
use crate::checkpoint_store::sorting::SnapshotLimits;
use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::checkpoints::{CheckpointFailure, Checkpoints, CheckpointsOff};
use crate::clock::Clock;
use crate::policy::CheckpointSettings;
use crate::session::Event;

const MEBIBYTE: u64 = 1024 * 1024;

/// Whether a session's process takes checkpoints of the workspace, settled before it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckpointSetup {
    /// It takes them, into this store.
    On(Box<CheckpointStore>),
    /// It takes none, for this reason.
    Off(CheckpointsOff),
}

/// A project's checkpoint store, opened and ready for snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointStore {
    jobs: StoreJobs,
    name: String,
    git_version: String,
    limits: SnapshotLimits,
    keep_days: u32,
}

impl CheckpointStore {
    /// Opens the store that `jobs` works on, or makes it in its folder, which exists. `name` is
    /// the folder's name, for the record, and `settings` say what the store keeps.
    pub async fn open(
        jobs: StoreJobs,
        name: String,
        settings: &CheckpointSettings,
        clock: &impl Clock,
    ) -> Result<CheckpointStore, StoreError> {
        let git_version = jobs.open(clock).await?;
        let own = SnapshotLimits::DEFAULT;
        Ok(CheckpointStore {
            jobs,
            name,
            git_version,
            limits: SnapshotLimits {
                file_bytes: u64::from(settings.max_file_mb) * MEBIBYTE,
                ignored_file_bytes: own.ignored_file_bytes.filter(|_| settings.ignored_files),
                ..own
            },
            keep_days: settings.keep_days,
        })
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

    /// The setup of a session whose record is of a format with no place for checkpoints. It takes
    /// none, and unless that was the user's choice anyway, it asks before files are lost.
    pub(crate) fn for_an_older_record(self) -> CheckpointSetup {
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
        Some(store.snapshot(session, clock, &events).await)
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
    /// The note of the earlier one.
    pub(crate) before: SnapshotNote,
    /// The note of the later one.
    pub(crate) after: SnapshotNote,
}

/// The checkpoints of one session while its process runs.
///
/// Dropping it stops everything it runs in the background.
pub(crate) struct SessionCheckpoints {
    /// None when the process takes no checkpoints from its start.
    store: Option<CheckpointStore>,
    /// Why no more snapshots are taken, once the workspace turned out to be too large.
    ended: Option<CheckpointFailure>,
    /// Whether a person is asked before a command loses files that no checkpoint can bring back.
    pub(crate) asks_before_loss: bool,
    session: String,
    /// How the first snapshot ended, until somebody has asked.
    first: Option<oneshot::Receiver<Result<String, CheckpointFailure>>>,
    /// The client, which hears how far a long snapshot is.
    events: Sender<Event>,
    /// Holds the task that takes the first snapshot and then tidies the store. Dropping the set
    /// stops the task.
    _background: JoinSet<()>,
}

impl SessionCheckpoints {
    /// Starts the first snapshot of `session`'s workspace in the background, and the tidying of
    /// the store after it. The first snapshot of a project stores every file, so it runs while
    /// the model works on its first reply.
    pub(crate) fn start<C: Clock + Clone + 'static>(
        setup: CheckpointSetup,
        session: String,
        clock: &C,
        events: Sender<Event>,
    ) -> SessionCheckpoints {
        let asks_before_loss = !setup.is_the_users_choice();
        let store = setup.into_store();
        let mut background = JoinSet::new();
        let first = store.clone().map(|store| {
            let (ended, first) = oneshot::channel();
            let (session, clock, events) = (session.clone(), clock.clone(), events.clone());
            background.spawn(async move {
                let taken = store.snapshot(&session, &clock, &events).await;
                // The session may have ended meanwhile, and then nobody asks.
                let _ = ended.send(taken);
                // Old snapshots that could not be dropped, or a store left unpacked, cost only
                // space, and the next session tries again.
                let _ = store.jobs.tidy(store.keep_days, &clock).await;
            });
            first
        });
        SessionCheckpoints {
            store,
            ended: None,
            asks_before_loss,
            session,
            first,
            events,
            _background: background,
        }
    }

    /// Whether the process takes checkpoints, as far as it is known. The first snapshot can still
    /// find the workspace too large.
    pub(crate) fn are_on(&self) -> bool {
        self.store.is_some()
    }

    /// Waits for the first snapshot, and returns why it could not be taken, the first time this
    /// is asked. When the workspace is over the store's limit, no snapshot is taken from then on.
    ///
    /// Dropping the future loses nothing: the snapshot goes on, and the next caller waits for it.
    pub(crate) async fn first_failure(&mut self) -> Option<CheckpointFailure> {
        let ended = self.first.as_mut()?.await;
        self.first = None;
        // The sender goes away unused only when the task panicked, which the task's own message
        // reports. The next snapshot then stands in for the first.
        let failure = ended.ok()?.err()?;
        self.end_when_too_large(&failure);
        Some(failure)
    }

    /// Why no more snapshots are taken, or none while they are, or were never to be.
    pub(crate) fn ended(&self) -> Option<&CheckpointFailure> {
        self.ended.as_ref()
    }

    /// What works on the store, or none when the process takes no checkpoints. The snapshots in
    /// it can still be read once no more are taken.
    pub(crate) fn jobs(&self) -> Option<&StoreJobs> {
        self.store.as_ref().map(|store| &store.jobs)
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
        let Some(CheckpointStore { jobs, .. }) = &self.store else {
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
            .map(|(changes, (before, after))| Compared {
                changes,
                before,
                after,
            }))
    }

    /// Takes a snapshot of the workspace as it is now and returns its id, or none when the
    /// process takes none or no more. The first snapshot has ended before this is called. When the
    /// workspace has grown over the store's limit, no snapshot is taken from then on.
    ///
    /// Dropping the future stops the snapshot.
    pub(crate) async fn take(
        &mut self,
        clock: &impl Clock,
    ) -> Option<Result<String, CheckpointFailure>> {
        if self.ended.is_some() {
            return None;
        }
        let store = self.store.as_ref()?;
        let taken = store.snapshot(&self.session, clock, &self.events).await;
        if let Err(failure) = &taken {
            self.end_when_too_large(failure);
        }
        Some(taken)
    }

    fn end_when_too_large(&mut self, failure: &CheckpointFailure) {
        if matches!(failure, CheckpointFailure::OverLimit { .. }) {
            self.ended = Some(failure.clone());
        }
    }
}

impl CheckpointStore {
    async fn snapshot(
        &self,
        session: &str,
        clock: &impl Clock,
        events: &Sender<Event>,
    ) -> Result<String, CheckpointFailure> {
        let mut progress = |done: SnapshotProgress| {
            // A client that is behind misses this number and hears the next one.
            let _ = events.try_send(Event::CheckpointProgress(done));
        };
        self.jobs
            .snapshot(session, &self.limits, clock, &mut progress)
            .await
    }
}
