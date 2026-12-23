//! Rewinding a session while its task runs: the two lines of a rewind and what lies between.

use super::{Event, Session, SessionError, send};
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::event::{Entry, Line};
use crate::model::ModelClient;
use crate::receipt::{FilesUntouched, Receipt, RewindKind};
use crate::resume::Step;
use crate::rewind::differences::differences;
use crate::rewind::{
    FilesPart, RewindRefused, RewindTo, RewoundSession, check_target, masked_failure, receipt,
    restore, unfinished_receipt, untouched_receipt,
};
use crate::rewind_targets::unfinished_rewind;

impl<C: Clock, M: ModelClient> Session<C, M> {
    /// Tells the client what the rewind `to` would do, or why it can't be done.
    pub(super) async fn preview_rewind(&mut self, to: RewindTo) -> Result<(), SessionError> {
        let event = match self.prepare_rewind(to).await? {
            Ok((_, files)) => {
                self.previewed = match &files {
                    FilesPart::Planned(planned) => Some((to, planned.clone())),
                    FilesPart::NotAsked | FilesPart::Untouched(_) | FilesPart::Unfinished(_) => {
                        None
                    }
                };
                let session = self.rewound_session();
                Event::RewindPreview {
                    to,
                    receipt: Box::new(session.preview(to, files)),
                }
            }
            Err(why) => Event::RewindRefused { to, why },
        };
        send(&self.log.events, event).await;
        Ok(())
    }

    /// Tells the client what the rewind `to` would change in each file, when it is the one that
    /// was last previewed.
    pub(super) async fn tell_differences(&mut self, to: RewindTo) {
        if let Some((previewed, files)) = &self.previewed
            && *previewed == to
        {
            let told = differences(files, &self.mask, &self.clock).await;
            let differences = told
                .map(Box::new)
                .map_err(|failure| masked_failure(failure, &self.mask));
            let event = Event::RewindDifferences { to, differences };
            send(&self.log.events, event).await;
        }
    }

    /// Tells the client what the session has changed in its workspace, with the snapshot of the
    /// workspace that it takes first.
    pub(super) async fn tell_changes(&mut self) -> Result<(), SessionError> {
        let now = self.snapshot_now().await?;
        let changes = self.rewound_session().changes(now, &self.clock).await;
        send(&self.log.events, Event::Changes(changes.map(Box::new))).await;
        Ok(())
    }

    /// Does the rewind `to` between two prompts, or tells the client why it can't be done.
    pub(super) async fn rewind_or_tell(&mut self, to: RewindTo) -> Result<(), SessionError> {
        if let Err(why) = self.rewind(to).await? {
            send(&self.log.events, Event::RewindRefused { to, why }).await;
        }
        Ok(())
    }

    /// Tells the client that `to` is no line to go back to, and returns whether it is one.
    pub(super) async fn is_target(&mut self, to: RewindTo) -> bool {
        match check_target(&self.log.lines, to) {
            Ok(()) => true,
            Err(why) => {
                send(&self.log.events, Event::RewindRefused { to, why }).await;
                false
            }
        }
    }

    /// Does the rewind `to` between two prompts. The record's last line is its `rewound` line
    /// then. A refused one leaves no line of its own and touches no file.
    pub(crate) async fn rewind(
        &mut self,
        to: RewindTo,
    ) -> Result<Result<(), RewindRefused>, SessionError> {
        let (workspace_before, files) = match self.prepare_rewind(to).await? {
            Ok(prepared) => prepared,
            Err(why) => return Ok(Err(why)),
        };
        self.write(Entry::RewindStarted {
            target: to.target,
            kind: to.kind,
            include_interrupted: to.include_interrupted,
            workspace_before,
        })
        .await?;
        self.complete_rewind(to, files, false).await?;
        Ok(Ok(()))
    }

    /// Writes the `session_resumed` line and finishes a rewind that was cut off, then stops the
    /// prompt that was cut off, if there is one, and does the rewind `to`. Returns its `rewound`
    /// line.
    pub(crate) async fn resume_to_rewind(
        &mut self,
        resumed: Entry,
        cut_off: Option<Step>,
        to: RewindTo,
    ) -> Result<Result<Line, RewindRefused>, SessionError> {
        self.write(resumed).await?;
        self.finish_cut_off_rewind().await?;
        if let Some(step) = cut_off {
            self.stop_at(step).await?;
        }
        let rewound = self.rewind(to).await?;
        let last = self.log.lines.last().cloned();
        Ok(rewound.map(|()| last.expect("a rewind that was done has just written its line")))
    }

    /// Finishes the record's last rewind if the process that began it stopped before its end.
    ///
    /// The plan comes from the same lines and the same snapshot as before, so what that process
    /// put back is found in place, and what it had not reached is put back now.
    pub(super) async fn finish_cut_off_rewind(&mut self) -> Result<(), SessionError> {
        let Some(line) = unfinished_rewind(&self.log.lines) else {
            return Ok(());
        };
        let Entry::RewindStarted {
            target,
            kind,
            include_interrupted,
            workspace_before,
        } = line.entry.clone()
        else {
            return Ok(());
        };
        let began = line.ts;
        let to = RewindTo {
            target,
            kind,
            include_interrupted,
        };
        let files = match (kind, workspace_before) {
            (RewindKind::Conversation, _) => FilesPart::NotAsked,
            (RewindKind::FilesAndConversation | RewindKind::Files, None) => {
                FilesPart::Untouched(FilesUntouched::CheckpointsOff)
            }
            (RewindKind::FilesAndConversation | RewindKind::Files, Some(before)) => {
                self.wait_for_first_snapshot().await?;
                // The record now also holds the line of the rewind itself. It adds no change to
                // the plan, since its snapshot is the one the plan starts from.
                let session = self.rewound_session();
                match session.plan(to, (&before, began), &self.clock).await {
                    Ok(planned) => FilesPart::Planned(planned),
                    Err(reason) => FilesPart::Unfinished(reason),
                }
            }
        };
        self.complete_rewind(to, files, true).await
    }

    /// Checks the rewind `to` and works out what it does to the files, with the snapshot of the
    /// workspace that it takes first.
    async fn prepare_rewind(
        &mut self,
        to: RewindTo,
    ) -> Result<Result<(Option<String>, FilesPart), RewindRefused>, SessionError> {
        if let Err(why) = check_target(&self.log.lines, to) {
            return Ok(Err(why));
        }
        let taken = match to.kind {
            RewindKind::Conversation => None,
            RewindKind::FilesAndConversation | RewindKind::Files => self.snapshot_now().await?,
        };
        let session = self.rewound_session();
        let files = session.prepare(to, taken.as_ref(), &self.clock).await;
        Ok(files.map(|files| (taken.and_then(Result::ok), files)))
    }

    /// A snapshot of the workspace as it is now, or why it failed. None when the session takes no
    /// checkpoints.
    async fn snapshot_now(
        &mut self,
    ) -> Result<Option<Result<String, CheckpointFailure>>, SessionError> {
        self.wait_for_first_snapshot().await?;
        let taken = self.checkpoints.take(&self.clock).await;
        Ok(taken.or_else(|| self.checkpoints.ended().cloned().map(Err)))
    }

    /// Does what `files` says, takes the snapshot after it, and writes the `rewound` line.
    async fn complete_rewind(
        &mut self,
        to: RewindTo,
        files: FilesPart,
        closed_late: bool,
    ) -> Result<(), SessionError> {
        let (receipt, workspace_after) = match files {
            FilesPart::NotAsked => (Receipt::default(), None),
            FilesPart::Untouched(reason) => (untouched_receipt(reason), None),
            FilesPart::Unfinished(reason) => {
                (unfinished_receipt(reason), self.workspace_after().await?)
            }
            FilesPart::Planned(files) => {
                let start = || self.shell.restore(&self.workspace);
                let restored = restore(&files, start, &self.clock).await;
                let after = self.workspace_after().await?;
                (receipt(files.plan, restored), after)
            }
        };
        let session = self.rewound_session();
        let (receipt, message) = session.conclude(to, receipt, &self.clock).await;
        self.write(Entry::Rewound {
            target: to.target,
            kind: to.kind,
            receipt: Box::new(receipt),
            message,
            workspace_after,
            closed_late,
        })
        .await?;
        match to.kind {
            RewindKind::FilesAndConversation | RewindKind::Conversation => {
                self.forget_hosts_left_behind();
            }
            RewindKind::Files => {}
        }
        Ok(())
    }

    /// The snapshot after a rewind, without which the rewind can't be undone. A failed one gets
    /// its line.
    async fn workspace_after(&mut self) -> Result<Option<String>, SessionError> {
        let taken = self.checkpoints.take(&self.clock).await;
        self.or_failed_line(taken).await
    }

    /// Waits until the process's first snapshot has ended. A failed one gets its line, if it has
    /// none yet.
    async fn wait_for_first_snapshot(&mut self) -> Result<(), SessionError> {
        let failure = self.checkpoints.first_failure().await;
        self.or_failed_line(failure.map(Err)).await?;
        Ok(())
    }

    /// The id of a snapshot that belongs to no call, once the line of a failed one is written.
    async fn or_failed_line(
        &mut self,
        taken: Option<Result<String, CheckpointFailure>>,
    ) -> Result<Option<String>, SessionError> {
        match taken {
            None => Ok(None),
            Some(Ok(snapshot)) => Ok(Some(snapshot)),
            Some(Err(failure)) => {
                self.write(Entry::CheckpointFailed {
                    call_id: None,
                    failure,
                })
                .await?;
                Ok(None)
            }
        }
    }

    /// Stops commands from reaching the hosts that the person allowed in the part of the
    /// conversation the session has left. The next command that does asks again.
    fn forget_hosts_left_behind(&mut self) {
        self.shell.forget_allowed_hosts();
        if let Some(review) = &mut self.review {
            review.hosts_allowed_since.clear();
        }
        self.allow_recorded_hosts();
    }

    fn rewound_session(&self) -> RewoundSession<'_> {
        RewoundSession {
            lines: &self.log.lines,
            id: &self.id,
            sessions_dir: self.log.record.sessions_dir(),
            workspace: &self.workspace,
            jobs: self.checkpoints.jobs(),
            mask: &self.mask,
        }
    }
}
