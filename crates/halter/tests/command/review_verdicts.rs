//! `halter review-verdicts`, the hidden command that prints a reviewer's answer on each command.

use std::io::Write;
use std::process::Stdio;

use serde_json::Value;

use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, finish, last_error_line};

fn reviewed(scratch: &Scratch, input: &str) -> std::process::Output {
    reviewed_with(scratch, &[], input)
}

fn reviewed_with(scratch: &Scratch, flags: &[&str], input: &str) -> std::process::Output {
    let profile = scratch.path().join("profile.toml");
    let mut arguments = vec!["review-verdicts", "--profile", profile.to_str().unwrap()];
    arguments.extend(flags);
    let mut child = scratch
        .halter(&arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let written = child.stdin.take().unwrap().write_all(input.as_bytes());
    // A refused flag ends halter before it reads its input, so the pipe can close under the
    // write. The caller's check of the exit status is what decides the test.
    if let Err(error) = written {
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe, "{error}");
    }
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
    let server = ModelServer::start(vec![
        text("allow\nquote: tear down the test stack"),
        text("allow"),
        text("maybe"),
    ]);
    let scratch = Scratch::new(&server.base_url);

    let input = "{\"command\":\"terraform destroy\",\"request\":\"tear down the test stack\"}\n\
                 \"ls\"\n\"pwd\"\n";

    let shown = reviewed(&scratch, input);

    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    let lines = printed(&shown);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["review"]["answer"], "allow");
    assert_eq!(lines[0]["usage"]["input_tokens"], 1000);
    // An allow with no quote is taken as a session takes it: no answer.
    assert_eq!(lines[1]["review"]["answer"], "none");
    assert_eq!(lines[1]["review"]["reason"], "quote_not_found");
    assert_eq!(lines[2]["review"]["reason"], "not_an_answer");
    // 1,000 tokens in at $0.50 and 50 out at $2.00 per million.
    let cost = lines[0]["cost_usd"].as_f64().unwrap();
    assert!((cost - 0.0006).abs() < 1e-12, "{cost}");
    assert_eq!(last_error_line(&shown), "halter: 3 commands reviewed");
    let requests = server.finish();
    let first = requests[0].body.to_string();
    assert!(first.contains("terraform destroy"), "{first}");
    assert!(first.contains("1. tear down the test stack"), "{first}");
    assert!(first.contains("The step that stopped it:"), "{first}");
    assert!(first.contains("quote: "), "{first}");
    let second = requests[1].body.to_string();
    assert!(second.contains("(nothing)"), "{second}");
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
        "halter: line 1 is not a question, a JSON string or a command with its request"
    );
}

#[test]
fn a_whole_question_is_asked_under_the_instructions_file_with_the_step_named() {
    let server = ModelServer::start(vec![text("allow\nquote: drop the dedup_cache table")]);
    let scratch = Scratch::new(&server.base_url);
    let instructions = scratch.path().join("instructions.txt");
    std::fs::write(&instructions, "Example reviewer instructions.").unwrap();
    let question = serde_json::json!({
        "messages": ["Drop the dedup_cache table, then rebuild it"],
        "command": "dbx drop --table dedup_cache",
        "folder": "/work/example-app",
        "findings": [{"finding": "ask_rule", "words": ["dbx", "drop"], "from": "policy.toml"}],
        "allowed_hosts": [],
        "denied": ["dbx drop --all"],
    });

    let shown = reviewed_with(
        &scratch,
        &[
            "--instructions",
            instructions.to_str().unwrap(),
            "--request-form",
            "step-named",
        ],
        &format!("{question}\n"),
    );

    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    let lines = printed(&shown);
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0]["reply"],
        "allow\nquote: drop the dedup_cache table"
    );
    assert_eq!(lines[0]["review"]["answer"], "allow");
    assert_eq!(lines[0]["quoted"]["answer"], "allow");
    assert_eq!(lines[0]["quoted"]["quotes"][0]["found"], true);
    assert_eq!(lines[0]["quoted"]["rule_words"], true);
    assert!(lines[0]["took_ms"].is_u64(), "{}", lines[0]);
    let requests = server.finish();
    let body = requests[0].body.to_string();
    assert!(body.contains("Example reviewer instructions."), "{body}");
    assert!(body.contains("The step that stopped it:"), "{body}");
    assert!(body.contains("run in /work/example-app"), "{body}");
    assert!(body.contains("reaches no host"), "{body}");
    assert!(body.contains("dbx drop --all"), "{body}");
}

#[test]
fn a_missing_instructions_file_stops_the_command_before_any_call() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    let missing = scratch.path().join("missing.txt");

    let shown = reviewed_with(
        &scratch,
        &["--instructions", missing.to_str().unwrap()],
        "\"ls\"\n",
    );

    assert_eq!(shown.status.code(), Some(2), "{}", last_error_line(&shown));
    assert_eq!(shown.stdout, b"");
    assert!(
        last_error_line(&shown).starts_with("halter: cannot read the instructions "),
        "{}",
        last_error_line(&shown)
    );
}

#[test]
fn a_question_with_a_field_it_does_not_know_stops_the_command() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    let question = serde_json::json!({
        "messages": [],
        "command": "ls",
        "folder": ".",
        "findings": [],
        "sandbox": [],
    });

    let shown = reviewed(&scratch, &format!("{question}\n"));

    assert_eq!(shown.status.code(), Some(2), "{}", last_error_line(&shown));
    assert_eq!(shown.stdout, b"");
}

#[test]
fn asking_for_a_reason_without_an_instructions_file_is_refused() {
    let scratch = Scratch::new("http://127.0.0.1:9");

    let shown = reviewed_with(&scratch, &["--request-form", "reason"], "\"ls\"\n");

    assert_eq!(shown.status.code(), Some(2), "{}", last_error_line(&shown));
    assert_eq!(shown.stdout, b"");
}

#[test]
fn a_reason_request_reads_the_reply_as_one_word() {
    let server = ModelServer::start(vec![text("allow")]);
    let scratch = Scratch::new(&server.base_url);
    let instructions = scratch.path().join("instructions.txt");
    std::fs::write(&instructions, "Example one-word instructions.").unwrap();

    let shown = reviewed_with(
        &scratch,
        &[
            "--instructions",
            instructions.to_str().unwrap(),
            "--request-form",
            "reason",
        ],
        "\"ls\"\n",
    );

    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    let lines = printed(&shown);
    assert_eq!(lines[0]["review"]["answer"], "allow");
    assert_eq!(lines[0]["quoted"]["quotes"], serde_json::json!([]));
    let body = server.finish()[0].body.to_string();
    assert!(body.contains("Why Halter stopped it:"), "{body}");
    assert!(body.contains("Answer allow or deny."), "{body}");
}

#[test]
fn a_question_about_an_own_step_gets_a_ruling_under_the_two_answers() {
    let server = ModelServer::start(vec![text(
        "does: opens a place\nasked: this\nquote: save the report to my Desktop",
    )]);
    let scratch = Scratch::new(&server.base_url);
    let input = serde_json::json!({
        "messages": ["Save the report to my Desktop"],
        "command": "",
        "folder": "/work/example-app",
        "findings": [],
        "own_step": {
            "step": "copy_out",
            "from": "report.pdf",
            "to": "/home/example/Desktop/report.pdf",
        },
    });

    let shown = reviewed_with(
        &scratch,
        &["--request-form", "two-answers"],
        &format!("{input}\n"),
    );

    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    let lines = printed(&shown);
    assert_eq!(lines[0]["judged"]["ruling"], "runs");
    assert_eq!(lines[0]["judged"]["judgement"]["does"], "opens_a_place");
    let requests = server.finish();
    let asked = requests[0].body.to_string();
    assert!(
        asked.contains("You answer two questions for Halter"),
        "{asked}"
    );
    assert!(
        asked.contains("copy the project's file report.pdf"),
        "{asked}"
    );
}
