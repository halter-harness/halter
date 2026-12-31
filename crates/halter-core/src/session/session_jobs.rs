//! The background jobs of an open session: which run, what the model was told of each, and the
//! record's line for each end.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::pending;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::Duration;

use super::masked_line::masked_line;
use super::millis;
use crate::clock::Clock;
use crate::event::{Entry, Guard, Line};
use crate::grant::Mask;
use crate::job_ending::JobEnding;
use crate::job_texts::Part;
use crate::jobs::{EndedJob, Jobs, NotPaused, TooManyJobs};
use crate::network_use::{NetworkUse, RefusedHost};
use crate::sandbox::job_ports::{AnsweringPorts, check_is_free};
use crate::sandbox::own_ports::ports_in_use;
use crate::sandbox::session_sandbox::{JobShellPorts, SessionSandbox};
use crate::session_checkpoints::Snapshots;
use crate::tool::job_output::{Found, JobOutput, Unseen};
use crate::tool::output_file::OutputFolder;

/// The jobs that this process has started.
pub(super) struct SessionJobs<C> {
    jobs: Jobs<C>,
    /// What each job's own sandbox is made from, or none when the model is offered no jobs.
    sandbox: Option<SessionSandbox>,
    workspace: PathBuf,
    outputs: OutputFolder,
    clock: C,
    /// Hides the credentials the session was granted.
    mask: Mask,
    told: BTreeMap<u32, Told>,
    /// Takes the snapshot after each job, if any are taken.
    snapshots: Option<Snapshots>,
    /// The lines about snapshots that failed, for which the lines of their jobs are there already.
    failed_snapshots: VecDeque<Entry>,
    /// The jobs that the user stopped while they were paused.
    to_stop: Vec<u32>,
    /// The paused job that moved too late to stop the command for it.
    moved_too_late: Option<u32>,
}

/// What a job of this process has printed, and what the model has seen of the job.
struct Told {
    output: JobOutput,
    /// The output in the last result that had some.
    last_shown: Option<Unseen>,
    /// The refused hosts that a result has named.
    hosts: Vec<String>,
    /// What it asked of its proxy, once it has ended.
    network: Option<NetworkUse>,
    /// The ports that it serves.
    ports: Vec<u16>,
    /// Those that answer, or none when it serves none or has ended.
    answering: Option<AnsweringPorts>,
}

/// What is about to start in a sandbox of its own.
#[derive(Debug, Clone, Copy)]
pub(super) enum Starts<'a> {
    /// A command that the call or the check waits for.
    Command,
    /// A job that serves these ports.
    Job { serves: &'a [u16] },
}

/// The ports of running jobs for what starts now. It has to be told of them only on macOS, so there
/// are none on Linux.
#[derive(Debug, Default)]
pub(super) struct OthersPorts {
    /// Those that it reaches.
    pub(super) answering: Vec<u16>,
    /// Those that Halter could not find out about. It doesn't reach them.
    pub(super) unknown: Vec<u16>,
}

/// The output for the next result about a job.
pub(super) struct ForAResult {
    /// The new output, or the last result's when there is none.
    pub(super) output: Unseen,
    /// Which part of all its output that is.
    pub(super) part: Part,
    /// Where the text that the call waited for was, if it named one.
    pub(super) found: Option<Found>,
}

impl<C: Clock + Clone + 'static> SessionJobs<C> {
    /// No jobs yet. They will start in `workspace` and save what they print in `outputs`. Without a
    /// `sandbox` the model is offered none. `snapshots` takes one after each of them.
    pub(super) fn new(
        sandbox: Option<SessionSandbox>,
        snapshots: Option<Snapshots>,
        workspace: PathBuf,
        outputs: OutputFolder,
        clock: C,
    ) -> SessionJobs<C> {
        SessionJobs {
            jobs: Jobs::new(outputs.clone(), clock.clone()).followed_by(snapshots.clone()),
            clock,
            mask: sandbox
                .as_ref()
                .map_or_else(Mask::default, |sandbox| sandbox.mask().clone()),
            sandbox,
            workspace,
            outputs,
            told: BTreeMap::new(),
            snapshots,
            failed_snapshots: VecDeque::new(),
            to_stop: Vec::new(),
            moved_too_late: None,
        }
    }

    /// Whether one more job can start now.
    pub(super) fn check_room(&self) -> Result<(), TooManyJobs> {
        self.jobs.check_room()
    }

    /// Whether the model is offered the job tool.
    pub(super) fn are_offered(&self) -> bool {
        self.sandbox.is_some()
    }

    /// Has the next jobs write in the folders that are open in `other`, the session's sandbox for its
    /// helpers. Returns the one of the jobs, which the commands start in too, or none when the
    /// session has no jobs.
    pub(super) fn open_folders_of(&mut self, other: &SessionSandbox) -> Option<&SessionSandbox> {
        let sandbox = self.sandbox.as_mut()?;
        *sandbox = sandbox.opened_like(other);
        Some(sandbox)
    }

    /// Finds out whether a job that serves `ports` could have them now. Fails, in words for the model,
    /// when a job or another program has one.
    pub(super) fn check_ports(
        &self,
        ports: &[u16],
    ) -> impl Future<Output = Result<(), String>> + Send + use<C> {
        let is_free = self.check_free(ports);
        let ports = ports.to_vec();
        let clock = self.clock.clone();
        async move {
            is_free?;
            if ports.is_empty() || cfg!(not(target_os = "macos")) {
                return Ok(());
            }
            let Some(in_use) = ports_in_use(&clock).await else {
                return Err("Halter couldn't find out which ports are free".to_owned());
            };
            match ports.iter().find(|port| in_use.contains(port)) {
                Some(port) => Err(has_another_program(*port)),
                None => Ok(()),
            }
        }
    }

    /// Whether no job serves one of `ports`, and Halter itself could listen on each.
    fn check_free(&self, ports: &[u16]) -> Result<(), String> {
        for port in ports {
            let serves = |job: &u32| {
                self.told
                    .get(job)
                    .is_some_and(|told| told.ports.contains(port))
            };
            if let Some(job) = self.running().find(serves) {
                return Err(format!("job {job} serves port {port} already"));
            }
            check_is_free(*port).map_err(|error| match error.kind() {
                ErrorKind::AddrInUse => has_another_program(*port),
                _ => format!("port {port} can't be used: {error}"),
            })?;
        }
        Ok(())
    }

    /// Starts `command` as the job with the number `job` that serves `ports`, whose `job_started`
    /// line is in the record. It also reaches the ports in `reaches`, which
    /// [`SessionJobs::look_at_ports`] found, and can't write the folders `repositories`. Fails with why it can't start, and then no line about its
    /// end follows by itself.
    pub(super) fn start(
        &mut self,
        job: u32,
        command: String,
        ports: Vec<u16>,
        reaches: &[u16],
        repositories: &[PathBuf],
    ) -> Result<(), String> {
        let Some(sandbox) = &self.sandbox else {
            return Err("this session has no sandbox for a job".to_owned());
        };
        let wanted = JobShellPorts {
            serves: &ports,
            reaches,
        };
        let shell = sandbox
            .job_shell(
                job,
                wanted,
                repositories,
                self.workspace.clone(),
                self.outputs.clone(),
            )
            .map_err(|error| error.to_string())?;
        let answering = shell.answering_ports();
        let started = self.jobs.start(job, command, shell);
        let told = Told {
            output: started.map_err(|full| full.to_string())?,
            last_shown: None,
            hosts: Vec::new(),
            network: None,
            ports,
            answering,
        };
        self.told.insert(job, told);
        Ok(())
    }

    /// The ports that the job with the number `job` serves, each with whether it answers now, or none
    /// when that can't be found out. There are no ports when it doesn't run.
    pub(super) async fn ports(&self, job: u32) -> Vec<(u16, Option<bool>)> {
        let told = self.told.get(&job).filter(|_| self.runs(job));
        let Some((told, answering)) = told.and_then(|told| Some((told, told.answering.as_ref()?)))
        else {
            return Vec::new();
        };
        let answering = answering.now(&self.clock).await;
        let ports = told.ports.iter();
        ports
            .map(|port| {
                let answers = answering.as_ref().map(|found| found.contains(port));
                (*port, answers)
            })
            .collect()
    }

    /// Waits until each port that the job with the number `job` serves answers at the same time. It
    /// never resolves for a job that serves none or that ends before.
    pub(super) fn all_ports_answer(&self, job: u32) -> impl Future<Output = ()> + Send + use<C> {
        let clock = self.clock.clone();
        let told = self.told.get(&job);
        let answering = told.and_then(|told| Some((told.ports.len(), told.answering.clone()?)));
        async move {
            match answering {
                Some((count, answering)) => answering.all(count, &clock).await,
                None => pending().await,
            }
        }
    }

    /// Finds out what has to be known of ports before `starts` does. Fails, in words for the model, as
    /// [`SessionJobs::check_ports`] does for a job.
    pub(super) fn look_at_ports(
        &self,
        starts: Starts<'_>,
    ) -> impl Future<Output = Result<OthersPorts, String>> + Send + use<C> {
        let (serves, waits_for_a_pause): (&[u16], bool) = match starts {
            Starts::Command => (&[], false),
            // It runs on after the pause and gains no port later.
            Starts::Job { serves } => (serves, true),
        };
        let are_free = self.check_ports(serves);
        // A paused job can't answer.
        let may_ask = waits_for_a_pause || self.jobs.paused().next().is_none();
        let looks = self.running().filter(|_| may_ask).filter_map(|job| {
            let told = self.told.get(&job)?;
            let answering = told.answering.clone()?;
            matches!(answering, AnsweringPorts::Looked(_)).then(|| (told.ports.clone(), answering))
        });
        let looks: Vec<(Vec<u16>, AnsweringPorts)> = looks.collect();
        let clock = self.clock.clone();
        async move {
            are_free.await?;
            let mut found = OthersPorts::default();
            for (ports, answering) in looks {
                match answering.now(&clock).await {
                    Some(answer) => found.answering.extend(answer),
                    None => found.unknown.extend(ports),
                }
            }
            Ok(found)
        }
    }

    /// Whether the job with the number `job` runs.
    pub(super) fn runs(&self, job: u32) -> bool {
        self.jobs.is_running(job)
    }

    /// How long the job with the number `job` has run, as [`Jobs::ran`] says.
    pub(super) fn ran(&self, job: u32) -> Option<Duration> {
        self.jobs.ran(job)
    }

    /// The numbers of the jobs that run, in order.
    pub(super) fn running(&self) -> impl Iterator<Item = u32> {
        self.jobs.running()
    }

    /// Stands in for the lines that a rewind writes when it stops the running jobs, with `now` as
    /// the snapshot after them, for a client that asks what the rewind would do.
    pub(super) fn lines_if_rewound(&self, now: Option<&str>) -> Vec<Entry> {
        let running = self.jobs.running();
        let lines = running.map(|job| Entry::JobEnded {
            job,
            ending: JobEnding::Rewound,
            ran_ms: None,
            output_bytes: None,
            network: self.jobs.network(job).map(Box::new),
            workspace_after: now.map(str::to_owned),
        });
        lines.collect()
    }

    /// Stops everything in every running job until [`SessionJobs::go_on`]. Fails with the job in the
    /// way, and then every job goes on. Their ports are closed to commands meanwhile, since a paused
    /// server takes connections and doesn't answer.
    pub(super) async fn pause(&mut self) -> Result<(), NotPaused> {
        let paused = self.jobs.pause().await?;
        if !paused.is_empty()
            && let Some(sandbox) = &self.sandbox
        {
            sandbox.close_job_ports();
        }
        Ok(())
    }

    /// The numbers of the jobs that are paused.
    pub(super) fn paused(&self) -> impl Iterator<Item = u32> {
        self.jobs.paused()
    }

    /// Waits until something in a paused job moves all the same, and gives the job's number.
    pub(super) fn moved(&self) -> impl Future<Output = u32> + Send + use<C> {
        self.jobs.moved()
    }

    /// The first paused job in which something moved that no command was stopped for.
    pub(super) async fn has_moved(&mut self) -> Option<u32> {
        match self.moved_too_late {
            Some(job) => Some(job),
            None => self.jobs.has_moved().await,
        }
    }

    /// Notes that the job with the number `job` moved in its pause, which [`SessionJobs::moved`]
    /// told of when the command had just ended.
    pub(super) fn note_moved_too_late(&mut self, job: u32) {
        self.moved_too_late = Some(job);
    }

    /// Lets the paused jobs go on, and returns their numbers.
    pub(super) fn go_on(&mut self) -> Vec<u32> {
        self.moved_too_late = None;
        let paused = self.jobs.paused().collect();
        // First the ports, so that a job that goes on finds those of the others.
        if let Some(sandbox) = &self.sandbox {
            sandbox.open_job_ports();
        }
        self.jobs.go_on();
        for job in std::mem::take(&mut self.to_stop) {
            self.stop(job, JobEnding::StoppedByUser);
        }
        paused
    }

    /// Asks the job with the number `job` to stop. Its line comes once none of its processes is left.
    pub(super) fn stop(&mut self, job: u32, ending: JobEnding) {
        self.jobs.stop(job, ending);
    }

    /// Stops the job with the number `job` because the user asked for it. A paused one stands still
    /// until it goes on, since a signal would let it change files under the command it is paused for.
    pub(super) fn stop_for_the_user(&mut self, job: u32) {
        if self.jobs.paused().any(|paused| paused == job) {
            self.to_stop.push(job);
        } else {
            self.stop(job, JobEnding::StoppedByUser);
        }
    }

    /// What the job with the number `job` prints, or none when another process ran it.
    pub(super) fn output(&self, job: u32) -> Option<JobOutput> {
        Some(self.told.get(&job)?.output.clone())
    }

    /// Takes the output that the next result about the job with the number `job` shows, and says
    /// where `until` was in it. Returns none when another process ran the job.
    pub(super) fn take_for_a_result(
        &mut self,
        job: u32,
        until: Option<&str>,
    ) -> Option<ForAResult> {
        let told = self.told.get_mut(&job)?;
        let (new, found) = match until {
            Some(until) => {
                let (new, found) = told.output.take_and_find(until);
                (new, Some(found))
            }
            None => (told.output.take_unseen(), None),
        };
        let (output, part) = match told.last_shown.take() {
            None => (new, Part::First),
            // A job that has ended prints nothing more, so its last words are shown again.
            Some(last) if new.text.is_empty() && !self.jobs.is_running(job) => (last, Part::Again),
            Some(last) if new.text.is_empty() => {
                told.last_shown = Some(last);
                return Some(ForAResult {
                    output: new,
                    part: Part::SinceTheLast,
                    found,
                });
            }
            Some(_) => (new, Part::SinceTheLast),
        };
        if !output.text.is_empty() {
            told.last_shown = Some(output.clone());
        }
        Some(ForAResult {
            output,
            part,
            found,
        })
    }

    /// The hosts that the job with the number `job` was refused and no result has named yet. They
    /// count as named from now on.
    pub(super) fn take_refused_hosts(&mut self, job: u32) -> Vec<RefusedHost> {
        let now = self.jobs.network(job);
        let Some(told) = self.told.get_mut(&job) else {
            return Vec::new();
        };
        let Some(network) = now.or_else(|| told.network.clone()) else {
            return Vec::new();
        };
        let mut refused = network.refused;
        refused.retain(|refused| !told.hosts.contains(&refused.host));
        told.hosts
            .extend(refused.iter().map(|refused| refused.host.clone()));
        refused
    }

    /// Waits for the next job to end and returns the line about it, or the one about the snapshot
    /// after it when that failed. It never resolves while no job runs, and dropping it loses no job.
    pub(super) async fn next_line(&mut self) -> Entry {
        if let Some(failed) = self.failed_snapshots.pop_front() {
            return failed;
        }
        match self.jobs.next_ended().await {
            Some(ended) => self.line_of(ended),
            None => pending().await,
        }
    }

    /// The line about a job that has ended already or about the snapshot after it, or none when
    /// there is none now.
    pub(super) fn next_line_already(&mut self) -> Option<Entry> {
        if let Some(failed) = self.failed_snapshots.pop_front() {
            return Some(failed);
        }
        let ended = self.jobs.next_ended_already()?;
        Some(self.line_of(ended))
    }

    /// Stops every job, to count as ended as `ending`. Returns how each one ended, once none of
    /// their processes is left, for [`SessionJobs::lines_of_all`].
    pub(super) async fn stop_all(&mut self, ending: JobEnding) -> Vec<EndedJob> {
        self.jobs.stop_all(ending).await
    }

    /// The lines about the jobs that all ended before the snapshot `after`, if one was taken.
    pub(super) fn lines_of_all(&mut self, ended: Vec<EndedJob>, after: Option<&str>) -> Vec<Entry> {
        let mut lines: Vec<Entry> = self.failed_snapshots.drain(..).collect();
        for ended in ended {
            let after = after.map(str::to_owned);
            let after = after.or_else(|| self.newest_after(&ended));
            let has_started = ended.ran.is_some();
            lines.push(self.line_with(ended, after.filter(|_| has_started)));
            lines.extend(self.failed_snapshots.drain(..));
        }
        lines
    }

    fn line_of(&mut self, ended: EndedJob) -> Entry {
        let after = self.newest_after(&ended);
        self.line_with(ended, after)
    }

    /// The last snapshot, when one was taken after the job. The session may have taken a later one
    /// than the job did, and a line may not name a snapshot older than those of the lines above it.
    fn newest_after(&self, ended: &EndedJob) -> Option<String> {
        match &ended.snapshot {
            Some(Ok(())) => self.snapshots.as_ref()?.newest(),
            Some(Err(_)) | None => None,
        }
    }

    fn line_with(&mut self, ended: EndedJob, workspace_after: Option<String>) -> Entry {
        if let Some(told) = self.told.get_mut(&ended.job) {
            told.network.clone_from(&ended.network);
            // It may hold files open.
            told.answering = None;
        }
        if let Some(Err(failure)) = ended.snapshot {
            self.failed_snapshots.push_back(Entry::CheckpointFailed {
                call_id: None,
                failure,
            });
        }
        let line = Entry::JobEnded {
            job: ended.job,
            ending: ended.ending,
            ran_ms: ended.ran.map(millis),
            output_bytes: Some(ended.output.bytes()),
            network: ended.network.map(Box::new),
            workspace_after,
        };
        masked_line(line, &self.mask)
    }
}

/// Why no job can serve `port`, when a program that is no job listens there.
fn has_another_program(port: u16) -> String {
    format!("another program on this computer uses port {port} already")
}

/// What the record says of a job.
pub(super) struct RecordedJob<'a> {
    /// The command.
    pub(super) command: &'a str,
    /// Whether it serves a port.
    pub(super) serves: bool,
    /// The line that started it.
    pub(super) started: &'a Line,
    /// How it ended and after how many milliseconds, or none when no line says that it has.
    pub(super) ended: Option<(&'a JobEnding, Option<u64>)>,
}

/// The call that started the job with the number `number`, if one did.
pub(super) fn call_of_job(lines: &[Line], number: u32) -> Option<String> {
    lines.iter().find_map(|line| match &line.entry {
        Entry::JobStarted { job, call_id, .. } if *job == number => Some(call_id.clone()),
        _ => None,
    })
}

/// What `lines` say of the job with the number `number`, or none when there was no such job.
pub(super) fn recorded_job(lines: &[Line], number: u32) -> Option<RecordedJob<'_>> {
    let mut found = None;
    for line in lines {
        match &line.entry {
            Entry::JobStarted {
                job,
                command,
                ports,
                ..
            } if *job == number => {
                found = Some(RecordedJob {
                    command,
                    serves: !ports.is_empty(),
                    started: line,
                    ended: None,
                });
            }
            Entry::JobEnded {
                job,
                ending,
                ran_ms,
                ..
            } if *job == number => {
                if let Some(found) = &mut found {
                    found.ended = Some((ending, *ran_ms));
                }
            }
            _ => {}
        }
    }
    found
}

/// The calls that started the jobs of a prompt with no end that ended by themselves in it or were
/// stopped there, so nobody can say whether the Git repositories were looked at after them. One that
/// the user was told of is left out.
pub(super) fn calls_of_jobs_not_looked_after(lines: &[Line]) -> Vec<String> {
    let mut calls = Vec::new();
    let mut in_a_prompt = false;
    for line in lines {
        match &line.entry {
            Entry::PromptStarted { .. } => in_a_prompt = true,
            Entry::PromptEnded { .. } => {
                in_a_prompt = false;
                calls.clear();
            }
            Entry::JobEnded { job, ending, .. } if in_a_prompt && ran_unwatched(ending) => {
                calls.extend(call_of_job(lines, *job));
            }
            Entry::GitChecked {
                call_id: Some(told),
                findings,
            } if findings.not_looked.is_some() => calls.retain(|call| call != told),
            _ => {}
        }
    }
    calls
}

/// Whether a job with this ending ran, and nobody looked at the Git repositories before its line was
/// written.
fn ran_unwatched(ending: &JobEnding) -> bool {
    match ending {
        JobEnding::Exited { .. }
        | JobEnding::StoppedByModel
        | JobEnding::StoppedByUser
        | JobEnding::DiskLimit
        | JobEnding::ClosedFileOpened { .. }
        | JobEnding::PausedJobMoved { .. } => true,
        JobEnding::SessionClosed
        | JobEnding::Rewound
        | JobEnding::FailedToStart { .. }
        | JobEnding::CutOff => false,
    }
}

/// The numbers of the jobs that have started and have no line about their end, in order.
pub(super) fn jobs_without_an_end(lines: &[Line]) -> Vec<u32> {
    let mut without = BTreeSet::new();
    for line in lines {
        match &line.entry {
            Entry::JobStarted { job, .. } => {
                without.insert(*job);
            }
            Entry::JobEnded { job, .. } => {
                without.remove(job);
            }
            _ => {}
        }
    }
    without.into_iter().collect()
}

/// The number for the next job. No number comes twice in a record, whatever a rewind took back.
pub(super) fn next_job_number(lines: &[Line]) -> u32 {
    let numbers = lines.iter().filter_map(|line| match line.entry {
        Entry::JobStarted { job, .. } => Some(job),
        _ => None,
    });
    numbers.max().unwrap_or(0) + 1
}

/// Whether a job with no port ended by itself after the last request was made, so the model has not
/// read of it.
pub(super) fn an_end_is_unseen(lines: &[Line]) -> bool {
    lines
        .iter()
        .rev()
        .take_while(|line| !matches!(line.entry, Entry::TurnStarted { .. }))
        .any(|line| match &line.entry {
            Entry::JobEnded { job, ending, .. } => {
                ending.is_by_itself() && recorded_job(lines, *job).is_some_and(|job| !job.serves)
            }
            _ => false,
        })
}

/// Whether the model was told in the prompt with the number `prompt` that jobs were still running.
pub(super) fn was_told_of_running_jobs(lines: &[Line], prompt: u32) -> bool {
    lines.iter().any(|line| {
        matches!(
            line.entry,
            Entry::GuardMessage {
                prompt: told_in,
                guard: Guard::RunningJobs,
                ..
            } if told_in == prompt
        )
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use jiff::Timestamp;

    use super::*;
    use crate::clock::ManualClock;
    use crate::sandbox::own_ports::OwnPorts;
    use crate::tool::job_output::JobPrinter;
    use crate::tool::output_file::OutputLimits;

    fn lines(entries: Vec<Entry>) -> Vec<Line> {
        let numbered = (0..).zip(entries);
        numbered
            .map(|(seq, entry): (u64, Entry)| Line {
                seq,
                parent: seq.checked_sub(1),
                ts: Timestamp::UNIX_EPOCH,
                entry,
            })
            .collect()
    }

    fn started(job: u32, command: &str, ports: &[u16]) -> Entry {
        Entry::JobStarted {
            job,
            call_id: "call_1".to_owned(),
            command: command.to_owned(),
            ports: ports.to_vec(),
            output_file: format!("outputs/job-{job}.txt"),
            workspace_before: None,
        }
    }

    fn ended(job: u32, ending: JobEnding) -> Entry {
        Entry::JobEnded {
            job,
            ending,
            ran_ms: Some(5),
            output_bytes: Some(0),
            network: None,
            workspace_after: None,
        }
    }

    #[tokio::test]
    async fn a_move_that_came_too_late_is_told_of_until_the_pause_is_over() {
        let outputs = OutputFolder::new(Path::new("/session"), OutputLimits::DEFAULT);
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let mut jobs = SessionJobs::new(None, None, PathBuf::from("/work"), outputs, clock);
        assert_eq!(jobs.has_moved().await, None);

        jobs.note_moved_too_late(1);

        assert_eq!(jobs.has_moved().await, Some(1));
        jobs.go_on();
        assert_eq!(jobs.has_moved().await, None);
    }

    const EXITED: JobEnding = JobEnding::Exited {
        exit_code: Some(0),
        signal: None,
    };

    #[tokio::test]
    async fn a_job_that_has_ended_holds_no_files_open_for_its_ports() {
        let outputs = OutputFolder::new(Path::new("/session"), OutputLimits::DEFAULT);
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let printer = JobPrinter::new(1, outputs.clone(), Mask::default(), clock.clone());
        let mut jobs = SessionJobs::new(None, None, PathBuf::from("/work"), outputs, clock);
        let (ports, _inside) = OwnPorts::new(&[5173]).unwrap();
        let ports = Arc::new(ports);
        let told = Told {
            output: printer.output(),
            last_shown: None,
            hosts: Vec::new(),
            network: None,
            ports: vec![5173],
            answering: Some(AnsweringPorts::Looked(Arc::clone(&ports))),
        };
        jobs.told.insert(1, told);

        jobs.line_of(EndedJob {
            job: 1,
            command: "npm run dev".to_owned(),
            ending: EXITED,
            ran: None,
            output: printer.output(),
            network: None,
            snapshot: None,
        });

        assert_eq!(Arc::strong_count(&ports), 1);
    }

    #[test]
    fn each_job_has_its_own_command_and_its_own_end() {
        let lines = lines(vec![
            started(1, "make", &[]),
            started(2, "npm run dev", &[5173]),
            ended(1, EXITED),
        ]);
        let first = recorded_job(&lines, 1).unwrap();
        assert_eq!((first.command, first.serves), ("make", false));
        assert_eq!(first.ended, Some((&EXITED, Some(5))));
        let second = recorded_job(&lines, 2).unwrap();
        assert_eq!((second.command, second.serves), ("npm run dev", true));
        assert_eq!(second.ended, None);
        assert!(recorded_job(&lines, 3).is_none());
    }

    #[test]
    fn only_the_end_of_a_job_that_nobody_stopped_and_that_serves_nothing_goes_unseen() {
        let after_a_request = |ports: &[u16], ending| {
            let turn = Entry::TurnStarted {
                turn: 1,
                request_sha256: "0".repeat(64),
            };
            let ended = ended(1, ending);
            an_end_is_unseen(&lines(vec![started(1, "make", ports), turn, ended]))
        };
        assert!(after_a_request(&[], EXITED));
        assert!(!after_a_request(&[5173], EXITED));
        assert!(!after_a_request(&[], JobEnding::StoppedByModel));
        assert!(!an_end_is_unseen(&lines(vec![ended(1, EXITED)])));
    }
}
