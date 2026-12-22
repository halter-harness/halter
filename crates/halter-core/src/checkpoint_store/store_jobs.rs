//! Starts the process that works on a checkpoint store, and reads its answer.

use std::path::PathBuf;
use std::time::Duration;

use serde::de::DeserializeOwned;
use tokio::process::Command;

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::serve_job::{SNAPSHOT_MODE, StoreJob, StorePaths};
use crate::clock::Clock;
use crate::sandbox::bubblewrap::Bubblewrap;
use crate::sandbox::seatbelt::{SANDBOX_EXEC, Seatbelt};
use crate::tool::shell::entry_process::{NoAnswer, ask_once};

/// How long opening a store may take, its wait for the lock included.
pub const OPEN_LIMIT: Duration = Duration::from_secs(30);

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
}

/// Why a job has no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum JobFailure {
    /// It ran past its time limit.
    TimedOut,
    /// The process could not start or ended without an answer.
    NoAnswer { problem: String },
}

impl StoreJobs {
    /// The jobs on the store in `paths`, run in `place`.
    pub fn new(place: StorePlace, paths: StorePaths) -> StoreJobs {
        StoreJobs { place, paths }
    }

    /// Makes the store in its folder, which exists, or opens the one that is there. Returns
    /// the version of the git that keeps it.
    pub async fn open(&self, clock: &impl Clock) -> Result<String, StoreError> {
        let answer = self.run::<Result<String, StoreError>>(&StoreJob::Open, OPEN_LIMIT, clock);
        answer.await.unwrap_or_else(|failure| {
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

    async fn run<A: DeserializeOwned>(
        &self,
        job: &StoreJob,
        limit: Duration,
        clock: &impl Clock,
    ) -> Result<A, JobFailure> {
        let program = self
            .program()
            .map_err(|problem| JobFailure::NoAnswer { problem })?;
        tokio::select! {
            biased;
            answer = ask_once(program, job) => answer.map_err(|failure| {
                let (NoAnswer::NotStarted(problem) | NoAnswer::NoReply(problem)) = failure;
                JobFailure::NoAnswer { problem }
            }),
            () = clock.sleep(limit) => Err(JobFailure::TimedOut),
        }
    }

    /// The command that starts the snapshot mode in its place, or why there is none.
    fn program(&self) -> Result<Command, String> {
        let mut program = match &self.place {
            StorePlace::Bubblewrap(bubblewrap) => {
                let mut program = Command::new(bubblewrap.program());
                program.args(bubblewrap.start_mode(SNAPSHOT_MODE)?.arguments());
                program
            }
            StorePlace::Seatbelt(seatbelt) => {
                let mut program = Command::new(SANDBOX_EXEC);
                program.args(seatbelt.mode_arguments(SNAPSHOT_MODE));
                program
            }
            StorePlace::Outside(entry) => {
                let mut program = Command::new(entry);
                program.arg(SNAPSHOT_MODE);
                program
            }
        };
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
