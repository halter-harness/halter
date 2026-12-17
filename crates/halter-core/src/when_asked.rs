//! Who answers when a call needs a decision before it runs.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Who answers when a call needs a decision before it runs. Fixed while a process holds the
/// session; a resume may set another, and its `session_resumed` line records the change.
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
}
