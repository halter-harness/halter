//! Lists the lines of a record that a rewind can go back to.

use jiff::Timestamp;

use crate::active_path::active_path;
use crate::event::{Entry, FIRST_VERSION_WITH_CHECKPOINTS, Line};
use crate::receipt::RewindKind;
use crate::rewind::RewindRefused;

/// A line a rewind can go back to. Every one lies between two prompts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindTarget {
    /// The line's `seq`.
    pub seq: u64,
    /// Where in the session it is.
    pub place: TargetPlace,
}

/// Where in the session a target is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetPlace {
    /// Just before a prompt of the conversation the session is in now.
    BeforePrompt {
        /// The prompt's number.
        prompt: u32,
        /// Its text.
        text: String,
        /// When it was sent.
        sent: Timestamp,
    },
    /// Where the session was when it was rewound. Going back there undoes that rewind.
    BeforeRewind {
        /// The number of the last prompt of the conversation there, or none before the first.
        after_prompt: Option<u32>,
        /// What that rewind took back.
        kind: RewindKind,
        /// When it began.
        rewound: Timestamp,
    },
}

/// The targets in `lines`, a session's whole record, the one that takes back least first. A
/// session that an older Halter started has none, and is refused.
///
/// They are the line before each prompt of the conversation the session is in now, and the line
/// each rewind began from, whichever branch it is on. A rewind that was cut off is no target
/// before it is finished.
pub fn rewind_targets(lines: &[Line]) -> Result<Vec<RewindTarget>, RewindRefused> {
    if let Some(Entry::SessionStarted(manifest)) = lines.first().map(|line| &line.entry)
        && manifest.schema_version < FIRST_VERSION_WITH_CHECKPOINTS
    {
        return Err(RewindRefused::OlderRecord);
    }
    let prompts = active_path(lines).into_iter().filter_map(|line| {
        let Entry::PromptStarted { prompt, text, .. } = &line.entry else {
            return None;
        };
        Some(RewindTarget {
            seq: line.parent?,
            place: TargetPlace::BeforePrompt {
                prompt: *prompt,
                text: text.clone(),
                sent: line.ts,
            },
        })
    });
    let unfinished = unfinished_rewind(lines).map(|rewind| rewind.seq);
    let rewinds = lines
        .iter()
        .filter(|line| Some(line.seq) != unfinished)
        .filter_map(|line| {
            let Entry::RewindStarted { kind, .. } = line.entry else {
                return None;
            };
            let seq = line.parent?;
            let there = lines.get(..=usize::try_from(seq).ok()?)?;
            Some(RewindTarget {
                seq,
                place: TargetPlace::BeforeRewind {
                    after_prompt: active_path(there).iter().rev().find_map(|line| {
                        let Entry::PromptStarted { prompt, .. } = line.entry else {
                            return None;
                        };
                        Some(prompt)
                    }),
                    kind,
                    rewound: line.ts,
                },
            })
        });
    let mut targets: Vec<RewindTarget> = prompts.chain(rewinds).collect();
    targets.sort_by_key(|target| std::cmp::Reverse(target.seq));
    Ok(targets)
}

/// The `rewind_started` line of a rewind that was cut off, if the record's last rewind was.
///
/// The process that opens the session next finishes it before anything else.
#[must_use]
pub fn unfinished_rewind(lines: &[Line]) -> Option<&Line> {
    lines
        .iter()
        .rev()
        .find(|line| {
            matches!(
                line.entry,
                Entry::RewindStarted { .. } | Entry::Rewound { .. }
            )
        })
        .filter(|line| matches!(line.entry, Entry::RewindStarted { .. }))
}
