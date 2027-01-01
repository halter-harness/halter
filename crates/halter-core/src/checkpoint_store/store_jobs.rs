//! Starts the process that works on a checkpoint store, and reads its answer.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::de::DeserializeOwned;
use tokio::process::Command;

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::changed_files::ToSnapshot;
use crate::checkpoint_store::contents_at::ContentsAtPaths;
use crate::checkpoint_store::difference::{Difference, SnapshotPair};
use crate::checkpoint_store::serve_job::{
    CopyProgress, JobLine, SNAPSHOT_MODE, StoreJob, StorePaths,
};
use crate::checkpoint_store::snapshot::{SnapshotProgress, failure};
use crate::checkpoint_store::snapshot_note::SnapshotNote;
use crate::checkpoint_store::sorting::{Coverage, SnapshotLimits};
use crate::checkpoint_store::store_lock::StoreLock;
use crate::checkpoint_store::store_summary::StoreSummary;
use crate::checkpoint_store::stored_contents::StoredContents;
use crate::checkpoint_store::tidying::Tidied;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::sandbox::bubblewrap::Bubblewrap;
use crate::sandbox::seatbelt::{SANDBOX_EXEC, Seatbelt};
use crate::tool::shell::entry_process::{NoAnswer, ask};
use crate::workspace_path::WorkspacePath;

/// How long opening a store may take.
pub const OPEN_LIMIT: Duration = Duration::from_secs(30);

/// How long a snapshot may take, its wait for the lock included.
pub const SNAPSHOT_LIMIT: Duration = Duration::from_secs(30);

/// How long a snapshot may take that says it has many files to store, as a project's first one
/// does.
pub const LONG_SNAPSHOT_LIMIT: Duration = Duration::from_mins(10);

/// How long comparing snapshots, or reading back the contents of one file, may take.
pub const READ_LIMIT: Duration = Duration::from_secs(30);

/// How long tidying may take. Packing a store of 300,000 files takes minutes.
pub const TIDY_LIMIT: Duration = Duration::from_hours(1);

/// Where the process that runs git on a store is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorePlace {
    /// In a bubblewrap sandbox, on Linux.
    Bubblewrap(Bubblewrap),
    /// Under a Seatbelt profile, on macOS.
    Seatbelt(Seatbelt),
    /// As a plain child of Halter, from the halter binary at this path. For a session whose
    /// commands run without a sandbox too.
    Outside(PathBuf),
}

impl StorePlace {
    /// The command that starts the halter binary's hidden `mode` here, or why there is none.
    pub(crate) fn start(&self, mode: &str) -> Result<Command, String> {
        Ok(match self {
            StorePlace::Bubblewrap(bubblewrap) => {
                let mut program = Command::new(bubblewrap.program());
                program.args(bubblewrap.start_mode(mode)?.arguments());
                program
            }
            StorePlace::Seatbelt(seatbelt) => {
                let mut program = Command::new(SANDBOX_EXEC);
                program.args(seatbelt.mode_arguments(mode));
                program
            }
            StorePlace::Outside(entry) => {
                let mut program = Command::new(entry);
                program.arg(mode);
                program
            }
        })
    }
}

/// The jobs Halter has done on one store.
///
/// A caller can rely on this for every job:
/// - It runs in a process of its own. Git never runs in this process's place, and in a sandbox
///   it can write nothing but the store.
/// - It ends within its time limit. Then, and when the future is dropped, the process and every
///   git it started are killed, and the store is as a killed git leaves it, which the next job
///   puts right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreJobs {
    place: StorePlace,
    paths: StorePaths,
    /// What the session's rules hide in the workspace.
    hidden: Vec<WorkspacePath>,
}

/// Why a job has no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum JobFailure {
    /// It ran past its time limit.
    TimedOut,
    /// The process could not start or ended without an answer.
    NoAnswer { problem: String },
}

impl From<JobFailure> for CheckpointFailure {
    fn from(failure: JobFailure) -> CheckpointFailure {
        match failure {
            JobFailure::TimedOut => CheckpointFailure::TimedOut,
            JobFailure::NoAnswer { problem } => CheckpointFailure::GitFailed { problem },
        }
    }
}

impl StoreJobs {
    /// The git program that keeps the store.
    pub(crate) fn git(&self) -> &Path {
        &self.paths.git
    }

    /// The jobs on the store in `paths`, run in `place`.
    pub fn new(place: StorePlace, paths: StorePaths) -> StoreJobs {
        StoreJobs {
            place,
            paths,
            hidden: Vec::new(),
        }
    }

    /// Whether these jobs and `other` cover the same files of one workspace, in one store.
    pub(crate) fn cover_the_same(&self, other: &StoreJobs) -> bool {
        self.paths == other.paths && self.hidden == other.hidden
    }

    /// What the jobs work with.
    pub(crate) fn paths(&self) -> &StorePaths {
        &self.paths
    }

    /// Notes that a command will wait for a snapshot in a moment, so that a copy of the workspace
    /// leaves the store alone until then. A copy that hears nothing only keeps the command waiting
    /// for the group of files that it is at, so a failure is no reason to stop.
    pub(crate) fn expect_a_command(&self, clock: &impl Clock) {
        // Nothing depends on the note, as said above.
        let _ = StoreLock::note_a_command(&self.paths.store, clock.now());
    }

    /// These jobs, with the `hidden` paths of the workspace left out of every snapshot.
    #[must_use]
    pub fn hiding(mut self, hidden: Vec<WorkspacePath>) -> StoreJobs {
        self.hidden = hidden;
        self
    }

    /// Makes the store in its folder, which exists, or opens the one that is there. Returns
    /// the version of the git that keeps it.
    pub async fn open(&self, clock: &impl Clock) -> Result<String, StoreError> {
        let mut ignore = |_: SnapshotProgress| ();
        let answer: Result<Result<String, StoreError>, JobFailure> = tokio::select! {
            biased;
            answer = self.run(&StoreJob::Open, &mut ignore) => answer,
            () = clock.sleep(OPEN_LIMIT) => Err(JobFailure::TimedOut),
        };
        answer.unwrap_or_else(|failure| {
            Err(StoreError::Failed {
                problem: match failure {
                    JobFailure::TimedOut => format!(
                        "opening the checkpoint store took longer than {} seconds",
                        OPEN_LIMIT.as_secs()
                    ),
                    JobFailure::NoAnswer { problem } => {
                        format!("the checkpoint store cannot be opened: {problem}")
                    }
                },
            })
        })
    }

    /// Takes a snapshot of the workspace for `session` and returns its id, or the last one's
    /// when nothing changed since. The store has been opened before.
    ///
    /// It ends within [`SNAPSHOT_LIMIT`]. A project's first snapshot, and one with
    /// thousands of files to store, has [`LONG_SNAPSHOT_LIMIT`], and `progress` hears how far it
    /// is.
    pub async fn snapshot(
        &self,
        session: &str,
        limits: &SnapshotLimits,
        clock: &impl Clock,
        progress: &mut (impl FnMut(SnapshotProgress) + Send),
    ) -> Result<String, CheckpointFailure> {
        let job = StoreJob::Snapshot {
            session: session.to_owned(),
            coverage: self.coverage(limits),
        };
        self.snapshot_answer(&job, clock, progress).await
    }

    /// The answer to a job that takes a snapshot, with the time that such a one has.
    async fn snapshot_answer<A: DeserializeOwned + Send>(
        &self,
        job: &StoreJob,
        clock: &impl Clock,
        progress: &mut (impl FnMut(SnapshotProgress) + Send),
    ) -> Result<A, CheckpointFailure> {
        let is_long = AtomicBool::new(false);
        let limit = async {
            clock.sleep(SNAPSHOT_LIMIT).await;
            if is_long.load(Ordering::Relaxed) {
                clock
                    .sleep(LONG_SNAPSHOT_LIMIT.saturating_sub(SNAPSHOT_LIMIT))
                    .await;
            }
        };
        // It is first polled once the snapshot mode has started and has its job.
        #[cfg(feature = "crash-points")]
        let limit = async {
            crate::crash_point::snapshot_started();
            limit.await;
        };
        let mut report = |done| {
            // Only a long snapshot reports, and it does so before it stores anything.
            is_long.store(true, Ordering::Relaxed);
            progress(done);
        };
        let answer: Result<Result<A, CheckpointFailure>, JobFailure> = tokio::select! {
            biased;
            answer = self.run(job, &mut report) => answer,
            () = limit => Err(JobFailure::TimedOut),
        };
        #[cfg(feature = "crash-points")]
        crate::crash_point::snapshot_taken();
        answer.unwrap_or_else(|failure| Err(failure.into()))
    }

    /// Copies the workspace for the running program `program`, group by group, and returns once
    /// the copy is whole. `progress` hears of each group, and of a disk that is nearly full, for
    /// which the copy waits.
    ///
    /// Other jobs run beside it: it lets go of the store's lock between two groups. It has no time
    /// limit. After a failure, and when the future is dropped, a next call goes on from the last
    /// group.
    pub async fn copy(
        &self,
        program: &str,
        limits: &SnapshotLimits,
        progress: &mut (impl FnMut(CopyProgress) + Send),
    ) -> Result<(), CheckpointFailure> {
        let job = StoreJob::Copy {
            program: program.to_owned(),
            coverage: self.coverage(limits),
        };
        let answer: Result<Result<(), CheckpointFailure>, JobFailure> =
            self.run(&job, progress).await;
        answer.unwrap_or_else(|failure| Err(failure.into()))
    }

    /// Takes a snapshot for `session` that holds the copy of the running program `program`, with
    /// what the workspace holds now at the `paths` it looks at. Returns its id, or none when the
    /// copy has to be made first, as after a change of what the whole workspace ignores. It has as
    /// long as [`StoreJobs::snapshot`], and `progress` hears how far it is when thousands of files
    /// changed. It fails when the disk has fewer than `least_free` bytes free.
    pub async fn snapshot_on_copy(
        &self,
        (session, program): (&str, &str),
        paths: ToSnapshot,
        limits: &SnapshotLimits,
        least_free: u64,
        clock: &impl Clock,
        progress: &mut (impl FnMut(SnapshotProgress) + Send),
    ) -> Result<Option<String>, CheckpointFailure> {
        let job = StoreJob::SnapshotOnCopy {
            session: session.to_owned(),
            program: program.to_owned(),
            paths,
            coverage: self.coverage(limits),
            least_free,
        };
        self.snapshot_answer(&job, clock, progress).await
    }

    fn coverage(&self, limits: &SnapshotLimits) -> Coverage {
        Coverage {
            limits: *limits,
            hidden: self.hidden.clone(),
        }
    }

    /// Drops the snapshots of every session that took its last one more than `keep_days` ago, at
    /// most once a day, and packs the store when it needs it. It ends within [`TIDY_LIMIT`].
    ///
    /// Other jobs can run beside it: it holds the store's lock only for its first and its last
    /// part, which are short.
    pub async fn tidy(
        &self,
        keep_days: u32,
        clock: &impl Clock,
    ) -> Result<Tidied, CheckpointFailure> {
        let job = StoreJob::Tidy { keep_days };
        let mut ignore = |_: SnapshotProgress| ();
        let answer: Result<Result<Tidied, CheckpointFailure>, JobFailure> = tokio::select! {
            biased;
            answer = self.run(&job, &mut ignore) => answer,
            () = clock.sleep(TIDY_LIMIT) => Err(JobFailure::TimedOut),
        };
        answer.unwrap_or_else(|failure| Err(failure.into()))
    }

    /// What differs in each of `pairs`. None for a pair of which the store no longer has both
    /// snapshots. It ends within [`READ_LIMIT`].
    ///
    /// A change of permission bits alone is not told, unless it decides whether the file can be
    /// executed, and neither is a change of a path that neither snapshot holds.
    pub async fn compare(
        &self,
        pairs: &[SnapshotPair],
        clock: &impl Clock,
    ) -> Result<Vec<Option<Difference>>, CheckpointFailure> {
        let job = StoreJob::Compare {
            pairs: pairs.to_vec(),
        };
        self.read_answer(&job, clock).await
    }

    /// The note of each of `snapshots`, or none for one the store no longer has. It ends within
    /// [`READ_LIMIT`].
    pub async fn notes(
        &self,
        snapshots: &[String],
        clock: &impl Clock,
    ) -> Result<Vec<Option<SnapshotNote>>, CheckpointFailure> {
        let job = StoreJob::Notes {
            snapshots: snapshots.to_vec(),
        };
        self.read_answer(&job, clock).await
    }

    /// What the whole store holds and `snapshot` leaves out, or none when the store no longer has
    /// that snapshot. It ends within [`READ_LIMIT`].
    pub async fn summary(
        &self,
        snapshot: &str,
        clock: &impl Clock,
    ) -> Result<Option<StoreSummary>, CheckpointFailure> {
        let job = StoreJob::Summary {
            snapshot: snapshot.to_owned(),
        };
        self.read_answer(&job, clock).await
    }

    /// The paths of the files that `snapshot` holds. One whose name is no text is left out. It ends
    /// within [`READ_LIMIT`], and fails when the store no longer has the snapshot.
    pub(crate) async fn files(
        &self,
        snapshot: &str,
        clock: &impl Clock,
    ) -> Result<Vec<String>, CheckpointFailure> {
        let job = StoreJob::Files {
            snapshot: snapshot.to_owned(),
        };
        self.read_answer(&job, clock).await
    }

    /// The id of what each of `snapshots` holds at each of `paths`, none where it holds no file, and none
    /// for a snapshot that the store no longer has. It ends within [`READ_LIMIT`].
    pub(crate) async fn contents_at(
        &self,
        snapshots: &[String],
        paths: &[WorkspacePath],
        clock: &impl Clock,
    ) -> Result<Vec<Option<ContentsAtPaths>>, CheckpointFailure> {
        let job = StoreJob::ContentsAt {
            snapshots: snapshots.to_vec(),
            paths: paths.to_vec(),
        };
        self.read_answer(&job, clock).await
    }

    /// Whether the workspace's ignore rules, as they are now, name each of `paths` or a folder it
    /// lies in. One behind a link counts as named. It ends within [`READ_LIMIT`].
    pub(crate) async fn are_ignored(
        &self,
        paths: &[WorkspacePath],
        clock: &impl Clock,
    ) -> Result<Vec<bool>, CheckpointFailure> {
        let job = StoreJob::Ignored {
            paths: paths.to_vec(),
        };
        self.read_answer(&job, clock).await
    }

    /// For each of `paths`, the paths in `snapshot` that are not among them and that a disk may
    /// take for it: those that differ from it only in letter case or in how a character is
    /// written. It can name a few more. It ends within [`READ_LIMIT`].
    pub async fn names_alike(
        &self,
        snapshot: &str,
        paths: &[WorkspacePath],
        clock: &impl Clock,
    ) -> Result<Vec<Vec<WorkspacePath>>, CheckpointFailure> {
        let job = StoreJob::NamesAlike {
            snapshot: snapshot.to_owned(),
            paths: paths.to_vec(),
        };
        self.read_answer(&job, clock).await
    }

    /// The answer to a job that only reads the store.
    async fn read_answer<A: DeserializeOwned + Send>(
        &self,
        job: &StoreJob,
        clock: &impl Clock,
    ) -> Result<A, CheckpointFailure> {
        self.answer_within(READ_LIMIT, job, clock).await
    }

    async fn answer_within<A: DeserializeOwned + Send>(
        &self,
        limit: Duration,
        job: &StoreJob,
        clock: &impl Clock,
    ) -> Result<A, CheckpointFailure> {
        let mut ignore = |_: SnapshotProgress| ();
        let answer: Result<Result<A, CheckpointFailure>, JobFailure> = tokio::select! {
            biased;
            answer = self.run(job, &mut ignore) => answer,
            () = clock.sleep(limit) => Err(JobFailure::TimedOut),
        };
        answer.unwrap_or_else(|failure| Err(failure.into()))
    }

    /// Starts reading the stored `contents`, ids that a
    /// [`PathChange`](super::difference::PathChange) gave. It has started
    /// within [`READ_LIMIT`].
    pub async fn read(
        &self,
        contents: Vec<String>,
        clock: &impl Clock,
    ) -> Result<StoredContents, CheckpointFailure> {
        let program = self.program().map_err(|problem| failure(&problem))?;
        tokio::select! {
            biased;
            started = StoredContents::ask_for(program, contents) => started,
            () = clock.sleep(READ_LIMIT) => Err(CheckpointFailure::TimedOut),
        }
    }

    async fn run<A: DeserializeOwned + Send, P: DeserializeOwned>(
        &self,
        job: &StoreJob,
        progress: &mut (impl FnMut(P) + Send),
    ) -> Result<A, JobFailure> {
        let program = self
            .program()
            .map_err(|problem| JobFailure::NoAnswer { problem })?;
        let mut read_line = |line: JobLine<A, P>| match line {
            JobLine::Progress(done) => {
                progress(done);
                None
            }
            JobLine::Answer(answer) => Some(answer),
        };
        ask(program, job, &mut read_line).await.map_err(|failure| {
            let (NoAnswer::NotStarted(problem) | NoAnswer::NoReply(problem)) = failure;
            JobFailure::NoAnswer { problem }
        })
    }

    /// The command that starts the snapshot mode in its place, or why there is none.
    fn program(&self) -> Result<Command, String> {
        let mut program = self.place.start(SNAPSHOT_MODE)?;
        program
            .arg("--git")
            .arg(&self.paths.git)
            .arg("--store")
            .arg(&self.paths.store)
            .arg("--workspace")
            .arg(&self.paths.workspace)
            .current_dir(&self.paths.store);
        Ok(program)
    }
}
