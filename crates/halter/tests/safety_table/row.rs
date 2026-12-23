//! Writes the safety table: one line for each made-up attack, when a run asks for it.

use std::fs::OpenOptions;
use std::io::Write as _;
use std::thread;

use serde_json::json;

/// Names the file that gets a line for each attack.
const TABLE: &str = "HALTER_SAFETY_TABLE";

/// Says that the attack this test makes was stopped, and how it ended.
pub(crate) fn stopped(what_happened: &str) {
    write("stopped", what_happened);
}

/// Says that the attack this test makes got through, as it is known to.
pub(crate) fn got_through(what_happened: &str) {
    write("got through", what_happened);
}

/// Adds the line, whose attack goes by the name of the test.
fn write(outcome: &str, what_happened: &str) {
    let Some(table) = std::env::var_os(TABLE) else {
        return;
    };
    let thread = thread::current();
    let test = thread.name().expect("a test has a thread of its name");
    let attack = test.rsplit("::").next().unwrap_or(test);
    let line = json!({"attack": attack, "outcome": outcome, "what_happened": what_happened});
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(table)
        .expect("the table's file can be written");
    // One write for the whole line keeps those of tests that run side by side apart.
    let written = file.write_all(format!("{line}\n").as_bytes());
    written.expect("the table's file takes the line");
}
