//! What the session's record says about a helper: a second conversation inside the session.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::event::EndReason;

/// What a helper is there for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HelperRole {
    /// It tries the work against the task before a prompt ends.
    Inspector,
    /// It answers a question about the code, and only reads.
    Explorer,
    /// A stronger model that the user named answers a question about the work.
    Advisor,
}

/// How a helper ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum HelperOutcome {
    /// Its conversation ended, for a reason that a prompt can end for too.
    Ended {
        /// The reason.
        #[serde(flatten)]
        end: EndReason,
    },
    /// Halter stopped while it ran. A later process wrote its end, and added up what it used from
    /// its own record.
    CutOff,
}
