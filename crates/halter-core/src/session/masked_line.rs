//! Hides granted credentials in the lines a session writes.

use crate::approval::{Question, ScriptFile};
use crate::event::Entry;
use crate::grant::Mask;
use crate::rewind::masked_failure;

/// The line with every credential that `mask` knows hidden in what it tells of a command's work:
/// a result, the files a question shows and the failure of a snapshot. Each can hold a value that
/// a command printed or put in a file's name.
///
/// What the model or the user wrote stays as it was written. The receipt of a rewind is masked
/// where it is made, since a preview shows one with no line.
pub(super) fn masked_line(mut entry: Entry, mask: &Mask) -> Entry {
    match &mut entry {
        Entry::ToolCallFinished { output, .. } => *output = mask.text(output),
        Entry::CheckpointFailed { failure, .. } => *failure = masked_failure(failure.clone(), mask),
        Entry::ApprovalRequested { question, .. } => match question {
            Question::Command {
                script_files,
                changed_beside,
                ..
            } => {
                *script_files = masked_paths(script_files, mask);
                for name in changed_beside {
                    *name = mask.text(name);
                }
            }
            Question::Hosts { .. } => {}
        },
        Entry::SessionStarted(_)
        | Entry::PromptStarted { .. }
        | Entry::UserMessage { .. }
        | Entry::GuardMessage { .. }
        | Entry::TurnStarted { .. }
        | Entry::ModelCallFailed { .. }
        | Entry::ModelCallStopped { .. }
        | Entry::AssistantMessage { .. }
        | Entry::ApprovalReviewed { .. }
        | Entry::ApprovalDecided { .. }
        | Entry::ToolCallStarted { .. }
        | Entry::RewindStarted { .. }
        | Entry::Rewound { .. }
        | Entry::ContextCleared { .. }
        | Entry::SessionResumed { .. }
        | Entry::PromptEnded { .. } => {}
    }
    entry
}

/// The script files with every credential that `mask` knows hidden in their paths.
pub(super) fn masked_paths(files: &[ScriptFile], mask: &Mask) -> Vec<ScriptFile> {
    let masked = |file: &ScriptFile| ScriptFile {
        path: mask.text(&file.path),
        ..file.clone()
    };
    files.iter().map(masked).collect()
}
