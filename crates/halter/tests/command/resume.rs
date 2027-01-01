//! `halter resume`: a second prompt on a finished session, and a session killed part way.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use halter_core::boundary::Boundary;
use halter_core::event::{EndReason, Entry, ToolStatus};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::when_asked::WhenAsked;
use nix::sys::signal::{Signal, kill};
use nix::sys::stat::Mode;
use nix::unistd::{Pid, mkfifo};
use serde_json::{Value, json};

use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{RUN_TEST, Scratch, end_of, last_error_line, output, statuses};

const TASK: &str = "make the failing test in tests/test_dates.py pass";

const SECOND: &str = "now say what the bug was";

/// A command that holds the scratch folder's `held` pipe open until it dies and reports through
/// its `ready` pipe. It reports only once its watchdog is running, since a kill in the moment
/// before the watchdog starts would leave the command with nobody to stop it. Then bash turns
/// into `sleep`, so nothing forks while a stop comes: on macOS a signal sent to a group can miss
/// a child forked at that moment.
const WAITING_COMMAND: &str = "exec 3> ../held; \
    until pgrep -f \"halter-watchdog $$ \" > /dev/null; do :; done; \
    echo $$ > ../ready; exec sleep 30";

fn dates_script() -> Vec<Reply> {
    vec![
        tool_call("call_1", "shell", &json!({"command": RUN_TEST})),
        tool_call(
            "call_2",
            "edit",
            &json!({
                "path": "src/dates.py",
                "old_text": "return end - start",
                "new_text": "return (end - start).days"
            }),
        ),
        tool_call("call_3", "shell", &json!({"command": RUN_TEST})),
        text("days_between now returns a count of days, and the test passes."),
    ]
}

/// The text of each message a request sent, as role and content.
fn messages(body: &Value) -> Vec<(String, String)> {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| {
            (
                message["role"].as_str().unwrap().to_owned(),
                message["content"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_second_prompt_carries_the_session_on_with_the_first_prompts_history() {
    let mut script = dates_script();
    script.push(text(
        "It returned a time span where a count of days was wanted.",
    ));
    let server = ModelServer::start(script);
    let scratch = Scratch::new(&server.base_url);
    let first = output(scratch.run(TASK, &[]));
    assert_eq!(first.status.code(), Some(0), "{}", last_error_line(&first));

    let second = output(scratch.resume(&[SECOND, "--output", "json"]));

    assert_eq!(
        second.status.code(),
        Some(0),
        "{}",
        last_error_line(&second)
    );
    assert_eq!(last_error_line(&second), "halter: prompt ended: completed");
    let requests = server.finish();
    assert_eq!(requests.len(), 5);
    let sent = messages(&requests[4].body);
    let first_prompt = sent
        .iter()
        .position(|(role, text)| role == "user" && text == TASK);
    let first_answer = sent.iter().position(|(role, text)| {
        role == "assistant" && text.starts_with("days_between now returns")
    });
    assert!(first_prompt < first_answer, "got {sent:?}");
    assert_eq!(sent.last(), Some(&("user".to_owned(), SECOND.to_owned())));
    let lines = scratch.lines();
    let resumed = lines
        .iter()
        .position(|line| matches!(line.entry, Entry::SessionResumed { .. }))
        .unwrap();
    assert!(matches!(
        &lines[resumed + 1].entry,
        Entry::PromptStarted { prompt: 2, text, .. } if text == SECOND
    ));
    assert!(matches!(
        &lines.last().unwrap().entry,
        Entry::PromptEnded { prompt: 2, .. }
    ));
    // The second prompt's own turns start at 1, and the first prompt's do not count against it.
    assert!(matches!(
        &lines[resumed + 2].entry,
        Entry::TurnStarted { turn: 1, .. }
    ));
}

#[test]
fn a_new_prompt_after_one_with_no_reply_goes_out_as_one_user_message() {
    let refused = json!({"error": {"message": "made-up refusal", "type": "invalid_request_error"}});
    let server = ModelServer::start(vec![Reply::Status(401, refused), text("Done.")]);
    let scratch = Scratch::new(&server.base_url);
    let first = output(scratch.run(TASK, &[]));
    assert_eq!(first.status.code(), Some(3), "{}", last_error_line(&first));

    let second = output(scratch.resume(&[SECOND]));

    assert_eq!(
        second.status.code(),
        Some(0),
        "{}",
        last_error_line(&second)
    );
    let sent = messages(&server.finish()[1].body);
    assert_eq!(
        sent[1..],
        [("user".to_owned(), format!("{TASK}\n\n{SECOND}"))],
        "got {sent:?}"
    );
}

#[test]
fn resume_with_no_prompt_after_an_ended_prompt_says_how_it_ended() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    let first = output(scratch.run(TASK, &[]));
    assert_eq!(first.status.code(), Some(0));
    let lines_before = scratch.lines().len();

    let second = output(scratch.resume(&[]));

    assert_eq!(second.status.code(), Some(2));
    assert_eq!(
        last_error_line(&second),
        "halter: the session's last prompt ended as completed, so there is nothing to carry on; \
         give a prompt to start the next one"
    );
    assert_eq!(scratch.lines().len(), lines_before);
}

#[test]
fn a_policy_file_broken_after_the_run_stops_the_resume_before_the_record_is_touched() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    assert_eq!(output(scratch.run(TASK, &[])).status.code(), Some(0));
    let record = scratch
        .sessions()
        .join(scratch.session_id())
        .join("record.jsonl");
    // A torn last line, which opening the record would cut.
    fs::OpenOptions::new()
        .append(true)
        .open(&record)
        .unwrap()
        .write_all(b"{\"seq\":9")
        .unwrap();
    let before = fs::read(&record).unwrap();
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    fs::write(&policy, "[rules]\nrefuse = [[]]\n").unwrap();

    let second = output(scratch.resume(&[SECOND]));

    assert_eq!(second.status.code(), Some(2));
    let line = last_error_line(&second);
    assert!(line.contains("rules.refuse"), "{line}");
    assert_eq!(fs::read(&record).unwrap(), before);
}

#[test]
fn a_resume_set_to_review_with_no_reviewer_stops_before_the_record_is_touched() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    assert_eq!(output(scratch.run(TASK, &[])).status.code(), Some(0));
    let record = scratch
        .sessions()
        .join(scratch.session_id())
        .join("record.jsonl");
    fs::OpenOptions::new()
        .append(true)
        .open(&record)
        .unwrap()
        .write_all(b"{\"seq\":9")
        .unwrap();
    let before = fs::read(&record).unwrap();

    let second = output(scratch.resume(&[SECOND, "--when-asked", "review"]));

    assert_eq!(second.status.code(), Some(2));
    let line = last_error_line(&second);
    assert!(line.contains("needs a reviewer"), "{line}");
    assert_eq!(fs::read(&record).unwrap(), before);
    assert_eq!(scratch.temporary_folders(), Vec::<String>::new());
}

#[test]
fn a_refused_resume_removes_no_folder_but_that_of_a_session_it_found() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    assert_eq!(output(scratch.run(TASK, &[])).status.code(), Some(0));
    let id = scratch.session_id();
    // As the same session has while a Halter with the other sessions folder runs it.
    let kept = scratch.path().join("home/.halter/temp").join(&id);
    fs::create_dir_all(&kept).unwrap();
    let other = scratch.path().join("other-sessions");

    for asked in [id.as_str(), "..", ""] {
        let args = ["resume", asked, "--session-dir", other.to_str().unwrap()];
        let refused = output(scratch.halter(&args));

        assert_eq!(refused.status.code(), Some(2), "{asked:?}");
        assert!(kept.is_dir(), "{asked:?}");
    }
}

/// The boundary each `session_resumed` line of the only session records.
fn resumed_boundaries(scratch: &Scratch) -> Vec<Option<Box<Boundary>>> {
    scratch
        .lines()
        .into_iter()
        .filter_map(|line| {
            if let Entry::SessionResumed { boundary, .. } = line.entry {
                Some(boundary)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn the_empty_files_of_a_killed_command_are_gone_after_a_resume_and_change_no_boundary() {
    let server = ModelServer::start(vec![text("Nothing to do."), text("Still nothing.")]);
    let scratch = Scratch::new(&server.base_url);
    assert_eq!(output(scratch.run(TASK, &[])).status.code(), Some(0));
    let left = [".git", ".halter"].map(|name| scratch.workspace().join(name));
    for path in &left {
        fs::write(path, "").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o444)).unwrap();
    }

    let second = output(scratch.resume(&[SECOND]));

    assert_eq!(
        second.status.code(),
        Some(0),
        "{}",
        last_error_line(&second)
    );
    assert!(left.iter().all(|path| !path.exists()));
    assert_eq!(resumed_boundaries(&scratch), vec![None]);
}

#[test]
fn a_resume_under_the_same_policy_records_no_boundary() {
    let server = ModelServer::start(vec![text("Nothing to do."), text("Still nothing.")]);
    let scratch = Scratch::new(&server.base_url);
    assert_eq!(output(scratch.run(TASK, &[])).status.code(), Some(0));

    let second = output(scratch.resume(&[SECOND]));

    assert_eq!(
        second.status.code(),
        Some(0),
        "{}",
        last_error_line(&second)
    );
    assert_eq!(resumed_boundaries(&scratch), vec![None]);
}

#[test]
fn credential_files_found_at_the_start_do_not_make_a_resume_record_a_boundary() {
    let server = ModelServer::start(vec![text("Nothing to do."), text("Still nothing.")]);
    let scratch = Scratch::new(&server.base_url);
    fs::write(scratch.workspace().join(".env"), "made-up").unwrap();
    assert_eq!(output(scratch.run(TASK, &[])).status.code(), Some(0));

    let second = output(scratch.resume(&[SECOND]));

    assert_eq!(
        second.status.code(),
        Some(0),
        "{}",
        last_error_line(&second)
    );
    assert_eq!(resumed_boundaries(&scratch), vec![None]);
}

#[test]
fn a_policy_changed_after_the_run_is_recorded_on_the_resume() {
    let server = ModelServer::start(vec![text("Nothing to do."), text("Still nothing.")]);
    let scratch = Scratch::new(&server.base_url);
    assert_eq!(
        output(scratch.run(TASK, &["--sandbox", "outside"]))
            .status
            .code(),
        Some(0)
    );
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    let with_a_hook = "sandbox = \"os\"\nwhen_asked = \"refuse\"\n\
                       [[hooks]]\nwhen = \"before_call\"\ntools = [\"shell\"]\n\
                       command = [\"/opt/guard\"]\n";
    fs::write(&policy, with_a_hook).unwrap();

    let second = output(scratch.resume(&[SECOND]));

    assert_eq!(
        second.status.code(),
        Some(0),
        "{}",
        last_error_line(&second)
    );
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(
        stderr.contains("does not apply the policy's hooks\n"),
        "{stderr}"
    );
    let boundaries = resumed_boundaries(&scratch);
    assert_eq!(boundaries.len(), 1);
    let boundary = boundaries[0]
        .as_ref()
        .expect("the changed boundary is recorded");
    assert_eq!(boundary.sandbox, SandboxSetting::Outside);
    // Who answers can change on a resume, unlike the sandbox.
    assert_eq!(boundary.when_asked, Some(WhenAsked::Refuse));
    assert_eq!(boundary.policy_files.len(), 1);
    assert_eq!(boundary.policy_files[0].path, policy.to_str().unwrap());
}

#[test]
fn a_refused_resume_that_cut_a_torn_line_still_records_how_much_it_cut() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);
    assert_eq!(output(scratch.run(TASK, &[])).status.code(), Some(0));
    let record = scratch
        .sessions()
        .join(scratch.session_id())
        .join("record.jsonl");
    let torn = "{\"seq\":9";
    fs::OpenOptions::new()
        .append(true)
        .open(&record)
        .unwrap()
        .write_all(torn.as_bytes())
        .unwrap();

    let refused = output(scratch.resume(&[]));

    assert_eq!(refused.status.code(), Some(2));
    let lines = scratch.lines();
    let Some(Entry::SessionResumed { bytes_cut, .. }) = lines.last().map(|line| &line.entry) else {
        panic!("the record ends with {:?}", lines.last());
    };
    assert_eq!(*bytes_cut, torn.len() as u64);
}

#[test]
fn a_killed_session_leaves_no_command_running_and_resumes_with_the_command_unknown() {
    let server = ModelServer::start_by_turn(
        vec![
            || tool_call("call_1", "shell", &json!({"command": WAITING_COMMAND})),
            || text("The command was cut off, so I will stop here."),
        ],
        2,
    );
    let scratch = Scratch::new(&server.base_url);
    let (mut child, command_gone) = start_and_wait_for_command(&scratch);

    kill(Pid::from_raw(child.id().cast_signed()), Signal::SIGKILL).unwrap();
    child.wait().unwrap();

    // The watchdog stops the command's group once Halter has gone.
    command_gone
        .recv_timeout(Duration::from_secs(3))
        .expect("the command's processes are gone within 3 seconds of the kill");
    let unfinished = output(scratch.resume(&["a new prompt"]));
    assert_eq!(unfinished.status.code(), Some(2));
    assert_eq!(
        last_error_line(&unfinished),
        "halter: prompt 1 has not ended, so a new prompt cannot start; resume with no prompt to \
         finish it"
    );

    let resumed = output(scratch.resume(&["--no-checkpoints"]));

    assert_eq!(
        resumed.status.code(),
        Some(0),
        "{}",
        last_error_line(&resumed)
    );
    let lines = scratch.lines();
    assert_eq!(statuses(&lines), vec![ToolStatus::Unknown]);
    assert_eq!(end_of(&lines), EndReason::Completed);
    let in_doubt = lines.iter().find_map(|line| match &line.entry {
        Entry::SessionResumed { calls_in_doubt, .. } => Some(calls_in_doubt.clone()),
        _ => None,
    });
    assert_eq!(in_doubt, Some(vec!["call_1".to_owned()]));
    // The resumed prompt carries its turn numbers on, and its one earlier turn counts.
    let turns: Vec<u32> = lines
        .iter()
        .filter_map(|line| match line.entry {
            Entry::TurnStarted { turn, .. } => Some(turn),
            _ => None,
        })
        .collect();
    assert_eq!(turns, vec![1, 2]);
    let Entry::PromptEnded { prompt_totals, .. } = &lines.last().unwrap().entry else {
        panic!("the record ends with the prompt's end");
    };
    assert_eq!(prompt_totals.turns, 2);
}

#[test]
fn a_resumed_prompt_keeps_the_turns_it_used_against_its_cap() {
    let server = ModelServer::start_by_turn(
        vec![
            || tool_call("call_1", "shell", &json!({"command": WAITING_COMMAND})),
            || text("Not reached."),
        ],
        1,
    );
    let scratch = Scratch::new(&server.base_url);
    let (mut child, _command_gone) = start_and_wait_for_command(&scratch);
    kill(Pid::from_raw(child.id().cast_signed()), Signal::SIGKILL).unwrap();
    child.wait().unwrap();

    let resumed = output(scratch.resume(&["--max-turns", "1", "--no-checkpoints"]));

    assert_eq!(
        resumed.status.code(),
        Some(1),
        "{}",
        last_error_line(&resumed)
    );
    assert_eq!(last_error_line(&resumed), "halter: prompt ended: turn_cap");
    assert_eq!(end_of(&scratch.lines()), EndReason::TurnCap);
}

#[test]
fn a_resumed_session_keeps_the_turn_cap_its_profile_named() {
    let server = ModelServer::start_by_turn(
        vec![
            || tool_call("call_1", "shell", &json!({"command": WAITING_COMMAND})),
            || text("Not reached."),
        ],
        1,
    );
    let scratch = Scratch::new(&server.base_url);
    scratch.cap_turns_in_profile(1);
    let (mut child, _command_gone) = start_and_wait_for_command(&scratch);
    kill(Pid::from_raw(child.id().cast_signed()), Signal::SIGKILL).unwrap();
    child.wait().unwrap();

    let resumed = output(scratch.resume(&["--no-checkpoints"]));

    assert_eq!(last_error_line(&resumed), "halter: prompt ended: turn_cap");
}

/// Starts a run whose command holds the scratch folder's `held` pipe open and reports through
/// its `ready` pipe, and returns once the command is running. The receiver hears once every
/// process of the command has gone.
fn start_and_wait_for_command(scratch: &Scratch) -> (Child, mpsc::Receiver<()>) {
    let held = scratch.path().join("held");
    let ready = scratch.path().join("ready");
    mkfifo(&held, Mode::S_IRWXU).unwrap();
    mkfifo(&ready, Mode::S_IRWXU).unwrap();
    // Reads the held pipe to its end, which comes once no process holds it open for writing.
    let (gone, command_gone) = mpsc::channel();
    thread::spawn(move || {
        let mut rest = Vec::new();
        File::open(held).unwrap().read_to_end(&mut rest).unwrap();
        // The test may have ended and dropped the receiver, which is no failure.
        let _ = gone.send(());
    });
    let child = scratch
        .run(TASK, &["--sandbox", "outside"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // The open waits for the command to open its end, so no test waits on time.
    let mut group = String::new();
    BufReader::new(File::open(&ready).unwrap())
        .read_line(&mut group)
        .unwrap();
    (child, command_gone)
}

#[test]
fn a_resume_keeps_the_check_and_can_name_another() {
    let done = || text("Done.");
    let server = ModelServer::start(vec![done(), done(), done()]);
    let scratch = Scratch::new(&server.base_url);
    let caps = ["--max-turns", "1"];
    let first = output(scratch.run(TASK, &[&caps[..], &["--check", "exit 1"]].concat()));
    assert_eq!(first.status.code(), Some(1));

    let kept = output(scratch.resume(&[&[SECOND][..], &caps].concat()));
    assert_eq!(kept.status.code(), Some(1), "{}", last_error_line(&kept));
    let another = ["--check", "test -d ."];
    let changed = output(scratch.resume(&[&[SECOND][..], &caps, &another].concat()));
    let last = last_error_line(&changed);
    assert_eq!(changed.status.code(), Some(0), "{last}");
}
