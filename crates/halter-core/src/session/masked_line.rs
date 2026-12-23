//! Hides granted credentials in the lines a session writes.

use crate::approval::Question;
use crate::event::Entry;
use crate::grant::Mask;
use crate::rewind::masked_failure;

/// The line with every credential that `mask` knows hidden in what it tells of a command's work:
/// a result, the addresses a search returned, the files a question shows and the failure of a
/// snapshot. Each can hold a value that a command printed or put in a file's name.
///
/// What the model or the user wrote stays as it was written. A question's script files are only
/// ones with no credential in their paths, since others are refused before it is asked. The
/// receipt of a rewind is masked where it is made, since a preview shows one with no line.
pub(super) fn masked_line(mut entry: Entry, mask: &Mask) -> Entry {
    match &mut entry {
        Entry::ToolCallFinished {
            output, addresses, ..
        } => {
            *output = mask.text(output);
            for address in addresses {
                *address = mask.text(address);
            }
        }
        Entry::CheckpointFailed { failure, .. } => *failure = masked_failure(failure.clone(), mask),
        Entry::ApprovalRequested { question, .. } => match question {
            Question::Command { changed_beside, .. } => {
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
        | Entry::HookFinished { .. }
        | Entry::RewindStarted { .. }
        | Entry::Rewound { .. }
        | Entry::ContextCleared { .. }
        | Entry::SessionResumed { .. }
        | Entry::PromptEnded { .. } => {}
    }
    entry
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;
    use crate::event::ToolStatus;
    use crate::grant::mask_for;
    use crate::session::finished;

    #[test]
    fn a_credential_is_hidden_in_the_addresses_a_search_returned() {
        let name = "DEPLOY_TOKEN";
        let value = OsString::from("made-up-token");
        let mask = mask_for(&[name.to_owned()], &[(OsString::from(name), value)]);
        let mut line = finished("call_1".to_owned(), ToolStatus::Completed, String::new());
        if let Entry::ToolCallFinished { addresses, .. } = &mut line {
            *addresses = vec![
                "https://example.org/a".to_owned(),
                "https://example.org/?q=made-up-token".to_owned(),
            ];
        }

        let Entry::ToolCallFinished { addresses, .. } = masked_line(line, &mask) else {
            panic!("the line is still a result");
        };

        assert_eq!(
            addresses,
            [
                "https://example.org/a",
                "https://example.org/?q=[DEPLOY_TOKEN]"
            ]
        );
    }
}
