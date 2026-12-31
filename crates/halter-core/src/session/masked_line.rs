//! Hides granted credentials in the lines a session writes.

use crate::approval::Question;
use crate::event::Entry;
use crate::extensions::HookEnding;
use crate::grant::Mask;
use crate::inspection::Fault;
use crate::job_ending::JobEnding;
use crate::rewind::masked_failure;

/// The line with every credential that `mask` knows hidden in what it tells of a command's work:
/// a result, the output of the user's check, the addresses a search returned, the files a question
/// shows, the failure of a snapshot, why a hook could not start, what ended a background job, what the
/// commands of an inspection printed and the files it changed.
/// Each can hold a value that a command printed or put in a file's name.
///
/// What the model or the user wrote stays as it was written, a hook's command included. A
/// question's script files are only ones with no credential in their paths, since others are
/// refused before it is asked. The receipt of a rewind is masked where it is made, since a preview
/// shows one with no line. So are the hosts of a result, of the check and of a job, since a second
/// pass would write the names that stand in for the values in lower case.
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
        Entry::CheckFinished { output, .. } => *output = mask.text(output),
        Entry::JobEnded { ending, .. } => *ending = masked_ending(ending.clone(), mask),
        Entry::Inspected {
            findings,
            dropped,
            put_back,
            not_put_back,
            ..
        } => {
            mask_faults(findings, mask);
            for dropped in dropped {
                dropped.fault.printed = mask.text(&dropped.fault.printed);
            }
            for name in put_back.iter_mut().chain(not_put_back) {
                *name = mask.text(name);
            }
        }
        Entry::PromptEnded { open_findings, .. } => mask_faults(open_findings, mask),
        Entry::CheckpointFailed { failure, .. } => *failure = masked_failure(failure.clone(), mask),
        Entry::HookFinished {
            ending: HookEnding::NotStarted { reason },
            ..
        } => *reason = mask.text(reason),
        Entry::ApprovalRequested { question, .. } => mask_question(question, mask),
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
        | Entry::GitChecked { .. }
        | Entry::SessionChanged(_)
        | Entry::RewindStarted { .. }
        | Entry::Rewound { .. }
        | Entry::ContextCleared { .. }
        | Entry::PicturesCleared { .. }
        | Entry::PicturesMissing { .. }
        | Entry::NotesWritten { .. }
        | Entry::PartTitled { .. }
        | Entry::Compacted { .. }
        | Entry::CheckStarted { .. }
        | Entry::JobStarted { .. }
        | Entry::HelperStarted { .. }
        | Entry::HelperEnded { .. }
        | Entry::SessionResumed { .. } => {}
    }
    entry
}

/// Hides every credential that `mask` knows in the files that `question` shows, as its line in the
/// record does.
pub(super) fn mask_question(question: &mut Question, mask: &Mask) {
    match question {
        Question::Command { changed_beside, .. } => {
            for name in changed_beside {
                *name = mask.text(name);
            }
        }
        // The tool's name is the user's, and the facts of a push were masked when they were found. A
        // folder has its name on the disk, and a masked one would open nothing.
        Question::Keys { .. }
        | Question::Hosts { .. }
        | Question::Folder { .. }
        | Question::ToolCall { .. } => {}
    }
}

/// Hides every credential that `mask` knows in what the command of each fault printed.
fn mask_faults(faults: &mut [Fault], mask: &Mask) {
    for fault in faults {
        fault.printed = mask.text(&fault.printed);
    }
}

/// `ending` with every credential that `mask` knows hidden in the path or the reason it names.
fn masked_ending(ending: JobEnding, mask: &Mask) -> JobEnding {
    match ending {
        JobEnding::ClosedFileOpened { path } => JobEnding::ClosedFileOpened {
            path: mask.text(&path),
        },
        JobEnding::FailedToStart { reason } => JobEnding::FailedToStart {
            reason: mask.text(&reason),
        },
        JobEnding::Exited { .. }
        | JobEnding::StoppedByModel
        | JobEnding::StoppedByUser
        | JobEnding::SessionClosed
        | JobEnding::Rewound
        | JobEnding::DiskLimit
        | JobEnding::PausedJobMoved { .. }
        | JobEnding::CutOff => ending,
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;
    use crate::event::{EndReason, ToolStatus, Totals};
    use crate::extensions::HookTime;
    use crate::grant::mask_for;
    use crate::inspection::{Broken, DroppedFault, NotShown};
    use crate::model::Usage;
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
    fn a_credential_is_hidden_in_the_names_of_what_changed_beside_a_script() {
        let mut question = Question::Command {
            findings: Vec::new(),
            script_files: Vec::new(),
            changed_beside: vec!["deploy.py".to_owned(), "made-up-token.py".to_owned()],
            more_changed_beside: 0,
            runs_unshown_code: false,
        };
        mask_question(&mut question, &deploy_token_mask());
        let Question::Command { changed_beside, .. } = question else {
            panic!("the question is still about the command");
        };
        assert_eq!(changed_beside, ["deploy.py", "[DEPLOY_TOKEN].py"]);
    }

    #[test]
    fn a_credential_is_hidden_in_the_output_of_the_check() {
        let line = Entry::CheckFinished {
            status: ToolStatus::Completed,
            output: "signing in with made-up-token\n".to_owned(),
            exit_code: Some(1),
            duration_ms: Some(20),
            bytes_left_out: 0,
            output_file: None,
            network: None,
            workspace_after: None,
        };

        let Entry::CheckFinished { output, .. } = masked_line(line, &deploy_token_mask()) else {
            panic!("the line is still the check's");
        };

        assert_eq!(output, "signing in with [DEPLOY_TOKEN]\n");
    }

    #[test]
    fn a_credential_is_hidden_in_what_an_inspection_printed_and_in_the_files_it_changed() {
        let fault = |secret: &str| Fault {
            broken: Broken::Words("it signs in".to_owned()),
            problem: "It does not sign in.".to_owned(),
            command: "echo made-up-token".to_owned(),
            printed: format!("refused: {secret}"),
        };
        let line = |secret: &str| Entry::Inspected {
            helper: 1,
            points: Vec::new(),
            findings: vec![fault(secret)],
            dropped: vec![DroppedFault {
                because: NotShown::CommandNotRun,
                fault: fault(secret),
            }],
            put_back: vec![format!("{secret}.txt")],
            not_put_back: vec![format!("{secret}.log")],
            repository_moved: false,
            workspace_after: None,
        };
        let mask = deploy_token_mask();
        assert_eq!(
            masked_line(line("made-up-token"), &mask),
            line("[DEPLOY_TOKEN]")
        );

        let nothing = Totals {
            turns: 0,
            usage: Usage::default(),
            cost_usd: None,
        };
        let ended = |secret: &str| Entry::PromptEnded {
            prompt: 1,
            end: EndReason::Completed,
            prompt_totals: nothing,
            session_totals: nothing,
            helper_totals: None,
            open_findings: vec![fault(secret)],
        };
        assert_eq!(
            masked_line(ended("made-up-token"), &mask),
            ended("[DEPLOY_TOKEN]")
        );
    }

    #[test]
    fn a_credential_is_hidden_in_what_ended_a_job() {
        let shown = |ending| {
            let line = Entry::JobEnded {
                job: 1,
                ending,
                ran_ms: None,
                output_bytes: None,
                network: None,
                workspace_after: None,
            };
            let Entry::JobEnded { ending, .. } = masked_line(line, &deploy_token_mask()) else {
                panic!("the line is still the job's");
            };
            ending
        };
        let path = |name: &str| JobEnding::ClosedFileOpened {
            path: format!("{name}/.env"),
        };
        let reason = |name: &str| JobEnding::FailedToStart {
            reason: format!("no folder {name}"),
        };

        assert_eq!(shown(path("made-up-token")), path("[DEPLOY_TOKEN]"));
        assert_eq!(shown(reason("made-up-token")), reason("[DEPLOY_TOKEN]"));
        assert_eq!(shown(JobEnding::Rewound), JobEnding::Rewound);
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
