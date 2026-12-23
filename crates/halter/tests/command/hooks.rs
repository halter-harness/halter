//! `halter hooks` on a pseudo-terminal, and sessions whose calls go through the scripts it
//! approved.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use halter_core::event::{Entry, ToolStatus};
use halter_core::extensions::HookEnding;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::json;

use crate::dialog::Dialog;
use crate::mcp_review::wait_until;
use crate::mcp_servers::write_script;
use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::{Scratch, finish, last_error_line, output, statuses};

/// A guard that refuses each command with `deploy` in it.
const GUARD: &str = r#"#!/bin/bash
read -r call
[[ $call != *deploy* ]] || { echo "ask Kim before you deploy" >&2; exit 2; }
"#;

pub(crate) fn script(scratch: &Scratch) -> PathBuf {
    scratch.path().join("home/hooks/guard.sh")
}

/// The policy's table of a hook that runs `program` before each call to one of `tools`.
pub(crate) fn table(program: &Path, tools: &[&str]) -> String {
    table_at("before_call", program, tools)
}

/// The same for one that runs after each call.
pub(crate) fn table_after(program: &Path, tools: &[&str]) -> String {
    table_at("after_call", program, tools)
}

fn table_at(when: &str, program: &Path, tools: &[&str]) -> String {
    format!(
        "[[hooks]]\nwhen = {when:?}\ntools = {tools:?}\ncommand = [{:?}]\n",
        program.display().to_string()
    )
}

/// Makes `tables` the policy, with checkpoints off.
pub(crate) fn write_policy(scratch: &Scratch, tables: &str) {
    let policy = format!("[checkpoints]\nenabled = false\n{tables}");
    fs::write(scratch.path().join("home/.halter/policy.toml"), policy).unwrap();
}

/// A folder whose policy has the guard, which nobody has approved yet.
pub(crate) fn with_guard(base_url: &str) -> Scratch {
    let scratch = Scratch::on_disk(base_url);
    for folder in [".halter", "hooks"] {
        fs::create_dir_all(scratch.path().join("home").join(folder)).unwrap();
    }
    write_script(&script(&scratch), GUARD);
    write_policy(&scratch, &table(&script(&scratch), &["shell"]));
    scratch
}

fn look(scratch: &Scratch) -> Dialog {
    Dialog::start(scratch.halter(&["hooks"]))
}

/// Says yes to the only hook of the policy.
pub(crate) fn approve(scratch: &Scratch) {
    approve_all(scratch, 1);
}

/// Says yes to each of the policy's hooks, of which there are so many.
pub(crate) fn approve_all(scratch: &Scratch, count: usize) {
    let mut dialog = look(scratch);
    dialog.page();
    for _ in 1..count {
        dialog.answer("y");
    }
    let (status, end) = dialog.end_with("y");
    let approved = format!("halter: approved {count} of {count} hooks");
    assert!(end.contains(&approved), "{end}");
    assert_eq!(status, 0);
}

/// The list on a pipe, where nothing is asked, and the last line beside it.
fn list(scratch: &Scratch) -> (String, String) {
    let listed = output(scratch.halter(&["hooks"]));
    assert_eq!(listed.status.code(), Some(0), "{listed:?}");
    let last = last_error_line(&listed);
    (String::from_utf8(listed.stdout).unwrap(), last)
}

pub(crate) fn run(scratch: &Scratch) -> Output {
    output(scratch.run("Deploy it.", &["--sandbox", "os"]))
}

pub(crate) fn calls_shell(id: &str, command: &str) -> crate::model_server::Reply {
    tool_call(id, "shell", &json!({ "command": command }))
}

/// Checks that no session starts, and returns why not.
pub(crate) fn why_no_session_starts(scratch: &Scratch) -> String {
    let ended = run(scratch);
    assert_eq!(ended.status.code(), Some(2), "{ended:?}");
    assert!(!scratch.sessions().exists() || fs::read_dir(scratch.sessions()).unwrap().count() == 0);
    last_error_line(&ended)
}

#[test]
fn a_script_is_shown_before_the_yes_and_then_stops_the_calls_it_refuses() {
    let server = ModelServer::start(vec![
        calls_shell("call_1", "echo deploy"),
        calls_shell("call_2", "echo tested"),
        text("Done."),
    ]);
    let scratch = with_guard(&server.base_url);
    let path = script(&scratch).display().to_string();

    let mut dialog = look(&scratch);
    let page = dialog.page();
    for wanted in [
        "State         not approved\n",
        "When          before a call\nTools         shell\nProjects      all\n",
        "Time limit    10 s\nWorkspace     read\nNetwork       none\n",
        "  read -r call\n",
        "y   approve this hook\n",
    ] {
        assert!(page.contains(wanted), "{wanted}: {page}");
    }
    let not_approved = format!("{path} is a hook that you have not approved");
    assert!(says(&page, &not_approved), "{page}");
    // The system's own bash is no part of what the yes covers.
    assert!(says(&page, "Files 1 file, "), "{page}");
    let (status, _) = dialog.end_with("y");
    assert_eq!(status, 0);
    let ended = run(&scratch);

    assert_eq!(ended.status.code(), Some(0), "{ended:?}");
    let lines = scratch.lines();
    assert_eq!(
        statuses(&lines),
        [ToolStatus::RefusedByBoundary, ToolStatus::Completed]
    );
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is {:?}", lines[0]);
    };
    let hooks = &manifest.extensions.as_ref().unwrap().hooks;
    assert_eq!(hooks[0].command, [path.as_str()]);
    let requests = server.finish();
    let read = requests[1].body["messages"].to_string();
    assert!(read.contains("ask Kim before you deploy"), "{read}");
}

#[test]
fn enter_alone_approves_nothing_and_no_session_starts_without_its_hook() {
    let scratch = with_guard("http://127.0.0.1:9");
    let mut dialog = look(&scratch);
    dialog.page();

    let (status, end) = dialog.end_with("");

    assert!(end.contains("halter: approved 0 of 1 hooks"), "{end}");
    assert_eq!(status, 0);
    assert!(!scratch.path().join("home/.halter/pins.json").exists());
    let why = why_no_session_starts(&scratch);
    for wanted in [
        "guard.sh can't run: you have not approved it.",
        "Look at it with `halter hooks`, or set `enabled = false`",
    ] {
        assert!(why.contains(wanted), "{why}");
    }
}

#[test]
fn a_script_that_changed_stops_new_sessions_until_a_new_yes() {
    let scratch = with_guard("http://127.0.0.1:9");
    approve(&scratch);
    let (listed, last) = list(&scratch);
    assert!(listed.contains("State         approved on "), "{listed}");
    assert_eq!(last, "halter: 1 of 1 can run");
    write_script(&script(&scratch), "#!/bin/bash\nexit 0\n");

    let why = why_no_session_starts(&scratch);

    assert!(
        why.contains("guard.sh has changed since you approved it"),
        "{why}"
    );
    let (listed, last) = list(&scratch);
    assert!(
        says(&listed, "changed since you approved it on "),
        "{listed}"
    );
    let line = "halter: 0 of 1 can run, and no session starts while one of its hooks can't";
    assert_eq!(last, line);
    let page = look(&scratch).page();
    let wanted = format!("- the file {} has changed", script(&scratch).display());
    assert!(says(&page, &wanted), "{page}");
    approve(&scratch);
    assert_eq!(list(&scratch).1, "halter: 1 of 1 can run");
}

#[test]
fn a_script_that_breaks_refuses_the_call_and_the_session_goes_on() {
    let server = ModelServer::start(vec![calls_shell("call_1", "echo tested"), text("Done.")]);
    let scratch = with_guard(&server.base_url);
    write_script(
        &script(&scratch),
        "#!/bin/bash\nread -r call; kill -SEGV $$\n",
    );
    approve(&scratch);

    let ended = run(&scratch);

    assert_eq!(ended.status.code(), Some(0), "{ended:?}");
    let lines = scratch.lines();
    assert_eq!(statuses(&lines), [ToolStatus::RefusedByBoundary]);
    let endings: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::HookFinished { ending, .. } => Some(ending.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(endings, [HookEnding::Signalled { signal: 11 }]);
}

#[test]
fn a_hook_that_commands_could_change_can_not_be_approved() {
    let scratch = with_guard("http://127.0.0.1:9");
    let inside = scratch.workspace().join("guard.sh");
    write_script(&inside, GUARD);
    let project = format!(
        "[[project]]\npath = {:?}\nhooks = [{{ when = \"before_call\", tools = [\"edit\"], command = [{:?}] }}]\n",
        scratch.workspace().display().to_string(),
        inside.display().to_string()
    );
    write_policy(&scratch, &project);

    let (status, seen) = look(&scratch).end();

    assert_eq!(status, 0);
    let wanted = "where the commands of a session could change it. Move it outside your projects";
    for wanted in ["can't run: ", wanted] {
        assert!(says(&seen, wanted), "{seen}");
    }
    assert!(why_no_session_starts(&scratch).contains("you have not approved it"));
}

#[test]
fn a_hook_that_is_switched_off_does_not_run() {
    let server = ModelServer::start(vec![calls_shell("call_1", "echo deploy"), text("Done.")]);
    let scratch = with_guard(&server.base_url);
    let off = table(&script(&scratch), &["shell"]) + "enabled = false\n";
    write_policy(&scratch, &off);

    assert_eq!(run(&scratch).status.code(), Some(0));

    assert_eq!(statuses(&scratch.lines()), [ToolStatus::Completed]);
    let (listed, last) = list(&scratch);
    assert!(says(&listed, "switched off in the policy file"), "{listed}");
    assert_eq!(last, "halter: 0 of 0 can run");
}

#[test]
fn only_a_hook_that_is_on_needs_approvals_that_can_be_read() {
    let server = ModelServer::start(vec![text("Done.")]);
    let scratch = with_guard(&server.base_url);
    fs::write(scratch.path().join("home/.halter/pins.json"), "{").unwrap();
    let why = why_no_session_starts(&scratch);
    assert!(why.contains("the approvals in "), "{why}");
    let off = table(&script(&scratch), &["shell"]) + "enabled = false\n";
    write_policy(&scratch, &off);

    let ended = run(&scratch);

    assert_eq!(ended.status.code(), Some(0), "{ended:?}");
}

#[test]
fn without_a_hook_there_is_nothing_to_list() {
    let scratch = with_guard("http://127.0.0.1:9");
    write_policy(&scratch, "");
    let (listed, last) = list(&scratch);
    assert_eq!(listed, "");
    assert!(last.starts_with("halter: no hook is set up in /"), "{last}");
}

/// Whether a page says `wanted`. Spaces and line breaks don't count, since a page breaks a long
/// path anywhere, and the words around it with it.
fn says(page: &str, wanted: &str) -> bool {
    let unspaced = |text: &str| text.split_whitespace().collect::<String>();
    unspaced(page).contains(&unspaced(wanted))
}

/// `command` with `folders` before the others in its `PATH`.
fn with_path(mut command: Command, folders: &[&Path]) -> Command {
    let path = std::env::var_os("PATH").unwrap();
    let folders = folders.iter().map(|folder| folder.to_path_buf());
    let path = std::env::join_paths(folders.chain(std::env::split_paths(&path)));
    command.env("PATH", path.unwrap());
    command
}

#[test]
fn a_hook_runs_with_the_same_interpreter_whichever_environment_is_active() {
    let server = ModelServer::start(vec![calls_shell("call_1", "echo tested"), text("Done.")]);
    let scratch = with_guard(&server.base_url);
    let guard = GUARD.replace("#!/bin/bash", "#!/usr/bin/env snake");
    write_script(&script(&scratch), &guard);
    let environment = scratch.workspace().join(".venv");
    let tools = scratch.workspace().join("tools");
    let programs = scratch.path().join("home/programs");
    for folder in [&environment.join("bin"), &tools, &programs] {
        fs::create_dir_all(folder).unwrap();
        let snake = "#!/bin/bash\nexec /bin/bash \"$@\"\n";
        write_script(&folder.join("snake"), snake);
    }
    fs::write(environment.join("pyvenv.cfg"), "").unwrap();
    let active = environment.join("bin");
    let session = |folders: &[&Path]| {
        let command = scratch.run("Deploy it.", &["--sandbox", "os"]);
        output(with_path(command, folders))
    };

    let review = with_path(scratch.halter(&["hooks"]), &[&active, &programs]);
    let mut dialog = Dialog::start(review);
    let page = dialog.page();
    assert!(says(&page, "home/programs/snake"), "{page}");
    dialog.end_with("y");
    assert_eq!(session(&[&active, &programs]).status.code(), Some(0));
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::Completed]);

    // A review can't know that the commands of this session write there.
    let mut dialog = Dialog::start(with_path(scratch.halter(&["hooks"]), &[&tools, &programs]));
    dialog.page();
    dialog.end_with("y");
    let ended = session(&[&tools, &programs]);
    assert_eq!(ended.status.code(), Some(2), "{ended:?}");
    let why = last_error_line(&ended);
    for wanted in [
        "Hooks here don't use /",
        "/tools, which is in your PATH",
        "by its whole path",
    ] {
        assert!(why.contains(wanted), "{why}");
    }
}

#[test]
fn a_script_that_may_not_be_started_is_told_of_with_the_cure() {
    let scratch = with_guard("http://127.0.0.1:9");
    let program = script(&scratch);
    let forbid = || fs::set_permissions(&program, fs::Permissions::from_mode(0o644)).unwrap();
    let cure = format!("may not be started. Run `chmod +x {}`", program.display());
    forbid();
    let (listed, _) = list(&scratch);
    assert!(says(&listed, &cure), "{listed}");

    write_script(&program, GUARD);
    approve(&scratch);
    forbid();
    let why = why_no_session_starts(&scratch);
    assert!(why.contains(&cure), "{why}");
}

/// A Python in the home folder that also loads modules from a folder of the workspace. Returns
/// the program and that folder.
pub(crate) fn python_with_project_modules(scratch: &Scratch) -> (PathBuf, PathBuf) {
    let python = scratch.path().join("home/python");
    let packages = python.join("lib/python3.13/site-packages");
    for folder in [&python.join("bin"), &packages] {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(python.join("lib/python3.13/os.py"), "").unwrap();
    let program = python.join("bin/python3.13");
    write_script(&program, "#!/bin/bash\n");
    let source = scratch.workspace().join("src");
    fs::write(packages.join("shop.pth"), source.display().to_string()).unwrap();
    (program, source)
}

#[test]
fn a_guard_whose_python_loads_modules_from_a_project_is_refused() {
    let scratch = with_guard("http://127.0.0.1:9");
    let (python, source) = python_with_project_modules(&scratch);
    let start = format!("#!{}\n", python.display());
    write_script(&script(&scratch), &start);
    approve(&scratch);

    let why = why_no_session_starts(&scratch);

    let wanted = format!(
        "its Python also loads modules from {}, as ",
        source.display()
    );
    assert!(why.contains(&wanted), "{why}");
    // A review knows of the projects that have a table.
    let project = format!("[[project]]\npath = {:?}\n", scratch.workspace());
    let policy = table(&script(&scratch), &["shell"]) + &project;
    write_policy(&scratch, &policy);
    let (listed, last) = list(&scratch);
    assert!(says(&listed, &wanted), "{listed}");
    assert!(last.starts_with("halter: 0 of 1 can run"), "{last}");
}

/// A folder with a hook that puts the project's notes in capitals after each edit and command.
/// Checkpoints are on, and the project is no Git repository.
fn with_formatter(base_url: &str, script_end: &str) -> Scratch {
    let scratch = Scratch::on_disk(base_url);
    for folder in [".halter", "hooks"] {
        fs::create_dir_all(scratch.path().join("home").join(folder)).unwrap();
    }
    let format = format!(
        "#!/bin/bash\nread -r call\ncd {:?} || exit 1\n\
         [[ $call == *'\"status\":\"completed\"'* ]] || exit 1\n\
         tr a-z A-Z < notes.txt > \"$TMPDIR/new\" && cat \"$TMPDIR/new\" > notes.txt\n{script_end}\n",
        scratch.workspace().display().to_string()
    );
    write_script(&script(&scratch), &format);
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::write(policy, table_after(&script(&scratch), &["shell", "edit"])).unwrap();
    fs::write(scratch.workspace().join("notes.txt"), "Milk.\n").unwrap();
    approve(&scratch);
    scratch
}

/// A session that adds a line to the notes with an edit and then one with a command.
fn adds_two_notes() -> Vec<crate::model_server::Reply> {
    let edit = json!({"path": "notes.txt", "old_text": "Milk.\n", "new_text": "Milk.\nEggs.\n"});
    vec![
        tool_call("call_1", "edit", &edit),
        calls_shell("call_2", "cat notes.txt; echo Salt. >> notes.txt"),
        text("Done."),
    ]
}

fn notes(scratch: &Scratch) -> String {
    fs::read_to_string(scratch.workspace().join("notes.txt")).unwrap()
}

#[test]
fn a_hook_after_a_call_changes_files_and_a_rewind_takes_that_back() {
    let mut replies = adds_two_notes();
    replies.insert(0, text("Hello."));
    let server = ModelServer::start(replies);
    let scratch = with_formatter(&server.base_url, "echo 'Formatted notes.txt.'");
    let ended = output(scratch.run("Say hello.", &["--sandbox", "os"]));
    assert_eq!(ended.status.code(), Some(0), "{ended:?}");

    let ended = output(scratch.resume(&["Add two notes."]));

    assert_eq!(ended.status.code(), Some(0), "{ended:?}");
    assert_eq!(notes(&scratch), "MILK.\nEGGS.\nSALT.\n");
    let lines = scratch.lines();
    assert_eq!(
        statuses(&lines),
        [ToolStatus::Completed, ToolStatus::Completed]
    );
    let requests = server.finish();
    let read = requests[3].body["messages"].to_string();
    assert_eq!(read.matches("Formatted notes.txt.").count(), 2, "{read}");
    // The command ran on what the hook had made of the edit.
    assert!(read.contains("MILK.\\nEGGS.\\n"), "{read}");

    let second = lines
        .iter()
        .rfind(|line| matches!(line.entry, Entry::PromptStarted { .. }));
    let before_it = (second.unwrap().seq - 1).to_string();
    let back = output(scratch.rewind(&["--to", &before_it]));

    assert_eq!(back.status.code(), Some(0), "{back:?}");
    assert_eq!(notes(&scratch), "Milk.\n");
}

#[test]
fn a_hook_after_a_call_that_breaks_is_told_of_and_the_work_goes_on() {
    let server = ModelServer::start(adds_two_notes());
    let scratch = with_formatter(&server.base_url, "echo 'no such rule' >&2; exit 3");

    let ended = run(&scratch);

    assert_eq!(ended.status.code(), Some(0), "{ended:?}");
    let read = server.finish()[2].body["messages"].to_string();
    let failed = "failed: it ended with exit status 3. The call itself ended as said above.";
    assert_eq!(read.matches(failed).count(), 2, "{read}");
    assert_eq!(
        read.matches("It wrote:\\nno such rule").count(),
        2,
        "{read}"
    );
}

/// Leaves the record as it is when Halter is killed after the first line that is `last`.
fn kill_after(scratch: &Scratch, last: impl Fn(&Entry) -> bool) {
    let lines = scratch.lines();
    let last = lines.iter().position(|line| last(&line.entry)).unwrap();
    let record = scratch.record();
    let left: String = record.split_inclusive('\n').take(last + 1).collect();
    let path = scratch.sessions().join(scratch.session_id());
    fs::write(path.join("record.jsonl"), left).unwrap();
}

#[test]
fn an_edit_that_its_hook_took_back_is_not_made_again_after_a_kill() {
    let edit = json!({"path": "notes.txt", "old_text": "Milk.\n", "new_text": "Milk.\nEggs.\n"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "edit", &edit),
        text("Done."),
        text("Then I leave it."),
    ]);
    let scratch = with_formatter(&server.base_url, "echo Milk. > notes.txt");
    assert_eq!(run(&scratch).status.code(), Some(0));
    assert_eq!(notes(&scratch), "Milk.\n");
    kill_after(&scratch, |entry| {
        matches!(entry, Entry::HookFinished { .. })
    });

    let ended = output(scratch.resume(&[]));

    assert_eq!(ended.status.code(), Some(0), "{ended:?}");
    assert_eq!(notes(&scratch), "Milk.\n");
    let lines = scratch.lines();
    assert_eq!(statuses(&lines), [ToolStatus::Unknown]);
    let hooks = lines
        .iter()
        .filter(|line| matches!(line.entry, Entry::HookFinished { .. }));
    assert_eq!(hooks.count(), 1);
    let read = server.finish()[2].body["messages"].to_string();
    assert!(
        read.contains("A hook of the user's that ran after the edit may have undone it"),
        "{read}"
    );
}

#[test]
fn ctrl_c_during_the_hook_of_an_edit_made_on_the_resume_ends_the_prompt() {
    let edit = json!({"path": "notes.txt", "old_text": "Milk.\n", "new_text": "Milk.\nEggs.\n"});
    let edits = tool_call("call_1", "edit", &edit);
    let server = ModelServer::start(vec![edits, text("Done."), text("Never asked.")]);
    let waits = "[ ! -e wait ] || { touch begun; exec sleep 30; }";
    let scratch = with_formatter(&server.base_url, waits);
    assert_eq!(run(&scratch).status.code(), Some(0));
    kill_after(&scratch, |entry| {
        matches!(entry, Entry::ToolCallStarted { .. })
    });
    fs::write(scratch.workspace().join("notes.txt"), "Milk.\n").unwrap();
    fs::write(scratch.workspace().join("wait"), "").unwrap();

    let mut resumed = scratch.resume(&[]);
    resumed.stdout(Stdio::piped()).stderr(Stdio::piped());
    let resumed = resumed.spawn().unwrap();
    let begun = scratch.workspace().join("begun");
    wait_until("the hook runs", || begun.exists());
    kill(Pid::from_raw(resumed.id().cast_signed()), Signal::SIGINT).unwrap();
    let ended = finish(resumed);

    assert_eq!(ended.status.code(), Some(130), "{ended:?}");
    assert_eq!(notes(&scratch), "MILK.\nEGGS.\n");
    assert_eq!(last_error_line(&ended), "halter: prompt ended: cancelled");
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::Completed]);
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn no_hook_runs_after_an_edit_that_could_not_be_made() {
    let edit = json!({"path": ".git/hooks/pre-commit", "old_text": "", "new_text": "exit 0\n"});
    let server = ModelServer::start(vec![tool_call("call_1", "edit", &edit), text("Done.")]);
    let scratch = with_formatter(&server.base_url, "");
    let mut git = Command::new("git");
    git.args(["init", "--quiet"])
        .current_dir(scratch.workspace());
    assert!(output(git).status.success());

    let ended = run(&scratch);

    assert_eq!(ended.status.code(), Some(0), "{ended:?}");
    let lines = scratch.lines();
    assert_eq!(statuses(&lines), [ToolStatus::Failed]);
    let of_type = |wanted: fn(&Entry) -> bool| lines.iter().any(|line| wanted(&line.entry));
    assert!(of_type(|entry| matches!(
        entry,
        Entry::ToolCallStarted { .. }
    )));
    assert!(!of_type(|entry| matches!(
        entry,
        Entry::HookFinished { .. }
    )));
    assert_eq!(notes(&scratch), "Milk.\n");
    server.finish();
}

#[test]
fn each_script_that_a_command_names_is_shown_once() {
    let scratch = with_guard("http://127.0.0.1:9");
    let guard = script(&scratch).display().to_string();
    let rules = scratch.path().join("home/hooks/rules.sh");
    write_script(&rules, "echo 'the rules'\n");
    let command = [&guard, &rules.display().to_string(), &guard];
    let table =
        format!("[[hooks]]\nwhen = \"before_call\"\ntools = [\"shell\"]\ncommand = {command:?}\n");
    write_policy(&scratch, &table);

    let mut dialog = look(&scratch);
    let page = dialog.page();

    assert_eq!(page.matches("read -r call").count(), 1, "{page}");
    assert_eq!(page.matches("echo 'the rules'").count(), 1, "{page}");
    dialog.end_with("n");
}
