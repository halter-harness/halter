//! Runs the user's hooks before a call. Any of them can refuse the call, and none can allow it.

use std::path::Path;

use serde::Serialize;
use tokio::sync::oneshot;

use super::{Session, SessionError, Watched, finished, millis, only_when_sent, until_done};
use crate::clock::Clock;
use crate::event::{EndReason, Entry, ToolStatus};
use crate::extensions::{HookEnding, HookTime};
use crate::hook::{Hook, HookRun, why_refused};
use crate::model::ModelClient;
use crate::tool_call::{Call, Checked};

/// What the hooks before a call make of it.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum HookVerdict {
    /// No hook refused it.
    GoesOn,
    /// It does not run, and its result is written. This holds the reason the prompt ends, if it
    /// does.
    Over(Option<EndReason>),
}

/// The line a hook reads.
#[derive(Serialize)]
struct CallLine<'a> {
    tool: &'a str,
    arguments: &'a serde_json::Value,
    workspace: &'a str,
}

impl<C: Clock, M: ModelClient> Session<C, M> {
    /// Runs the hooks before a shell call or an edit. A call to another tool meets its hooks once
    /// the session knows that it has the tool.
    pub(super) async fn run_hooks_for(&mut self, call: &Call) -> Result<HookVerdict, SessionError> {
        match &call.checked {
            Checked::Shell { input, .. } | Checked::Edit { input, .. } => {
                self.run_hooks_before(&call.id, &call.name, input).await
            }
            Checked::Other { .. } | Checked::Rejected(_) => Ok(HookVerdict::GoesOn),
        }
    }

    /// Runs each hook that is set before calls to the tool `name`, in order, until one does not
    /// let the call go on. A hook that ends in any way but with exit status 0 refuses the call: one
    /// that broke could have been about to refuse it. A cancel stops the hook and ends the call,
    /// and so does the end of the prompt's time.
    pub(super) async fn run_hooks_before(
        &mut self,
        call_id: &str,
        name: &str,
        input: &serde_json::Value,
    ) -> Result<HookVerdict, SessionError> {
        let hooks: Vec<Hook> = self
            .hooks
            .iter()
            .filter(|hook| hook.set.when == HookTime::BeforeCall)
            .filter(|hook| hook.set.tools.iter().any(|tool| tool == name))
            .cloned()
            .collect();
        let line = call_line(name, input, &self.workspace);
        for hook in hooks {
            let (run, asked_to_stop) = self.run_hook(&hook, call_id, &line).await?;
            let ends = if asked_to_stop {
                Some(EndReason::Cancelled)
            } else if self.limits.time_left(self.prompt_time()).is_zero() {
                Some(EndReason::TimeCap)
            } else {
                None
            };
            if let Some(end) = ends {
                let over = self.end_before(call_id.to_owned(), end).await?;
                return Ok(HookVerdict::Over(over));
            }
            if let Some(why) = why_refused(&hook, &run) {
                let status = ToolStatus::RefusedByBoundary;
                self.write(finished(call_id.to_owned(), status, why))
                    .await?;
                return Ok(HookVerdict::Over(None));
            }
        }
        Ok(HookVerdict::GoesOn)
    }

    /// Runs one hook and writes its line. Returns what came of it, and whether a cancel asked it
    /// to stop.
    async fn run_hook(
        &mut self,
        hook: &Hook,
        call_id: &str,
        line: &str,
    ) -> Result<(HookRun, bool), SessionError> {
        let time_left = self.limits.time_left(self.prompt_time());
        let (stop, stopped) = oneshot::channel::<()>();
        let began = self.clock.now();
        let time_is_up = self.clock.sleep(time_left);
        let stops = async move {
            tokio::select! {
                () = only_when_sent(stopped) => {}
                () = time_is_up => {}
            }
        };
        let running = hook.runner.run(line, hook.limit, Box::pin(stops));
        let (mut run, asked_to_stop) = until_done(
            running,
            stop,
            Watched::nothing(),
            &mut self.inbox,
            &mut self.log,
            &self.clock,
            self.prompt,
        )
        .await?;
        if run.ending == HookEnding::Cancelled && !asked_to_stop {
            // The end of the prompt's time stopped it, and nobody did.
            run.ending = HookEnding::TimedOut;
        }
        let entry = Entry::HookFinished {
            call_id: call_id.to_owned(),
            when: hook.set.when,
            command: hook.set.command.clone(),
            ending: run.ending.clone(),
            duration_ms: millis(self.since(began)),
        };
        self.write(entry).await?;
        Ok((run, asked_to_stop))
    }
}

/// What a hook reads of a call: one line of JSON.
fn call_line(name: &str, input: &serde_json::Value, workspace: &Path) -> String {
    let call = CallLine {
        tool: name,
        arguments: input,
        workspace: &workspace.to_string_lossy(),
    };
    let line = serde_json::to_string(&call).expect("a JSON value and two texts convert to JSON");
    line + "\n"
}
