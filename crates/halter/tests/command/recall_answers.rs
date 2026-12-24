//! `halter recall-answers`, the hidden command that asks a model about a recorded session.

use std::io::Write;
use std::process::{Output, Stdio};

use serde_json::{Value, json};

use crate::model_server::{ModelServer, Reply, text, tool_call, with_tokens};
use crate::scratch::{Scratch, finish, last_error_line, output};

/// Runs a session of two commands and then puts each of `questions` to `halter recall-answers`. The
/// second command's turn is so large that the first one leaves in a compaction.
fn asked(questions: &[String], answers: Vec<Reply>) -> (Output, Vec<Value>, Scratch) {
    let shell = |id, command| tool_call(id, "shell", &json!({"command": command}));
    let mut replies = vec![
        shell("c1", "echo one"),
        with_tokens(shell("c2", "echo two"), 1_000, 20_000),
        text("done"),
    ];
    let of_the_session = replies.len();
    replies.extend(answers);
    let server = ModelServer::start(replies);
    let scratch = Scratch::new(&server.base_url);
    let ran = output(scratch.run("Fix the dates.", &[]));
    assert_eq!(ran.status.code(), Some(0), "{}", last_error_line(&ran));

    let (profile, sessions) = (scratch.path().join("profile.toml"), scratch.sessions());
    let mut child = scratch
        .halter(&[
            "recall-answers",
            "--profile",
            profile.to_str().unwrap(),
            "--sessions",
            sessions.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let id = scratch.session_id();
    let input: String = questions
        .iter()
        .map(|question| question.replace("ID", &id) + "\n")
        .collect();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let shown = finish(child);
    let requests = server.requests();
    let bodies = requests[of_the_session..]
        .iter()
        .map(|one| one.body.clone());
    (shown, bodies.collect(), scratch)
}

fn question(view: &Value, asked: &Value) -> String {
    json!({"session": "ID", "view": view, "asked": asked}).to_string()
}

#[test]
fn each_question_is_answered_from_its_view_with_the_cost() {
    let what_ran = json!({"message": "What ran first?"});
    let digest = json!({"digest": {"notes": "The day is wrong."}});
    let questions = [
        question(&json!("whole"), &json!("notes")),
        question(&digest, &what_ran),
        question(&json!({"summary": {"text": "All is well."}}), &what_ran),
    ];
    let answers = vec![text("The day is wrong."), text("echo one"), text("no idea")];
    let (shown, requests, scratch) = asked(&questions, answers);

    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    assert_eq!(last_error_line(&shown), "halter: 3 questions asked");
    let printed: Vec<Value> = String::from_utf8(shown.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let texts: Vec<&Value> = printed.iter().map(|line| &line["text"]).collect();
    assert_eq!(texts, ["The day is wrong.", "echo one", "no idea"]);
    // 1,000 tokens in at $0.50 and 50 out at $2.00 per million.
    let cost = printed[1]["cost_usd"].as_f64().unwrap();
    assert!((cost - 0.0006).abs() < 1e-12, "{cost}");

    let texts: Vec<String> = requests.iter().map(Value::to_string).collect();
    assert!(!texts[0].contains("Digest 1."), "{}", texts[0]);
    assert!(texts[1].contains("Digest 1."), "{}", texts[1]);
    assert!(texts[1].contains("The day is wrong."), "{}", texts[1]);
    assert!(texts[1].contains("What ran first?"), "{}", texts[1]);
    assert!(texts[2].contains("All is well."), "{}", texts[2]);
    assert!(!texts[2].contains("Digest 1."), "{}", texts[2]);
    let outputs = scratch
        .sessions()
        .join(scratch.session_id())
        .join("outputs");
    // Both commands left, and the reply that ended the prompt stays.
    assert_eq!(std::fs::read_dir(outputs).unwrap().count(), 2);
}

#[test]
fn a_line_that_is_no_question_and_an_unknown_session_end_the_command() {
    let (shown, requests, _) = asked(&["{}".to_owned()], Vec::new());
    assert_ne!(shown.status.code(), Some(0));
    let error = last_error_line(&shown);
    assert!(error.contains("line 1 is no question"), "{error}");
    assert_eq!(requests, [] as [Value; 0]);

    let other = json!({"session": "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90", "view": "whole",
        "asked": "notes"});
    // The session that is still open from the question before must not stand in for it.
    let known = question(&json!("whole"), &json!("notes"));
    let (shown, requests, _) = asked(&[known, other.to_string()], vec![text("Notes.")]);
    assert_ne!(shown.status.code(), Some(0));
    let error = last_error_line(&shown);
    assert!(error.contains("session 0194f3a2"), "{error}");
    assert_eq!(requests.len(), 1);
}
