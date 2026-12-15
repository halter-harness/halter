//! Halter's core: the agent loop and the record it keeps.
//!
//! It depends on no HTTP client and on no other Halter crate, so no model provider's code can
//! reach the loop. The provider adapters live in `halter-models`.

pub mod clock;
pub mod event;
pub mod limits;
pub mod manifest;
pub mod model;
pub mod profile;
pub mod record;
pub mod scripted_model;
pub mod tool;
