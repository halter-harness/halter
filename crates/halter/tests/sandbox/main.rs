//! Runs real commands through the shell tool inside the operating system's sandbox, and checks
//! what each one could reach.
#![cfg(any(target_os = "linux", target_os = "macos"))]

mod both;
mod cut_off_rewind;
mod edits;
mod failed_snapshot;
mod hidden_credential;
mod host_question;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_proxy;
#[cfg(target_os = "macos")]
mod macos;
mod restore;
mod rewind_plan;
mod scripts;
#[cfg(target_os = "linux")]
mod server;
mod session_changes;
mod store;
mod support;
