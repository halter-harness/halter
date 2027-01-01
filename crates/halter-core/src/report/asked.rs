//! What the user asked in a session, and how each prompt ended.

use std::borrow::Cow;
use std::collections::BTreeSet;

use crate::attached_files::without_called_skill;
use crate::check_command::as_run;
use crate::check_said::CheckSaid;
use crate::command_result::CommandResult;
use crate::event::{EndReason, Entry, Line};

/// A message of the user's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The line that holds it.
    pub seq: u64,
    /// What the user wrote, with what the model is told of the files that came with it. The text of
    /// a skill they called is left out.
    pub text: String,
    /// Whether it started a prompt.
    pub sent_as: AskedAs,
    /// Whether a rewind took it out of the conversation again.
    pub taken_back: bool,
}

/// How a message of the user's came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskedAs {
    /// It started a prompt.
    Prompt {
        /// Why the prompt ended, or none when it has not.
        end: Option<EndReason>,
        /// What the last run of the check that ended in the prompt, after a reply of the model's,
        /// said of the work. None when there was no such run.
        check: Option<CheckSaid>,
    },
    /// It came while a prompt ran.
    WhileItWorked,
}

/// Every message of the user's in `lines`, of which `path` are those of the conversation as it is
/// now.
pub(super) fn asked(lines: &[Line], path: &[&Line]) -> Vec<Asked> {
    let on_path: BTreeSet<u64> = path.iter().map(|line| line.seq).collect();
    let mut asked: Vec<Asked> = Vec::new();
    let mut prompt = None;
    let mut has_replied = false;
    let mut check_command = Cow::default();
    for line in lines {
        let (text, sent_as) = match &line.entry {
            Entry::PromptStarted { text, .. } => {
                prompt = Some(asked.len());
                has_replied = false;
                let running = AskedAs::Prompt {
                    end: None,
                    check: None,
                };
                (text, running)
            }
            Entry::UserMessage { text, .. } => (text, AskedAs::WhileItWorked),
            Entry::AssistantMessage { .. } => {
                has_replied = true;
                continue;
            }
            Entry::CheckStarted {
                command, pipefail, ..
            } => {
                check_command = as_run(command, *pipefail);
                continue;
            }
            Entry::CheckFinished {
                status,
                exit_code,
                output,
                ..
            } => {
                if has_replied && let Some((_, check)) = running(&mut asked, prompt) {
                    let result =
                        exit_code.map(|code| CommandResult::new(&check_command, code, output));
                    *check = Some(CheckSaid::new(*status, *exit_code, result));
                }
                continue;
            }
            Entry::PromptEnded { end: reason, .. } => {
                if let Some((end, _)) = running(&mut asked, prompt.take()) {
                    *end = Some(reason.clone());
                }
                continue;
            }
            _ => continue,
        };
        asked.push(Asked {
            seq: line.seq,
            text: without_called_skill(text).to_owned(),
            sent_as,
            taken_back: !on_path.contains(&line.seq),
        });
    }
    asked
}

/// The end and the check of the message at `prompt`, which started a prompt.
fn running(
    asked: &mut [Asked],
    prompt: Option<usize>,
) -> Option<(&mut Option<EndReason>, &mut Option<CheckSaid>)> {
    match &mut asked.get_mut(prompt?)?.sent_as {
        AskedAs::Prompt { end, check } => Some((end, check)),
        AskedAs::WhileItWorked => None,
    }
}
