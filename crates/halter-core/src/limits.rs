//! The caps that end a prompt early.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The caps on one run. Turns and time count per prompt, and cost counts the whole session.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Limits {
    /// The most model calls one prompt may make.
    pub max_turns: u32,
    /// The most wall-clock seconds one prompt may take in this process.
    pub max_seconds: u64,
    /// The most the session may spend, in US dollars, or no cap.
    pub max_cost_usd: Option<f64>,
}
