//! Runs real commands through the shell tool inside the operating system's sandbox, and checks
//! what each one could reach.
#![cfg(any(target_os = "linux", target_os = "macos"))]

mod attacks;
mod both;
mod brew;
mod copy_out;
mod cut_off_rewind;
mod edits;
mod failed_snapshot;
// The tests inside the library need the same, and this program can't reach what is only for those.
mod first_key_use;
#[path = "../../../halter-core/src/sandbox/free_port.rs"]
mod free_port;
mod helpers;
mod hidden_credential;
mod hook;
mod host_question;
mod job;
mod job_tool;
mod kept_work;
#[cfg(target_os = "linux")]
mod large_workspace;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_proxy;
#[cfg(target_os = "linux")]
mod llama_model;
mod local_server;
#[cfg(target_os = "macos")]
mod macos;
mod model;
mod nested_git;
mod new_folder;
#[path = "../../../halter-core/tests/fixtures/on_a_thread.rs"]
mod on_a_thread;
mod open_folder;
#[cfg(target_os = "linux")]
mod outside;
mod own_steps;
mod push;
mod push_look;
mod reader;
mod restore;
mod rewind_on_a_copy;
mod rewind_plan;
mod scratch_folder;
mod scripts;
mod search_service;
mod server;
mod session_changes;
mod side_by_side;
mod store;
mod support;
#[cfg(target_os = "linux")]
mod thin_wall;
mod view;
