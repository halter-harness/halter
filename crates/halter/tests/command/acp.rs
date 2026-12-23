//! `halter acp`: an editor that runs Halter and talks to it on standard input and output.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

use halter_core::approval::DecidedBy;
use halter_core::event::{EndReason, Entry, ToolStatus};
use halter_core::when_asked::WhenAsked;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::{Value, json};

use crate::model_server::{ModelServer, text, tool_call};
use crate::notes::user_texts;
use crate::scratch::{Scratch, end_of, statuses};
use crate::skills::{LIST, approve_all, put_pdf};

/// How long Halter may take for its next line. It checks the sandbox before a session opens.
const PATIENCE: Duration = Duration::from_secs(20);

/// An editor that started `halter acp`.
struct Editor {
    halter: Child,
    /// Every line Halter writes to standard output, read as JSON.
    lines: Receiver<Value>,
    asked: u32,
}

impl Editor {
    fn start(scratch: &Scratch, extra: &[&str]) -> Editor {
        let profile = scratch.path().join("profile.toml");
        let sessions = scratch.sessions();
        let mut args = vec![
            "acp",
            "--profile",
            profile.to_str().unwrap(),
            "--session-dir",
            sessions.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        let mut halter = scratch
            .halter(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(halter.stdout.take().unwrap());
        let (sender, lines) = channel();
        thread::spawn(move || {
            for line in output.lines() {
                // A line that is no message ends the thread, and the test fails waiting.
                let Ok(message) = serde_json::from_str(&line.unwrap()) else {
                    return;
                };
                // The test may be over and no longer reading.
                let _ = sender.send(message);
            }
        });
        Editor {
            halter,
            lines,
            asked: 0,
        }
    }

    /// Sends a request without waiting for its answer.
    fn send(&mut self, method: &str, params: &Value) {
        self.asked += 1;
        let request =
            json!({"jsonrpc": "2.0", "id": self.asked, "method": method, "params": params});
        writeln!(self.halter.stdin.as_ref().unwrap(), "{request}").unwrap();
    }

    /// The updates up to the answer to the last request, and the answer.
    fn answer(&self) -> (Vec<Value>, Value) {
        let mut updates = Vec::new();
        loop {
            let message = self
                .lines
                .recv_timeout(PATIENCE)
                .expect("halter writes its next message, and nothing else");
            if message["id"] == self.asked {
                return (updates, message);
            }
            assert_eq!(message["method"], "session/update", "{message}");
            updates.push(message["params"]["update"].clone());
        }
    }

    /// Greets Halter and asks for a session in the scratch workspace. Returns the answer.
    fn open(&mut self, scratch: &Scratch) -> Value {
        let params =
            json!({"protocolVersion": 1, "clientCapabilities": {"session": {"notices": {}}}});
        self.send("initialize", &params);
        self.answer();
        let params = json!({"cwd": scratch.workspace(), "mcpServers": []});
        self.send("session/new", &params);
        self.answer().1
    }

    fn prompt(&mut self, session: &Value, words: &str) {
        let prompt = json!([{"type": "text", "text": words}]);
        self.send(
            "session/prompt",
            &json!({"sessionId": session, "prompt": prompt}),
        );
    }

    /// Waits until Halter has exited, and returns its status and what it wrote to standard
    /// error.
    fn wait(self) -> (ExitStatus, String) {
        let ended = crate::scratch::finish(self.halter);
        (ended.status, String::from_utf8(ended.stderr).unwrap())
    }
}

#[test]
fn an_editor_gets_a_whole_prompt_with_its_command_and_its_edit() {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "echo listed"})),
        tool_call(
            "call_2",
            "edit",
            &json!({"path": "tax.py", "old_text": "", "new_text": "tax = 2\n"}),
        ),
        text("Done."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let mut editor = Editor::start(&scratch, &[]);

    let opened = editor.open(&scratch);
    let session = &opened["result"]["sessionId"];
    assert_eq!(*session, scratch.session_id(), "{opened}");
    editor.prompt(session, "Set the tax.");
    let (updates, answer) = editor.answer();

    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    let finished: Vec<&Value> = updates
        .iter()
        .filter(|update| update["status"] == "completed")
        .map(|update| &update["toolCallId"])
        .collect();
    assert_eq!(finished, ["1.1.call_1", "1.2.call_2"], "{updates:?}");
    assert_eq!(updates.last().unwrap()["content"]["text"], "Done.");
    let (status, errors) = editor.wait();
    assert_eq!(status.code(), Some(0), "{errors}");
    assert_eq!(errors, "halter: the editor's connection is closed\n");
    assert_eq!(end_of(&scratch.lines()), EndReason::Completed);
    let tax = fs::read_to_string(scratch.workspace().join("tax.py")).unwrap();
    assert_eq!(tax, "tax = 2\n");
    let temp = scratch.path().join("home/.halter/temp");
    assert_eq!(fs::read_dir(temp).unwrap().count(), 0);
}

#[test]
fn a_question_nobody_can_be_asked_is_refused_and_the_prompt_goes_on() {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "echo deploy"})),
        text("It was refused."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    let rules = "when_asked = \"ask\"\n[rules]\nask = [[\"echo\", \"deploy\"]]\n";
    fs::write(&policy, rules).unwrap();
    let mut editor = Editor::start(&scratch, &[]);

    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Deploy it.");
    let (_, answer) = editor.answer();

    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    editor.wait();
    let lines = scratch.lines();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is not the manifest: {:?}", lines[0].entry);
    };
    let boundary = manifest.boundary.as_ref().unwrap();
    assert_eq!(boundary.when_asked, Some(WhenAsked::Refuse));
    let decided: Vec<DecidedBy> = lines
        .iter()
        .filter_map(|line| match line.entry {
            Entry::ApprovalDecided { decided_by, .. } => Some(decided_by),
            _ => None,
        })
        .collect();
    assert_eq!(decided, [DecidedBy::RefuseSetting]);
    assert_eq!(statuses(&lines), [ToolStatus::RefusedByBoundary]);
}

#[test]
fn a_session_that_cannot_start_tells_the_editor_why_and_the_connection_stays() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    let mut editor = Editor::start(&scratch, &["--when-asked", "ask"]);

    for _ in 0..2 {
        let opened = editor.open(&scratch);
        assert_eq!(
            opened["error"]["message"],
            "halter acp can't ask anyone; give --when-asked refuse, allow, review or \
             review,refuse",
            "{opened}"
        );
    }

    let (status, errors) = editor.wait();
    assert_eq!(status.code(), Some(0), "{errors}");
}

#[test]
fn an_editor_opens_no_session_without_a_sandbox_until_the_user_says_who_answers() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    let mut editor = Editor::start(&scratch, &["--sandbox", "outside"]);

    let opened = editor.open(&scratch);
    let problem = opened["error"]["message"].as_str().unwrap();
    assert!(problem.contains("--when-asked review,refuse"), "{opened}");
    assert!(!scratch.sessions().exists(), "{opened}");

    let (status, errors) = editor.wait();
    assert_eq!(status.code(), Some(0), "{errors}");
}

#[test]
fn what_a_session_starts_with_is_told_to_the_editor_as_notices() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    let mut editor = Editor::start(&scratch, &["--sandbox", "outside", "--when-asked", "allow"]);

    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Say hello.");
    let (updates, _) = editor.answer();

    let notices: Vec<&str> = updates
        .iter()
        .filter(|update| update["sessionUpdate"] == "notice")
        .filter_map(|update| update["title"].as_str())
        .collect();
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("no command the gate stops will ask first")),
        "{updates:?}"
    );
    let (_, errors) = editor.wait();
    assert_eq!(errors, "halter: the editor's connection is closed\n");
}

#[test]
fn an_editors_session_is_offered_the_approved_skills() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    let mut editor = Editor::start(&scratch, &["--sandbox", "os"]);

    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Say hello.");
    let (_, answer) = editor.answer();

    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    assert_eq!(
        user_texts(&server.requests()[0].body),
        [format!("{LIST}Say hello.")]
    );
    let session = scratch.sessions().join(scratch.session_id());
    assert!(session.join("skills/pdf/SKILL.md").exists());
}

#[test]
fn a_signal_cancels_the_prompt_and_leaves_a_whole_record() {
    let sleep = json!({"command": "exec sleep 30"});
    let server = ModelServer::start(vec![tool_call("call_1", "shell", &sleep)]);
    let scratch = Scratch::new(&server.base_url);
    let mut editor = Editor::start(&scratch, &[]);
    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Wait.");
    wait_for_update(&editor, "in_progress");

    kill(
        Pid::from_raw(editor.halter.id().cast_signed()),
        Signal::SIGTERM,
    )
    .unwrap();

    let (_, answer) = editor.answer();
    assert_eq!(answer["result"]["stopReason"], "cancelled", "{answer}");
    // Standard input is still open here, so it is the signal that ends Halter.
    let after = editor.lines.recv_timeout(PATIENCE);
    assert_eq!(after, Err(RecvTimeoutError::Disconnected));
    let (status, errors) = editor.wait();
    assert_eq!(status.code(), Some(0), "{errors}");
    let lines = scratch.lines();
    assert_eq!(end_of(&lines), EndReason::Cancelled);
    assert_eq!(statuses(&lines), [ToolStatus::Cancelled]);
}

/// Reads updates until a call has the given status.
fn wait_for_update(editor: &Editor, status: &str) {
    loop {
        let message = editor.lines.recv_timeout(PATIENCE).unwrap();
        if message["params"]["update"]["status"] == status {
            return;
        }
    }
}
