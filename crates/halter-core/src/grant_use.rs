//! How a granted credential reaches the calls that list it.

use serde::Deserialize;

/// How a granted credential reaches the calls that list it in a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantUse {
    /// Each call that lists the credential stops for a decision first.
    Ask,
    /// A call that lists the credential runs with it and no question, until the session has read
    /// outside text, which is any result of the web tools or of an MCP server. From then on it
    /// stops for a decision.
    Free,
}
