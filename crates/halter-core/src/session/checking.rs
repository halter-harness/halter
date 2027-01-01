//! Running the user's check, and what each run means for the prompt.

use std::time::Duration;

use super::session_jobs::Starts;
use super::{
    Before, EndReason, Entry, Guard, LEFT_COMMAND_ENDS_WITHIN, Session, SessionError, changed,
    millis,
};
use crate::advisor::FAILED_TWICE_TEXT;
use crate::check_command::{as_run, needs_pipefail};
use crate::clock::Clock;
use crate::event::{CheckSetting, SessionChange};
use crate::model::ModelClient;
use crate::resume::Step;
use crate::user_check::{
    CheckRun, MOST_ROUNDS, Verdict, check_failed_message, check_now, check_set_message,
    is_of_a_run, left_running_at, may_have_changed_files, rounds, run_after_last_reply,
    run_since_it_was_set, untold_check, untold_cut_off_jobs,
};

/// How long a run of the check may take when the prompt has more time left.
const CHECK_TIME: Duration = Duration::from_mins(30);

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Makes `command` the session's check, unless there is none or it is the check already.
    pub(super) async fn set_check(&mut self, command: Option<String>) -> Result<(), SessionError> {
        if command.is_none() || command.as_deref() == check_now(&self.log.lines) {
            return Ok(());
        }
        let change = SessionChange {
            check: command.map(CheckSetting::Command),
            ..SessionChange::default()
        };
        self.write(changed(change)).await
    }

    /// Runs a check that the model has not been told of, and tells the model of it. Returns the
    /// reason the prompt ends when the check did not run to its end, so that no work starts on a
    /// check that can't tell anything.
    pub(super) async fn introduce_check(&mut self) -> Result<Option<EndReason>, SessionError> {
        loop {
            self.write_arrived().await?;
            let Some(command) = untold_check(&self.log.lines).map(str::to_owned) else {
                return Ok(None);
            };
            let Some(first) = run_since_it_was_set(&self.log.lines, self.prompt, &command) else {
                if let Some(end) = self.run_check(&command).await? {
                    return Ok(Some(end));
                }
                continue;
            };
            let text = match first.verdict {
                Verdict::NotRun => return Ok(Some(EndReason::CheckNotRun)),
                Verdict::Passed | Verdict::Failed => check_set_message(&command, &first),
            };
            self.tell_of_check(Guard::CheckSet, text).await?;
            return Ok(None);
        }
    }

    /// The reason a prompt ends whose last reply says that the work is done, or none when it goes
    /// on. A check that is due runs first, and the finish check is asked only where the user named
    /// no check.
    pub(super) async fn end_of_work(&mut self) -> Result<Option<EndReason>, SessionError> {
        loop {
            self.write_arrived().await?;
            let Some(command) = self.due_check().map(str::to_owned) else {
                let goes_on = self.ask_to_check_finish().await?;
                return Ok((!goes_on).then_some(EndReason::Completed));
            };
            let Some(run) = run_after_last_reply(&self.log.lines, &command) else {
                // The model has not seen the message, so it is not done.
                if self.message_unseen() {
                    return Ok(None);
                }
                if self.inbox.take_cancel() {
                    return Ok(Some(EndReason::Cancelled));
                }
                if let Some(end) = self.run_check(&command).await? {
                    return Ok(Some(end));
                }
                continue;
            };
            let had_its_rounds = rounds(&self.log.lines, self.prompt) >= MOST_ROUNDS;
            return match run.verdict {
                Verdict::Passed => Ok((!self.message_unseen()).then_some(EndReason::Completed)),
                Verdict::NotRun => Ok(Some(EndReason::CheckNotRun)),
                // A message that came as the check ran can be what the work needed.
                Verdict::Failed if had_its_rounds && !self.message_unseen() => {
                    Ok(Some(EndReason::CheckFailed))
                }
                Verdict::Failed => {
                    let cut_off = untold_cut_off_jobs(&self.log.lines);
                    let mut text = check_failed_message(&command, &run, &cut_off);
                    if rounds(&self.log.lines, self.prompt) == 1 && self.can_ask_the_advisor() {
                        text.push_str(FAILED_TWICE_TEXT);
                    }
                    self.tell_of_check(Guard::Check, text).await?;
                    Ok(None)
                }
            };
        }
    }

    /// What ends a prompt that would end for `end`, once its last reply is owed no reminder. A check
    /// that is due says whether the work is done, so it runs after a last reply that says nothing
    /// as it does after an answer.
    pub(super) fn end_left_to_the_check(&self, end: EndReason) -> EndReason {
        let is_left = end == EndReason::NoUsableReply
            && self.due_check().is_some()
            && self.owed_reminder(&end).is_none();
        if is_left { EndReason::Completed } else { end }
    }

    /// The step of a resume, with the end of a prompt as `end_left_to_the_check` gives it.
    pub(super) fn left_to_the_check(&self, step: Step) -> Step {
        match step {
            Step::EndPrompt { prompt, end } => Step::EndPrompt {
                prompt,
                end: self.end_left_to_the_check(end),
            },
            Step::NewPrompt { .. } | Step::CallModel { .. } | Step::CloseCalls { .. } => step,
        }
    }

    /// Whether a prompt whose last step was written can't end for `reason` yet, because its check
    /// has not passed on the work.
    pub(super) fn owes_a_check(&self, reason: &EndReason) -> bool {
        *reason == EndReason::Completed
            && self
                .due_check()
                .is_some_and(|command| self.last_verdict(command) != Some(Verdict::Passed))
    }

    /// The end of a prompt that `reason` ends when a check that is due runs no more.
    pub(super) fn end_without_a_run(&self, reason: EndReason) -> EndReason {
        let due = self.due_check().filter(|_| reason == EndReason::Completed);
        match due.map(|command| self.last_verdict(command)) {
            None | Some(Some(Verdict::Passed)) => reason,
            Some(Some(Verdict::Failed)) => EndReason::CheckFailed,
            Some(Some(Verdict::NotRun) | None) => EndReason::CheckNotRun,
        }
    }

    /// What the check `command` said of the work as the last reply left it, if it ran.
    fn last_verdict(&self, command: &str) -> Option<Verdict> {
        run_after_last_reply(&self.log.lines, command).map(|run: CheckRun<'_>| run.verdict)
    }

    /// The check that has to pass before the prompt ends as completed. In a session that stays open
    /// a prompt that changed no file needs none, so that a question ends with its answer.
    fn due_check(&self) -> Option<&str> {
        let is_due = !self.stays_open || may_have_changed_files(&self.log.lines, self.prompt);
        check_now(&self.log.lines).filter(|_| is_due)
    }

    async fn tell_of_check(&mut self, guard: Guard, text: String) -> Result<(), SessionError> {
        self.write(Entry::GuardMessage {
            prompt: self.prompt,
            guard,
            text,
        })
        .await
    }

    /// Runs the check `command` between two snapshots and writes its lines. It runs as the model's
    /// commands do, but gets no credential, and nobody is asked about it. Returns the reason the
    /// prompt ends when a cancel or the end of its time came before or after the run. One that came
    /// during the run is in its last line.
    async fn run_check(&mut self, command: &str) -> Result<Option<EndReason>, SessionError> {
        self.wait_for_left_check().await;
        let workspace_before = match self.checkpoint_before(None, &[], &[]).await? {
            Before::Ready { snapshot, .. } => snapshot,
            Before::Ended(end) => return Ok(Some(end)),
        };
        let look = self.inbox.jobs.look_at_ports(Starts::Command);
        // Only a job's own ports can be refused, and a check has none.
        let Some(reaches) = self.unless_stopped(look).await? else {
            return Ok(Some(EndReason::Cancelled));
        };
        let pipefail = needs_pipefail(command);
        self.write(Entry::CheckStarted {
            command: command.to_owned(),
            pipefail,
            workspace_before,
        })
        .await?;
        let limit = self.limit_within(CHECK_TIME);
        let run = self
            .run_command(
                &as_run(command, pipefail),
                None,
                limit,
                reaches.unwrap_or_default(),
            )
            .await?;
        let after = self.checkpoint_after(None).await?;
        self.write(Entry::CheckFinished {
            status: run.status(),
            exit_code: run.exit_code(),
            duration_ms: Some(millis(run.duration)),
            bytes_left_out: run.bytes_left_out,
            output: run.output,
            output_file: run.output_file,
            network: run.network.map(Box::new),
            workspace_after: after.snapshot,
        })
        .await?;
        Ok(after.stopped.then_some(EndReason::Cancelled))
    }

    /// Tells the user, once after a run of the check was cut off, that nobody looked at the Git
    /// repositories after it.
    pub(super) async fn tell_of_cut_off_check(&mut self) -> Result<(), SessionError> {
        let started = self.log.lines.iter().rposition(is_of_a_run);
        let since = started.map_or(&[][..], |started| &self.log.lines[started..]);
        let is_open = since
            .first()
            .is_some_and(|line| matches!(line.entry, Entry::CheckStarted { .. }));
        let is_told = since
            .iter()
            .any(|line| matches!(line.entry, Entry::GitChecked { call_id: None, .. }));
        if is_open && !is_told {
            self.write_nobody_looked(None).await?;
        }
        Ok(())
    }

    /// Waits until a run of the check that an earlier process left is gone for certain, so that it
    /// changes nothing under what comes next. That is a few seconds at most.
    pub(super) async fn wait_for_left_check(&self) {
        if let Some(taken_over) = left_running_at(&self.log.lines) {
            let until_gone = LEFT_COMMAND_ENDS_WITHIN.saturating_sub(self.since(taken_over));
            self.clock.sleep(until_gone).await;
        }
    }
}
