//! Halter's core: the agent loop and the record it keeps.
//!
//! It depends on no HTTP client and on no other Halter crate, so no model provider's code can
//! reach the loop. The provider adapters live in `halter-models`.

pub mod active_path;
pub mod approval;
pub mod boundary;
pub mod call_gate;
pub mod checkpoint_store;
pub mod checkpoints;
pub mod clearing;
pub mod clock;
mod command_walk;
pub mod context;
#[cfg(feature = "crash-points")]
mod crash_point;
pub mod credential_files;
mod database_wipe;
mod destructive_list;
pub mod event;
mod finish_check;
pub mod gate;
pub mod gate_environment;
pub mod grant;
pub mod grant_use;
pub mod guards;
pub mod host_rule;
mod http_delete;
pub mod limits;
mod loopback_target;
pub mod manifest;
pub mod meter;
pub mod model;
pub mod network_log;
pub mod network_use;
pub mod policy;
pub mod profile;
pub mod project_instructions;
mod prompt;
pub mod proxy;
pub mod public_address;
mod raw_text;
pub mod receipt;
pub mod record;
mod refused_hosts;
pub mod request_target;
pub mod restore_files;
pub mod resume;
pub mod retry;
pub mod review_reply;
pub mod reviewer;
pub mod sandbox;
pub mod sandbox_setting;
mod script_file;
pub mod scripted_model;
pub mod session;
mod session_boundary;
pub mod sha256;
mod shell_invocation;
mod shell_word;
pub mod tool;
mod tool_arguments;
mod tool_call;
mod totals;
mod unknown_key;
pub mod when_asked;
pub mod workspace_path;
mod wrapper_command;
