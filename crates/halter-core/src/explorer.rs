//! The explorer: a helper that finds something out about the code, and the tool that asks one.

use std::time::Duration;

use crate::added_tool::AddedTool;
use crate::event::{Entry, Line};
use crate::finish_check::prompt_lines;
use crate::helper::{Helper, HelperTool, SharedModel};
use crate::helper_run::HelperRole;
use crate::profile::Profile;
use crate::tool::ToolSpec;

/// The name of the tool that asks an explorer.
pub const EXPLORE: &str = "explore";

/// What an explorer is told before its question.
pub(crate) const INSTRUCTIONS: &str = include_str!("prompt/explorer.md");

/// What the session's model is told of the tool.
const DESCRIPTION: &str = "Searches and reads code in a context of its own, and returns only the \
    answer, with files and line numbers. Use it proactively when you need to search or understand \
    the code without changing it, such as \"how is a failed job tried again?\" or \"which settings \
    have no effect here?\". To open one file you can name or find one symbol, run the command \
    yourself. The helper changes nothing. Several calls in one reply run at the same time, up to \
    four.";

/// What the session's model is told of the question.
const QUESTION: &str = "Everything the helper has to know. It sees nothing of this conversation.";

/// What the session's model reads below the result that makes a prompt's results long, when it asked
/// no explorer. `{read}` is how many characters the prompt's results hold.
pub(crate) const READ_A_LOT_TEXT: &str = "\n\nHalter: you have read {read} characters for this prompt. \
    If it needs more reading, give the rest to `explore`, with what you know so far.";

/// How many characters of results a prompt reads before the model is reminded of the explorer.
const READ_A_LOT: usize = 40_000;

/// The most model calls for one question.
const MAX_TURNS: u32 = 30;

/// How long one question may take.
const LIMIT: Duration = Duration::from_mins(10);

/// What the model is told of the tool.
pub fn spec() -> ToolSpec {
    helper_tool().spec()
}

/// The tool `explore`, whose helpers go by `profile` and call `model`.
///
/// Only the sandbox keeps an explorer from changing files, so a session without one is not to be
/// given the tool.
pub fn explore_tool(profile: Profile, model: SharedModel) -> AddedTool {
    helper_tool().asking(Helper {
        role: HelperRole::Explorer,
        profile,
        model,
        instructions: INSTRUCTIONS.to_owned(),
        max_turns: MAX_TURNS,
    })
}

/// What to add to a result of `newest` characters, the next one of `prompt` in the session of
/// `lines`: a reminder of the explorer when that result takes the prompt past a lot of reading and no
/// explorer was asked in it. That happens once a prompt at most.
pub(crate) fn reminder(lines: &[Line], prompt: u32, newest: usize) -> Option<String> {
    let mut before = 0;
    for line in prompt_lines(lines, prompt) {
        match &line.entry {
            Entry::ToolCallFinished { output, .. } => before += output.chars().count(),
            Entry::HelperStarted {
                role: HelperRole::Explorer,
                ..
            } => return None,
            _ => {}
        }
    }
    let read = before + newest;
    (before < READ_A_LOT && read >= READ_A_LOT)
        .then(|| READ_A_LOT_TEXT.replace("{read}", &with_commas(read)))
}

/// `count` with a comma before each three digits.
fn with_commas(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn helper_tool() -> HelperTool {
    HelperTool {
        name: EXPLORE.to_owned(),
        description: DESCRIPTION.to_owned(),
        question: QUESTION.to_owned(),
        limit: LIMIT,
    }
}
