//! The user's word on a tool of an MCP server: whether a call to it runs, asks first or is refused.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What the user says about a server's tool. It is always the user's word, never the server's.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ToolWord {
    /// Every call runs. The tool changes nothing and can't send data to a place its caller picks.
    Read,
    /// Every call stops for a decision first.
    Ask,
    /// A call runs until the session has read outside text, which is any result of the web tools
    /// or of an MCP server. From then on it stops for a decision. What a command prints doesn't
    /// count, whatever it downloaded.
    Free,
    /// The model isn't offered the tool. Any review the user gave it still holds.
    Off,
}
