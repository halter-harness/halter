//! Takes the older turns out of the model's view when the next request would be too large.

use std::collections::BTreeMap;
use std::panic::resume_unwind;

use super::{Session, SessionError, in_time, unless_cancelled};
use crate::active_path::active_path;
use crate::changed_by_calls::snapshots_around;
use crate::changed_profile::profile_now;
use crate::clock::Clock;
use crate::compaction::{Compaction, Due, due_before_turn};
use crate::digest::{ToDigest, digest};
use crate::event::{CompactionCause, EndReason, Entry, Line, NotesFailure};
use crate::handover_notes::{notes_in, notes_request, waiting_notes};
use crate::model::{DeltaSink, ModelClient};
use crate::past_calls::past_calls;
use crate::saved_results::{SavedResults, save_results};
use crate::user_check::check_now;
use crate::user_words::user_words;

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Compacts the older turns when that is due: saves the results that leave, has the model write
    /// its notes and writes a `compacted` line. Returns the reason the prompt ends, if a cancel or a
    /// cap came first or the request is still too large.
    ///
    /// Stopped part way, it leaves the conversation as it was, and the next one goes on from the notes
    /// that are in the record.
    pub(super) async fn compact_if_due(&mut self) -> Result<Option<EndReason>, SessionError> {
        match due_before_turn(&self.log.lines) {
            None => return Ok(None),
            Some(Due::TooLarge(largest)) => return Ok(Some(EndReason::ContextFull { largest })),
            Some(Due::Compact(compaction)) => {
                let Some(changed) = self.files_changed(&compaction).await? else {
                    return Ok(Some(EndReason::Cancelled));
                };
                let saved = self.save_leaving(&compaction).await;
                if let Some(reason) = self.write_notes_if_none(&compaction).await? {
                    return Ok(Some(reason));
                }
                let line = self.compacted(&compaction, &changed, &saved);
                self.write(line).await?;
            }
        }
        // A compaction rules out another one, so what can be due now is only the end.
        let Some(Due::TooLarge(largest)) = due_before_turn(&self.log.lines) else {
            return Ok(None);
        };
        Ok(Some(EndReason::ContextFull { largest }))
    }

    /// Asks the model for its notes in a call of its own, with a `notes_written` line however that
    /// ends. The call isn't a turn, its text doesn't stream to the client and a failure isn't tried
    /// again. Returns the reason the prompt ends, if a cancel or a cap ended it.
    ///
    /// There is no call when the record holds notes that no compaction has used yet, and none when the
    /// provider refused the conversation as too long or its model has no window for it.
    async fn write_notes_if_none(
        &mut self,
        of: &Compaction,
    ) -> Result<Option<EndReason>, SessionError> {
        let window = profile_now(&self.log.lines).and_then(|now| now.model.window_tokens);
        let is_refused = of.because == CompactionCause::TooLong
            || window.is_some_and(|window| of.tokens_before > window);
        if is_refused || waiting_notes(&self.log.lines).is_some() {
            return Ok(None);
        }
        let mut request = self.next_request().await?;
        request.messages.push(notes_request(of.limit));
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
        let call = in_time(model.call(&request, &sink), left, &*clock);
        let answer = unless_cancelled(call, inbox, log, &*clock, *prompt).await?;
        let (notes, usage, ends) = match answer {
            None => (Err(NotesFailure::Stopped), None, Some(EndReason::Cancelled)),
            Some(None) => (Err(NotesFailure::Stopped), None, Some(EndReason::TimeCap)),
            Some(Some(Err(failure))) => (Err(NotesFailure::ModelError { failure }), None, None),
            Some(Some(Ok(reply))) => (notes_in(&reply, of.limit), reply.usage, None),
        };
        let usage = usage.or_else(|| sink.usage_seen());
        let (text, failure) = match notes {
            Ok(text) => (text, None),
            Err(failure) => (String::new(), Some(failure)),
        };
        self.write(Entry::NotesWritten {
            model: profile_now(&self.log.lines)
                .map_or_else(String::new, |profile| profile.model.id.clone()),
            text,
            usage,
            cost_usd: self.cost_of(usage.as_ref()),
            failure,
        })
        .await?;
        Ok(ends.or_else(|| self.limits.reached(&self.used())))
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

    /// The line that takes the older turns out of the model's view, once their results are `saved`
    /// and the notes are in the record.
    fn compacted(
        &self,
        of: &Compaction,
        changed: &BTreeMap<u64, Vec<String>>,
        saved: &SavedResults,
    ) -> Entry {
        let path = active_path(&self.log.lines);
        let earlier = path
            .iter()
            .filter(|line| matches!(line.entry, Entry::Compacted { .. }));
        let number = u32::try_from(earlier.count() + 1).unwrap_or(u32::MAX);
        let most_characters = of.most_message_characters();
        let words = user_words(&path, of.through_seq, most_characters, &saved.messages);
        let calls = past_calls(&path);
        let leaving = calls.range(of.after_seq + 1..=of.through_seq);
        Entry::Compacted {
            because: of.because,
            through_seq: of.through_seq,
            digest: digest(&ToDigest {
                number,
                path: &path,
                after_seq: of.after_seq,
                through_seq: of.through_seq,
                changed,
                saved: &saved.results,
                check: check_now(&self.log.lines),
                notes: waiting_notes(&self.log.lines),
            }),
            user_words: words.text,
            shortened: Vec::new(),
            calls: u32::try_from(leaving.count()).unwrap_or(u32::MAX),
            user_messages: words.messages,
            tokens_before: of.tokens_before,
            bytes_removed: of.bytes_removed,
        }
    }
}
