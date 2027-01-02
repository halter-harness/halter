//! The calls to the job tool: each starts a background job, waits for one or stops one.

use std::collections::BTreeMap;
use std::future::pending;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::pin::pin;
use std::time::Duration;

use serde_json::{Value, json};

use super::hooks_before::HookVerdict;
use super::masked_line::mask_question;
use super::session_jobs::{
    OthersPorts, Starts, an_end_is_unseen, next_job_number, recorded_job, was_told_of_running_jobs,
};
use super::{
    Arrival, GatedCommand, MayStart, Session, SessionError, Shown, command_question, finished,
    last_snapshot, millis, sha256_of_input, unless_cancelled,
};
use crate::approval::{Finding, SettledBy};
use crate::call_gate::REFUSED_SCRIPTS_UNREAD;
use crate::clock::Clock;
use crate::earlier_no::{REFUSED_BEFORE, was_just_refused};
use crate::event::{EndReason, Entry, Guard, ToolStatus};
use crate::job_ending::JobEnding;
use crate::job_input::{JOB, JobInput};
use crate::job_texts::{
    JobState, Returned, moved_before_text, moved_reason, named, not_paused_text, on_a_new_line,
    output_from_before, output_text, paused_line, port_line, saved_in, state_text, still_running,
    unknown_ports_line,
};
use crate::jobs::{NotPaused, job_output_file};
use crate::listed_keys::ListedKeys;
use crate::model::ModelClient;
use crate::open_folders::CLOSED_AS_TOO_SLOW_LINE;
use crate::refused_hosts::{hosts_to_ask_about, refused_hosts_line};
use crate::sha256::sha256_hex;
use crate::tool::job_output::Found;
use crate::tool::shell::is_a_slow_look;
use crate::when_asked::WhenAsked;

/// The tool that a start goes through the gate and the hooks as.
const SHELL: &str = "shell";

/// How long a start waits for the job's first output.
const FIRST_LOOK: Duration = Duration::from_secs(5);

/// How long the start of a job that serves ports waits until all of them answer.
const PORTS_LOOK: Duration = Duration::from_secs(30);

/// A call to the job tool whose intent line is written.
struct JobCall {
    call_id: String,
    input: Value,
    /// The job it is about.
    job: u32,
    /// The text whose appearance ends its wait.
    until: Option<String>,
    /// The ports of other jobs that a started one doesn't reach, since Halter could not find out about
    /// them.
    unknown_ports: Vec<u16>,
}

/// What a call waits for besides the job's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaitsFor<'a> {
    /// Nothing more.
    Nothing,
    /// This text in the output.
    Text(&'a str),
    /// An answer on each port that the job serves.
    Ports,
}

/// What ended the wait of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Followed {
    /// The job has ended.
    ToItsEnd,
    /// The text appeared.
    ToTheText,
    /// Each of its ports answers.
    ToItsPorts,
    /// The call's time was up.
    ForItsTime,
    /// The prompt's time was up.
    ForThePromptsTime,
    /// The user sent a message.
    ToAMessage,
    /// The user stopped the prompt.
    ToACancel,
}

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Runs a call to the job tool that `asked` for this, and writes its lines. A start that was
    /// `allowed` before a resume is not asked about again. The job runs on when the call returns.
    /// Returns the reason the prompt ends, if it was stopped or its time ran out.
    pub(super) async fn run_job_call(
        &mut self,
        call_id: String,
        input: Value,
        asked: Result<JobInput, String>,
        allowed: Option<Shown>,
    ) -> Result<Option<EndReason>, SessionError> {
        if !self.inbox.jobs.are_offered() {
            return self.run_added(call_id, JOB.to_owned(), input, false).await;
        }
        match asked {
            Ok(JobInput::Start { command, ports }) => {
                self.start_job(call_id, input, (command, ports), allowed)
                    .await
            }
            Ok(JobInput::Wait { job, until, limit }) => {
                let call = JobCall {
                    call_id,
                    input,
                    job,
                    until,
                    unknown_ports: Vec::new(),
                };
                self.wait_for_job(call, limit).await
            }
            Ok(JobInput::Stop { job }) => {
                let call = JobCall {
                    call_id,
                    input,
                    job,
                    until: None,
                    unknown_ports: Vec::new(),
                };
                self.stop_job(call).await
            }
            Err(problem) => {
                let text = format!("the input does not fit the {JOB} tool: {problem}");
                self.write(finished(call_id, ToolStatus::Rejected, text))
                    .await?;
                Ok(None)
            }
        }
    }

    /// Starts a job that runs a command and serves ports, past the same gate, hooks and questions as a
    /// shell call with that command. Then it waits until every port answers, or for the first output
    /// of a job without one.
    async fn start_job(
        &mut self,
        call_id: String,
        input: Value,
        (command, ports): (String, Vec<u16>),
        allowed: Option<Shown>,
    ) -> Result<Option<EndReason>, SessionError> {
        if let Err(full) = self.inbox.jobs.check_room() {
            let text = format!("{full}. Stop one or wait for one to end.");
            self.write(finished(call_id, ToolStatus::Failed, text))
                .await?;
            return Ok(None);
        }
        let check = self.inbox.jobs.check_ports(&ports);
        match self.unless_stopped(check).await? {
            None => return self.end_before(call_id, EndReason::Cancelled).await,
            Some(Err(taken)) => return self.refuse_ports(call_id, &taken).await,
            Some(Ok(())) => {}
        }
        let as_shell_input = json!({"command": command});
        if let HookVerdict::Over(ends) = self
            .run_hooks_before(&call_id, SHELL, &as_shell_input)
            .await?
        {
            return Ok(ends);
        }
        let gated = GatedCommand {
            input: &input,
            for_hooks: &as_shell_input,
            command: &command,
            grants: &ListedKeys::default(),
            starts: Starts::Job { serves: &ports },
        };
        let MayStart {
            before,
            reaches,
            settled_by,
        } = match self.pass_gate(&call_id, gated, allowed).await? {
            ControlFlow::Continue(may_start) => may_start,
            ControlFlow::Break(ends) => return Ok(ends),
        };
        self.write(job_call_started(&call_id, &input, Some(settled_by)))
            .await?;
        let began = self.clock.awake();
        let job = next_job_number(&self.log.lines);
        let before = self.checkpoints.newest_before(before);
        self.write(Entry::JobStarted {
            job,
            call_id: call_id.clone(),
            command: command.clone(),
            ports: ports.clone(),
            output_file: job_output_file(job),
            workspace_before: before,
        })
        .await?;
        let (waits_for, limit) = if ports.is_empty() {
            (WaitsFor::Nothing, FIRST_LOOK)
        } else {
            (WaitsFor::Ports, PORTS_LOOK)
        };
        let started = match self.repositories_to_close().await? {
            Ok(repositories) => {
                let reaches = &reaches.answering;
                let jobs = &mut self.inbox.jobs;
                jobs.start(job, command, ports, reaches, &repositories)
            }
            Err(why) => Err(why),
        };
        if let Err(reason) = started {
            self.write(Entry::JobEnded {
                job,
                ending: JobEnding::FailedToStart { reason },
                ran_ms: None,
                output_bytes: None,
                network: None,
                workspace_after: None,
            })
            .await?;
        }
        let followed = self.follow(job, waits_for, Some(limit)).await?;
        let call = JobCall {
            call_id,
            input,
            job,
            until: None,
            unknown_ports: reaches.unknown,
        };
        self.finish_job_call(call, followed, began).await
    }

    /// The folders of Git repositories that a job which starts now must not write, or why it can't
    /// start. A cancel ends the look at them, and is left for the next step.
    async fn repositories_to_close(
        &mut self,
    ) -> Result<Result<Vec<PathBuf>, String>, SessionError> {
        self.open_recorded_folders().await?;
        let look = self.shell.look_before_a_job(&self.clock);
        let looked = unless_cancelled(
            look,
            &mut self.inbox,
            &mut self.log,
            &self.clock,
            self.prompt,
        )
        .await?;
        let Some(looked) = looked else {
            self.inbox.cancel_waiting = true;
            return Ok(Err("the prompt was cancelled".to_owned()));
        };
        Ok(looked.map_err(|why| {
            if is_a_slow_look(&why) && self.close_as_too_slow() {
                format!("{why}. {CLOSED_AS_TOO_SLOW_LINE}")
            } else {
                why
            }
        }))
    }

    /// Takes away what jobs added to Git repositories, if any ran since the last time, and writes
    /// the line about it.
    pub(super) async fn undo_of_jobs_in_git(&mut self) -> Result<(), SessionError> {
        let none_runs = self.inbox.jobs.running().next().is_none();
        let findings = self.shell.undo_of_jobs(&self.clock).await;
        if none_runs && findings.not_looked.is_none() {
            self.shell.forget_jobs();
        }
        if !findings.is_empty() {
            self.write(Entry::GitChecked {
                call_id: None,
                findings,
            })
            .await?;
        }
        Ok(())
    }

    /// Writes the result of a start whose ports can't be had for the reason `taken`.
    pub(super) async fn refuse_ports(
        &mut self,
        call_id: String,
        taken: &str,
    ) -> Result<Option<EndReason>, SessionError> {
        let text = format!("{taken}, so nothing was started.");
        self.write(finished(call_id, ToolStatus::Failed, text))
            .await?;
        Ok(None)
    }

    /// Finds out for the call `call_id` what has to be known of ports before `starts` does. Breaks with
    /// how the prompt goes on when it must not start: then the call has its result, and the paused
    /// jobs go on.
    pub(super) async fn look_at_ports(
        &mut self,
        call_id: &str,
        starts: Starts<'_>,
    ) -> Result<ControlFlow<Option<EndReason>, OthersPorts>, SessionError> {
        let look = self.inbox.jobs.look_at_ports(starts);
        let over = match self.unless_stopped(look).await? {
            Some(Ok(found)) => return Ok(ControlFlow::Continue(found)),
            Some(Err(taken)) => self.refuse_ports(call_id.to_owned(), &taken).await?,
            None => {
                self.end_before(call_id.to_owned(), EndReason::Cancelled)
                    .await?
            }
        };
        self.inbox.jobs.go_on();
        Ok(ControlFlow::Break(over))
    }

    /// Waits until the job ends or prints the text that the call names, for at most `limit`. A
    /// message from the user ends the wait, also one that the model has not read yet.
    async fn wait_for_job(
        &mut self,
        call: JobCall,
        limit: Duration,
    ) -> Result<Option<EndReason>, SessionError> {
        if recorded_job(&self.log.lines, call.job).is_none() {
            return self.refuse_unknown_job(call).await;
        }
        self.write(job_call_started(&call.call_id, &call.input, None))
            .await?;
        let began = self.clock.awake();
        let waits_for = call
            .until
            .as_deref()
            .map_or(WaitsFor::Nothing, WaitsFor::Text);
        let followed = if self.message_unseen() && self.inbox.jobs.runs(call.job) {
            Followed::ToAMessage
        } else {
            self.follow(call.job, waits_for, Some(limit)).await?
        };
        self.finish_job_call(call, followed, began).await
    }

    /// Stops a job and waits until none of its processes is left. One that has ended stays as it is.
    async fn stop_job(&mut self, call: JobCall) -> Result<Option<EndReason>, SessionError> {
        if recorded_job(&self.log.lines, call.job).is_none() {
            return self.refuse_unknown_job(call).await;
        }
        self.write(job_call_started(&call.call_id, &call.input, None))
            .await?;
        let began = self.clock.awake();
        self.inbox.jobs.stop(call.job, JobEnding::StoppedByModel);
        let followed = self.follow(call.job, WaitsFor::Nothing, None).await?;
        self.finish_job_call(call, followed, began).await
    }

    async fn refuse_unknown_job(
        &mut self,
        call: JobCall,
    ) -> Result<Option<EndReason>, SessionError> {
        let last = next_job_number(&self.log.lines) - 1;
        let there_are = match last {
            0 => "no job was started in this session".to_owned(),
            1 => "the only one so far is job 1".to_owned(),
            last => format!("the jobs so far are 1 to {last}"),
        };
        let text = format!("there is no job {}; {there_are}", call.job);
        self.write(finished(call.call_id, ToolStatus::Rejected, text))
            .await?;
        Ok(None)
    }

    /// Waits until the job with the number `job` has ended or what the call `waits_for` is
    /// there, for at most `limit`. Without a limit nothing but a cancel or the end of the prompt's time cuts it short.
    /// The job is stopped when something moves in another one that is paused for its start.
    /// A line about another job, a message and a changed setting that come meanwhile are written at
    /// once.
    async fn follow(
        &mut self,
        job: u32,
        waits_for: WaitsFor<'_>,
        limit: Option<Duration>,
    ) -> Result<Followed, SessionError> {
        let output = self.inbox.jobs.output(job);
        let answer = self.inbox.jobs.all_ports_answer(job);
        let mut is_there = pin!(async {
            match (&output, waits_for) {
                (Some(output), WaitsFor::Text(until)) => {
                    output.printed_text(until).await;
                    Followed::ToTheText
                }
                (_, WaitsFor::Ports) => {
                    answer.await;
                    Followed::ToItsPorts
                }
                (None, WaitsFor::Text(_)) | (_, WaitsFor::Nothing) => pending().await,
            }
        });
        let left = self.limits.time_left(self.prompt_time());
        // When both run out together, the prompt's time is out too.
        let (time, out_of_time) = match limit {
            Some(limit) if limit < left => (limit, Followed::ForItsTime),
            Some(_) | None => (left, Followed::ForThePromptsTime),
        };
        let clock = self.clock.clone();
        let mut time = pin!(clock.sleep(time));
        let mut paused_moves = pin!(self.inbox.jobs.moved());
        // From then on only its end counts, since the others stay paused until none of it is left.
        let mut stopped_for = None;
        let mut is_cancelled = false;
        while self.inbox.jobs.runs(job) {
            tokio::select! {
                biased;
                moved = &mut paused_moves, if stopped_for.is_none() => {
                    stopped_for = Some(moved);
                    self.inbox.jobs.stop(job, JobEnding::PausedJobMoved { paused_job: moved });
                }
                arrival = self.inbox.next() => match arrival {
                    Arrival::Cancel if stopped_for.is_some() => is_cancelled = true,
                    Arrival::Cancel => return Ok(Followed::ToACancel),
                    Arrival::Message(kept) => {
                        let entry = kept.during(self.prompt);
                        self.log.write_now(&self.clock, entry)?;
                        if limit.is_some() && stopped_for.is_none() {
                            return Ok(Followed::ToAMessage);
                        }
                    }
                    Arrival::Line(entry) => self.log.write_now(&self.clock, entry)?,
                    Arrival::Decide { .. } => {}
                },
                followed = &mut is_there, if stopped_for.is_none() => return Ok(followed),
                () = &mut time, if stopped_for.is_none() => return Ok(out_of_time),
                () = self.log.send_one() => {}
            }
        }
        if let Some(moved) = stopped_for {
            let (_, state) = self.state_of(job);
            if !matches!(state, JobState::Ended(JobEnding::PausedJobMoved { .. }, _)) {
                self.inbox.jobs.note_moved_too_late(moved);
            }
        }
        Ok(if is_cancelled {
            Followed::ToACancel
        } else {
            Followed::ToItsEnd
        })
    }

    /// Writes the result of `call`, whose wait `began` when the machine had been awake for so long and `followed` its job so far: where the
    /// job stands and what it printed since the last result. Jobs that were paused for the call go
    /// on. The person is asked about the hosts that it was refused since then.
    async fn finish_job_call(
        &mut self,
        call: JobCall,
        followed: Followed,
        began: Duration,
    ) -> Result<Option<EndReason>, SessionError> {
        let lasted = self.clock.awake().saturating_sub(began);
        let paused = self.end_pause().await;
        let JobCall {
            call_id,
            input,
            job,
            until,
            unknown_ports,
        } = call;
        let (mut ends, mut status) = match followed {
            Followed::ToACancel => (Some(EndReason::Cancelled), ToolStatus::Cancelled),
            Followed::ForThePromptsTime => (Some(EndReason::TimeCap), ToolStatus::Completed),
            Followed::ToItsEnd
            | Followed::ToTheText
            | Followed::ToItsPorts
            | Followed::ForItsTime
            | Followed::ToAMessage => (None, ToolStatus::Completed),
        };
        // While the person answers, the job can print more and end. So the rest is read after that.
        let (hosts, cancelled) = self
            .tell_of_refused_hosts(&call_id, &input, job, ends.is_none())
            .await?;
        let (name, state) = self.state_of(job);
        let was_started_here = matches!(input["action"].as_str(), Some("start"));
        let mut exit_code = None;
        if let JobState::Ended(ending, _) = &state {
            match ending {
                JobEnding::Exited {
                    exit_code: code, ..
                } => exit_code = *code,
                JobEnding::FailedToStart { .. } | JobEnding::PausedJobMoved { .. }
                    if was_started_here =>
                {
                    status = ToolStatus::Failed;
                }
                _ => {}
            }
        }
        let shown = self.inbox.jobs.take_for_a_result(job, until.as_deref());
        let found = shown.as_ref().and_then(|shown| shown.found);
        let mut text = state_text(&name, &state, returned(followed, until.as_deref(), found));
        for (port, answers) in self.inbox.jobs.ports(job).await {
            text.push('\n');
            text.push_str(&port_line(port, answers));
        }
        let mut bytes_left_out = 0;
        let mut output_file = None;
        if let (Some(output), Some(shown)) = (self.inbox.jobs.output(job), shown) {
            bytes_left_out = shown.output.left_out;
            output_file = (output.bytes() > 0).then(|| job_output_file(job));
            text.push('\n');
            text.push_str(&output_text(
                shown.part,
                &shown.output,
                &saved_in(job, output.saved()),
                output.incomplete().as_ref(),
            ));
        } else if !matches!(state, JobState::Ended(JobEnding::FailedToStart { .. }, _)) {
            text.push('\n');
            text.push_str(&output_from_before(job));
        }
        let unknown = (!unknown_ports.is_empty()).then(|| unknown_ports_line(&unknown_ports));
        for line in [unknown, paused, hosts].into_iter().flatten() {
            on_a_new_line(&mut text);
            text.push_str(&line);
        }
        // An ended job gets no later result, so this one names the hosts it was refused meanwhile.
        if matches!(state, JobState::Ended(..)) {
            let refused = self.inbox.jobs.take_refused_hosts(job);
            if !refused.is_empty() {
                on_a_new_line(&mut text);
                text.push_str(&refused_hosts_line(&refused));
            }
        }
        if cancelled {
            ends = Some(EndReason::Cancelled);
        }
        self.write(Entry::ToolCallFinished {
            page: None,
            call_id,
            status,
            output: text,
            exit_code,
            duration_ms: Some(millis(lasted)),
            bytes_left_out,
            output_file,
            network: None,
            workspace_after: None,
            closed_late: false,
            outside_text: false,
            addresses: Vec::new(),
            pictures: Vec::new(),
        })
        .await?;
        Ok(ends)
    }

    /// The lines about the hosts that the job was refused since the last result, if there are any.
    /// The person is asked about them where one is there and the prompt `goes_on`. Returns also
    /// whether they stopped the prompt instead of answering.
    async fn tell_of_refused_hosts(
        &mut self,
        call_id: &str,
        input: &Value,
        job: u32,
        goes_on: bool,
    ) -> Result<(Option<String>, bool), SessionError> {
        let refused = self.inbox.jobs.take_refused_hosts(job);
        if refused.is_empty() {
            return Ok((None, false));
        }
        let mut text = refused_hosts_line(&refused);
        let hosts = hosts_to_ask_about(&refused);
        if !goes_on || hosts.is_empty() || !self.asks_about_what_is_closed() {
            return Ok((Some(text), false));
        }
        let input = serde_json::to_vec(input).expect("a JSON value converts to JSON");
        let (lines, cancelled) = self
            .ask_about_hosts(call_id, sha256_hex(&input), hosts)
            .await?;
        for line in lines {
            text.push('\n');
            text.push_str(&line);
        }
        Ok((Some(text), cancelled))
    }

    /// Sees to it that no job changes a file while the question about `call_id`, the `gated` command
    /// with these `findings`, is open, so that what somebody looks at before the answer is what runs. When the
    /// setting answers, nobody looks. Breaks as [`Session::pause_jobs_for`] does.
    ///
    /// A switch of who answers that came by now counts for this question. A later one waits for the next:
    /// it could send this one to the user with the jobs still running.
    ///
    /// Under `wait` the question ends this process, so the jobs are stopped before it: they may
    /// write as they stop. They run on when the command's scripts can't be read or the user has just
    /// refused the same call. It is then refused here, without a question, since a job may change the
    /// scripts before another look at them. A question that waits only because the reviewer gave no
    /// answer comes before the jobs are stopped. A script that one of them then changes is no
    /// longer as shown, and the call is refused after a yes.
    pub(super) async fn hold_jobs_for_a_question(
        &mut self,
        call_id: &str,
        gated: &GatedCommand<'_>,
        findings: &[Finding],
    ) -> Result<ControlFlow<Option<EndReason>>, SessionError> {
        self.write_arrived().await?;
        match self.when_asked() {
            WhenAsked::Ask | WhenAsked::Review => return self.pause_jobs_for(call_id).await,
            WhenAsked::Wait => {
                let seen = match self.script_files(gated.command).await? {
                    Ok(seen) => seen,
                    Err(problem) => {
                        let text = REFUSED_SCRIPTS_UNREAD.replace("{problem}", &problem);
                        self.refuse(call_id, text).await?;
                        return Ok(ControlFlow::Break(None));
                    }
                };
                let input_sha256 = sha256_of_input(gated.input);
                let mut question = command_question(findings, seen);
                mask_question(&mut question, &self.mask);
                if was_just_refused(&self.log.lines, &input_sha256, &question) {
                    self.refuse(call_id, REFUSED_BEFORE.to_owned()).await?;
                    return Ok(ControlFlow::Break(None));
                }
                let ending = JobEnding::SessionClosed;
                self.stop_all_jobs(ending, Some(last_snapshot())).await?;
            }
            WhenAsked::Allow | WhenAsked::Bypass | WhenAsked::Refuse => {}
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Sees to it that no job changes a file under the command of `call_id`, which starts next. Jobs
    /// that stand still since the question must not have moved. Breaks as
    /// [`Session::pause_jobs_for`] does.
    pub(super) async fn hold_jobs_for_a_start(
        &mut self,
        call_id: &str,
    ) -> Result<ControlFlow<Option<EndReason>>, SessionError> {
        if self.inbox.jobs.paused().next().is_none() {
            return self.pause_jobs_for(call_id).await;
        }
        let Some(job) = self.inbox.jobs.has_moved().await else {
            return Ok(ControlFlow::Continue(()));
        };
        let text = moved_before_text(&self.state_of(job).0);
        self.write(finished(call_id.to_owned(), ToolStatus::Failed, text))
            .await?;
        Ok(ControlFlow::Break(None))
    }

    /// Stops everything in the running jobs, so that none of them changes a file under the command of
    /// `call_id`. [`Session::end_pause`] ends that. Breaks with how the prompt goes on when a
    /// job was in the way or the user stopped the prompt meanwhile: then the call has its result,
    /// and its command must not run.
    async fn pause_jobs_for(
        &mut self,
        call_id: &str,
    ) -> Result<ControlFlow<Option<EndReason>>, SessionError> {
        let paused = self.inbox.jobs.pause().await;
        // A pause can take seconds, in which nobody looked at what the user sent.
        self.write_arrived().await?;
        if self.inbox.take_cancel() {
            let over = self.end_before(call_id.to_owned(), EndReason::Cancelled);
            return Ok(ControlFlow::Break(over.await?));
        }
        let Err(NotPaused { job, obstacle }) = paused else {
            return Ok(ControlFlow::Continue(()));
        };
        let text = not_paused_text(&self.state_of(job).0, obstacle);
        self.write(finished(call_id.to_owned(), ToolStatus::Failed, text))
            .await?;
        Ok(ControlFlow::Break(None))
    }

    /// Waits until something moves in a job that is paused for a command, and gives the reason why
    /// that command has to stop. It never resolves when no job is paused.
    pub(super) fn paused_job_moves(&self) -> impl Future<Output = String> + Send + use<C, M> {
        let moved = self.inbox.jobs.moved();
        let running = self.inbox.jobs.running();
        let names: BTreeMap<u32, String> = running.map(|job| (job, self.state_of(job).0)).collect();
        async move { moved_reason(&names[&moved.await]) }
    }

    /// Lets the jobs go on that were paused for a command that has ended, and returns the lines about
    /// them for its result, or none when none was. They say so when something moved in one of them
    /// that the command was not stopped for.
    pub(super) async fn end_pause(&mut self) -> Option<String> {
        let moved = self.inbox.jobs.has_moved().await;
        let moved = moved.map(|job| self.state_of(job).0);
        let paused = self.inbox.jobs.go_on();
        let names: Vec<String> = paused.iter().map(|job| self.state_of(*job).0).collect();
        (!names.is_empty()).then(|| paused_line(&names, moved.as_deref()))
    }

    /// Whether a prompt whose last reply would end it as completed goes on because of a job. It does
    /// when a job ended by itself while the model wrote that reply, since the model may not know of
    /// it, and once when jobs are still running, for which this writes the message. A job that
    /// serves a port may stay up, so it counts for neither. A cap already reached ends the prompt
    /// all the same, since the model could not answer.
    pub(super) async fn goes_on_for_a_job(&mut self) -> Result<bool, SessionError> {
        if !self.inbox.jobs.are_offered() || self.limits.reached(&self.used()).is_some() {
            return Ok(false);
        }
        if an_end_is_unseen(&self.log.lines) {
            return Ok(true);
        }
        let running: Vec<String> = self
            .inbox
            .jobs
            .running()
            .filter_map(|job| Some((job, recorded_job(&self.log.lines, job)?)))
            .filter(|(_, recorded)| !recorded.serves)
            .map(|(job, recorded)| named(job, recorded.command))
            .collect();
        if running.is_empty() || was_told_of_running_jobs(&self.log.lines, self.prompt) {
            return Ok(false);
        }
        self.write(Entry::GuardMessage {
            prompt: self.prompt,
            guard: Guard::RunningJobs,
            text: still_running(&running, self.stays_open),
        })
        .await?;
        Ok(true)
    }

    /// The name of the job with the number `job` and where it stands, as the record has it: a job
    /// of an earlier process has its end there too.
    fn state_of(&self, job: u32) -> (String, JobState) {
        let Some(recorded) = recorded_job(&self.log.lines, job) else {
            let nobody_knows = JobEnding::Exited {
                exit_code: None,
                signal: None,
            };
            return (named(job, ""), JobState::Ended(nobody_knows, None));
        };
        let ran = self.inbox.jobs.ran(job);
        let state = match recorded.ended {
            Some((ending, ran_ms)) => JobState::Ended(ending.clone(), ran_ms),
            None => JobState::Running(ran.unwrap_or_else(|| self.since(recorded.started.ts))),
        };
        (named(job, recorded.command), state)
    }
}

/// The intent line of a call to the job tool. What the job itself does has lines of its own.
/// `settled_by` is the check that let the command of a new job start.
fn job_call_started(call_id: &str, input: &Value, settled_by: Option<SettledBy>) -> Entry {
    Entry::ToolCallStarted {
        call_id: call_id.to_owned(),
        name: JOB.to_owned(),
        input: Box::new(input.clone()),
        before_sha256: None,
        after_sha256: None,
        workspace_before: None,
        server: None,
        cannot_write_workspace: true,
        settled_by,
    }
}

/// What a result says about why its call returned, or none when where the job stands says it all.
/// `found` says where the text was that the call waited for.
fn returned(followed: Followed, until: Option<&str>, found: Option<Found>) -> Option<Returned<'_>> {
    match (followed, until, found) {
        (Followed::ToAMessage, _, _) => Some(Returned::ForAMessage),
        (Followed::ToACancel, _, _) => Some(Returned::ForACancel),
        // By now the text can have left the part of the output that is kept.
        (Followed::ToTheText, Some(text), _) | (_, Some(text), Some(Found::New)) => {
            Some(Returned::Printed(text))
        }
        (_, Some(text), Some(Found::Earlier)) => Some(Returned::NotPrinted {
            text,
            earlier: true,
        }),
        (_, Some(text), Some(Found::Nowhere)) => Some(Returned::NotPrinted {
            text,
            earlier: false,
        }),
        (_, None, _) | (_, _, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_that_ended_the_wait_has_appeared_wherever_it_is_now() {
        for found in [Found::New, Found::Earlier, Found::Nowhere] {
            let returned = returned(Followed::ToTheText, Some("ready"), Some(found));
            assert!(
                matches!(returned, Some(Returned::Printed("ready"))),
                "{found:?}"
            );
        }
    }
}
