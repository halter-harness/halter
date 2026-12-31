//! Who answers when a call needs a decision before it runs.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Who answers when a call needs a decision before it runs. The person can switch it at the
/// terminal, which a `session_changed` line records. A resume may set another, and its
/// `session_resumed` line records that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WhenAsked {
    /// The person at the terminal answers.
    Ask,
    /// The session stops and waits for an answer given when it is resumed.
    Wait,
    /// The call is refused with no question.
    Refuse,
    /// A reviewer model the user names answers.
    Review,
    /// The call runs with no question.
    Allow,
    /// Every call runs with no question, and what the sandbox kept closed opens when a command
    /// needs it. Only the command line can set it, for one start of Halter.
    Bypass,
}
