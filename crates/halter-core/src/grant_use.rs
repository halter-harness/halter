//! How a granted credential reaches the calls that list it.

use serde::Deserialize;

/// How a granted credential reaches the calls that list it in a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantUse {
    /// Each call that lists the credential stops for a decision first.
    Ask,
    /// A call that lists the credential runs with it and no question.
    Free,
}
