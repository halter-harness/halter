//! Runs several calls of one reply side by side, when each only asks an explorer.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use super::helper_call::{RunningHelpers, Said, answer, ending_of};
use super::{Asked, Session, SessionError, StartingCall};
use crate::added_tool::{CallEnding, ToolAnswer, ToolRunner};
use crate::clock::Clock;
use crate::event::{EndReason, Entry};
use crate::extensions::HookTime;
use crate::helper::{Helper, question_in};
use crate::helper_run::HelperRole;
use crate::model::{ModelClient, Provider};
use crate::tool_call::Checked;

/// The most explorers that run at the same time.
const MOST_AT_ONCE: usize = 4;

/// A call that asks an explorer, with nothing to settle before it runs.
pub(super) struct ExplorerCall {
    id: String,
    name: String,
    input: serde_json::Value,
    question: String,
    explorer: Arc<Helper>,
    /// How long the explorer may take.
    limit: Duration,
}

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Takes the calls from the front of `calls` that can run side by side with `first`, and gives
    /// all of them back in the reply's order. It is none when `first` has to run alone.
    ///
    /// Only calls to explorers that can't change the workspace qualify, so no order among them can
    /// matter. One that has a question to the user or a hook of theirs to wait for runs alone. So
    /// does one on a model that Halter runs. That model answers one call at a time, and the time
    /// explorers wait for each other would count as their own.
    pub(super) fn side_by_side(
        &self,
        first: &StartingCall,
        calls: &mut VecDeque<StartingCall>,
    ) -> Vec<ExplorerCall> {
        let beside = calls.iter().take(MOST_AT_ONCE - 1);
        let together: Vec<ExplorerCall> = std::iter::once(first)
            .chain(beside)
            .map_while(|call| self.explorer_call(call))
            .collect();
        if together.len() < 2 {
            return Vec::new();
        }
        calls.drain(..together.len() - 1);
        together
    }

    /// The call as one to an explorer, or none when it is another one or something has to be settled
    /// before it.
    fn explorer_call(&self, starting: &StartingCall) -> Option<ExplorerCall> {
        let StartingCall {
            call,
            asked: Asked::Nothing,
        } = starting
        else {
            return None;
        };
        let Checked::Other { input } = &call.checked else {
            return None;
        };
        let tool = self.tool_to_run(&call.name, input).ok()?;
        let ToolRunner::Helper(explorer) = &tool.runner else {
            return None;
        };
        let has_hook_before = !self.hooks_of(HookTime::BeforeCall, &call.name).is_empty();
        if explorer.role != HelperRole::Explorer
            || explorer.profile.model.provider == Provider::Local
            || has_hook_before
            || self.can_write(&tool)
            || !self.findings_of(&tool, input).is_empty()
        {
            return None;
        }
        Some(ExplorerCall {
            id: call.id.clone(),
            name: call.name.clone(),
            input: input.clone(),
            question: question_in(input).ok()?.to_owned(),
            explorer: Arc::clone(explorer),
            limit: tool.limit,
        })
    }

    /// Runs `calls` side by side and writes their lines. The first call's lines enclose those of
    /// every explorer, and the other calls' lines follow in the reply's order, so that the record
    /// holds one call at a time. A process that is killed meanwhile leaves the other calls as not
    /// started, and a resume asks them again. Returns the reason the prompt ends, if they were
    /// stopped.
    pub(super) async fn run_side_by_side(
        &mut self,
        calls: Vec<ExplorerCall>,
    ) -> Result<Option<EndReason>, SessionError> {
        if let Some(first) = calls.first() {
            self.write_explorer_started(first).await?;
        }
        let mut seq = self.last_seq();
        let (answers, asked_to_stop) = self.answers_of(&calls).await?;
        let all_answered = answers
            .iter()
            .all(|(answer, _)| matches!(answer.ending, CallEnding::Answered { .. }));
        for (at, (call, (answer, lasted))) in calls.into_iter().zip(answers).enumerate() {
            if at > 0 {
                self.write_explorer_started(&call).await?;
                seq = self.last_seq();
            }
            let answer = self.keep(answer, asked_to_stop, seq);
            self.write(answer.line(call.id, lasted, None)).await?;
        }
        if asked_to_stop && all_answered {
            // All of them ended before the cancel reached them, so it is for the next step.
            self.inbox.cancel_waiting = true;
            return Ok(None);
        }
        Ok(asked_to_stop.then_some(EndReason::Cancelled))
    }

    async fn write_explorer_started(&mut self, call: &ExplorerCall) -> Result<(), SessionError> {
        self.write(Entry::ToolCallStarted {
            call_id: call.id.clone(),
            name: call.name.clone(),
            input: Box::new(call.input.clone()),
            before_sha256: None,
            after_sha256: None,
            workspace_before: None,
            server: None,
            cannot_write_workspace: true,
            settled_by: None,
        })
        .await
    }

    /// Asks every explorer and waits until all have ended. Returns the answers in the order of the
    /// calls, each with how long it took, and whether they were asked to stop.
    async fn answers_of(
        &mut self,
        calls: &[ExplorerCall],
    ) -> Result<(Vec<(ToolAnswer, Duration)>, bool), SessionError> {
        let began = self.clock.now();
        let at_once = u32::try_from(calls.len()).expect("a few calls run side by side");
        let mut running = RunningHelpers::default();
        let mut places = BTreeMap::new();
        let mut ended = BTreeMap::new();
        for (at, call) in calls.iter().enumerate() {
            let limit = call.limit.min(self.limits.time_left(self.prompt_time()));
            let said = Said::Question(call.question.clone());
            match self.prepared(&call.explorer, said, limit, at_once) {
                Ok(start) => {
                    places.insert(start.number, at);
                    self.begin_helper(&call.explorer, Some(&call.id), start, &mut running)
                        .await?;
                }
                Err(why) => {
                    let not_asked = answer(CallEnding::NotSent { why });
                    ended.insert(at, (not_asked, Duration::ZERO));
                }
            }
        }
        let mut asked_to_stop = false;
        while !places.is_empty() {
            let (number, run, stopped) = self.next_helper_end(&mut running).await?;
            asked_to_stop |= stopped;
            let at = places.remove(&number).expect("each helper ends once");
            ended.insert(at, (answer(ending_of(&run)), self.since(began)));
        }
        Ok((ended.into_values().collect(), asked_to_stop))
    }
}
