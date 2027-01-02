//! Saves what a call that opened a file made of it, and gives the call's answer.

use super::Session;
use super::added_call::SavedAnswer;
use crate::active_path::active_path;
use crate::clock::Clock;
use crate::event::{Entry, Line, ToolStatus};
use crate::message_file::sent_as_pictures;
use crate::model::ModelClient;
use crate::picture_clearing::not_seen_yet;
use crate::told_of_file::{told_of_file, why_no_picture};
use crate::tool::shell::KeptAnswer;
use crate::view_input::{VIEW, ViewInput};
use crate::viewed::{FILE_CHANGED_LINE, TOO_MANY_IN_STEP, Viewed};

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Saves what `viewed` holds under the record number `seq` of the call's `tool_call_started`
    /// line, and gives the call's answer.
    pub(super) fn keep_viewed(&mut self, viewed: Viewed, seq: u64) -> SavedAnswer {
        let reads_pictures = self.files.reads_pictures;
        let has_changed = viewed.asked.region.is_some()
            && shown_before(&viewed.asked, &self.log.lines)
                .is_some_and(|before| before != viewed.source_sha256);
        let no_picture = why_no_picture(
            &viewed.made,
            reads_pictures,
            not_seen_yet(&self.log.lines),
            TOO_MANY_IN_STEP,
        );
        let mut told = told_of_file(viewed, no_picture, &self.mask, |ending, bytes| {
            self.shell.keep_file(&format!("{seq}-1.{ending}"), bytes)
        });
        if told.is_shown && has_changed {
            told.text.push('\n');
            told.text.push_str(FILE_CHANGED_LINE);
        }
        SavedAnswer {
            exit_code: None,
            status: if told.is_shown {
                ToolStatus::Completed
            } else {
                ToolStatus::Failed
            },
            was_sent: true,
            kept: KeptAnswer {
                text: self.mask.text(&told.text),
                bytes_left_out: 0,
                output_file: told.text_file,
            },
            network: None,
            outside_text: true,
            addresses: Vec::new(),
            pictures: told.picture.into_iter().collect(),
            page: None,
        }
    }
}

/// The SHA-256 of the file whose pixels the model counts in when it asks for a region of the path and
/// the page that are `asked` for: the one that was last shown whole, or else the last one.
fn shown_before(asked: &ViewInput, lines: &[Line]) -> Option<String> {
    let mut last_whole = None;
    let mut last = None;
    // Calls run one at a time, so a result is that of the call started last.
    let mut is_same = false;
    let mut is_whole = false;
    for line in active_path(lines) {
        match &line.entry {
            Entry::ToolCallStarted { name, input, .. } => {
                let other = ViewInput::read(input).ok().filter(|other| {
                    name == VIEW && (&other.path, other.page) == (&asked.path, asked.page)
                });
                is_same = other.is_some();
                is_whole = other.is_some_and(|other| other.region.is_none());
            }
            Entry::ToolCallFinished { pictures, .. } if is_same => {
                let shown = pictures.first().map(|picture| &picture.source_sha256);
                last = shown.or(last);
                if is_whole {
                    last_whole = shown.or(last_whole);
                }
            }
            Entry::PromptStarted { attached, .. } | Entry::UserMessage { attached, .. }
                if asked.page.is_none() =>
            {
                // A picture that came with a message was shown whole.
                let shown = sent_as_pictures(attached)
                    .filter(|(file, _)| file.path == asked.path)
                    .map(|(_, picture)| &picture.source_sha256)
                    .last();
                last_whole = shown.or(last_whole);
            }
            Entry::SessionStarted(_)
            | Entry::PromptStarted { .. }
            | Entry::UserMessage { .. }
            | Entry::GuardMessage { .. }
            | Entry::TurnStarted { .. }
            | Entry::ModelCallFailed { .. }
            | Entry::ModelCallStopped { .. }
            | Entry::AssistantMessage { .. }
            | Entry::ApprovalRequested { .. }
            | Entry::ApprovalReviewed { .. }
            | Entry::ApprovalDecided { .. }
            | Entry::ToolCallFinished { .. }
            | Entry::SessionChanged(_)
            | Entry::HookFinished { .. }
            | Entry::GitChecked { .. }
            | Entry::CheckpointFailed { .. }
            | Entry::RewindStarted { .. }
            | Entry::Rewound { .. }
            | Entry::ContextCleared { .. }
            | Entry::PicturesCleared { .. }
            | Entry::PicturesMissing { .. }
            | Entry::NotesWritten { .. }
            | Entry::PartTitled { .. }
            | Entry::Compacted { .. }
            | Entry::CheckStarted { .. }
            | Entry::CheckFinished { .. }
            | Entry::JobStarted { .. }
            | Entry::JobEnded { .. }
            | Entry::HelperStarted { .. }
            | Entry::HelperEnded { .. }
            | Entry::Inspected { .. }
            | Entry::SessionResumed { .. }
            | Entry::PromptEnded { .. } => {}
        }
    }
    last_whole.or(last).cloned()
}
