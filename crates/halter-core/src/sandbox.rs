//! Runs the model's commands inside the operating system's sandbox.

pub(crate) mod bare_repository;
pub(crate) mod blocked_files;
pub mod bubblewrap;
pub(crate) mod changeable_link;
pub mod clean_environment;
pub(crate) mod closed_names;
mod closed_paths;
pub mod entry_status;
pub(crate) mod extension_files;
pub mod file_rules;
pub(crate) mod first_process;
#[cfg(all(test, target_os = "linux"))]
mod free_port;
pub mod hidden_paths;
mod home_folder;
pub mod job_ports;
pub(crate) mod kept_output;
pub mod missing_places;
pub(crate) mod model_sandbox;
pub(crate) mod outside_folder;
pub mod own_ports;
pub mod pause_pipes;
mod process_filter;
pub mod process_lists;
pub(crate) mod program_run;
pub(crate) mod reader_sandbox;
pub mod running_program;
mod running_services;
pub mod seatbelt;
pub mod session_sandbox;
pub mod stand_in;
pub mod startup_check;
pub mod thin_wall;
