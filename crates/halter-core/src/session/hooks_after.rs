//! Runs the user's hooks after a call, and adds what they say to the call's result.

use super::hook_run::call_line;
use super::{Session, SessionError};
use crate::clock::Clock;
use crate::event::{EndReason, Entry, ToolStatus};
use crate::extensions::HookTime;
use crate::hook::{after_the_call, may_have_been_cut_off, never_ran};
use crate::model::ModelClient;

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Whether a hook is set after calls to the tool `name`. It may change the workspace, so such
    /// a call has a snapshot before and after it whatever the tool itself can do.
    pub(super) fn has_hook_after(&self, name: &str) -> bool {
        !self.hooks_of(HookTime::AfterCall, name).is_empty()
    }

    /// Runs each hook that is set after calls to the tool `name`, in order, once a call has run
    /// and before its second snapshot. One that failed leaves the ones after it to run. What each
    /// has to say is added to `result`. A cancel stops the hook that runs and those after it, and
    /// so does the end of the prompt's time, and `result` names each one that did not run. Returns
    /// why the prompt ends then.
    pub(super) async fn run_hooks_after(
        &mut self,
        call_id: &str,
        name: &str,
        input: &serde_json::Value,
        status: ToolStatus,
        result: &mut String,
    ) -> Result<Option<EndReason>, SessionError> {
        let line = call_line(name, input, &self.workspace, Some(status));
        let mut ends = None;
        for hook in self.hooks_of(HookTime::AfterCall, name) {
            if self.limits.time_left(self.prompt_time()).is_zero() {
                ends = ends.or(Some(EndReason::TimeCap));
            }
            if ends.is_some() {
                add_paragraph(result, &never_ran(&hook));
                continue;
            }
            let (run, ended) = self.run_hook(&hook, call_id, &line).await?;
            if let Some(text) = after_the_call(&hook, &run, ended.as_ref()) {
                add_paragraph(result, &text);
            }
            ends = ended;
        }
        Ok(ends)
    }

    /// Adds to the `result` of a call to the tool `name`, which was cut off when Halter stopped,
    /// that its hooks may have been cut off with it: those that were on when the call started.
    /// They don't run again, since the files may have changed since.
    pub(super) fn tell_of_cut_off_hooks(&self, call_id: &str, name: &str, result: &mut String) {
        let lines = &self.log.lines;
        let started = lines.iter().rposition(|line| {
            matches!(&line.entry, Entry::ToolCallStarted { call_id: id, .. } if id == call_id)
        });
        let until_the_call = started.map_or(&lines[..], |started| &lines[..started]);
        for hook in self.hooks_at(until_the_call, HookTime::AfterCall, name) {
            add_paragraph(result, &may_have_been_cut_off(&hook));
        }
    }
}

fn add_paragraph(result: &mut String, text: &str) {
    if !result.is_empty() {
        result.push_str("\n\n");
    }
    result.push_str(text);
}
