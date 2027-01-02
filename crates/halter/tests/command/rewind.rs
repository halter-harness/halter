//! `halter rewind`: goes back in a stopped session, with its files or without them, says first
//! what it would do, and undoes itself.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use halter_core::event::{EndReason, Entry, Line};
use halter_core::receipt::{FilesUntouched, RewindKind};
use halter_core::record::Record;
use serde_json::json;

use crate::checkpoints_off::{resume, run};
use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{DATES, Scratch, end_of, last_error_line, output};

/// A prompt that writes two files, and one that changes one of them, makes files in a new
/// folder, and deletes a folder of the user's.
fn two_prompts() -> Vec<Reply> {
    let command = |id: &str, command: &str| tool_call(id, "shell", &json!({"command": command}));
    vec![
        command("call_1", "echo one > kept.txt; echo one > shared.txt"),
        text("Wrote both."),
        command(
            "call_2",
            "echo two > kept.txt; echo two >> shared.txt; mkdir -p out/deep; \
             echo new > out/deep/new.txt; rm -r src",
        ),
        text("Changed them."),
        text("Carried on."),
    ]
}

/// Runs both prompts of [`two_prompts`], and then changes `shared.txt` as the user.
fn worked(server: &ModelServer, flags: &[&str]) -> Scratch {
    let scratch = Scratch::with_checkpoints(&server.base_url);
    run(&scratch, flags);
    resume(&scratch, &["Second prompt."]);
    fs::write(scratch.workspace().join("shared.txt"), "mine\n").expect("the file is written");
    scratch
}

/// Every file in the workspace with its text, by its path.
fn files(scratch: &Scratch) -> BTreeMap<String, String> {
    fn add(folder: &Path, root: &Path, files: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(folder).expect("the folder lists") {
            let path = entry.expect("the folder reads").path();
            if path.is_dir() {
                files.insert(format!("{}/", below(&path, root)), String::new());
                add(&path, root, files);
            } else {
                let text = fs::read_to_string(&path).expect("the file is text");
                files.insert(below(&path, root), text);
            }
        }
    }
    fn below(path: &Path, root: &Path) -> String {
        let path = path.strip_prefix(root).expect("it is in the workspace");
        path.display().to_string()
    }
    let root = scratch.workspace();
    let mut files = BTreeMap::new();
    add(&root, &root, &mut files);
    files
}

fn rewind(scratch: &Scratch, flags: &[&str]) -> Output {
    output(scratch.rewind(flags))
}

/// What a rewind that has to work printed.
fn rewound(scratch: &Scratch, flags: &[&str]) -> String {
    let ended = rewind(scratch, flags);
    assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
    String::from_utf8(ended.stdout).expect("the output is text")
}

/// The line just before the prompt with this number.
fn before_prompt(scratch: &Scratch, number: u32) -> String {
    let lines = scratch.lines();
    let started = lines
        .iter()
        .find(|line| matches!(line.entry, Entry::PromptStarted { prompt, .. } if prompt == number));
    let before = started.and_then(|line| line.parent);
    before.expect("a line comes before the prompt").to_string()
}

/// Cuts the session's record after its last line that is `wanted`, as when Halter was killed
/// there.
fn keep_through(scratch: &Scratch, wanted: impl Fn(&Entry) -> bool) {
    let record = scratch
        .sessions()
        .join(scratch.session_id())
        .join("record.jsonl");
    let last = scratch
        .lines()
        .into_iter()
        .rfind(|line| wanted(&line.entry));
    let kept = last.expect("the record has such a line").seq + 1;
    let kept = usize::try_from(kept).expect("the record is short");
    let whole = scratch.record();
    let cut: String = whole.split_inclusive('\n').take(kept).collect();
    fs::write(record, cut).expect("the record is written");
}

fn has(files: &BTreeMap<String, String>, path: &str) -> Option<String> {
    files.get(path).cloned()
}

/// What each row of a receipt after the files ends with, for commands that ran in the sandbox.
const SANDBOX_FOLDERS: &str = "/  is outside the workspace";

/// The same for commands that ran with no sandbox.
const NO_SANDBOX: &str = "commands ran with no sandbox, so what they reached is not known";

/// Checks that `said` is `files` and then only rows that end with `outside`.
fn assert_receipt(said: &str, files: &str, outside: &str) {
    let rest = said.strip_prefix(files);
    let rest = rest.unwrap_or_else(|| panic!("{said}\ndoes not begin with\n{files}"));
    assert!(!rest.is_empty(), "{said}");
    assert!(rest.lines().all(|row| row.ends_with(outside)), "{said}");
}

fn rewind_goes_back_and_is_undone(flags: &[&str], outside: &str) {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, flags);
    let worked = files(&scratch);
    let target = before_prompt(&scratch, 2);

    let said = rewound(&scratch, &["--to", &target]);

    assert_receipt(
        &said,
        "rewound to before prompt 2, files and conversation\n\
         restored     3 files\n\
         \x20            kept.txt          contents put back\n\
         \x20            out/deep/new.txt  removed, created since\n\
         \x20            src/dates.py      brought back\n\
         left alone   1 file changed outside Halter\n\
         \x20            shared.txt\n",
        outside,
    );
    let back = files(&scratch);
    assert_eq!(has(&back, "kept.txt").as_deref(), Some("one\n"));
    assert_eq!(has(&back, "src/dates.py").as_deref(), Some(DATES));
    assert_eq!(has(&back, "shared.txt").as_deref(), Some("mine\n"));
    assert_eq!(has(&back, "out/"), None);

    // The rewind began at the last line of the second prompt, so going back there undoes it.
    let left = scratch.lines().iter().find_map(|line| match line.entry {
        Entry::RewindStarted { .. } => line.parent,
        _ => None,
    });
    let left = left.expect("the rewind has its line").to_string();
    let listed = rewound(&scratch, &["--list"]);
    assert!(
        listed.starts_with(&format!("{left:>6}  after prompt 2")),
        "{listed}"
    );
    assert!(
        listed.contains("undoes the rewind of files and conversation"),
        "{listed}"
    );
    let said = rewound(&scratch, &["--to", &left]);
    assert_eq!(files(&scratch), worked);
    // No call ran after that line, so there is nothing to say of any.
    assert!(!said.contains(outside), "{said}");
}

#[test]
fn a_rewind_goes_back_and_can_be_undone_in_the_sandbox() {
    rewind_goes_back_and_is_undone(&[], SANDBOX_FOLDERS);
}

#[test]
fn a_rewind_goes_back_and_can_be_undone_with_no_sandbox() {
    rewind_goes_back_and_is_undone(&["--sandbox", "outside"], NO_SANDBOX);
}

#[test]
fn the_next_prompt_follows_the_line_the_session_went_back_to() {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, &["--sandbox", "outside"]);
    rewound(&scratch, &["--to", &before_prompt(&scratch, 2)]);

    resume(&scratch, &["Another way."]);

    let requests = server.finish();
    let last = requests
        .last()
        .expect("the model was called")
        .body
        .to_string();
    assert!(last.contains("Wrote both."), "{last}");
    assert!(last.contains("Another way."), "{last}");
    assert!(!last.contains("Second prompt."), "{last}");
    let told = "they could not be put back: \\\"shared.txt\\\"";
    assert!(last.contains(told), "{last}");
    let numbers: Vec<u32> = prompts(&scratch.lines());
    assert_eq!(numbers, [1, 2, 3]);
}

/// The number of each prompt in the record, in file order.
fn prompts(lines: &[Line]) -> Vec<u32> {
    let number = |line: &Line| match line.entry {
        Entry::PromptStarted { prompt, .. } => Some(prompt),
        _ => None,
    };
    lines.iter().filter_map(number).collect()
}

#[test]
fn a_preview_says_what_would_be_done_and_changes_nothing() {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, &[]);
    let (before, record) = (files(&scratch), scratch.record());

    let said = rewound(
        &scratch,
        &["--to", &before_prompt(&scratch, 2), "--preview"],
    );

    assert_receipt(
        &said,
        "rewind to before prompt 2, files and conversation\n\
         restore      3 files\n\
         \x20            kept.txt          contents will be put back\n\
         \x20            out/deep/new.txt  created since, will be removed\n\
         \x20            src/dates.py      deleted since, comes back\n\
         leave alone  1 file changed outside Halter\n\
         \x20            shared.txt\n",
        SANDBOX_FOLDERS,
    );
    assert_eq!(files(&scratch), before);
    assert_eq!(scratch.record(), record);
}

#[test]
fn a_rewind_takes_back_the_files_or_the_conversation_alone() {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, &["--sandbox", "outside"]);
    let worked = files(&scratch);
    let target = before_prompt(&scratch, 2);

    let said = rewound(&scratch, &["--to", &target, "--conversation"]);
    assert_receipt(
        &said,
        "rewound to before prompt 2, conversation only\n",
        NO_SANDBOX,
    );
    assert_eq!(files(&scratch), worked);
    assert_eq!(
        last_message(&scratch),
        "The user took this session back to this point. The conversation that came after it is \
         gone, but the files were not put back.\n\n\
         Halter changed these files after this point, and they still hold those changes: \
         \"kept.txt\", \"out/deep/new.txt\", \"shared.txt\", \"src/dates.py\"\n\n\
         1 command ran after this point with no sandbox, so what was done outside the workspace \
         isn't known.\n\n\
         Look at a file again before you rely on what this conversation says about it."
    );
    let last = scratch.lines().pop().expect("the record has lines");
    assert_eq!(last.parent.map(|line| line.to_string()), Some(target));

    // Prompt 1 is still in the conversation, and its files are not.
    let target = before_prompt(&scratch, 1);
    rewound(&scratch, &["--to", &target, "--files"]);
    let back = files(&scratch);
    assert_eq!(has(&back, "kept.txt"), None);
    assert_eq!(has(&back, "src/dates.py").as_deref(), Some(DATES));
    let last = scratch.lines().pop().expect("the record has lines");
    assert_eq!(last.parent, last.seq.checked_sub(1));
    let message = last_message(&scratch);
    assert!(
        message.contains("These files were put back: \"kept.txt\", "),
        "{message}"
    );
}

#[test]
fn the_model_is_told_nothing_when_all_is_as_the_conversation_says() {
    let command = |id: &str, command: &str| tool_call(id, "shell", &json!({"command": command}));
    let server = ModelServer::start(vec![
        text("Hello."),
        command("call_1", "echo new > new.txt"),
        text("Wrote it."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    run(&scratch, &[]);
    resume(&scratch, &["Second prompt."]);

    let said = rewound(&scratch, &["--to", &before_prompt(&scratch, 2)]);

    // The user hears of the folders in Halter's home that the command could write to.
    assert_receipt(
        &said,
        "rewound to before prompt 2, files and conversation\n\
         restored     1 file\n\
         \x20            new.txt  removed, created since\n",
        SANDBOX_FOLDERS,
    );
    let last = scratch.lines().pop().expect("the record has lines");
    assert!(
        matches!(last.entry, Entry::Rewound { message: None, .. }),
        "{last:?}"
    );
}

#[test]
fn the_model_is_told_what_no_checkpoint_holds_when_only_the_conversation_goes_back() {
    let server = ModelServer::start(two_prompts());
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let workspace = scratch.workspace();
    fs::write(workspace.join(".gitignore"), "build/\n").expect("the file is written");
    fs::create_dir(workspace.join("build")).expect("the folder is made");
    fs::write(workspace.join("build/out"), "").expect("the file is written");
    run(&scratch, &[]);
    resume(&scratch, &["Second prompt."]);

    let target = before_prompt(&scratch, 2);
    rewound(&scratch, &["--to", &target, "--conversation"]);

    let message = last_message(&scratch);
    assert!(
        message.contains("No checkpoint holds these, so they may have changed: \"build\"\n"),
        "{message}"
    );
}

#[test]
fn a_rewind_with_no_call_to_take_back_names_nothing_no_checkpoint_holds() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let workspace = scratch.workspace();
    fs::write(workspace.join(".gitignore"), "build/\n").expect("the file is written");
    fs::create_dir(workspace.join("build")).expect("the folder is made");
    fs::write(workspace.join("build/out"), "").expect("the file is written");
    run(&scratch, &[]);
    resume(&scratch, &["Second prompt."]);

    let said = rewound(&scratch, &["--to", &before_prompt(&scratch, 2)]);

    assert_eq!(said, "rewound to before prompt 2, files and conversation\n");
    let last = scratch.lines().pop().expect("the record has lines");
    assert!(
        matches!(last.entry, Entry::Rewound { message: None, .. }),
        "{last:?}"
    );
}

/// What the model is told after the last rewind.
fn last_message(scratch: &Scratch) -> String {
    let message = scratch
        .lines()
        .into_iter()
        .rev()
        .find_map(|line| match line.entry {
            Entry::Rewound { message, .. } => Some(message),
            _ => None,
        });
    let message = message.expect("the session was rewound");
    message.expect("there is something to tell")
}

#[test]
fn the_list_names_every_prompt_with_its_line() {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, &["--sandbox", "outside"]);

    let ended = rewind(&scratch, &["--list"]);

    assert_eq!(
        last_error_line(&ended),
        format!(
            "halter: session {} can go back to 2 lines",
            scratch.session_id()
        )
    );
    let listed = String::from_utf8(ended.stdout).expect("the output is text");
    let rows: Vec<&str> = listed.lines().collect();
    assert_eq!(rows.len(), 2, "{listed}");
    let second = before_prompt(&scratch, 2);
    assert!(
        rows[0].starts_with(&format!("{second:>6}  before prompt 2 ")),
        "{listed}"
    );
    assert!(rows[0].ends_with("UTC  Second prompt."), "{listed}");
    assert!(rows[1].starts_with("     0  before prompt 1 "), "{listed}");
}

#[test]
fn a_line_that_is_no_target_is_refused_and_nothing_is_written() {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, &["--sandbox", "outside"]);
    let record = scratch.record();

    let ended = rewind(&scratch, &["--to", "3"]);

    assert_eq!(ended.status.code(), Some(2));
    assert_eq!(
        last_error_line(&ended),
        "halter: line 3 is not one a rewind can go back to; --list prints those it can go back to"
    );
    assert_eq!(scratch.record(), record);
}

#[test]
fn a_session_from_an_older_record_format_is_not_rewound() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    run(&scratch, &["--no-checkpoints"]);
    let record = scratch
        .sessions()
        .join(scratch.session_id())
        .join("record.jsonl");
    let older = scratch
        .record()
        .replacen(r#""schema_version":3"#, r#""schema_version":2"#, 1)
        .replacen(r#","checkpoints":{"status":"off","reason":"flag"}"#, "", 1);
    fs::write(&record, older).expect("the record is written");

    for flags in [["--list"].as_slice(), &["--to", "0"]] {
        let ended = rewind(&scratch, flags);
        assert_eq!(ended.status.code(), Some(2));
        assert_eq!(
            last_error_line(&ended),
            "halter: an older Halter started this session, and such a session can't be rewound"
        );
    }
}

#[test]
fn without_checkpoints_only_the_conversation_goes_back() {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, &["--sandbox", "outside"]);
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::write(&policy, "[checkpoints]\nenabled = false\n").expect("the policy is written");
    let worked = files(&scratch);
    let target = before_prompt(&scratch, 2);

    let ended = rewind(&scratch, &["--to", &target, "--files"]);
    assert_eq!(ended.status.code(), Some(2));
    assert_eq!(
        last_error_line(&ended),
        "halter: the files can't be restored: the session takes no checkpoints; --conversation \
         takes back the conversation alone"
    );
    let said = rewound(&scratch, &["--to", &target]);

    assert_receipt(
        &said,
        "rewound to before prompt 2, files and conversation\n\
         files        no file was touched: the session takes no checkpoints\n",
        NO_SANDBOX,
    );
    let message = last_message(&scratch);
    assert!(
        message.contains("1 call ran after this point without a checkpoint, so"),
        "{message}"
    );
    assert_eq!(files(&scratch), worked);
    let kinds: Vec<RewindKind> = scratch
        .lines()
        .iter()
        .filter_map(|line| match line.entry {
            Entry::Rewound { kind, .. } => Some(kind),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, [RewindKind::FilesAndConversation]);
}

#[test]
fn a_store_that_lost_a_snapshot_leaves_every_file_alone() {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, &["--sandbox", "outside"]);
    fs::remove_dir_all(scratch.path().join("home/.halter/checkpoints")).expect("it is removed");
    let worked = files(&scratch);

    let ended = rewind(&scratch, &["--to", &before_prompt(&scratch, 2)]);

    assert_eq!(ended.status.code(), Some(2));
    assert_eq!(
        last_error_line(&ended),
        "halter: the files can't be restored: the checkpoint store no longer has the snapshots; \
         --conversation takes back the conversation alone"
    );
    assert_eq!(files(&scratch), worked);
}

#[test]
fn a_cut_off_rewind_that_cannot_be_finished_says_so_and_can_be_undone() {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, &["--sandbox", "outside"]);
    rewound(&scratch, &["--to", &before_prompt(&scratch, 2)]);
    keep_through(&scratch, |entry| {
        matches!(entry, Entry::RewindStarted { .. })
    });
    fs::remove_dir_all(scratch.path().join("home/.halter/checkpoints")).expect("it is removed");

    resume(&scratch, &["Go on."]);

    let lines = scratch.lines();
    let finished = lines.iter().find_map(|line| match &line.entry {
        Entry::Rewound {
            receipt,
            workspace_after,
            ..
        } => Some((receipt, workspace_after)),
        _ => None,
    });
    let (receipt, workspace_after) = finished.expect("the rewind was finished");
    assert_eq!(receipt.files_unfinished, Some(FilesUntouched::SnapshotGone));
    assert_eq!(receipt.files_untouched, None);
    assert!(workspace_after.is_some());
    let message = last_message(&scratch);
    assert!(message.contains("could not finish"), "{message}");
}

#[test]
fn a_preview_leaves_alone_what_a_command_changed_before_it_was_cut_off_unless_asked() {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, &[]);
    let target = before_prompt(&scratch, 2);
    keep_through(&scratch, |entry| {
        matches!(entry, Entry::ToolCallStarted { .. })
    });

    let cut_off = "changed while a command was cut off (--include-interrupted puts them back)";
    let said = rewound(&scratch, &["--to", &target, "--preview"]);
    assert!(said.contains(&format!("4 files {cut_off}")), "{said}");
    let flags = ["--to", &target, "--preview", "--include-interrupted"];
    let said = rewound(&scratch, &flags);
    assert!(!said.contains(cut_off), "{said}");
    assert!(
        said.contains("kept.txt          contents will be put back"),
        "{said}"
    );
}

#[test]
fn a_preview_leaves_alone_what_changed_while_a_job_ran_unless_asked() {
    let server = ModelServer::start(two_prompts());
    let scratch = worked(&server, &[]);
    let after_the_commands = scratch
        .lines()
        .into_iter()
        .rev()
        .find_map(|line| match line.entry {
            Entry::ToolCallFinished {
                workspace_after, ..
            } => workspace_after,
            _ => None,
        });
    let job = Entry::JobStarted {
        job: 1,
        call_id: "call_3".to_owned(),
        command: "npm run dev".to_owned(),
        ports: Vec::new(),
        output_file: "outputs/job-1.txt".to_owned(),
        workspace_before: after_the_commands,
    };
    let opened = Record::open(&scratch.sessions(), &scratch.session_id());
    let mut record = opened.expect("the record reads").record;
    let at = scratch.lines().last().expect("the record has lines").ts;
    record.append(at, job).expect("the record is written");
    drop(record);
    let target = before_prompt(&scratch, 2);

    let beside = "changed while job 1 ran (--with-job-changes puts them back)";
    let said = rewound(&scratch, &["--to", &target, "--preview"]);
    assert!(said.contains(&format!("1 file {beside}")), "{said}");
    let flags = ["--to", &target, "--preview", "--with-job-changes"];
    let said = rewound(&scratch, &flags);
    assert!(!said.contains(beside), "{said}");
    assert!(
        said.contains("contents will be put back, job 1 ran while it changed"),
        "{said}"
    );
    let flags = ["--to", &target, "--conversation", "--with-job-changes"];
    assert_eq!(rewind(&scratch, &flags).status.code(), Some(2));
}

#[test]
fn a_prompt_that_waits_for_a_decision_ends_before_the_session_goes_back() {
    let server = ModelServer::start(vec![
        text("Hello."),
        tool_call(
            "call_1",
            "shell",
            &json!({"command": "git push --force origin main"}),
        ),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    run(&scratch, &["--sandbox", "outside"]);
    let waiting = output(scratch.resume(&["Push it."]));
    assert_eq!(
        waiting.status.code(),
        Some(5),
        "{}",
        last_error_line(&waiting)
    );

    rewound(&scratch, &["--to", &before_prompt(&scratch, 2)]);

    let mut lines = scratch.lines();
    let last = lines.pop().expect("the record has lines");
    assert!(matches!(last.entry, Entry::Rewound { .. }), "{last:?}");
    lines.pop();
    assert_eq!(end_of(&lines), EndReason::Cancelled);
}

#[test]
fn a_granted_credential_in_a_file_name_is_hidden_in_what_a_rewind_says() {
    // A path is shown with the backslash escaped, so the name is not the value's own text.
    const TOKEN: &str = "made-up\\ci-token-0123456789";
    const END: &str = "ci-token-0123456789";
    let input = json!({"command": "echo new > \"$CI_TOKEN.txt\"", "grants": ["CI_TOKEN"]});
    let server = ModelServer::start(vec![tool_call("call_1", "shell", &input), text("Done.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let flags = ["--hand-over", "CI_TOKEN", "--when-asked", "allow"];
    let with_token = |mut command: Command| {
        command.env("CI_TOKEN", TOKEN);
        let ended = output(command);
        assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
        String::from_utf8(ended.stdout).expect("the output is text")
    };
    with_token(scratch.run("First prompt.", &flags));
    let made = scratch.workspace().join(format!("{TOKEN}.txt"));
    assert!(made.exists());
    let to = before_prompt(&scratch, 1);
    let rewind =
        |to: &str, flags: &[&str]| with_token(scratch.rewind(&[&["--to", to], flags].concat()));

    let previewed = rewind(&to, &["--preview"]);
    let kept = rewind(&to, &["--conversation"]);
    let told = last_message(&scratch);
    let left = scratch.lines().iter().find_map(|line| match line.entry {
        Entry::RewindStarted { .. } => line.parent,
        _ => None,
    });
    let left = left.expect("the rewind has its line").to_string();
    rewind(&left, &[]);
    let done = rewind(&to, &[]);

    assert!(!made.exists());
    let hidden = "[CI_TOKEN].txt";
    assert!(previewed.contains(hidden), "{previewed}");
    assert!(told.contains(hidden), "{told}");
    assert!(done.contains(hidden), "{done}");
    for said in [&previewed, &kept, &done, &scratch.record()] {
        assert!(!said.contains(END), "{said}");
    }
}

#[test]
fn a_credential_that_could_not_be_granted_now_stops_no_rewind() {
    let server = ModelServer::start(two_prompts());
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let with_token = |mut command: Command, value: &str| {
        command.env("CI_TOKEN", value);
        let ended = output(command);
        assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
    };
    let flags = ["--hand-over", "CI_TOKEN", "--when-asked", "allow"];
    with_token(scratch.run("First prompt.", &flags), "made-up-token-1");
    let to = before_prompt(&scratch, 1);
    for value in [None, Some("short-1"), Some("not-short")] {
        let mut preview = scratch.rewind(&["--to", &to, "--preview"]);
        preview.envs(value.map(|value| ("CI_TOKEN", value)));
        let said = String::from_utf8(output(preview).stderr).expect("the output is text");
        let warned = said.contains("warning: CI_TOKEN was granted to this session");
        assert_eq!(warned, value != Some("not-short"), "{said}");
    }
    for flags in [&["--preview"][..], &[]] {
        let rewind = scratch.rewind(&[&["--to", &to], flags].concat());
        with_token(rewind, "two\nlines-of-it");
    }
}

#[test]
fn what_the_store_can_no_longer_tell_is_told_as_not_known() {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "true"})),
        text("Done."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    run(&scratch, &[]);
    fs::remove_dir_all(scratch.path().join("home/.halter/checkpoints"))
        .expect("the store is removed");

    // A new store within the same second would otherwise hold a snapshot with the same id.
    fs::write(scratch.path().join("workspace/later.txt"), "").expect("the workspace is writable");

    rewound(
        &scratch,
        &["--to", &before_prompt(&scratch, 1), "--conversation"],
    );

    let message = last_message(&scratch);
    assert!(message.contains("files in ignored folders"), "{message}");
    // The one call had a checkpoint on both sides, and the two are the same.
    assert!(!message.contains("without a checkpoint"), "{message}");
}

#[test]
fn what_the_store_can_no_longer_tell_is_not_told_when_no_call_ran() {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "true"})),
        text("Done."),
        text("Hello."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    run(&scratch, &[]);
    resume(&scratch, &["Second prompt."]);
    // Its snapshots are the only ones after the second prompt.
    let to = before_prompt(&scratch, 1);
    let second = before_prompt(&scratch, 2);
    rewound(&scratch, &["--to", &to, "--files"]);
    fs::remove_dir_all(scratch.path().join("home/.halter/checkpoints"))
        .expect("the store is removed");

    rewound(&scratch, &["--to", &second, "--conversation"]);

    let last = scratch.lines().pop().expect("the record has lines");
    assert!(
        matches!(last.entry, Entry::Rewound { message: None, .. }),
        "{last:?}"
    );
}
