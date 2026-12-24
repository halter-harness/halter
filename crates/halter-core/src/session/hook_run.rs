//! Runs one of the user's hooks for a call and writes its line.

use std::path::Path;

use serde::Serialize;
use tokio::sync::oneshot;

use super::{
    Session, SessionError, Watched, millis, only_when_sent, recorded_hook_switch, until_done,
};
use crate::clock::Clock;
use crate::event::{EndReason, Entry, Line, ToolStatus};
use crate::extensions::{HookEnding, HookTime};
use crate::hook::{Hook, HookRun};
use crate::model::ModelClient;

/// The line a hook reads.
#[derive(Serialize)]
struct CallLine<'a> {
    tool: &'a str,
    arguments: &'a serde_json::Value,
    workspace: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<ToolStatus>,
}

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// The hooks that run at this time of a call to the tool `name`, in order, without those that
    /// are switched off now.
    pub(super) fn hooks_of(&self, when: HookTime, name: &str) -> Vec<Hook> {
        self.hooks_at(&self.log.lines, when, name)
    }

    /// The same as things stood after `lines`, which start the record.
    pub(super) fn hooks_at(&self, lines: &[Line], when: HookTime, name: &str) -> Vec<Hook> {
        self.hooks
            .iter()
            .filter(|hook| hook.set.when == when)
            .filter(|hook| hook.set.tools.iter().any(|tool| tool == name))
            .filter(|hook| recorded_hook_switch(lines, &hook.set).unwrap_or(hook.is_on))
            .cloned()
            .collect()
    }

    /// The session's hooks, each on or off as it is now.
    pub(super) fn hooks_now(&self) -> Vec<Hook> {
        let mut hooks = self.hooks.clone();
        for hook in &mut hooks {
            hook.is_on = recorded_hook_switch(&self.log.lines, &hook.set).unwrap_or(hook.is_on);
        }
        hooks
    }

    /// Runs one hook and writes its line. A cancel stops it, and so does the end of the prompt's
    /// time. Returns what came of it, and why the prompt ends, if it does.
    pub(super) async fn run_hook(
        &mut self,
        hook: &Hook,
        call_id: &str,
        line: &str,
    ) -> Result<(HookRun, Option<EndReason>), SessionError> {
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
        let ends = if asked_to_stop {
            Some(EndReason::Cancelled)
        } else if self.limits.time_left(self.prompt_time()).is_zero() {
            Some(EndReason::TimeCap)
        } else {
            None
        };
        Ok((run, ends))
    }
}

/// What a hook reads of a call: one line of JSON. The call has a `status` once it has run.
pub(super) fn call_line(
    name: &str,
    input: &serde_json::Value,
    workspace: &Path,
    status: Option<ToolStatus>,
) -> String {
    let call = CallLine {
        tool: name,
        arguments: input,
        workspace: &workspace.to_string_lossy(),
        status,
    };
    let line = serde_json::to_string(&call).expect("a JSON value and texts convert to JSON");
    line + "\n"
}
