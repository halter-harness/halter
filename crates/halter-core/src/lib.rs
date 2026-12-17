//! Halter's core: the agent loop and the record it keeps.
//!
//! It depends on no HTTP client and on no other Halter crate, so no model provider's code can
//! reach the loop. The provider adapters live in `halter-models`.

pub mod approval;
pub mod boundary;
pub mod clearing;
pub mod clock;
pub mod context;
#[cfg(feature = "crash-points")]
mod crash_point;
pub mod credential_files;
pub mod event;
pub mod grant_use;
pub mod host_rule;
pub mod limits;
pub mod manifest;
pub mod meter;
pub mod model;
pub mod network_use;
pub mod policy;
pub mod profile;
pub mod project_instructions;
mod prompt;
pub mod public_address;
pub mod record;
pub mod request_target;
pub mod resume;
pub mod retry;
pub mod sandbox;
pub mod sandbox_setting;
pub mod scripted_model;
pub mod session;
mod session_boundary;
pub mod sha256;
pub mod tool;
mod tool_call;
mod totals;
mod unknown_key;
pub mod when_asked;
