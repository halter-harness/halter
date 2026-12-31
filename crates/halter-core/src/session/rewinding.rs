//! Rewinding a session while its task runs: the two lines of a rewind and what lies between.

use super::{Event, Session, SessionError, StartedBy, send};
use crate::checkpoint_store::store_jobs::LONG_SNAPSHOT_LIMIT;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::event::{Entry, Line};
use crate::job_ending::JobEnding;
use crate::live_copy::SnapshotNeeds;
use crate::model::ModelClient;
use crate::receipt::{FilesUntouched, Receipt, RewindKind};
use crate::resume::Step;
use crate::rewind::differences::differences;
use crate::rewind::{
    FilesPart, RewindRefused, RewindTo, RewoundSession, check_target, masked_failure, receipt,
    restore, unfinished_receipt, untouched_receipt,
};
use crate::rewind_plan::Include;
use crate::rewind_targets::unfinished_rewind;
use crate::workspace_path::WorkspacePath;

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Tells the client what the rewind `to` would do, or why it can't be done.
    pub(super) async fn preview_rewind(&mut self, to: RewindTo) -> Result<(), SessionError> {
        let event = match self.prepare_rewind(to).await? {
            Ok((now, files)) => {
                self.previewed = match &files {
                    FilesPart::Planned(planned) => Some((to, planned.clone())),
                    FilesPart::NotAsked | FilesPart::Untouched(_) | FilesPart::Unfinished(_) => {
                        None
                    }
                };
                let lines = self.lines_if_rewound(now.as_deref());
                let session = RewoundSession {
                    lines: &lines,
                    ..self.rewound_session()
                };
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

    /// The record as it is once a rewind has stopped the running jobs, with `now` as the snapshot
    /// after them.
    fn lines_if_rewound(&self, now: Option<&str>) -> Vec<Line> {
        let mut lines = self.log.lines.clone();
        let last = lines.last().map(|line| line.seq);
        let stopped = self.inbox.jobs.lines_if_rewound(now);
        lines.extend(stopped.into_iter().zip(1..).map(|(entry, number)| Line {
            seq: last.unwrap_or(0) + number,
            parent: last,
            ts: self.clock.now(),
            entry,
        }));
        lines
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
        let now = self.snapshot_now(0).await?;
        let changes = self
            .rewound_session()
            .changes(now, self.clock.now(), &self.clock)
            .await;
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
    ///
    /// The background jobs are stopped first, and their lines come before those of the rewind. One
    /// that is refused before that leaves them running. When what they did last is in its way, it
    /// is refused all the same once they are stopped.
    pub(crate) async fn rewind(
        &mut self,
        to: RewindTo,
    ) -> Result<Result<(), RewindRefused>, SessionError> {
        let mut prepared = self.prepare_rewind(to).await?;
        if prepared.is_ok()
            && let Some(taken) = self
                .stop_all_jobs(
                    JobEnding::Rewound,
                    Some((SnapshotNeeds::of_a_rewind(&[]), LONG_SNAPSHOT_LIMIT)),
                )
                .await?
        {
            prepared = self.prepare_from(to, Some(taken)).await;
        }
        let (workspace_before, files) = match prepared {
            Ok(prepared) => prepared,
            Err(why) => return Ok(Err(why)),
        };
        self.write(Entry::RewindStarted {
            target: to.target,
            kind: to.kind,
            include_interrupted: to.include.interrupted,
            include_job_changes: to.include.job_changes,
            workspace_before,
        })
        .await?;
        self.complete_rewind(to, files, false).await?;
        Ok(Ok(()))
    }

    /// Writes the `session_resumed` line and those of the jobs that were cut off, and finishes a
    /// rewind that was cut off. Then stops the prompt that was cut off, if there is one, and does
    /// the rewind `to`. Returns its `rewound` line.
    pub(crate) async fn resume_to_rewind(
        &mut self,
        resumed: Entry,
        cut_off: Option<Step>,
        to: RewindTo,
    ) -> Result<Result<Line, RewindRefused>, SessionError> {
        self.write(resumed).await?;
        self.write_cut_off_jobs().await?;
        self.write_cut_off_helpers().await?;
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
            include_job_changes,
            workspace_before,
        } = line.entry.clone()
        else {
            return Ok(());
        };
        let began = line.ts;
        let to = RewindTo {
            target,
            kind,
            include: Include {
                interrupted: include_interrupted,
                job_changes: include_job_changes,
            },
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
            RewindKind::FilesAndConversation | RewindKind::Files => {
                self.snapshot_now(to.target).await?
            }
        };
        Ok(self.prepare_from(to, taken).await)
    }

    /// Works out what the rewind `to` does to the files, with the snapshot `taken` of the workspace
    /// as it is now.
    async fn prepare_from(
        &self,
        to: RewindTo,
        taken: Option<Result<String, CheckpointFailure>>,
    ) -> Result<(Option<String>, FilesPart), RewindRefused> {
        let session = self.rewound_session();
        let files = session.prepare(to, taken.as_ref(), &self.clock).await?;
        let before = match to.kind {
            RewindKind::Conversation => None,
            RewindKind::FilesAndConversation | RewindKind::Files => taken.and_then(Result::ok),
        };
        Ok((before, files))
    }

    /// A snapshot of the workspace as it is now, or why it failed. None when the session takes no
    /// checkpoints.
    ///
    /// What the session changed after the line `target` is in it even when the first copy of the
    /// workspace has not got there, so that all of it can be taken back.
    pub(super) async fn snapshot_now(
        &mut self,
        target: u64,
    ) -> Result<Option<Result<String, CheckpointFailure>>, SessionError> {
        self.wait_for_first_snapshot().await?;
        let touched = self.rewound_session().touched(target, &self.clock).await;
        let needs = SnapshotNeeds::of_a_rewind(&touched);
        let taken = self.checkpoints.take(needs, &self.clock).await;
        Ok(taken.or_else(|| self.checkpoints.ended().map(Err)))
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
                (unfinished_receipt(reason), self.workspace_after(&[]).await?)
            }
            FilesPart::Planned(files) => {
                self.open_recorded_folders().await?;
                if self.inbox.cancel_waiting {
                    // One of them can be gone without the session knowing, and nothing starts then. What
                    // is put back lies in none of them.
                    self.go_on_with(Vec::new()).await?;
                }
                let start = || self.shell.restore(&self.workspace);
                let restored = restore(&files, start, &self.clock).await;
                let paths = files.plan.restore.iter().map(|it| it.path.clone());
                let after = self.workspace_after(&paths.collect::<Vec<_>>()).await?;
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
                self.allow_recorded_hosts();
                self.inbox.titles.prompt_left_behind();
            }
            RewindKind::Files => {}
        }
        Ok(())
    }

    /// The snapshot after a rewind, without which the rewind can't be undone. What it `put_back` is
    /// in it even when the copy of the workspace had to start over, as when that was an ignore
    /// file. A failed one gets its line.
    async fn workspace_after(
        &mut self,
        put_back: &[WorkspacePath],
    ) -> Result<Option<String>, SessionError> {
        let needs = SnapshotNeeds::of_a_rewind(put_back);
        let taken = self.checkpoints.take(needs, &self.clock).await;
        self.or_failed_line(taken).await
    }

    /// Waits until the process's first snapshot has ended. A failed one gets its line, if it has
    /// none yet.
    async fn wait_for_first_snapshot(&mut self) -> Result<(), SessionError> {
        let failure = self.checkpoints.first_failure(&self.clock).await;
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

    pub(super) fn rewound_session(&self) -> RewoundSession<'_> {
        // The sessions beside a helper's are those beside the one that started it, which only waits.
        let (id, sessions_dir) = match &self.started_by {
            Some(StartedBy { id, sessions_dir }) => (id, sessions_dir.as_path()),
            None => (&self.id, self.log.record.sessions_dir()),
        };
        RewoundSession {
            lines: &self.log.lines,
            id,
            sessions_dir,
            workspace: &self.workspace,
            jobs: self.checkpoints.jobs(),
            mask: &self.mask,
        }
    }
}
