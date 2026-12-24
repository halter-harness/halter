//! The advisor: a stronger model that the user named and that the session's model can ask, and the tool
//! that asks it.

use std::time::Duration;

use crate::active_path::active_path;
use crate::added_tool::AddedTool;
use crate::event::{Entry, Line};
use crate::finish_check::prompt_lines;
use crate::helper::{Helper, HelperTool, SharedModel};
use crate::helper_run::HelperRole;
use crate::inspector::{block, user_messages, what_ran};
use crate::profile::Profile;
use crate::tool::ToolSpec;

/// The name of the tool that asks the advisor.
pub const ASK_ADVISOR: &str = "ask_advisor";

/// What an advisor is told before its question.
pub(crate) const INSTRUCTIONS: &str = include_str!("prompt/advisor.md");

/// What the session's model is told of the tool.
const DESCRIPTION: &str = "Asks a stronger model for advice and returns its answer. Use it when you \
    are stuck, or before a choice that is costly to undo. The advisor gets the user's messages, the \
    list of what you ran and a diff of what you changed, and can run nothing. It costs far more than \
    you do, so ask one precise question. You can ask three times for each message of the user.";

/// What the session's model is told of the question.
const QUESTION: &str = "The question, with whatever the user's messages, your commands and your diff \
    don't show, such as the text of an error.";

/// What the session's model reads in place of an answer once it has asked too often.
pub(crate) const ASKED_TOO_OFTEN: &str = "You have asked the advisor three times since the user's \
    last message, which is the most. Go on without it.";

/// What the session's model reads below the second failure of the user's check in a prompt.
pub(crate) const FAILED_TWICE_TEXT: &str = "\n\nHalter: the check has failed twice on your work now. \
    You can ask a stronger model for advice with ask_advisor.";

/// The most questions in one prompt.
const MOST_QUESTIONS: usize = 3;

/// The most model calls for one question. It takes one, and more only when an answer was cut off.
const MAX_TURNS: u32 = 3;

/// How long one question may take.
const LIMIT: Duration = Duration::from_mins(10);

/// What stands below a message of the user that files came with, which the advisor doesn't get.
const FILES_NOT_SHOWN: &str = "\n\n(Files came with this message, and you can't see them.)";

/// What the model is told of the tool.
pub fn spec() -> ToolSpec {
    helper_tool().spec()
}

/// The tool `ask_advisor`, whose advisor goes by `profile` and calls `model`.
pub fn advisor_tool(profile: Profile, model: SharedModel) -> AddedTool {
    helper_tool().asking(Helper {
        role: HelperRole::Advisor,
        profile,
        model,
        instructions: INSTRUCTIONS.to_owned(),
        max_turns: MAX_TURNS,
    })
}

fn helper_tool() -> HelperTool {
    HelperTool {
        name: ASK_ADVISOR.to_owned(),
        description: DESCRIPTION.to_owned(),
        question: QUESTION.to_owned(),
        limit: LIMIT,
    }
}

/// Whether the prompt number `prompt` of `lines` has asked the advisor as often as it may.
pub(crate) fn asked_too_often(lines: &[Line], prompt: u32) -> bool {
    let asked = prompt_lines(lines, prompt).iter().filter(|line| {
        matches!(
            line.entry,
            Entry::HelperStarted {
                role: HelperRole::Advisor,
                ..
            }
        )
    });
    asked.count() >= MOST_QUESTIONS
}

/// What the advisor reads: what the user wrote and the calls that ran in the session of `lines`, what
/// it `changed`, and the `question`.
pub(crate) fn message(lines: &[Line], changed: &str, question: &str) -> String {
    let path = active_path(lines);
    let mut text = String::from("Everything the user wrote to the other agent, oldest first:\n\n");
    for message in user_messages(&path, FILES_NOT_SHOWN) {
        text.push_str(&block("user_message", &message));
    }
    text.push_str(&block("what_the_other_agent_ran", &what_ran(&path)));
    text.push_str(&block("what_changed", changed));
    text.push_str(&block("question", question));
    text
}
