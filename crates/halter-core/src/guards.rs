//! The profile's `[guards]` table: the fixed rules Halter's code applies during a session.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Which guards a session applies. A guard adds a message to the conversation; it never allows
/// a command, a write or a host that the boundary would not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Guards {
    /// Ask the model once a prompt to check its work before the prompt ends as completed. It
    /// applies only in a headless session, since at the terminal a person reads the answer.
    #[serde(default)]
    pub finish_check: bool,
}
