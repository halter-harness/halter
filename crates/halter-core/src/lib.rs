//! Halter's core: the agent loop and the record it keeps.
//!
//! It depends on no HTTP client and on no other Halter crate, so no model provider's code can
//! reach the loop. The provider adapters live in `halter-models`.

pub mod clock;
pub mod context;
pub mod event;
pub mod limits;
pub mod manifest;
pub mod model;
pub mod profile;
mod prompt;
pub mod record;
pub mod scripted_model;
mod sha256;
pub mod tool;
mod unknown_key;
