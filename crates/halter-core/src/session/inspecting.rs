//! Runs an inspection of the work: the inspector's own two prompts, and what the session that asked
//! for it writes of it.

use std::sync::Arc;

use super::helper_call::{HelperRun, Said};
use super::kept_work::{Left, WorkspaceState};
use super::{
    Before, Event, InspectionEnd, KeptMessage, Mode, Session, SessionError, SessionHandle,
    SessionSetup, create, in_time, send, spawn, unless_cancelled,
};
use crate::added_tool::{CallEnding, ToolAnswer};
use crate::clock::Clock;
use crate::context::last_words;
use crate::event::{EndReason, Entry, Line, SessionChange};
use crate::helper::Helper;
use crate::inspection::TaskPoint;
use crate::inspector::{
    ToInspect, answer_to_a_report, faults_in, points_in, report_tool, work_up_to,
};
use crate::model::ModelClient;
use crate::more_tools::MoreTools;
use crate::rewind::RewoundSession;
use crate::tool::shell_alone;
use crate::when_asked::WhenAsked;

/// Starts a session whose one prompt is an inspection of `work` by `inspector`, in a task of its own.
///
/// A caller can rely on this:
/// - Everything `start` promises of the record, the events and a cancel holds here too. The prompt's
///   text is what the user wrote to the agent whose work it is.
/// - The inspector goes by the profile of `setup`, so its client must be for that profile's model:
///   that model's key is one no command sees. The session's own model is never called.
/// - No command sees the variables in `other_keys` either, such as the key of a reviewer that the
///   policy names and an inspection never asks.
/// - Nobody is asked anything. What `setup` would ask about is refused, a command Halter can't read
///   included.
/// - A message that comes meanwhile is written, and no model reads it.
/// - A session that was cut off can't be resumed. Its work is still there to inspect again.
/// - The record holds one `inspected` line after the inspector's `helper_ended`, with every fault it
///   showed until then, whatever ended it.
/// - The prompt ends as the inspector's conversation did: as completed once it was done, and at a
///   limit, by a cancel or by a failed model call otherwise.
///
/// Fails as `start` does, and the session fails with `InspectorNotStarted` when the inspector can't
/// start.
///
/// # Panics
///
/// When called outside a Tokio runtime, as `tokio::spawn` does.
pub fn inspect<C>(
    setup: SessionSetup<C>,
    inspector: Helper,
    work: ToInspect,
    other_keys: &[String],
) -> Result<SessionHandle, SessionError>
where
    C: Clock + Clone + 'static,
{
    let inspector = Helper {
        profile: setup.profile.clone(),
        ..inspector
    };
    let asks = setup.when_asked != WhenAsked::Refuse;
    let setup = SessionSetup {
        when_asked: WhenAsked::Refuse,
        ..setup
    };
    let model = inspector.model.clone();
    let (mut parts, first_line) = create(setup, Mode::Inspection, model, None, other_keys)?;
    parts.gate.refuses_unreadable = asks;
    Ok(spawn(parts, move |mut session| async move {
        session.announce(first_line).await;
        let ended = session.run_inspection(&inspector, work).await;
        session.close_jobs(ended).await
    }))
}

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Runs a prompt that is one inspection of `work` and nothing else.
    async fn run_inspection(
        &mut self,
        inspector: &Helper,
        work: ToInspect,
    ) -> Result<EndReason, SessionError> {
        self.start_prompt(1, work.messages.join("\n\n").into())
            .await?;
        let before = match self.checkpoint_before(None, &[], &[]).await? {
            Before::Ready { snapshot, .. } => snapshot,
            Before::Ended(end) => return self.end_prompt(end).await,
        };
        let end = self.inspected(inspector, work, before).await?;
        let end = end.map_err(|why| SessionError::InspectorNotStarted { why })?;
        self.end_prompt(end).await
    }

    /// Has `inspector` inspect what the session did so far, while no prompt runs, and tells the client
    /// how that ended.
    pub(super) async fn inspect_so_far(&mut self, inspector: &Helper) -> Result<(), SessionError> {
        // Its time is its own, and not what is left of the last prompt's.
        self.prompt_started = self.clock.awake();
        self.inbox.keep_messages();
        let end = self.inspection_so_far(inspector).await;
        let kept = self.inbox.give_kept_messages();
        let end = end?;
        // A job can have ended meanwhile, and nothing else looks after it before the next prompt.
        self.undo_of_jobs_in_git().await?;
        self.start_or_write(kept).await?;
        send(&self.log.events, Event::InspectionDone(end)).await;
        Ok(())
    }

    /// Lets the messages `kept` start the next prompt. In a session that is closing none comes, so
    /// they are written for the prompt after the session is opened again.
    async fn start_or_write(&mut self, kept: Vec<KeptMessage>) -> Result<(), SessionError> {
        if !self.inbox.closing {
            self.inbox.start_with(kept);
            return Ok(());
        }
        for message in kept {
            self.write(message.during(self.prompt)).await?;
        }
        Ok(())
    }

    /// A snapshot that can put the work back, or what to answer when there is none.
    async fn needed_snapshot(&mut self) -> Result<Result<String, InspectionEnd>, SessionError> {
        Ok(match self.checkpoint_before(None, &[], &[]).await? {
            Before::Ended(end) => Err(InspectionEnd::Stopped { end }),
            Before::Ready { snapshot, .. } => snapshot.ok_or_else(|| {
                let why = "Nothing was inspected, since Halter needs a checkpoint to put back what \
                           the inspector changes, and it has none.";
                InspectionEnd::NotStarted {
                    why: why.to_owned(),
                }
            }),
        })
    }

    async fn inspection_so_far(
        &mut self,
        inspector: &Helper,
    ) -> Result<InspectionEnd, SessionError> {
        let now = match self.needed_snapshot().await? {
            Ok(now) => now,
            Err(end) => return Ok(end),
        };
        let left = self.limits.time_left(self.prompt_time());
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
        let reading = in_time(work_up_to(session, now, &*clock), left, &*clock);
        let read = match unless_cancelled(reading, inbox, log, &*clock, *prompt).await? {
            None => {
                return Ok(InspectionEnd::Stopped {
                    end: EndReason::Cancelled,
                });
            }
            Some(None) => {
                return Ok(InspectionEnd::Stopped {
                    end: EndReason::TimeCap,
                });
            }
            Some(Some(read)) => read,
        };
        if read.work.messages.is_empty() {
            let why = "Nothing was inspected, since you have asked for nothing yet.".to_owned();
            return Ok(InspectionEnd::NotStarted { why });
        }
        // What somebody changed while the diff was read is theirs, so it is not to be put back.
        let before = match self.needed_snapshot().await? {
            Ok(before) => Some(before),
            Err(end) => return Ok(end),
        };
        Ok(match self.inspected(inspector, read.work, before).await? {
            Ok(end) => InspectionEnd::Ended {
                end,
                no_diff: read.no_diff,
            },
            Err(why) => InspectionEnd::NotStarted { why },
        })
    }

    /// Has `inspector` inspect `work`, and writes what it found. What it changes is put back as the
    /// snapshot `before` has it, and stays without one. Returns why the inspector's conversation
    /// ended, or why it can't start, as a sentence.
    async fn inspected(
        &mut self,
        inspector: &Helper,
        work: ToInspect,
        before: Option<String>,
    ) -> Result<Result<EndReason, String>, SessionError> {
        let work = Arc::new(work);
        let limit = self.limits.time_left(self.prompt_time());
        let start = self.prepared(inspector, Said::Work(Arc::clone(&work)), limit, 1);
        let mut start = match start {
            Ok(start) => start,
            Err(why) => return Ok(Err(why)),
        };
        start.workspace_before = before;
        let helper = start.number;
        let untouched = WorkspaceState::of(&self.workspace).await;
        let (HelperRun { end, lines }, _) = self.run_helper(inspector, None, start).await?;
        let left = Left::by(&lines, &untouched, &self.workspace).await;
        let after = self.checkpoint_after(None).await?;
        let (findings, dropped) = faults_in(&lines, &work);
        self.write(Entry::Inspected {
            helper,
            points: points_of(&lines),
            findings,
            dropped,
            put_back: left.put_back,
            not_put_back: left.not_put_back,
            repository_moved: left.repository_moved,
            workspace_after: after.snapshot,
        })
        .await?;
        Ok(Ok(if after.stopped {
            EndReason::Cancelled
        } else {
            end
        }))
    }

    /// Goes through an inspection of `work` as the inspector, and puts back what it changed in the
    /// workspace, whatever ended it. Only once its record can't be written do its changes stay.
    pub(super) async fn inspect_and_put_back(
        &mut self,
        work: &Arc<ToInspect>,
    ) -> Result<EndReason, SessionError> {
        let end = self.inspect_as_told(work).await?;
        self.put_files_back().await?;
        Ok(end)
    }

    /// Goes through an inspection of `work` as the inspector: lists what the work must do with no
    /// tool and no sight of the work, then tries it. Both count against the same limits.
    async fn inspect_as_told(&mut self, work: &Arc<ToInspect>) -> Result<EndReason, SessionError> {
        let end = self.run_prompt(1, work.first_message().into()).await?;
        if end != EndReason::Completed {
            return Ok(end);
        }
        // The next prompt would forget a close that came with the last reply of this one, and a
        // helper is stopped by a close.
        if self.inbox.closing {
            return Ok(EndReason::Cancelled);
        }
        let used = self.used();
        self.limits.max_turns = self.limits.max_turns.saturating_sub(used.prompt_turns);
        let time_left = self.limits.time_left(used.prompt_time);
        self.limits.max_seconds = time_left.as_secs();
        let mut specs = shell_alone(self.gate.sandbox);
        specs.push(report_tool(Arc::clone(work)).spec);
        self.write(Entry::SessionChanged(Box::new(SessionChange {
            more_tools: Some(Box::new(MoreTools {
                specs,
                ..MoreTools::default()
            })),
            ..SessionChange::default()
        })))
        .await?;
        self.run_prompt(2, work.second_message().into()).await
    }

    /// What the call with `input` that reports a fault of `work` answers.
    pub(super) fn answer_of_report(
        &self,
        work: &ToInspect,
        input: &serde_json::Value,
    ) -> ToolAnswer {
        let answer = answer_to_a_report(input, &self.log.lines, work);
        let is_error = answer.is_err();
        ToolAnswer {
            ending: CallEnding::Answered {
                text: answer.unwrap_or_else(|why| why),
                is_error,
            },
            files: Vec::new(),
            outside_text: false,
            addresses: Vec::new(),
            network: None,
        }
    }
}

/// What the work must do, as the inspector with the record `lines` listed it in its first prompt.
fn points_of(lines: &[Line]) -> Vec<TaskPoint> {
    let first_ended = lines
        .iter()
        .position(|line| matches!(line.entry, Entry::PromptEnded { .. }));
    let first: Vec<&Line> = lines[..first_ended.unwrap_or(lines.len())].iter().collect();
    points_in(&last_words(&first))
}
