//! Writes down what the advisor gets to read of the session's work.

use std::ops::ControlFlow;

use serde_json::json;

use super::{Before, Session, SessionError, in_time, unless_cancelled};
use crate::advisor::{ASK_ADVISOR, asked_too_often, message};
use crate::clock::Clock;
use crate::event::EndReason;
use crate::model::ModelClient;
use crate::report::edited_files;
use crate::rewind::RewoundSession;
use crate::rewind::work_diff::without_snapshots;

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Whether the model has the advisor's tool, the user has it on and this prompt has a question left.
    pub(super) fn can_ask_the_advisor(&self) -> bool {
        self.tool_to_run(ASK_ADVISOR, &json!({})).is_ok()
            && !asked_too_often(&self.log.lines, self.prompt)
    }

    /// The whole message for the advisor with the `question` of the call `call_id`: what the user
    /// wrote, what ran and what the session changed. A credential that the session's sandbox hides is
    /// hidden in all of it.
    ///
    /// Takes a snapshot for the changes, and names only the files that the edit tool changed when there
    /// is none. Breaks off when the prompt ends meanwhile, with whether a cancel ended it.
    pub(super) async fn for_the_advisor(
        &mut self,
        call_id: &str,
        question: &str,
    ) -> Result<ControlFlow<bool, String>, SessionError> {
        let now = match self.checkpoint_before(Some(call_id), &[], &[]).await? {
            Before::Ready { snapshot, .. } => snapshot.map(Ok),
            Before::Ended(why) => return Ok(ControlFlow::Break(why == EndReason::Cancelled)),
        };
        let left = self.limits.time_left(self.prompt_time());
        // The lines that come in meanwhile are of no change to a file.
        let lines = self.log.lines.clone();
        let sessions_dir = self.log.record.sessions_dir().to_owned();
        let Session {
            checkpoints,
            clock,
            id,
            inbox,
            log,
            mask,
            prompt,
            workspace,
            ..
        } = self;
        let session = RewoundSession {
            lines: &lines,
            id,
            sessions_dir: &sessions_dir,
            workspace,
            jobs: checkpoints.jobs(),
            mask,
        };
        let working = in_time(session.work_diff(now, clock.now(), &*clock), left, &*clock);
        let changed = match unless_cancelled(working, inbox, log, &*clock, *prompt).await? {
            None => return Ok(ControlFlow::Break(true)),
            Some(None) => return Ok(ControlFlow::Break(false)),
            Some(Some(changed)) => changed,
        };
        let changed = changed.unwrap_or_else(|_| without_snapshots(&edited_files(&lines)));
        let message = message(&lines, &changed, question);
        Ok(ControlFlow::Continue(self.mask.text(&message)))
    }
}
