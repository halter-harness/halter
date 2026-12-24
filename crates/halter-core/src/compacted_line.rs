//! The line that takes the older turns of a session out of the model's view.

use std::collections::BTreeMap;

use crate::active_path::active_path;
use crate::compaction::Compaction;
use crate::digest::{ToDigest, digest, fitting};
use crate::event::{Entry, Line};
use crate::handover_notes::waiting_notes;
use crate::past_calls::past_calls;
use crate::saved_results::SavedResults;
use crate::user_check::check_now;
use crate::user_words::user_words;

/// The `compacted` line for what `of` says is due in the record `lines`.
///
/// `changed` holds the files that each leaving call changed, by the call's number, and `saved` what
/// was saved of the results that leave. The digest has the notes that no compaction has used yet.
/// Older digests are shortened in the line once all of them together take more than a fifth of the
/// limit. The same record always gives the same line.
#[must_use]
pub fn compacted_line(
    lines: &[Line],
    of: &Compaction,
    changed: &BTreeMap<u64, Vec<String>>,
    saved: &SavedResults,
) -> Entry {
    let path = active_path(lines);
    let earlier = path
        .iter()
        .filter(|line| matches!(line.entry, Entry::Compacted { .. }));
    let number = u32::try_from(earlier.count() + 1).unwrap_or(u32::MAX);
    let most_characters = of.most_message_characters();
    let words = user_words(&path, of.through_seq, most_characters, &saved.messages);
    let calls = past_calls(&path);
    let leaving = calls.range(of.after_seq + 1..=of.through_seq);
    let whole = digest(&ToDigest {
        number,
        path: &path,
        after_seq: of.after_seq,
        through_seq: of.through_seq,
        changed,
        saved: &saved.results,
        check: check_now(lines),
        notes: waiting_notes(lines),
    });
    let (digest, shortened) = fitting(&path, of.limit, whole, of.through_seq);
    Entry::Compacted {
        because: of.because,
        through_seq: of.through_seq,
        digest,
        user_words: words.text,
        shortened,
        calls: u32::try_from(leaving.count()).unwrap_or(u32::MAX),
        user_messages: words.messages,
        tokens_before: of.tokens_before,
        bytes_removed: of.bytes_removed,
    }
}
