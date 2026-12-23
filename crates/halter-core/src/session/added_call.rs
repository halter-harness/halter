//! Runs a call to a tool beyond the shell and the edit tool.

use std::time::Duration;

use tokio::sync::oneshot;

use super::hooks_before::HookVerdict;
use super::{Before, Session, SessionError, Watched, finished, millis, only_when_sent, until_done};
use crate::added_tool::{
    ANSWERED_WITH_NO_TEXT, AddedTool, CallEnding, MAY_HAVE_BEEN_DONE, REFUSED_HOLDS_A_CREDENTIAL,
    REFUSED_NEEDS_A_YES, REFUSED_NOT_SET_UP, ToolAnswer, listed_names,
};
use crate::clock::Clock;
use crate::event::{EndReason, Entry, ToolStatus};
use crate::model::ModelClient;
use crate::network_use::NetworkUse;
use crate::tool::shell::KeptAnswer;
use crate::tool_word::ToolWord;

/// The answer to a call that was made, once it is saved.
struct SavedAnswer {
    status: ToolStatus,
    kept: KeptAnswer,
    network: Option<NetworkUse>,
    outside_text: bool,
    addresses: Vec<String>,
}

impl SavedAnswer {
    /// The call's result line.
    fn line(self, call_id: String, lasted: Duration, workspace_after: Option<String>) -> Entry {
        Entry::ToolCallFinished {
            call_id,
            status: self.status,
            output: self.kept.text,
            exit_code: None,
            duration_ms: Some(millis(lasted)),
            bytes_left_out: self.kept.bytes_left_out,
            output_file: self.kept.output_file,
            network: self.network.map(Box::new),
            workspace_after,
            closed_late: false,
            outside_text: self.outside_text,
            addresses: self.addresses,
        }
    }
}

impl<C: Clock, M: ModelClient> Session<C, M> {
    /// Runs a call to a tool beyond the shell and the edit tool, and writes its lines. A call
    /// that can't run gets only its result line. Only a call that may write in the workspace, by
    /// itself or by a hook after it, gets a snapshot before and after it. Returns the reason the prompt ends, if it was
    /// stopped.
    pub(super) async fn run_added(
        &mut self,
        call_id: String,
        name: String,
        input: serde_json::Value,
    ) -> Result<Option<EndReason>, SessionError> {
        let tool = match self.tool_to_run(&name, &input) {
            Ok(tool) => tool,
            Err((status, text)) => {
                self.write(finished(call_id, status, text)).await?;
                return Ok(None);
            }
        };
        let hooks = self.run_hooks_before(&call_id, &name, &input).await?;
        if let HookVerdict::Over(ends) = hooks {
            return Ok(ends);
        }
        let can_write = tool.writes_workspace || self.has_hook_after(&name);
        let mut before = None;
        if can_write {
            before = match self.checkpoint_before(&call_id).await? {
                Before::Ready(snapshot) => snapshot,
                Before::Ended(end) => return self.end_before(call_id, end).await,
            };
        }
        self.write(Entry::ToolCallStarted {
            call_id: call_id.clone(),
            name: name.clone(),
            input: Box::new(input.clone()),
            before_sha256: None,
            after_sha256: None,
            workspace_before: before,
            server: tool.server.clone(),
            cannot_write_workspace: !can_write,
        })
        .await?;
        let seq = self.last_seq();
        let began = self.clock.now();
        let (answer, asked_to_stop) = self.answer_of(&tool, &name, &input).await?;
        let lasted = self.since(began);
        let answered = matches!(answer.ending, CallEnding::Answered { .. });
        if asked_to_stop && answered {
            // It ended before the cancel reached it, so the cancel is for the next step.
            self.inbox.cancel_waiting = true;
        }
        let mut ends = (asked_to_stop && !answered).then_some(EndReason::Cancelled);
        let was_sent = !matches!(answer.ending, CallEnding::NotSent { .. });
        let mut answer = self.keep(answer, asked_to_stop, seq);
        if ends.is_none() && was_sent {
            let result = &mut answer.kept.text;
            ends = self
                .run_hooks_after(&call_id, &name, &input, answer.status, result)
                .await?;
        }
        let mut after = None;
        if can_write {
            let taken = self.checkpoint_after(&call_id).await?;
            after = taken.snapshot;
            if taken.stopped {
                ends = Some(EndReason::Cancelled);
            }
        }
        self.write(answer.line(call_id, lasted, after)).await?;
        Ok(ends)
    }

    /// Saves the answer to the call whose `tool_call_started` line is `seq` whole, and shortens its
    /// text as a command's output is.
    fn keep(&mut self, answer: ToolAnswer, asked_to_stop: bool, seq: u64) -> SavedAnswer {
        let (status, mut text) = ended_as(answer.ending, asked_to_stop);
        // At the end, which is kept when the middle is cut out.
        for line in self.shell.keep_files(&answer.files, seq) {
            text.push('\n');
            text.push_str(&line);
        }
        let mut network = answer.network;
        if let Some(network) = &mut network {
            self.mask.network(network);
        }
        SavedAnswer {
            status,
            kept: self.shell.keep_answer(&text, seq),
            network,
            outside_text: answer.outside_text,
            addresses: answer.addresses,
        }
    }

    /// The tool beyond the two that a call to `name` with `input` runs, or the status and the
    /// text of its result when it can't run.
    fn tool_to_run(
        &self,
        name: &str,
        input: &serde_json::Value,
    ) -> Result<AddedTool, (ToolStatus, String)> {
        let offered = match self.log.lines.first().map(|line| &line.entry) {
            Some(Entry::SessionStarted(manifest)) => manifest.tools.as_slice(),
            Some(_) | None => &[],
        };
        if !offered.iter().any(|spec| spec.name == name) {
            let tools = listed_names(offered);
            let text = format!("there is no tool named {name:?}; the tools are {tools}");
            return Err((ToolStatus::Rejected, text));
        }
        if !input.is_object() {
            let text = format!("the input does not fit the {name} tool: it is not a JSON object");
            return Err((ToolStatus::Rejected, text));
        }
        let refused = |text: &str| Err((ToolStatus::RefusedByBoundary, text.to_owned()));
        if self.mask.finds_a_value_in(input) {
            return refused(REFUSED_HOLDS_A_CREDENTIAL);
        }
        let Some(tool) = self.added_tools.iter().find(|tool| tool.spec.name == name) else {
            return refused(REFUSED_NOT_SET_UP);
        };
        match tool.word {
            ToolWord::Read => {}
            ToolWord::Ask | ToolWord::Free => return refused(REFUSED_NEEDS_A_YES),
            ToolWord::Off => return refused(REFUSED_NOT_SET_UP),
        }
        match tool.web.and_then(|web| web.refusal(input, &self.log.lines)) {
            Some(refusal) => Err(refusal),
            None => Ok(tool.clone()),
        }
    }

    /// Makes one call and waits for its answer. A cancel asks it to stop, and a message that
    /// comes meanwhile is written at once. Returns the answer, and whether it was asked to stop.
    async fn answer_of(
        &mut self,
        tool: &AddedTool,
        name: &str,
        input: &serde_json::Value,
    ) -> Result<(ToolAnswer, bool), SessionError> {
        let limit = tool.limit.min(self.limits.time_left(self.prompt_time()));
        let (stop, stopped) = oneshot::channel::<()>();
        let running = tool
            .runner
            .run(name, input, limit, Box::pin(only_when_sent(stopped)));
        until_done(
            running,
            stop,
            Watched::nothing(),
            &mut self.inbox,
            &mut self.log,
            &self.clock,
            self.prompt,
        )
        .await
    }
}

/// The status and the text of a call to a tool beyond the two that ended as `ending`. One that
/// was sent and got no answer is `unknown` whatever stopped it, since it may have been done.
fn ended_as(ending: CallEnding, asked_to_stop: bool) -> (ToolStatus, String) {
    match ending {
        CallEnding::Answered { text, is_error } => {
            let status = if is_error {
                ToolStatus::Failed
            } else {
                ToolStatus::Completed
            };
            // A provider may refuse a request that holds a failed result with no text.
            let text = if text.trim().is_empty() {
                ANSWERED_WITH_NO_TEXT.to_owned()
            } else {
                text
            };
            (status, text)
        }
        CallEnding::NotSent { why } if asked_to_stop => (ToolStatus::Cancelled, why),
        CallEnding::NotSent { why } => (ToolStatus::Failed, why),
        CallEnding::NoAnswer { why } => {
            (ToolStatus::Unknown, format!("{why} {MAY_HAVE_BEEN_DONE}"))
        }
    }
}
