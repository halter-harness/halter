//! Hides granted credentials in the lines a session writes.

use crate::approval::Question;
use crate::event::Entry;
use crate::extensions::HookEnding;
use crate::grant::Mask;
use crate::rewind::masked_failure;

/// The line with every credential that `mask` knows hidden in what it tells of a command's work:
/// a result, the addresses a search returned, the hosts that were reached and refused, the files a
/// question shows, the failure of a snapshot and why a hook could not start. Each can hold a value that a command printed or put
/// in a file's name.
///
/// What the model or the user wrote stays as it was written, a hook's command included. A question's script files are only
/// ones with no credential in their paths, since others are refused before it is asked. The
/// receipt of a rewind is masked where it is made, since a preview shows one with no line.
pub(super) fn masked_line(mut entry: Entry, mask: &Mask) -> Entry {
    match &mut entry {
        Entry::ToolCallFinished {
            output,
            addresses,
            network,
            ..
        } => {
            *output = mask.text(output);
            if let Some(network) = network {
                mask.network(network);
            }
            for address in addresses {
                *address = mask.text(address);
            }
        }
        Entry::CheckpointFailed { failure, .. } => *failure = masked_failure(failure.clone(), mask),
        Entry::HookFinished {
            ending: HookEnding::NotStarted { reason },
            ..
        } => *reason = mask.text(reason),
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
    use crate::extensions::HookTime;
    use crate::grant::mask_for;
    use crate::network_use::{HostRefusal, NetworkUse, RefusedHost};
    use crate::session::finished;

    fn deploy_token_mask() -> Mask {
        let name = "DEPLOY_TOKEN";
        let value = OsString::from("made-up-token");
        mask_for(&[name.to_owned()], &[(OsString::from(name), value)])
    }

    #[test]
    fn a_credential_is_hidden_in_the_addresses_a_search_returned() {
        let mask = deploy_token_mask();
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

    #[test]
    fn a_credential_is_hidden_in_the_hosts_a_call_reached_and_was_refused() {
        let mask = deploy_token_mask();
        let mut line = finished("call_1".to_owned(), ToolStatus::Completed, String::new());
        if let Entry::ToolCallFinished { network, .. } = &mut line {
            *network = Some(Box::new(NetworkUse {
                reached: vec!["made-up-token.example.org".to_owned()],
                refused: vec![RefusedHost {
                    host: "a.made-up-token.example.net".to_owned(),
                    reason: HostRefusal::NotAllowed,
                }],
                left_out: 0,
            }));
        }

        let Entry::ToolCallFinished {
            network: Some(network),
            ..
        } = masked_line(line, &mask)
        else {
            panic!("the line still has its hosts");
        };

        assert_eq!(network.reached, ["[DEPLOY_TOKEN].example.org"]);
        assert_eq!(network.refused[0].host, "a.[DEPLOY_TOKEN].example.net");
    }

    #[test]
    fn a_credential_is_hidden_in_why_a_hook_could_not_start() {
        let line = Entry::HookFinished {
            call_id: "call_1".to_owned(),
            when: HookTime::BeforeCall,
            command: vec!["/opt/hooks/check.sh".to_owned()],
            ending: HookEnding::NotStarted {
                reason: "no file /srv/made-up-token/check.sh".to_owned(),
            },
            duration_ms: 0,
        };

        let Entry::HookFinished { ending, .. } = masked_line(line, &deploy_token_mask()) else {
            panic!("the line is still a hook's");
        };

        assert_eq!(
            ending,
            HookEnding::NotStarted {
                reason: "no file /srv/[DEPLOY_TOKEN]/check.sh".to_owned()
            }
        );
    }
}
