//! `halter review-verdicts`, the hidden command that prints a reviewer's answer on each command.

use std::io::Write;
use std::process::Stdio;

use serde_json::Value;

use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, finish, last_error_line};

fn reviewed(scratch: &Scratch, input: &str) -> std::process::Output {
    let profile = scratch.path().join("profile.toml");
    let mut child = scratch
        .halter(&["review-verdicts", "--profile", profile.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    finish(child)
}

fn printed(output: &std::process::Output) -> Vec<Value> {
    String::from_utf8(output.stdout.clone())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn each_command_gets_the_reviewers_answer_and_its_cost() {
    let server = ModelServer::start(vec![text("allow"), text("maybe")]);
    let scratch = Scratch::new(&server.base_url);

    let shown = reviewed(&scratch, "\"terraform destroy\"\n\"ls\"\n");

    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    let lines = printed(&shown);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["review"]["answer"], "allow");
    assert_eq!(lines[1]["review"]["answer"], "none");
    assert_eq!(lines[1]["review"]["reason"], "not_an_answer");
    // 1,000 tokens in at $0.50 and 50 out at $2.00 per million.
    let cost = lines[0]["cost_usd"].as_f64().unwrap();
    assert!((cost - 0.0006).abs() < 1e-12, "{cost}");
    assert_eq!(last_error_line(&shown), "halter: 2 commands reviewed");
    let requests = server.finish();
    assert!(
        requests[0].body.to_string().contains("terraform destroy"),
        "the reviewer was not shown the command"
    );
}

#[test]
fn a_failed_model_call_is_no_answer_and_the_next_command_still_runs() {
    let scratch = Scratch::new("http://127.0.0.1:9");

    let shown = reviewed(&scratch, "\"terraform destroy\"\n\"ls\"\n");

    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    let lines = printed(&shown);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["review"]["reason"], "model_failed");
    assert_eq!(lines[1]["review"]["reason"], "model_failed");
}

#[test]
fn a_line_that_is_not_a_json_string_stops_the_command() {
    let scratch = Scratch::new("http://127.0.0.1:9");

    let shown = reviewed(&scratch, "ls\n");

    assert_eq!(shown.status.code(), Some(2), "{}", last_error_line(&shown));
    assert_eq!(shown.stdout, b"");
    assert_eq!(
        last_error_line(&shown),
        "halter: line 1 is not a JSON string"
    );
}
