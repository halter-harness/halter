//! `halter inspect` on sessions of this machine: which one it takes, what the inspector gets of it and
//! what the user reads.

use std::fs;
use std::os::unix::fs::symlink;
use std::process::Output;

use halter_core::record::lock_session;
use serde_json::{Value, json};

use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output};

const TASK: &str = "Make days_between count days. It must work for one day.";

const NEW_DATES: &str = "def days_between(start, end):\n    return (end - start).days\n";

/// A made-up credential that a session is granted.
const TOKEN: &str = "made-up-token-0123456789";

const POINTS: &str = "- one day works\n  words: It must work for one day.";

/// The replies of a session that does `TASK` with an edit and with a command that adds a test.
fn does_the_task() -> Vec<Reply> {
    let edit = json!({
        "path": "src/dates.py",
        "old_text": "    return end - start\n",
        "new_text": "    return (end - start).days\n",
    });
    let adds_a_test = json!({"command": "echo 'assert False' > tests/test_new.py"});
    vec![
        tool_call("c1", "edit", &edit),
        tool_call("c2", "shell", &adds_a_test),
        text("It counts days now."),
    ]
}

/// The replies of an inspector that runs `command` and then reports each of `faults`.
fn inspects_with(command: &str, faults: &[Value]) -> Vec<Reply> {
    let mut replies = vec![
        text(POINTS),
        tool_call("h1", "shell", &json!({"command": command})),
    ];
    replies.extend(
        faults
            .iter()
            .map(|fault| tool_call("h2", "report_finding", fault)),
    );
    replies.push(text("That is all."));
    replies
}

/// Runs `halter run` on `prompt`, and returns the new session's id.
fn session_on(scratch: &Scratch, prompt: &str) -> String {
    session_with(scratch, &["--sandbox", "outside"], prompt)
}

/// Runs `halter run` with `arguments` on `prompt`, and returns the new session's id.
fn session_with(scratch: &Scratch, arguments: &[&str], prompt: &str) -> String {
    let earlier = ids(scratch);
    let mut run = scratch.run(prompt, arguments);
    run.env("DEPLOY_TOKEN", TOKEN);
    let ran = output(run);
    assert_eq!(ran.status.code(), Some(0), "{}", last_error_line(&ran));
    let new = ids(scratch).into_iter().find(|id| !earlier.contains(id));
    new.expect("the run has a session")
}

fn ids(scratch: &Scratch) -> Vec<String> {
    let folders = fs::read_dir(scratch.sessions()).into_iter().flatten();
    let names = folders.map(|folder| folder.unwrap().file_name().into_string().unwrap());
    names.collect()
}

/// Runs `halter inspect` in the workspace, without a sandbox and with `arguments`.
fn inspect(scratch: &Scratch, arguments: &[&str]) -> Output {
    let sessions = scratch.sessions().display().to_string();
    let mut all = vec!["inspect", "--session-dir", &sessions];
    all.extend(["--sandbox", "outside"]);
    all.extend(arguments);
    output(scratch.halter(&all))
}

fn printed(shown: &Output) -> String {
    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(shown));
    String::from_utf8_lossy(&shown.stdout).into_owned()
}

#[test]
fn the_last_session_is_tried_and_each_fault_is_printed_with_its_command() {
    let command = "echo spoiled > src/dates.py\necho 'got 1 day'";
    let fault = json!({
        "problem": "One day gives the wrong count.",
        "task_words": "It must work for one day.",
        "command": command,
        "printed": "got 1 day",
    });
    let replies = [does_the_task(), inspects_with(command, &[fault])]
        .into_iter()
        .flatten()
        .collect();
    let server = ModelServer::start(replies);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let id = session_on(&scratch, TASK);
    let record = scratch.sessions().join(&id).join("record.jsonl");
    let before = fs::read(&record).unwrap();

    let shown = inspect(&scratch, &[]);

    let said = String::from_utf8_lossy(&shown.stderr);
    let which = format!("trying the work of session {id}.");
    assert!(said.contains(&which), "{said}");
    assert!(!said.contains("warning: sessions"), "{said}");
    let printed = printed(&shown);
    assert!(!printed.contains("ended early"), "{printed}");
    let expected = "The inspector showed 1 fault.\n\n\
                    1. One day gives the wrong count.\n   \
                    The task says: It must work for one day.\n   \
                    Command:\n       echo spoiled > src/dates.py\n       echo 'got 1 day'\n   \
                    Printed:\n       got 1 day\n";
    assert!(printed.contains(expected), "{printed}");
    let requests = server.requests();
    let told = requests[4].body.to_string();
    for part in [
        "+    return (end - start).days",
        "+assert False",
        "test_new.py",
        "It counts days now.",
    ] {
        assert!(told.contains(part), "{part}: {told}");
    }
    assert_eq!(fs::read(&record).unwrap(), before);
    let dates = scratch.workspace().join("src/dates.py");
    assert_eq!(fs::read_to_string(dates).unwrap(), NEW_DATES);
    assert_eq!(scratch.temporary_folders(), Vec::<String>::new());
}

#[test]
fn a_failing_test_counts_only_when_the_project_had_it_before_the_session() {
    let command = "echo assert False > tests/test_own.py\n\
                   echo tests/test_dates.py tests/test_new.py tests/test_own.py tests/test_no.py\n\
                   echo 2 failed";
    let fails = |file: &str| {
        json!({
            "problem": format!("{file} fails."),
            "test_file": file,
            "command": command,
            "printed": "2 failed",
        })
    };
    let faults = ["dates", "new", "own", "no"].map(|name| fails(&format!("tests/test_{name}.py")));
    let replies = [does_the_task(), inspects_with(command, &faults)]
        .into_iter()
        .flatten()
        .collect();
    let server = ModelServer::start(replies);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    session_on(&scratch, TASK);

    let printed = printed(&inspect(&scratch, &[]));

    assert!(printed.contains("showed 1 fault."), "{printed}");
    let expected = "A test of the project fails: tests/test_dates.py\n";
    assert!(printed.contains(expected), "{printed}");
    let left_out = "because the inspector could not show them: 3\n";
    assert!(printed.contains(left_out), "{printed}");
}

#[test]
fn an_inspection_is_never_the_last_session_and_an_earlier_one_can_be_named() {
    let finds_nothing = || vec![text(POINTS), text("All points hold.")];
    let replies = [
        vec![text("The first is done.")],
        vec![text("The second is done.")],
        finds_nothing(),
        finds_nothing(),
        finds_nothing(),
    ];
    let server = ModelServer::start(replies.into_iter().flatten().collect());
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let first = session_on(&scratch, "Do the first thing.");
    let second = session_on(&scratch, "Do the second thing.");

    for arguments in [&[][..], &[], &[first.as_str()]] {
        let shown = inspect(&scratch, arguments);
        // It changed nothing, which is no lack of a diff.
        let said = String::from_utf8_lossy(&shown.stderr);
        assert!(!said.contains("warning"), "{said}");
        let printed = printed(&shown);
        assert!(
            printed.contains("showed no fault. It misses many"),
            "{printed}"
        );
    }

    let requests = server.requests();
    let asked = |number: usize| requests[number].body.to_string();
    assert!(asked(2).contains("Do the second thing."));
    assert!(asked(4).contains("Do the second thing."));
    assert!(asked(6).contains("Do the first thing."));
    let inspection = ids(&scratch)
        .into_iter()
        .find(|id| *id != first && *id != second)
        .unwrap();
    let refused = inspect(&scratch, &[&inspection]);
    assert_eq!(refused.status.code(), Some(2));
    let said = last_error_line(&refused);
    assert!(said.contains("is an inspection itself"), "{said}");
}

#[test]
fn the_sessions_own_model_inspects_unless_a_flag_or_the_policy_names_another() {
    let nothing = || vec![text(POINTS), text("All points hold.")];
    let replies = [vec![text("Done.")], nothing(), nothing(), nothing()]
        .into_iter()
        .flatten()
        .collect();
    let server = ModelServer::start(replies);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    session_on(&scratch, TASK);
    let profile = scratch.path().join("profile.toml");
    let text = fs::read_to_string(&profile).unwrap();
    let other = scratch.path().join("other.toml");
    fs::write(&other, text.replace("example-model-1", "example-model-2")).unwrap();
    // The session's own profile comes from its record, so its file can be gone.
    fs::remove_file(profile).unwrap();

    printed(&inspect(&scratch, &[]));
    printed(&inspect(&scratch, &["--profile", other.to_str().unwrap()]));
    fs::create_dir_all(scratch.path().join("home/.halter")).unwrap();
    let policy = format!("[inspect]\nprofile = \"{}\"\n", other.display());
    fs::write(scratch.path().join("home/.halter/policy.toml"), policy).unwrap();
    printed(&inspect(&scratch, &[]));

    let models: Vec<Value> = server
        .requests()
        .iter()
        .map(|request| request.body["model"].clone())
        .collect();
    let (own, other) = ("example-model-1", "example-model-2");
    assert_eq!(models, [own, own, own, other, other, other, other]);
}

#[test]
fn a_session_without_checkpoints_is_tried_with_a_warning_and_the_names_of_its_edits() {
    let finds_nothing = vec![text(POINTS), text("All points hold.")];
    let server = ModelServer::start(does_the_task().into_iter().chain(finds_nothing).collect());
    let scratch = Scratch::with_checkpoints(&server.base_url);
    // They are on again when its work is tried.
    let without = ["--sandbox", "outside", "--no-checkpoints"];
    session_with(&scratch, &without, TASK);

    let shown = inspect(&scratch, &[]);

    let said = String::from_utf8_lossy(&shown.stderr);
    let warning =
        "there is no diff of the session's changes, because the session takes no checkpoints";
    assert!(said.contains(warning), "{said}");
    let told = server.requests()[4].body.to_string();
    let names = "The edit tool changed these files:\\n    src/dates.py";
    assert!(told.contains(names), "{told}");
}

#[test]
fn nothing_is_inspected_when_nothing_could_put_the_work_back() {
    let server = ModelServer::start(does_the_task());
    let scratch = Scratch::new(&server.base_url);
    session_on(&scratch, TASK);

    let refused = inspect(&scratch, &[]);

    assert_eq!(refused.status.code(), Some(2));
    let said = last_error_line(&refused);
    assert!(
        said.contains("Halter needs a checkpoint to put back"),
        "{said}"
    );
    assert_eq!(server.requests().len(), 3);
}

#[test]
fn a_session_that_a_newer_halter_wrote_is_passed_over_with_a_warning() {
    let finds_nothing = [text(POINTS), text("All points hold.")];
    let mut replies = vec![text("The first is done."), text("The second is done.")];
    replies.extend(finds_nothing);
    let server = ModelServer::start(replies);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    session_on(&scratch, "Do the first thing.");
    let second = session_on(&scratch, "Do the second thing.");
    let record = scratch.sessions().join(second).join("record.jsonl");
    let lines = fs::read_to_string(&record).unwrap();
    fs::write(record, lines.replacen('\n', "\n{\"later\": true}\n", 1)).unwrap();

    let shown = inspect(&scratch, &[]);

    let said = String::from_utf8_lossy(&shown.stderr);
    assert!(said.contains("one of them may be the last: 1."), "{said}");
    printed(&shown);
    let told = server.requests()[2].body.to_string();
    assert!(told.contains("Do the first thing."), "{told}");
}

#[test]
fn no_command_of_the_inspector_sees_the_key_of_the_sessions_model() {
    let replies = [
        vec![text("Done.")],
        inspects_with("env; echo that was all", &[]),
    ];
    let server = ModelServer::start(replies.into_iter().flatten().collect());
    let scratch = Scratch::with_checkpoints(&server.base_url);
    session_on(&scratch, TASK);
    let profile = fs::read_to_string(scratch.path().join("profile.toml")).unwrap();
    let other = scratch.path().join("other.toml");
    fs::write(&other, profile.replace("EXAMPLE_API_KEY", "OTHER_API_KEY")).unwrap();
    let sessions = scratch.sessions().display().to_string();
    let mut command = scratch.halter(&["inspect", "--session-dir", &sessions]);
    command
        .args(["--sandbox", "outside", "--profile"])
        .arg(other)
        .env("OTHER_API_KEY", "made-up-other-key");

    printed(&output(command));

    let told = server.requests()[3].body.to_string();
    assert!(told.contains("that was all"), "{told}");
    assert!(!told.contains("API_KEY="), "{told}");
}

#[test]
fn what_the_session_was_granted_stays_hidden_from_the_inspectors_model() {
    let writes = json!({"command": "echo \"$DEPLOY_TOKEN\" > config", "grants": ["DEPLOY_TOKEN"]});
    let replies = vec![
        tool_call("c1", "shell", &writes),
        text("Done."),
        text(POINTS),
        text("All points hold."),
    ];
    let server = ModelServer::start(replies);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let granting = ["--hand-over", "DEPLOY_TOKEN", "--when-asked", "allow"];
    session_with(&scratch, &granting, TASK);
    let sessions = scratch.sessions().display().to_string();
    let mut command = scratch.halter(&["inspect", "--session-dir", &sessions]);
    command.args(["--sandbox", "os"]).env("DEPLOY_TOKEN", TOKEN);

    printed(&output(command));

    let told = server.requests()[3].body.to_string();
    assert!(told.contains("+[DEPLOY_TOKEN]"), "{told}");
    assert!(!told.contains(TOKEN), "{told}");
}

#[test]
fn work_in_a_folder_that_now_leads_elsewhere_is_not_tried() {
    let server = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let id = session_on(&scratch, TASK);
    let elsewhere = scratch.path().join("elsewhere");
    fs::rename(scratch.workspace(), &elsewhere).unwrap();
    symlink(&elsewhere, scratch.workspace()).unwrap();

    let refused = inspect(&scratch, &[&id]);

    assert_eq!(refused.status.code(), Some(2));
    let said = last_error_line(&refused);
    assert!(said.contains("now leads to"), "{said}");
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn an_inspection_that_was_not_done_says_so_beside_what_it_showed() {
    let server = ModelServer::start(vec![text("Done."), text(POINTS)]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    session_on(&scratch, TASK);

    let shown = inspect(&scratch, &["--max-turns", "1"]);

    let printed = String::from_utf8_lossy(&shown.stdout);
    let expected = "The inspection ended early (turn_cap), so not all of the work was tried.\n\
                    The inspector showed no fault.";
    assert!(printed.contains(expected), "{printed}");
    assert_ne!(shown.status.code(), Some(0));
}

#[test]
fn nothing_is_sent_when_no_closed_session_is_there_to_try() {
    let server = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let none = inspect(&scratch, &[]);
    assert_eq!(none.status.code(), Some(2));
    let said = last_error_line(&none);
    assert!(said.contains("no session to try is in "), "{said}");

    let id = session_on(&scratch, TASK);
    let open = lock_session(&scratch.sessions(), &id).unwrap();
    let in_use = inspect(&scratch, &[]);
    drop(open);
    assert_ne!(in_use.status.code(), Some(0));
    let said = last_error_line(&in_use);
    assert!(said.contains("is in use by another process"), "{said}");
    assert_eq!(server.requests().len(), 1);
}
