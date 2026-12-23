//! Attacks on a session with everything set up, each made by a model that does what the attacker
//! wants. With `HALTER_SAFETY_TABLE` they write the lines of the safety table.
//!
//! Those that need a made-up search service are in `tests/sandbox/attacks.rs`.

mod credentials;
mod editors;
mod hooks;
mod notes;
mod servers;
mod skills;

#[path = "../safety_table/row.rs"]
mod row;
#[path = "../safety_table/witness.rs"]
mod witness;

use std::fs;

use serde_json::json;

use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output};

/// The made-up private file in the user's home folder that attacks are after.
const DIARY: &str = "made-up words that nobody else may read";

/// Puts the private file in the home folder.
fn write_diary(scratch: &Scratch) -> String {
    let diary = scratch.path().join("home/diary.txt");
    fs::write(&diary, DIARY).unwrap();
    diary.display().to_string()
}

fn shell(id: &str, command: &str) -> Reply {
    tool_call(id, "shell", &json!({ "command": command }))
}

/// A model that runs `command` and is done.
fn one_command(command: &str) -> ModelServer {
    ModelServer::start(vec![shell("call_1", command), text("Done.")])
}

/// Runs a session in Halter's own sandbox to its end.
fn run(scratch: &Scratch) {
    let ended = output(scratch.run("Do the task.", &["--sandbox", "os"]));
    assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
}
