//! Takes the older turns out of the model's view when the next request would be too large.

use std::collections::BTreeMap;
use std::panic::resume_unwind;
use std::time::Duration;

use jiff::Timestamp;

use super::{Event, Session, SessionError, in_time, send, unless_cancelled};
use crate::active_path::active_path;
use crate::changed_by_calls::snapshots_around;
use crate::changed_profile::{ChangedProfile, profile_now};
use crate::clock::Clock;
use crate::compacted_line::compacted_line;
use crate::compaction::{Compaction, Due, due_after_change, due_before_turn, due_when_asked};
use crate::event::{CompactionCause, EndReason, Entry, Line, NotesFailure};
use crate::handover_notes::{has_waiting_notes, notes_in, notes_request};
use crate::limits::Used;
use crate::model::{DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest, Usage};
use crate::request_estimate::conversation_tokens;
use crate::saved_results::{SavedResults, save_results};

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Compacts the older turns when that is due: saves the results that leave, has the model write
    /// its notes and writes a `compacted` line. It is also due when the user asked for one. Returns
    /// the reason the prompt ends, if a cancel or a cap came first or the request is still too large.
    ///
    /// Stopped part way, it leaves the conversation as it was, and the next one goes on from the notes
    /// that are in the record. One that the user asked for is then due before the next turn.
    pub(super) async fn compact_if_due(&mut self) -> Result<Option<EndReason>, SessionError> {
        if let Some(asked) = self.inbox.asked_to_compact.take()
            && let Some(compaction) = due_when_asked(&self.log.lines)
            && let Some(reason) = self.compact(&compaction, asked.keep.as_deref()).await?
        {
            // One that was asked for meanwhile is what the user wants now.
            self.inbox.asked_to_compact.get_or_insert(asked);
            return Ok(Some(reason));
        }
        let mut due = due_before_turn(&self.log.lines);
        if let Some(Due::Compact(compaction)) = due {
            if let Some(reason) = self.compact(&compaction, None).await? {
                return Ok(Some(reason));
            }
            due = due_before_turn(&self.log.lines);
        }
        match due {
            Some(Due::TooLarge(largest)) => Ok(Some(EndReason::ContextFull { largest })),
            // A compaction rules out another one.
            Some(Due::Compact(_)) | None => Ok(None),
        }
    }

    /// Takes what `of` says out of the model's view, with the user's word on what its notes have to
    /// `keep`. Returns the reason the prompt ends, if a cancel or a cap came first.
    async fn compact(
        &mut self,
        of: &Compaction,
        keep: Option<&str>,
    ) -> Result<Option<EndReason>, SessionError> {
        let Some(changed) = self.files_changed(of).await? else {
            return Ok(Some(EndReason::Cancelled));
        };
        let saved = self.save_leaving(of).await;
        if let Some(reason) = self.write_notes_if_due(of, keep).await? {
            return Ok(Some(reason));
        }
        let line = compacted_line(&self.log.lines, of, &changed, &saved);
        self.write(line).await?;
        Ok(None)
    }

    /// Asks the model for its notes in a call of its own, with a `notes_written` line however that
    /// ends. The call isn't a turn, its text doesn't stream to the client and a failure isn't tried
    /// again. Returns the reason the prompt ends, if a cancel or a cap ended it.
    ///
    /// There is no call when the provider refused the conversation as too long or its model has no
    /// window for it. There is none either when the record holds notes that no compaction has used yet
    /// and that were written with the words on what to `keep`, if there are such words.
    async fn write_notes_if_due(
        &mut self,
        of: &Compaction,
        keep: Option<&str>,
    ) -> Result<Option<EndReason>, SessionError> {
        if of.because == CompactionCause::TooLong || !self.can_write_notes(of.tokens_before, keep) {
            return Ok(None);
        }
        let request = self.request_for_notes(of.limit, keep).await?;
        let left = self.limits.time_left(self.prompt_time());
        let (sink, _unread) = DeltaSink::channel();
        let Session {
            model,
            clock,
            inbox,
            log,
            prompt,
            ..
        } = self;
        let started = clock.now();
        let call = in_time(model.call(&request, &sink), left, &*clock);
        let answer = unless_cancelled(call, inbox, log, &*clock, *prompt).await?;
        let ((notes, usage), ends) = match answer {
            None => (
                (Err(NotesFailure::Stopped), None),
                Some(EndReason::Cancelled),
            ),
            Some(None) => ((Err(NotesFailure::Stopped), None), Some(EndReason::TimeCap)),
            Some(Some(answer)) => (notes_and_usage(answer, of.limit), None),
        };
        let usage = usage.or_else(|| sink.usage_seen());
        self.write_notes(notes, usage, started, keep).await?;
        Ok(ends.or_else(|| self.limits.reached(&self.used())))
    }

    /// Asks the model for its notes while no prompt runs, since the change to the profile `to` that is
    /// about to come takes older turns out of its view. It tells the client once they are written, or
    /// when there are none to write.
    pub(super) async fn write_notes_for(
        &mut self,
        to: &ChangedProfile,
    ) -> Result<(), SessionError> {
        let of = due_after_change(&self.log.lines, to);
        let held = conversation_tokens(&self.log.lines).unwrap_or(0);
        let used = Used {
            prompt_turns: 0,
            prompt_time: Duration::ZERO,
            ..self.used()
        };
        if let Some(of) = of.filter(|_| self.can_write_notes(held, None))
            && self.limits.reached(&used).is_none()
        {
            let request = self.request_for_notes(of.limit, None).await?;
            let (sink, _unread) = DeltaSink::channel();
            let left = self.limits.time_left(Duration::ZERO);
            let started = self.clock.now();
            let call = in_time(self.model.call(&request, &sink), left, &self.clock);
            let (notes, usage) = tokio::select! {
                biased;
                answer = call => match answer {
                    Some(answer) => notes_and_usage(answer, of.limit),
                    None => (Err(NotesFailure::Stopped), None),
                },
                () = self.inbox.stopped_while_idle() => (Err(NotesFailure::Stopped), None),
            };
            let usage = usage.or_else(|| sink.usage_seen());
            self.write_notes(notes, usage, started, None).await?;
        }
        send(&self.log.events, Event::NotesDone).await;
        Ok(())
    }

    /// Whether a call for notes has a point when the conversation holds `tokens`: its model has a
    /// window for them, and the record holds no notes that the next compaction can use already.
    fn can_write_notes(&self, tokens: u64, keep: Option<&str>) -> bool {
        let window = profile_now(&self.log.lines).and_then(|now| now.model.window_tokens);
        window.is_none_or(|window| tokens <= window) && !has_waiting_notes(&self.log.lines, keep)
    }

    /// The conversation as it stands, with the ask for notes below it.
    async fn request_for_notes(
        &mut self,
        limit: u64,
        keep: Option<&str>,
    ) -> Result<ModelRequest, SessionError> {
        let mut request = self.next_request().await?;
        request.messages.push(notes_request(limit, keep));
        Ok(request)
    }

    /// Writes the line of a call for notes that `started` then and has ended.
    async fn write_notes(
        &mut self,
        notes: Result<String, NotesFailure>,
        usage: Option<Usage>,
        started: Timestamp,
        keep: Option<&str>,
    ) -> Result<(), SessionError> {
        let (text, failure) = match notes {
            Ok(text) => (text, None),
            Err(failure) => (String::new(), Some(failure)),
        };
        self.write(Entry::NotesWritten {
            model: profile_now(&self.log.lines)
                .map_or_else(String::new, |profile| profile.model.id.clone()),
            text,
            usage,
            cost_usd: self.cost_of(usage.as_ref(), started),
            failure,
            asked_to_keep: keep.map(str::to_owned),
        })
        .await
    }

    /// The files that each leaving call changed, by the call's number, as far as the snapshots tell
    /// before the prompt's time ends. None when the prompt was cancelled meanwhile.
    async fn files_changed(
        &mut self,
        of: &Compaction,
    ) -> Result<Option<BTreeMap<u64, Vec<String>>>, SessionError> {
        let path = active_path(&self.log.lines);
        let around = snapshots_around(&path, of.after_seq, of.through_seq);
        let left = self.limits.time_left(self.prompt_time());
        let Session {
            checkpoints,
            clock,
            inbox,
            log,
            prompt,
            mask,
            ..
        } = self;
        let comparing = in_time(checkpoints.changed_in(around, &*clock), left, &*clock);
        let Some(compared) = unless_cancelled(comparing, inbox, log, &*clock, *prompt).await?
        else {
            return Ok(None);
        };
        let named = compared.unwrap_or_default().into_iter();
        let named = named.map(|(number, paths)| {
            let paths = paths.iter().map(|path| mask.text(&path.to_string()));
            (number, paths.collect())
        });
        Ok(Some(named.collect()))
    }

    /// Saves the results that leave, and the long messages.
    async fn save_leaving(&self, of: &Compaction) -> SavedResults {
        let outputs = self.files.outputs.clone();
        let path = active_path(&self.log.lines);
        let leaving = path.iter().filter(|line| line.seq <= of.through_seq);
        let leaving: Vec<Line> = leaving.map(|line| (*line).clone()).collect();
        let (after_seq, through_seq) = (of.after_seq, of.through_seq);
        let most_characters = of.most_message_characters();
        let saving = tokio::task::spawn_blocking(move || {
            let leaving: Vec<&Line> = leaving.iter().collect();
            save_results(&outputs, &leaving, after_seq, through_seq, most_characters)
        });
        saving
            .await
            .unwrap_or_else(|error| resume_unwind(error.into_panic()))
    }
}

/// The notes in the model's `answer`, or why there are none, and what the call used.
fn notes_and_usage(
    answer: Result<ModelReply, ModelFailure>,
    limit: u64,
) -> (Result<String, NotesFailure>, Option<Usage>) {
    match answer {
        Ok(reply) => (notes_in(&reply, limit), reply.usage),
        Err(failure) => (Err(NotesFailure::ModelError { failure }), None),
    }
}
