//! The caps that end a prompt early.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::event::EndReason;

/// The caps on one run. Turns count per prompt. Time counts per prompt in this process, so a
/// resume that carries a prompt on starts its time again. Cost counts the whole session.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Limits {
    /// The most model calls one prompt may make.
    pub max_turns: u32,
    /// The most wall-clock seconds one prompt may take in this process.
    pub max_seconds: u64,
    /// The most the session may spend, in US dollars, or no cap.
    pub max_cost_usd: Option<f64>,
    /// How many minutes a model call that keeps failing in a way that passes, such as a server
    /// that is down, is tried again once its first five attempts are used up.
    // Left out of the line at 0, so a session without it writes its lines as before.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wait_for_model_minutes: u32,
}

/// Whether nothing is waited for past the first attempts.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a field to this by reference"
)]
fn is_zero(minutes: &u32) -> bool {
    *minutes == 0
}

impl Limits {
    /// The cap that ends the prompt, if one has been reached, checked in the order turns, time,
    /// cost.
    ///
    /// A cap is reached when what was used is at or past it. A session with a cost cap and no
    /// prices is refused before it starts, so a cost cap with no cost to compare means a reply's
    /// cost could not be counted, and that ends the prompt too.
    pub fn reached(&self, used: &Used) -> Option<EndReason> {
        if used.prompt_turns >= self.max_turns {
            return Some(EndReason::TurnCap);
        }
        if used.prompt_time >= self.prompt_time() {
            return Some(EndReason::TimeCap);
        }
        match (self.max_cost_usd, used.session_cost_usd) {
            (Some(cap), Some(cost)) if cost >= cap => Some(EndReason::CostCap),
            (Some(_), Some(_)) | (None, _) => None,
            (Some(_), None) => Some(EndReason::CostUnknown),
        }
    }

    /// How long the prompt may still run, which bounds each command and each wait.
    pub fn time_left(&self, prompt_time: Duration) -> Duration {
        self.prompt_time().saturating_sub(prompt_time)
    }

    /// How long a failing model call is tried again once its first attempts are used up.
    pub fn wait_for_model(&self) -> Duration {
        Duration::from_secs(u64::from(self.wait_for_model_minutes) * 60)
    }

    fn prompt_time(&self) -> Duration {
        Duration::from_secs(self.max_seconds)
    }
}

/// What a prompt and its session have used so far, to check against the caps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Used {
    /// Model calls in this prompt that got a reply.
    pub prompt_turns: u32,
    /// Time this prompt has run in this process.
    pub prompt_time: Duration,
    /// What the whole session has cost, or none when the profile has no prices or a reply's
    /// tokens were not reported.
    pub session_cost_usd: Option<f64>,
}
