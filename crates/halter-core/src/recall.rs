//! Asks a model about a recorded session that it sees whole or compacted, to measure what a
//! compaction keeps.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::active_path::active_path;
use crate::changed_profile::ChangedProfile;
use crate::clock::Clock;
use crate::compacted_line::compacted_line;
use crate::compaction::{Compaction, due_when_asked};
use crate::context::{ContextError, build_request};
use crate::event::{Entry, Line, SessionChange};
use crate::handover_notes::{notes_in, notes_request};
use crate::model::{
    Block, DeltaSink, Message, ModelClient, ModelFailure, ModelReply, ModelRequest, StopReason,
    Usage,
};
use crate::profile::Profile;
use crate::saved_results::{SavedResults, save_results};
use crate::tool::output_file::OutputFolder;
use crate::totals::cost_usd;

/// How long a reply may take.
const REPLY_TIME: Duration = Duration::from_mins(15);

/// What the model sees of the session's older turns.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecalledView {
    /// All of them.
    Whole,
    /// The digest that a compaction puts in their place.
    Digest {
        /// The notes in it, or none for a digest without any.
        notes: Option<String>,
    },
    /// A summary where the digest would stand, with the rest of the request the same.
    Summary {
        /// The summary.
        text: String,
    },
}

/// What the model is asked at the end of the session.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Asked {
    /// The notes that Halter asks for before a compaction. The reply is cut as those are.
    Notes,
    /// This message of the user's.
    Message(String),
}

/// What one question gave.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Recalled {
    /// The reply's text, or none when no reply came or it holds no text.
    pub text: Option<String>,
    /// The input of each tool call in the reply. None of them ran.
    pub calls: Vec<Value>,
    /// Why no reply came, or none when one did.
    pub failure: Option<RecallFailure>,
    /// The tokens reported, by the reply or by the stream before it was dropped.
    pub usage: Usage,
    /// Their cost at the profile's prices, or none when the profile has no prices.
    pub cost_usd: Option<f64>,
    /// How long the reply took on the clock, in milliseconds.
    pub took_ms: u64,
}

/// Why a question got no reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecallFailure {
    /// The call failed.
    ModelError {
        /// How.
        failure: ModelFailure,
    },
    /// The reply was still coming after 15 minutes.
    TimedOut,
    /// The model or its provider refused. What came before that is dropped, since it isn't whole.
    Refused,
}

/// Why a question can't be put.
#[derive(Debug, thiserror::Error)]
pub enum RecallError {
    /// All of the session's turns stay in a compaction, so it has no other view.
    #[error("the session has no older turn that a compaction would take out")]
    NothingLeaves,
    /// The record gives no request.
    #[error("the record gives no request: {0}")]
    NoRequest(#[from] ContextError),
}

/// A recorded session that goes on under another profile.
#[derive(Debug)]
pub struct RecalledSession {
    lines: Vec<Line>,
    due: Compaction,
    saved: SavedResults,
}

impl RecalledSession {
    /// The session of `lines` once the user has moved it to `profile`. The results that leave the
    /// view are saved in `outputs`, as in a compaction. It waits for the disk.
    ///
    /// # Errors
    ///
    /// When no older turn would leave the view.
    pub fn open(
        mut lines: Vec<Line>,
        profile: &Profile,
        outputs: &OutputFolder,
    ) -> Result<RecalledSession, RecallError> {
        let change = ChangedProfile::new(profile.clone(), None);
        push(
            &mut lines,
            Entry::SessionChanged(Box::new(SessionChange {
                profile: Some(Box::new(change)),
                ..SessionChange::default()
            })),
        );
        let due = due_when_asked(&lines).ok_or(RecallError::NothingLeaves)?;
        let path = active_path(&lines);
        let most = due.most_message_characters();
        let saved = save_results(outputs, &path, due.after_seq, due.through_seq, most);
        Ok(RecalledSession { lines, due, saved })
    }

    /// The request that asks this of a model that sees the session in `view`.
    ///
    /// # Errors
    ///
    /// When the record gives no request.
    pub fn request(&self, view: &RecalledView, asked: &Asked) -> Result<ModelRequest, RecallError> {
        let mut lines = self.lines.clone();
        match view {
            RecalledView::Whole => {}
            RecalledView::Digest { notes } => {
                if let Some(notes) = notes {
                    push(&mut lines, notes_written(notes));
                }
                let line = self.compacted(&lines);
                push(&mut lines, line);
            }
            RecalledView::Summary { text } => {
                let mut line = self.compacted(&lines);
                if let Entry::Compacted { digest, .. } = &mut line {
                    digest.clone_from(text);
                }
                push(&mut lines, line);
            }
        }
        let mut request = build_request(&lines)?;
        request.messages.push(match asked {
            Asked::Notes => notes_request(self.due.limit, None),
            Asked::Message(text) => Message::User {
                text: text.clone(),
                pictures: Vec::new(),
            },
        });
        Ok(request)
    }

    /// The compaction of the session as it stands in `lines`. No snapshots are at hand, so the
    /// digest names the files of edits alone.
    fn compacted(&self, lines: &[Line]) -> Entry {
        compacted_line(lines, &self.due, &BTreeMap::new(), &self.saved)
    }

    /// Puts the question to `model` once and prices the reply by `profile`. A call that fails and
    /// one that takes too long are values, with the tokens they had reported by then.
    ///
    /// # Errors
    ///
    /// When the record gives no request. Nothing is sent then.
    pub async fn ask<M: ModelClient, C: Clock>(
        &self,
        model: &M,
        clock: &C,
        profile: &Profile,
        view: &RecalledView,
        asked: &Asked,
    ) -> Result<Recalled, RecallError> {
        let request = self.request(view, asked)?;
        let started = clock.now();
        let (sink, _deltas) = DeltaSink::channel();
        let answer = tokio::select! {
            biased;
            result = model.call(&request, &sink) => {
                result.map_err(|failure| RecallFailure::ModelError { failure })
            }
            () = clock.sleep(REPLY_TIME) => Err(RecallFailure::TimedOut),
        };
        let took = Duration::try_from(clock.now().duration_since(started)).unwrap_or_default();
        let reported = answer.as_ref().ok().and_then(|reply| reply.usage);
        let usage = reported.or_else(|| sink.usage_seen()).unwrap_or_default();
        let (text, calls, failure) = match answer {
            Ok(reply) if reply.stop == StopReason::Refused => {
                (None, Vec::new(), Some(RecallFailure::Refused))
            }
            Ok(reply) => (self.text_of(&reply, asked), calls_in(&reply), None),
            Err(failure) => (None, Vec::new(), Some(failure)),
        };
        let prices = profile.price_usd_per_million_tokens.as_ref();
        Ok(Recalled {
            text,
            calls,
            failure,
            usage,
            cost_usd: cost_usd(&usage, prices, &(started..=clock.now())),
            took_ms: u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
        })
    }

    fn text_of(&self, reply: &ModelReply, asked: &Asked) -> Option<String> {
        match asked {
            Asked::Notes => notes_in(reply, self.due.limit).ok(),
            Asked::Message(_) => {
                let texts = reply.blocks.iter().filter_map(|block| match block {
                    Block::Text { text } => Some(text.as_str()),
                    Block::ToolCall { .. } | Block::MalformedToolCall { .. } => None,
                });
                let text = texts.collect::<Vec<_>>().join("\n");
                (!text.trim().is_empty()).then_some(text)
            }
        }
    }
}

fn calls_in(reply: &ModelReply) -> Vec<Value> {
    let calls = reply.blocks.iter().filter_map(|block| match block {
        Block::Text { .. } => None,
        Block::ToolCall { input, .. } => Some(input.clone()),
        Block::MalformedToolCall { arguments, .. } => Some(Value::from(arguments.as_str())),
    });
    calls.collect()
}

fn notes_written(text: &str) -> Entry {
    Entry::NotesWritten {
        model: String::new(),
        text: text.to_owned(),
        usage: None,
        cost_usd: None,
        failure: None,
        asked_to_keep: None,
    }
}

/// Adds a line after the last one, at the same moment.
fn push(lines: &mut Vec<Line>, entry: Entry) {
    if let Some(last) = lines.last() {
        let (seq, ts) = (last.seq, last.ts);
        lines.push(Line {
            seq: seq + 1,
            parent: Some(seq),
            ts,
            entry,
        });
    }
}
