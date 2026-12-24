//! Takes the older turns out of the model's view when the next request would be too large.

use std::collections::BTreeMap;
use std::panic::resume_unwind;

use super::{Session, SessionError, in_time, unless_cancelled};
use crate::active_path::active_path;
use crate::changed_by_calls::snapshots_around;
use crate::clock::Clock;
use crate::compaction::{Compaction, Due, due_before_turn};
use crate::digest::{ToDigest, digest};
use crate::event::{EndReason, Entry, Line};
use crate::model::ModelClient;
use crate::past_calls::past_calls;
use crate::saved_results::{SavedResults, save_results};
use crate::user_check::check_now;
use crate::user_words::user_words;

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Compacts the older turns when that is due, with a `compacted` line once the results are
    /// saved. Returns the reason the prompt ends, if a cancel came first or the request is still too
    /// large.
    pub(super) async fn compact_if_due(&mut self) -> Result<Option<EndReason>, SessionError> {
        match due_before_turn(&self.log.lines) {
            None => return Ok(None),
            Some(Due::TooLarge(largest)) => return Ok(Some(EndReason::ContextFull { largest })),
            Some(Due::Compact(compaction)) => {
                let Some(changed) = self.files_changed(&compaction).await? else {
                    return Ok(Some(EndReason::Cancelled));
                };
                let line = self.compact(compaction, changed).await;
                self.write(line).await?;
            }
        }
        // A compaction rules out another one, so what can be due now is only the end.
        let Some(Due::TooLarge(largest)) = due_before_turn(&self.log.lines) else {
            return Ok(None);
        };
        Ok(Some(EndReason::ContextFull { largest }))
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

    /// Saves the results that leave, and gives the line that takes them out of the model's view.
    async fn compact(&self, of: Compaction, changed: BTreeMap<u64, Vec<String>>) -> Entry {
        let outputs = self.files.outputs.clone();
        let path = active_path(&self.log.lines);
        let leaving = path.iter().filter(|line| line.seq <= of.through_seq);
        let leaving: Vec<Line> = leaving.map(|line| (*line).clone()).collect();
        let most_characters = of.most_message_characters();
        let saving = tokio::task::spawn_blocking(move || {
            let leaving: Vec<&Line> = leaving.iter().collect();
            save_results(
                &outputs,
                &leaving,
                of.after_seq,
                of.through_seq,
                most_characters,
            )
        });
        let SavedResults { results, messages } = saving
            .await
            .unwrap_or_else(|error| resume_unwind(error.into_panic()));
        let earlier = path
            .iter()
            .filter(|line| matches!(line.entry, Entry::Compacted { .. }));
        let number = u32::try_from(earlier.count() + 1).unwrap_or(u32::MAX);
        let words = user_words(&path, of.through_seq, most_characters, &messages);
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
                changed: &changed,
                saved: &results,
                check: check_now(&self.log.lines),
                notes: None,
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
