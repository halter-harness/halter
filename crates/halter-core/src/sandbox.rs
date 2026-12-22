//! Runs the model's commands inside the operating system's sandbox.

pub(crate) mod bare_repository;
pub mod bubblewrap;
pub(crate) mod changeable_link;
pub mod clean_environment;
pub mod entry_status;
pub mod file_rules;
pub mod hidden_paths;
pub mod seatbelt;
pub mod session_sandbox;
pub mod stand_in;
pub mod startup_check;
