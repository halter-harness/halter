//! Background jobs in a session of the built `halter`: one run and the terminal UI.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpStream};

use halter_core::event::Entry;
use halter_core::job_ending::JobEnding;
use serde_json::json;

use crate::acp::Editor;
use crate::free_port::port;
use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output};
use crate::screen::{Last, OnTerminal, PROMPT_END_MARK};
use crate::web_search::set_policy;

/// A server that answers `page ` and what it got, on the port it is given.
const SERVER: &str = "\
import socket, sys
server = socket.socket()
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(('127.0.0.1', int(sys.argv[1])))
server.listen(8)
while True:
    client = server.accept()[0]
    with client:
        got = b''.join(iter(lambda: client.recv(4096), b''))
        client.sendall(b'page ' + got)
";

/// The model's call that starts the server on `port` as a job.
fn start_the_server(port: u16) -> Reply {
    let command = format!("exec python3 serve.py {port}");
    let input = json!({"action": "start", "command": command, "ports": [port]});
    tool_call("c1", "job", &input)
}

fn with_the_server(model: &ModelServer) -> Scratch {
    let scratch = Scratch::on_disk(&model.base_url);
    set_policy(&scratch, "[search]\nenabled = false");
    std::fs::write(scratch.workspace().join("serve.py"), SERVER).unwrap();
    scratch
}

/// How each job of the session ended.
fn endings(scratch: &Scratch) -> Vec<JobEnding> {
    let lines = scratch.lines();
    let ended = lines.iter().filter_map(|line| match &line.entry {
        Entry::JobEnded { ending, .. } => Some(ending.clone()),
        _ => None,
    });
    ended.collect()
}

fn nobody_listens_on(port: u16) -> bool {
    let refused = TcpStream::connect((Ipv4Addr::LOCALHOST, port));
    refused.is_err_and(|error| error.kind() == ErrorKind::ConnectionRefused)
}

/// What the computer's own browser would get for `hi` on `port`.
fn asked_from_outside(port: u16) -> String {
    let mut client = TcpStream::connect(("localhost", port)).unwrap();
    client.write_all(b"hi").unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    let mut got = String::new();
    client.read_to_string(&mut got).unwrap();
    got
}

#[test]
fn in_one_run_a_command_reaches_the_server_of_a_job_which_stops_once_the_prompt_ended() {
    let port = port();
    let ask = format!(
        "python3 -c \"import socket; c = socket.create_connection(('localhost', {port})); \
         c.sendall(b'hi'); c.shutdown(1); print(c.makefile().read())\""
    );
    let model = ModelServer::start(vec![
        start_the_server(port),
        tool_call("c2", "shell", &json!({ "command": ask })),
        text("The server answers."),
    ]);
    let scratch = with_the_server(&model);

    let done = output(scratch.run("Does the server answer?", &["--sandbox", "os"]));

    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
    let requests = model.requests();
    let last = requests[2].body["messages"].as_array().unwrap().last();
    let read = last.unwrap()["content"].as_str().unwrap();
    assert!(read.contains("page hi"), "{read}");
    assert_eq!(endings(&scratch), [JobEnding::SessionClosed]);
    assert!(nobody_listens_on(port));
}

#[test]
fn on_the_screen_a_job_runs_on_after_the_prompt_until_the_user_stops_it() {
    let port = port();
    let model = ModelServer::start(vec![start_the_server(port), text("It is up.")]);
    let scratch = with_the_server(&model);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("Start the server.\r");
    halter.written.wait_for(PROMPT_END_MARK);

    assert_eq!(asked_from_outside(port), "page hi");
    halter.press("/jobs\r");
    let address = format!("Job 1 is at http://localhost:{port}");
    halter.written.wait_for_a_row(&address);
    halter.press("s");
    halter.written.wait_for_a_row("stopped by you");
    assert!(nobody_listens_on(port));
    let (ended, written) = halter.end_with(Last::Keys("\u{1b}\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(endings(&scratch), [JobEnding::StoppedByUser]);
}

#[test]
fn the_question_in_an_editor_says_that_a_job_runs_on_and_names_its_port() {
    let port = port();
    let start = json!({"action": "start", "command": "echo deploy", "ports": [port]});
    let model = ModelServer::start(vec![tool_call("c1", "job", &start), text("It is up.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_policy(
        &scratch,
        "[rules]\nask = [[\"echo\", \"deploy\"]]\n[search]\nenabled = false",
    );
    let mut editor = Editor::start(&scratch, &[]);
    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Deploy it.");
    let (questions, _, answer) = editor.answer_choosing("allow");
    editor.wait();

    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    assert_eq!(questions.len(), 1, "{questions:?}");
    let words = &questions[0]["toolCall"]["content"][0]["content"]["text"];
    let says = format!(
        " It runs on in the background until it ends or this session closes, and your browser can \
         open what it serves on port {port}."
    );
    assert!(words.as_str().unwrap().contains(&says), "{words}");
}

#[test]
fn the_question_in_an_editor_says_that_the_jobs_are_paused() {
    let port = port();
    let deploy = json!({"command": "echo deploy"});
    let model = ModelServer::start(vec![
        start_the_server(port),
        tool_call("c2", "shell", &deploy),
        text("It is out."),
    ]);
    let scratch = with_the_server(&model);
    set_policy(
        &scratch,
        "[rules]\nask = [[\"echo\", \"deploy\"]]\n[search]\nenabled = false",
    );
    let mut editor = Editor::start(&scratch, &[]);
    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Deploy it.");
    let (questions, _, answer) = editor.answer_choosing("allow");
    editor.wait();

    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    assert_eq!(questions.len(), 1, "{questions:?}");
    let words = &questions[0]["toolCall"]["content"][0]["content"]["text"];
    let says = " Your background jobs are paused while this question is open.";
    assert!(words.as_str().unwrap().contains(says), "{words}");
}
