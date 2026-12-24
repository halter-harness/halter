//! The explorer: a helper that finds something out about the code, and the tool that asks one.

use std::time::Duration;

use crate::added_tool::AddedTool;
use crate::helper::{Helper, HelperTool, SharedModel};
use crate::helper_run::HelperRole;
use crate::profile::Profile;
use crate::tool::ToolSpec;

/// The name of the tool that asks an explorer.
pub const EXPLORE: &str = "explore";

/// What an explorer is told before its question.
pub(crate) const INSTRUCTIONS: &str = include_str!("prompt/explorer.md");

/// What the session's model is told of the tool.
const DESCRIPTION: &str = "Asks a helper a question about the code and returns its answer, with \
    files and line numbers. Use it when the answer takes reading many files and you need only the \
    answer. When you know which file to read, read it yourself. The helper reads the workspace and \
    changes nothing. Several calls in one reply run at the same time, up to four.";

/// What the session's model is told of the question.
const QUESTION: &str = "Everything the helper has to know. It sees nothing of this conversation.";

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

fn helper_tool() -> HelperTool {
    HelperTool {
        name: EXPLORE.to_owned(),
        description: DESCRIPTION.to_owned(),
        question: QUESTION.to_owned(),
        limit: LIMIT,
    }
}
