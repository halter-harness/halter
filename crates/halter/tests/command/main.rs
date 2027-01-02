//! Runs the built `halter` binary the way a user would, against a stand-in model server on the
//! local machine and a copy of the made-up dates repository.

#![expect(
    clippy::unwrap_used,
    reason = "the helpers here belong to the tests, where a panic is a failed test"
)]

mod acp;
mod advisor;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod attacks;
mod checkbox_file;
mod checkpoints_off;
mod checkpoints_on;
mod compact_here;
#[cfg(feature = "crash-points")]
mod crash;
mod credential_question;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod dialog;
mod explorer;
// The tests inside the library need the same, and this program can't reach what is only for those.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "../../../halter-core/src/sandbox/free_port.rs"]
mod free_port;
mod gate_verdicts;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod github_server;
mod given_more;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod hooks;
mod inspect;
mod inspect_here;
mod inspect_session;
mod instructions;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod jobs;
mod keep_awake;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod local_model;
mod mcp_at_address;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod mcp_review;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod mcp_servers;
mod meter;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod model_change;
mod model_server;
mod models;
mod named_files;
#[path = "../sandbox/new_folder.rs"]
mod new_folder;
mod notes;
mod only_local;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pages;
mod part_changes;
mod recall_answers;
mod report;
mod resume;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod review_here;
mod review_verdicts;
mod rewind;
mod run;
#[cfg(target_os = "linux")]
mod run_outside;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod sandbox;
mod scratch;
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "../sandbox/scratch_folder.rs"]
mod scratch_folder;
mod screen;
mod server_added_here;
mod server_review_here;
mod skills;
mod skills_here;
mod stored_keys;
mod view;
mod web_search;
mod when_asked;
