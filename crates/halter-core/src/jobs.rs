//! The background jobs of a session: starts them, stops them, and tells how each one ended.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::future::poll_fn;
use std::panic::resume_unwind;
use std::pin::pin;
use std::sync::PoisonError;
use std::task::Poll;
use std::time::Duration;

use tokio::sync::{oneshot, watch};
use tokio::task::{JoinError, JoinSet};

use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::job_ending::JobEnding;
use crate::live_copy::SnapshotNeeds;
use crate::network_use::NetworkUse;
use crate::sandbox::pause_pipes::{PAUSE_LIMIT, PauseAnswer, PauseLine, pause_pipes};
use crate::session_checkpoints::Snapshots;
use crate::tool::job_file::job_file;
use crate::tool::job_output::{JobOutput, JobPrinter};
use crate::tool::output_file::{OUTPUTS_FOLDER, OutputFolder};
use crate::tool::shell::{Ending, JobRun, NetworkSoFar, STARTING, Shell};

/// How long the answer about a pause may take on top of the pause itself.
const ANSWER_TIME: Duration = Duration::from_secs(1);

/// How many jobs run at once.
pub const MOST_AT_ONCE: usize = 5;

/// The jobs of one session that are running or whose end nobody has heard of yet.
///
/// A caller can rely on this:
///
/// - A job runs on beside everything else the session does, in the async runtime that called
///   [`Jobs::start`].
/// - A job that ended has no process left, with two exceptions. Where its shell has no sandbox, a
///   process that the command left behind runs on. In a Seatbelt sandbox, one can leave the job's
///   group and then kill the process that would stop it. It runs on in the sandbox, without a
///   proxy.
/// - Dropping this ends every job as [`Shell::run`] says of a command that is dropped, and nobody
///   hears how it ended. The empty files that a job's sandbox keeps in the workspace on Linux then
///   stay there, so a session that Halter outlives has to be ended with [`Jobs::stop_all`]. Halter's
///   own death stops the jobs too, as [`Shell::run`] says as well.
#[derive(Debug)]
pub struct Jobs<C> {
    outputs: OutputFolder,
    clock: C,
    running: BTreeMap<u32, RunningJob>,
    /// The jobs that ended in the pause that is on, each with the line that may still hold what its
    /// program inside said.
    ended_in_pause: BTreeMap<u32, Option<PauseLine>>,
    // One task for each job. It returns once the job has ended.
    tasks: JoinSet<EndedJob>,
    /// The jobs that a dropped [`Jobs::stop_all`] saw the end of.
    untold: VecDeque<EndedJob>,
    /// Takes a snapshot of the workspace after each job, if any are taken.
    snapshots: Option<Snapshots>,
    /// Whether one snapshot is taken after all jobs, so that none takes its own.
    stopping_all: watch::Sender<bool>,
}

/// A job that is running.
#[derive(Debug)]
struct RunningJob {
    command: String,
    /// When it started, by the time that the machine has been awake.
    started: Duration,
    output: JobOutput,
    network: Option<NetworkSoFar>,
    /// Over which it is paused, or none when that did not work before.
    pause: Option<PauseLine>,
    is_paused: bool,
    /// Whether none of its processes is left, though its snapshot may not be taken yet.
    is_over: watch::Receiver<bool>,
    /// Sends how the job is to count as ended. None once it was asked to stop.
    stop: Option<oneshot::Sender<JobEnding>>,
}

/// How a job ended, for its line in the record.
#[derive(Debug)]
pub struct EndedJob {
    /// The job's number.
    pub job: u32,
    /// The command.
    pub command: String,
    /// How it ended.
    pub ending: JobEnding,
    /// How long it ran, without the time in which the machine slept, or none when it never started.
    pub ran: Option<Duration>,
    /// What it printed. All of it has arrived.
    pub output: JobOutput,
    /// The hosts it reached and was refused, with granted credentials masked, or none when it
    /// asked for no host.
    pub network: Option<NetworkUse>,
    /// How the snapshot of the workspace went that was taken once it had ended. None when none was
    /// taken: it never started, all jobs were being stopped, or the session takes none.
    pub snapshot: Option<Result<(), CheckpointFailure>>,
}

/// Why no job was started: as many run as may.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooManyJobs {
    /// The number and the command of each job that runs.
    pub running: Vec<(u32, String)>,
}

impl fmt::Display for TooManyJobs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let running: Vec<String> = self
            .running
            .iter()
            .map(|(job, command)| format!("job {job} ({command})"))
            .collect();
        write!(
            f,
            "{MOST_AT_ONCE} jobs are running, and no more can run at once: {}",
            running.join(", ")
        )
    }
}

impl std::error::Error for TooManyJobs {}

/// Why a job could not be paused. No job is paused then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotPaused {
    /// The number of the job in the way.
    pub job: u32,
    /// What was in the way.
    pub obstacle: Obstacle,
}

/// What kept a job from being paused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Obstacle {
    /// A process in it did not stop in time.
    TooSlow,
    /// The system does not let Halter hold a process in it still, or a debugger in the job has that
    /// process. Trying again is of no use.
    CannotBeHeld,
}

impl RunningJob {
    /// Lets it go on if it is paused.
    fn go_on(&mut self) {
        if self.is_paused {
            self.is_paused = false;
            // It fails only when the job is ending, and then nothing is left to go on.
            let _ = self.pause.as_mut().map(PauseLine::go_on);
        }
    }
}

impl<C: Clock + Clone + 'static> Jobs<C> {
    /// No jobs yet. They will save what they print in `outputs`.
    pub fn new(outputs: OutputFolder, clock: C) -> Jobs<C> {
        Jobs {
            outputs,
            clock,
            running: BTreeMap::new(),
            ended_in_pause: BTreeMap::new(),
            tasks: JoinSet::new(),
            untold: VecDeque::new(),
            snapshots: None,
            stopping_all: watch::Sender::new(false),
        }
    }

    /// These jobs, with a snapshot of the workspace taken after each one that ends.
    pub(crate) fn followed_by(self, snapshots: Option<Snapshots>) -> Jobs<C> {
        Jobs { snapshots, ..self }
    }

    /// Whether one more job can start now.
    ///
    /// # Errors
    ///
    /// Fails with the running jobs when there are [`MOST_AT_ONCE`].
    pub fn check_room(&self) -> Result<(), TooManyJobs> {
        let running = self.running.iter();
        let running: Vec<_> = running
            .filter(|(_, running)| !*running.is_over.borrow())
            .collect();
        if running.len() < MOST_AT_ONCE {
            return Ok(());
        }
        Err(TooManyJobs {
            running: running
                .into_iter()
                .map(|(job, running)| (*job, running.command.clone()))
                .collect(),
        })
    }

    /// Starts `command` in `shell` as the job with the number `job`, which no other job of the
    /// session has had, and returns what it prints. It returns at once: a command that cannot start
    /// is told of as an ended job.
    ///
    /// # Errors
    ///
    /// Fails as [`Jobs::check_room`] does, and then nothing was started.
    pub fn start(
        &mut self,
        job: u32,
        command: String,
        mut shell: Shell,
    ) -> Result<JobOutput, TooManyJobs> {
        self.check_room()?;
        let clock = self.clock.clone();
        let mut printer =
            JobPrinter::new(job, self.outputs.clone(), shell.fresh_mask(), clock.clone());
        let output = printer.output();
        let (stop, stopped) = oneshot::channel();
        let (over, is_over) = watch::channel(false);
        let (pause, pause_inside) = {
            // The lock guards no data, so one a panicking thread left poisoned is still sound.
            let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
            match pause_pipes() {
                Ok((line, inside)) => (Some(line), Ok(inside)),
                Err(error) => (None, Err(error)),
            }
        };
        let running = RunningJob {
            command: command.clone(),
            started: clock.awake(),
            output: output.clone(),
            network: shell.network_so_far(),
            pause,
            is_paused: false,
            is_over,
            stop: Some(stop),
        };
        self.running.insert(job, running);
        let all_of_it = output.clone();
        let snapshots = self.snapshots.clone();
        let mut stopping_all = self.stopping_all.subscribe();
        self.tasks.spawn(async move {
            let mut asked = None;
            let stop = async {
                match stopped.await {
                    Ok(ending) => asked = Some(ending),
                    // The task is dropped with `Jobs`, so there is nothing to wait for.
                    Err(_) => std::future::pending().await,
                }
            };
            let run = shell
                .run_job(&command, &clock, stop, pause_inside, &mut printer)
                .await;
            printer.finish().await;
            over.send_replace(true);
            let JobRun {
                ending,
                ran,
                network,
            } = run;
            let started = !matches!(ending, Ending::CouldNotStart(_));
            let snapshot = match &snapshots {
                Some(snapshots) if started => tokio::select! {
                    biased;
                    // It fails only when `Jobs` is gone, and this task with it.
                    _ = stopping_all.wait_for(|stopping| *stopping) => None,
                    taken = snapshots.take(SnapshotNeeds::of_a_call(&[]), &clock) => taken,
                },
                Some(_) | None => None,
            };
            EndedJob {
                job,
                command,
                ending: job_ending(ending, asked),
                ran: started.then_some(ran),
                output: all_of_it,
                network,
                snapshot: snapshot.map(|taken| taken.map(|_| ())),
            }
        });
        Ok(output)
    }

    /// The numbers of the jobs that run, in order. One that has ended counts until
    /// [`Jobs::next_ended`] has told of it.
    pub fn running(&self) -> impl Iterator<Item = u32> {
        self.running.keys().copied()
    }

    /// Whether the job with the number `job` runs, as [`Jobs::running`] counts it.
    pub fn is_running(&self, job: u32) -> bool {
        self.running.contains_key(&job)
    }

    /// How long the job with the number `job` has run, without the time in which the machine slept, or
    /// none when it doesn't run.
    pub fn ran(&self, job: u32) -> Option<Duration> {
        let started = self.running.get(&job)?.started;
        Some(self.clock.awake().saturating_sub(started))
    }

    /// What the job with the number `job` prints, or none when it doesn't run.
    pub fn output(&self, job: u32) -> Option<&JobOutput> {
        self.running.get(&job).map(|running| &running.output)
    }

    /// The hosts that the job with the number `job` has reached and was refused so far, with granted
    /// credentials masked, or none when it doesn't run or has no proxy.
    pub fn network(&self, job: u32) -> Option<NetworkUse> {
        Some(self.running.get(&job)?.network.as_ref()?.now())
    }

    /// Stops all processes of every running job until [`Jobs::go_on`], and returns the jobs' numbers.
    /// A process that had stopped itself stays stopped after that. A job whose processes can't be
    /// stopped within about [`PAUSE_LIMIT`] fails it. [`Jobs::moved`] tells when one of them moves
    /// all the same.
    ///
    /// It doesn't reach a process on macOS that outlived its job or its command, which [`Jobs`]
    /// says how to do. There a system call that waits when its process is stopped also goes on to
    /// its end. One that starts a program lets that run, and [`Jobs::moved`] tells of it. Nothing
    /// tells of one that ends with a write to a file, so a program made for that can still change
    /// one in a pause.
    ///
    /// Dropping the future can leave some jobs paused, so call [`Jobs::go_on`] after that too.
    ///
    /// # Errors
    ///
    /// Fails when a job is in the way, and then every job goes on.
    pub async fn pause(&mut self) -> Result<Vec<u32>, NotPaused> {
        let jobs: Vec<u32> = self.running().collect();
        for running in self.running.values_mut() {
            running.is_paused = true;
            // Nobody reads it in a job that is ending, which shows when its answer is waited for.
            let _ = running.pause.as_mut().map(PauseLine::pause);
        }
        let clock = self.clock.clone();
        let mut time = pin!(clock.sleep(PAUSE_LIMIT + ANSWER_TIME));
        for job in &jobs {
            if let Err(obstacle) = self.is_paused_in(*job, &mut time).await {
                self.go_on();
                return Err(NotPaused {
                    job: *job,
                    obstacle,
                });
            }
        }
        // One that ended meanwhile is no longer there to pause.
        self.ended_in_pause.clear();
        Ok(self.paused().collect())
    }

    /// Waits until the job with the number `job`, which was asked to pause, has done so or has
    /// ended. Fails when it does neither before `time` is up.
    async fn is_paused_in(
        &mut self,
        job: u32,
        time: &mut (impl Future<Output = ()> + Unpin),
    ) -> Result<(), Obstacle> {
        if let Some(running) = self.running.get_mut(&job) {
            let Some(line) = &mut running.pause else {
                return Err(Obstacle::TooSlow);
            };
            let answer = tokio::select! {
                biased;
                answer = line.answer() => answer,
                () = &mut *time => {
                    // Its answer may still come. Closing the line lets everything in it go on.
                    running.pause = None;
                    return Err(Obstacle::TooSlow);
                }
            };
            match answer {
                Some(PauseAnswer::Paused) => return Ok(()),
                Some(PauseAnswer::NotPaused) => return Err(Obstacle::TooSlow),
                Some(PauseAnswer::CannotBeHeld) => return Err(Obstacle::CannotBeHeld),
                // The program inside has ended, and nothing of the job is left soon after. The
                // snapshot that follows can take longer than a pause may.
                None => {
                    let over = tokio::select! {
                        biased;
                        // It fails when the task is gone, which has told of the end by then.
                        _ = running.is_over.wait_for(|over| *over) => Ok(()),
                        () = &mut *time => Err(Obstacle::TooSlow),
                    };
                    running.is_paused = false;
                    return over;
                }
            }
        }
        Ok(())
    }

    /// Waits until something in a paused job moves all the same, and gives the job's number. A
    /// program that is killed can set another one going, and no pause can keep it from being killed.
    /// So whatever the pause was for has to stop.
    ///
    /// Call it once [`Jobs::pause`] has returned. It never resolves when no job is paused.
    pub fn moved(&self) -> impl Future<Output = u32> + Send + use<C> {
        let running = self.running.iter().filter(|(_, running)| running.is_paused);
        let lines = running.filter_map(|(job, running)| Some((*job, running.pause.as_ref()?)));
        let mut waits: Vec<_> = lines
            .map(|(job, line)| (job, Box::pin(line.moved())))
            .collect();
        poll_fn(move |context| {
            for (job, moved) in &mut waits {
                if moved.as_mut().poll(context).is_ready() {
                    return Poll::Ready(*job);
                }
            }
            Poll::Pending
        })
    }

    /// The first job in which something moved in the pause that is on, or none. It takes one more
    /// look, so call it when what the pause was for has ended, and before [`Jobs::go_on`]. A job in
    /// which that look takes too long counts as one that moved. One that [`Jobs::moved`] told of
    /// does not.
    pub async fn has_moved(&mut self) -> Option<u32> {
        let paused = self.running.iter_mut();
        let paused = paused.filter(|(_, running)| running.is_paused);
        let lines = paused.map(|(job, running)| (job, &mut running.pause));
        for (job, pause) in lines.chain(&mut self.ended_in_pause) {
            let Some(line) = pause else {
                continue;
            };
            let has_moved = tokio::select! {
                biased;
                has_moved = line.has_moved() => has_moved,
                () = self.clock.sleep(ANSWER_TIME) => {
                    // As when a pause takes too long.
                    *pause = None;
                    true
                }
            };
            if has_moved {
                return Some(*job);
            }
        }
        None
    }

    /// Lets every paused job go on.
    pub fn go_on(&mut self) {
        self.ended_in_pause.clear();
        self.running.values_mut().for_each(RunningJob::go_on);
    }

    /// The numbers of the jobs that are paused, in order, and then of those that ended in the pause.
    pub fn paused(&self) -> impl Iterator<Item = u32> {
        let paused = self.running.iter().filter(|(_, running)| running.is_paused);
        let ended = self.ended_in_pause.keys().copied();
        paused.map(|(job, _)| *job).chain(ended)
    }

    /// Asks the job with the number `job` to stop, to count as ended as `ending`. Its processes get
    /// SIGTERM and SIGCONT, and SIGKILL 2 seconds later. [`Jobs::next_ended`] tells when none is
    /// left.
    ///
    /// Returns false when no such job runs. A job that ends by itself at the same moment counts as
    /// that, and one that was asked to stop before keeps the first `ending`.
    pub fn stop(&mut self, job: u32, ending: JobEnding) -> bool {
        let Some(running) = self.running.get_mut(&job) else {
            return false;
        };
        // A paused process can't act on the signal.
        running.go_on();
        if let Some(stop) = running.stop.take() {
            // It fails when the job has just ended by itself.
            let _ = stop.send(ending);
        }
        true
    }

    /// Waits for the next job to end and tells how it did, or returns none when no job runs.
    ///
    /// Each job is told of once. Dropping the future loses none.
    pub async fn next_ended(&mut self) -> Option<EndedJob> {
        if let Some(ended) = self.untold.pop_front() {
            return Some(ended);
        }
        self.join_next().await
    }

    /// The next job that has ended already and was not told of, or none when there is none now.
    pub fn next_ended_already(&mut self) -> Option<EndedJob> {
        if let Some(ended) = self.untold.pop_front() {
            return Some(ended);
        }
        let joined = self.tasks.try_join_next()?;
        Some(self.ended(joined))
    }

    async fn join_next(&mut self) -> Option<EndedJob> {
        let joined = self.tasks.join_next().await?;
        Some(self.ended(joined))
    }

    fn ended(&mut self, joined: Result<EndedJob, JoinError>) -> EndedJob {
        let ended = match joined {
            Ok(ended) => ended,
            // Nothing cancels a task while this value is there, so it panicked.
            Err(error) => resume_unwind(error.into_panic()),
        };
        if let Some(running) = self.running.remove(&ended.job)
            && running.is_paused
        {
            self.ended_in_pause.insert(ended.job, running.pause);
        }
        ended
    }

    /// Stops every job, to count as ended as `ending`, and returns how each one ended, once none of
    /// their processes is left. None of them takes a snapshot of its own from now on.
    ///
    /// Dropping the future loses no job: they still stop, and [`Jobs::next_ended`] tells of each.
    pub async fn stop_all(&mut self, ending: JobEnding) -> Vec<EndedJob> {
        self.stopping_all.send_replace(true);
        let running: Vec<u32> = self.running().collect();
        for job in running {
            self.stop(job, ending.clone());
        }
        while let Some(ended) = self.join_next().await {
            self.untold.push_back(ended);
        }
        self.stopping_all.send_replace(false);
        std::mem::take(&mut self.untold).into()
    }
}

/// Where the output of the job with the number `job` is saved, as a path inside the session folder.
pub fn job_output_file(job: u32) -> String {
    format!("{OUTPUTS_FOLDER}/{}", job_file(job))
}

/// How a job ended, from how its command did and, when it was stopped, what it was `asked` to count
/// as.
fn job_ending(ending: Ending, asked: Option<JobEnding>) -> JobEnding {
    let nobody_knows = JobEnding::Exited {
        exit_code: None,
        signal: None,
    };
    match ending {
        Ending::Exited(code) => JobEnding::Exited {
            exit_code: Some(code),
            signal: None,
        },
        Ending::Signalled(number) => JobEnding::Exited {
            exit_code: None,
            signal: Some(number),
        },
        Ending::Cancelled => asked.unwrap_or(nobody_knows),
        // A job has no time limit.
        Ending::TimedOut(_) | Ending::Abandoned(_) => nobody_knows,
        Ending::CouldNotStart(reason) => JobEnding::FailedToStart { reason },
        Ending::DiskFilled(_) => JobEnding::DiskLimit,
        Ending::ClosedFileOpened(path) => JobEnding::ClosedFileOpened {
            path: path.display().to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use jiff::Timestamp;

    use super::*;
    use crate::clock::ManualClock;
    use crate::tool::output_file::OutputLimits;

    #[tokio::test]
    async fn a_job_whose_last_look_takes_too_long_counts_as_one_that_moved() {
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let outputs = OutputFolder::new(Path::new("/session"), OutputLimits::DEFAULT);
        let mut jobs = Jobs::new(outputs, clock.clone());
        // What is inside never answers.
        let (line, _inside) = pause_pipes().unwrap();
        jobs.ended_in_pause.insert(1, Some(line));

        let (moved, ()) = tokio::join!(jobs.has_moved(), clock.advance_through_sleep(ANSWER_TIME));

        assert_eq!(moved, Some(1));
        // Nobody waits for it once more.
        assert_eq!(jobs.has_moved().await, None);
    }
}
