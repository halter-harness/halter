//! What the model reads in place of the lines that a compaction took out of its view.

use std::collections::BTreeMap;

use crate::event::{Entry, Line};

/// The texts that stand for the older part of a conversation, by the newest compaction in it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CompactedView<'a> {
    /// The line of that compaction.
    pub(crate) by: u64,
    /// The newest line that the model no longer sees.
    pub(crate) through_seq: u64,
    /// The digest of each compaction, oldest first, each as it was shortened last.
    pub(crate) digests: Vec<&'a str>,
    /// The user's words up to `through_seq`.
    pub(crate) user_words: &'a str,
}

/// How `path` stands compacted, or none when no compaction is on it.
///
/// `path` is an active path, so a rewind to before a compaction leaves that compaction out, and
/// brings the full conversation back.
pub(crate) fn compacted_view<'a>(path: &[&'a Line]) -> Option<CompactedView<'a>> {
    let mut digests = BTreeMap::new();
    let mut newest = None;
    for line in path {
        if let Entry::Compacted {
            through_seq,
            digest,
            user_words,
            shortened,
            ..
        } = &line.entry
        {
            for shorter in shortened {
                digests.insert(shorter.seq, shorter.digest.as_str());
            }
            digests.insert(line.seq, digest.as_str());
            newest = Some((line.seq, *through_seq, user_words.as_str()));
        }
    }
    let (by, through_seq, user_words) = newest?;
    Some(CompactedView {
        by,
        through_seq,
        digests: digests.into_values().collect(),
        user_words,
    })
}
