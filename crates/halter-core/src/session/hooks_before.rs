//! Runs the user's hooks before a call. Any of them can refuse the call, and none can allow it.

use super::hook_run::call_line;
use super::{Session, SessionError, finished};
use crate::clock::Clock;
use crate::event::{EndReason, ToolStatus};
use crate::extensions::HookTime;
use crate::hook::why_refused;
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

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Runs the hooks before a shell call or an edit. A call to another tool meets its hooks once
    /// the session knows that it has the tool, and that the call can run.
    pub(super) async fn run_hooks_for(&mut self, call: &Call) -> Result<HookVerdict, SessionError> {
        match &call.checked {
            Checked::Shell { input, .. } | Checked::Edit { input, .. } => {
                self.run_hooks_before(&call.id, &call.name, input).await
            }
            Checked::Job { .. } | Checked::Other { .. } | Checked::Rejected(_) => {
                Ok(HookVerdict::GoesOn)
            }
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
        let line = call_line(name, input, &self.workspace, None);
        for hook in self.hooks_of(HookTime::BeforeCall, name) {
            let (run, ends) = self.run_hook(&hook, call_id, &line).await?;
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
}
