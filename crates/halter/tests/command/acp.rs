//! `halter acp`: an editor that runs Halter and talks to it on standard input and output.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

use halter_core::approval::DecidedBy;
use halter_core::event::{EndReason, Entry, Line, ToolStatus};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::{Value, json};

use crate::model_server::{ModelServer, text, tool_call};
use crate::notes::user_texts;
use crate::scratch::{Scratch, end_of, output, statuses};
use crate::skills::{LIST, approve_all, put_pdf};
use crate::view::{pictures, with_a_picture};
use crate::web_search::{offered, set_policy};

/// How long Halter may take for its next line. It checks the sandbox before a session opens.
const PATIENCE: Duration = Duration::from_secs(20);

/// An editor that started `halter acp`.
pub(crate) struct Editor {
    halter: Child,
    /// Every line Halter writes to standard output, read as JSON.
    lines: Receiver<Value>,
    asked: u32,
}

impl Editor {
    pub(crate) fn start(scratch: &Scratch, extra: &[&str]) -> Editor {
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

    pub(crate) fn pid(&self) -> u32 {
        self.halter.id()
    }

    /// Sends a request without waiting for its answer.
    pub(crate) fn send(&mut self, method: &str, params: &Value) {
        self.asked += 1;
        let request =
            json!({"jsonrpc": "2.0", "id": self.asked, "method": method, "params": params});
        writeln!(self.halter.stdin.as_ref().unwrap(), "{request}").unwrap();
    }

    /// The updates up to the answer to the last request, and the answer. Nothing is asked before
    /// it.
    pub(crate) fn answer(&self) -> (Vec<Value>, Value) {
        let (questions, updates, answer) = self.answer_choosing("none");
        assert_eq!(questions, Vec::<Value>::new());
        (updates, answer)
    }

    /// As `answer`, for an editor that answers every question with `option`. The questions come
    /// first.
    pub(crate) fn answer_choosing(&self, option: &str) -> (Vec<Value>, Vec<Value>, Value) {
        let (mut questions, mut updates) = (Vec::new(), Vec::new());
        loop {
            let message = self
                .lines
                .recv_timeout(PATIENCE)
                .expect("halter writes its next message, and nothing else");
            if message["id"] == self.asked {
                return (questions, updates, message);
            }
            if message["method"] == "session/request_permission" {
                let outcome = json!({"outcome": "selected", "optionId": option});
                let answer =
                    json!({"jsonrpc": "2.0", "id": message["id"], "result": {"outcome": outcome}});
                writeln!(self.halter.stdin.as_ref().unwrap(), "{answer}").unwrap();
                questions.push(message["params"].clone());
                continue;
            }
            assert_eq!(message["method"], "session/update", "{message}");
            updates.push(message["params"]["update"].clone());
        }
    }

    /// Greets Halter and asks for a session in the scratch workspace. Returns the answer.
    pub(crate) fn open(&mut self, scratch: &Scratch) -> Value {
        self.greet();
        let params = json!({"cwd": scratch.workspace(), "mcpServers": []});
        self.send("session/new", &params);
        self.answer().1
    }

    pub(crate) fn greet(&mut self) {
        let params = json!({
            "protocolVersion": 1,
            "clientInfo": {"name": "Example Editor", "version": "1.2"},
            "clientCapabilities": {"session": {"notices": {}}},
        });
        self.send("initialize", &params);
        self.answer();
    }

    /// Asks for the session `session` with its conversation, for an editor that has `folder`
    /// open. Returns what comes before the answer, and the answer.
    fn load(&mut self, session: &str, folder: &Path) -> (Vec<Value>, Value) {
        let params = json!({"sessionId": session, "cwd": folder, "mcpServers": []});
        self.send("session/load", &params);
        self.answer()
    }

    pub(crate) fn prompt(&mut self, session: &Value, words: &str) {
        let prompt = json!([{"type": "text", "text": words}]);
        self.send(
            "session/prompt",
            &json!({"sessionId": session, "prompt": prompt}),
        );
    }

    /// Waits until Halter has exited, and returns its status and what it wrote to standard
    /// error.
    pub(crate) fn wait(self) -> (ExitStatus, String) {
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

/// Puts what an ask rule for `echo deploy` needs into the user's policy file.
fn ask_before_deploys(scratch: &Scratch) {
    set_policy(scratch, "[rules]\nask = [[\"echo\", \"deploy\"]]\n");
}

/// Who answered each question of the session, with the editor the answer came through.
fn decided_by(scratch: &Scratch) -> Vec<(DecidedBy, Option<String>)> {
    let decided = |line: Line| match line.entry {
        Entry::ApprovalDecided {
            decided_by, editor, ..
        } => Some((decided_by, editor)),
        _ => None,
    };
    scratch.lines().into_iter().filter_map(decided).collect()
}

#[test]
fn a_stopped_command_is_asked_about_in_the_editor_and_runs_after_a_yes() {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "echo deploy"})),
        text("Deployed."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    ask_before_deploys(&scratch);
    let mut editor = Editor::start(&scratch, &[]);

    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Deploy it.");
    let (questions, _, answer) = editor.answer_choosing("allow");

    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    let [question] = questions.as_slice() else {
        panic!("one question is asked: {questions:?}");
    };
    let names: Vec<&Value> = question["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|option| &option["name"])
        .collect();
    assert_eq!(names, ["Run it this once", "Don't run it"]);
    let words = question["toolCall"]["content"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(
        words.starts_with(
            "**Halter stopped this command before it ran:**\n\n```\necho deploy\n```\n\nIt \
             matches the user's rule to ask first"
        ),
        "{words}"
    );
    assert!(
        words.contains("\n\nThe sandbox lets it write to "),
        "{words}"
    );
    editor.wait();
    assert_eq!(
        decided_by(&scratch),
        [(DecidedBy::Editor, Some("Example Editor 1.2".to_owned()))]
    );
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::Completed]);
}

#[test]
fn an_editor_that_says_yes_to_everything_allows_a_host_only_where_the_user_says_so() {
    let fetch = json!({"command": "curl -sS http://not-allowed.example/; echo ended"});
    for (flags, asked) in [(&[][..], 0), (&["--person-answers"], 1)] {
        let server = ModelServer::start(vec![
            tool_call("call_1", "shell", &fetch),
            text("It ended."),
        ]);
        let scratch = Scratch::new(&server.base_url);
        let mut editor = Editor::start(&scratch, flags);

        let opened = editor.open(&scratch);
        editor.prompt(&opened["result"]["sessionId"], "Fetch it.");
        let (questions, _, answer) = editor.answer_choosing("allow");

        assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
        assert_eq!(questions.len(), asked, "{questions:?}");
        if let Some(question) = questions.first() {
            assert_eq!(
                question["options"][0]["name"],
                "Allow them for this session"
            );
            let words = question["toolCall"]["content"][0]["content"]["text"].to_string();
            assert!(words.contains("not-allowed.example"), "{words}");
            assert!(words.contains("Allowed hosts in /settings"), "{words}");
        }
        editor.wait();
        assert_eq!(decided_by(&scratch).len(), asked);
        let told = server.requests()[1].body["messages"].to_string();
        assert!(told.contains("refused not-allowed.example"), "{told}");
    }
}

#[test]
fn the_editor_asks_about_the_web_search_once_and_the_answer_is_kept() {
    let search = json!({"query": "rust 1.100 release notes"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "web_search", &search),
        text("I can't look it up."),
        text("Hello."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "");
    let mut editor = Editor::start(&scratch, &["--person-answers"]);

    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "When was it released?");
    let (questions, updates, _) = editor.answer_choosing("refuse");

    assert_eq!(questions.len(), 1, "{questions:?}");
    let kept = "Your answer is saved to policy.toml, so new sessions don't ask.";
    assert!(
        updates.iter().any(|update| update["title"] == kept),
        "{updates:?}"
    );
    let policy = fs::read_to_string(scratch.path().join("home/.halter/policy.toml")).unwrap();
    assert!(policy.contains("[search]\nenabled = false"), "{policy}");
    editor.wait();

    // With no word that a person answers there, neither the search nor the copy is even offered.
    set_policy(&scratch, "");
    let mut editor = Editor::start(&scratch, &[]);
    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Say hello.");
    editor.answer_choosing("allow");
    editor.wait();
    assert_eq!(
        offered(&server.requests()[0].body),
        [
            "shell",
            "edit",
            "job",
            "view",
            "copy_out",
            "web_search",
            "web_fetch"
        ]
    );
    assert_eq!(
        offered(&server.requests()[2].body),
        ["shell", "edit", "job", "view"]
    );
}

#[test]
fn an_editor_asks_about_a_command_nobody_can_read_when_there_is_no_sandbox() {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "eval \"$MADE_UP\""})),
        text("Not run."),
        text("Hello."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let mut editor = Editor::start(&scratch, &["--sandbox", "outside"]);

    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Run it.");
    let (questions, updates, _) = editor.answer_choosing("refuse");

    assert_eq!(questions.len(), 1, "{questions:?}");
    let warned = |updates: &[Value]| format!("{updates:?}").contains("say yes by itself");
    assert!(warned(&updates), "{updates:?}");
    editor.wait();
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::RefusedByBoundary]);

    // Nothing is left to check once the user has said that a person answers.
    let arguments = ["--sandbox", "outside", "--person-answers"];
    let mut editor = Editor::start(&scratch, &arguments);
    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Say hello.");
    let (updates, _) = editor.answer();
    assert!(!warned(&updates), "{updates:?}");
    editor.wait();
}

#[test]
fn a_session_that_cannot_start_tells_the_editor_why_and_the_connection_stays() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    let mut editor = Editor::start(&scratch, &["--when-asked", "wait"]);

    for _ in 0..2 {
        let opened = editor.open(&scratch);
        assert_eq!(
            opened["error"]["message"],
            "--when-asked wait is for halter run, where nobody can answer until later; the \
             terminal UI and halter acp ask with --when-asked ask",
            "{opened}"
        );
    }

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
fn an_editors_session_is_offered_the_approved_skills_and_can_call_them() {
    let server = ModelServer::start(vec![text("Hello."), text("Filled in.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    let mut editor = Editor::start(&scratch, &["--sandbox", "os"]);

    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Say hello.");
    let (updates, answer) = editor.answer();

    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    let listed = updates
        .iter()
        .find(|update| update["sessionUpdate"] == "available_commands_update")
        .unwrap();
    assert_eq!(listed["availableCommands"][0]["name"], "pdf");
    editor.prompt(&opened["result"]["sessionId"], "/pdf fill in a.pdf");
    editor.answer();
    let sent = user_texts(&server.requests()[1].body);
    assert_eq!(sent[0], format!("{LIST}Say hello."));
    assert!(sent[1].starts_with("/pdf fill in a.pdf\n\n<called_skill name=\"pdf\">"));
    let session = scratch.sessions().join(scratch.session_id());
    assert!(session.join("skills/pdf/SKILL.md").exists());
}

#[test]
fn a_session_opened_again_in_the_editor_offers_the_skills_that_are_still_approved() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::new(&server.base_url);
    let pdf = put_pdf(&scratch, "workspace");
    let tables = pdf.with_file_name("tables");
    fs::create_dir(&tables).unwrap();
    let tables_text = "---\nname: tables\ndescription: Reads tables.\n---\nPrint it first.\n";
    fs::write(tables.join("SKILL.md"), tables_text).unwrap();
    approve_all(&scratch);
    let ran = output(scratch.run("Say hello.", &["--sandbox", "os"]));
    assert!(ran.status.success(), "{ran:?}");
    fs::remove_dir_all(&pdf).unwrap();
    approve_all(&scratch);
    let mut editor = Editor::start(&scratch, &["--sandbox", "os"]);
    editor.greet();

    let session = scratch.session_id();
    let (mut updates, _) = editor.load(&session, &scratch.workspace());
    editor.prompt(&json!(session), "Say it again.");
    updates.extend(editor.answer().0);

    let notices: Vec<&str> = updates
        .iter()
        .filter(|update| update["sessionUpdate"] == "notice")
        .filter_map(|update| update["title"].as_str())
        .collect();
    assert_eq!(notices.len(), 1, "{updates:?}");
    let told = "the skill pdf, because you no longer approve it.";
    assert!(notices[0].contains(told), "{notices:?}");
    let listed = updates
        .iter()
        .find(|update| update["sessionUpdate"] == "available_commands_update")
        .unwrap();
    let names: Vec<_> = listed["availableCommands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|command| &command["name"])
        .collect();
    assert_eq!(names, ["tables"]);
    editor.wait();
}

#[test]
fn a_session_from_the_terminal_is_listed_opened_and_closed_in_the_editor() {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "echo listed"})),
        text("Done."),
        text("Still here."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let ran = output(scratch.run("Look around.", &[]));
    assert!(ran.status.success(), "{ran:?}");
    let session = scratch.session_id();
    let mut editor = Editor::start(&scratch, &[]);
    editor.greet();

    for (folder, listed) in [
        (None, 1),
        (Some(scratch.workspace()), 1),
        (Some("/".into()), 0),
    ] {
        editor.send("session/list", &json!({"cwd": folder}));
        let (_, answer) = editor.answer();
        let sessions = answer["result"]["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), listed, "{folder:?}: {answer}");
        for one in sessions {
            assert_eq!(one["sessionId"], session);
            assert_eq!(one["title"], "Look around.");
            let folder = scratch.workspace().canonicalize().unwrap();
            assert_eq!(one["cwd"], json!(folder));
        }
    }
    let (shown, answer) = editor.load(&session, &scratch.workspace());
    assert!(answer["error"].is_null(), "{answer}");
    let texts: Vec<_> = shown
        .iter()
        .filter_map(|update| update["content"]["text"].as_str())
        .collect();
    assert_eq!(texts, ["Look around.", "Done."]);
    editor.prompt(&json!(session), "Are you there?");
    let (updates, _) = editor.answer();
    assert_eq!(updates.last().unwrap()["content"]["text"], "Still here.");

    // While it is open here nobody else can open it. Once it is closed it leaves nothing behind.
    let elsewhere = output(scratch.resume(&["--prompt", "Hello?"]));
    assert!(!elsewhere.status.success(), "{elsewhere:?}");
    let temp = scratch.path().join("home/.halter/temp");
    let left = || fs::read_dir(&temp).unwrap().count();
    assert_ne!(left(), 0);
    editor.send("session/close", &json!({"sessionId": session}));
    let (_, answer) = editor.answer();
    assert_eq!(answer["result"], json!({}), "{answer}");
    assert_eq!(left(), 0);
    editor.wait();
}

#[test]
fn a_session_that_began_without_a_sandbox_says_so_when_new_ones_have_one() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello."), text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    let ran = output(scratch.run("Say hello.", &["--sandbox", "outside"]));
    assert!(ran.status.success(), "{ran:?}");

    for (flags, told) in [
        (&["--person-answers"][..], true),
        (&["--person-answers", "--sandbox", "outside"], false),
    ] {
        let mut editor = Editor::start(&scratch, flags);
        editor.greet();
        editor.load(&scratch.session_id(), &scratch.workspace());
        editor.prompt(&json!(scratch.session_id()), "Say it again.");
        let (updates, _) = editor.answer();
        let says_so = |update: &Value| {
            let notice = update["title"].as_str().unwrap_or_default();
            notice.starts_with("This session runs its commands without a sandbox")
        };
        assert_eq!(updates.iter().any(says_so), told, "{updates:?}");
        editor.wait();
    }
}

#[test]
fn a_session_opens_again_only_in_its_own_project_and_within_the_editors_flags() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    let ran = output(scratch.run("Say hello.", &[]));
    assert!(ran.status.success(), "{ran:?}");
    let session = scratch.session_id();
    let own = scratch.workspace().canonicalize().unwrap();
    let other = scratch.path().join("other");
    fs::create_dir(&other).unwrap();

    for (flags, folder, problem) in [
        (
            &[][..],
            &other,
            format!(
                "this session works in {}, and your editor has {} open. Open the session from \
                 its own folder",
                own.display(),
                other.display()
            ),
        ),
        (
            &["--read-only"],
            &own,
            format!(
                "your editor starts Halter with --read-only, and that session can change files. \
                 You can open it in a terminal with halter --resume {session}"
            ),
        ),
    ] {
        let before = scratch.record();
        let mut editor = Editor::start(&scratch, flags);
        editor.greet();
        let (_, answer) = editor.load(&session, folder);
        assert_eq!(answer["error"]["message"], problem);
        editor.wait();
        assert_eq!(scratch.record(), before);
    }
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

#[test]
fn a_picture_from_the_editor_reaches_the_model_and_one_the_model_looks_at_shows_in_the_editor() {
    let model = ModelServer::start(vec![
        tool_call("c1", "view", &json!({"path": "red.png"})),
        text("Both are red."),
    ]);
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "[search]\nenabled = false");
    let mut editor = Editor::start(&scratch, &[]);
    let opened = editor.open(&scratch);
    let id = &opened["result"]["sessionId"];
    // One red pixel.
    let sent = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4\
                z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    let picture = json!({"type": "image", "mimeType": "image/png", "data": sent});
    let words = json!({"type": "text", "text": "Is it like red.png? "});
    editor.send(
        "session/prompt",
        &json!({"sessionId": id, "prompt": [words, picture]}),
    );
    let (updates, answer) = editor.answer();
    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    assert_eq!(editor.wait().0.code(), Some(0));

    let sent: Vec<usize> = model
        .requests()
        .iter()
        .map(|sent| pictures(&sent.body))
        .collect();
    assert_eq!(sent, [1, 2]);
    let call = updates
        .iter()
        .find(|update| update["sessionUpdate"] == "tool_call")
        .unwrap();
    assert_eq!(call["title"], "View red.png");
    let ended = updates
        .iter()
        .find(|update| update["status"] == "completed")
        .unwrap();
    let shown = &ended["content"][1]["content"];
    assert_eq!(
        (&shown["type"], &shown["mimeType"]),
        (&json!("image"), &json!("image/png"))
    );
    // What every PNG starts with, in base64.
    assert!(shown["data"].as_str().unwrap().starts_with("iVBOR"));
}
