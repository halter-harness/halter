//! Checks what a session says it has changed in its workspace, from the snapshots of a real store.

use std::ffi::OsString;
use std::fs;

use halter_core::advisor::{ASK_ADVISOR, advisor_tool};
use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::store_folder::make_store_folder;
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, Line};
use halter_core::helper::SharedModel;
use halter_core::model::{Block, Message, ModelFailure, ModelReply, StopReason};
use halter_core::policy::{CheckpointSettings, Policy};
use halter_core::receipt::{
    FilesUntouched, LeftAlonePath, LeftAloneReason, NotTracked, RewindKind,
};
use halter_core::resume::{StoppedSession, reopen};
use halter_core::rewind::RewindTo;
use halter_core::rewind::differences::{FileContents, FileDifference, HeldFile};
use halter_core::rewind::session_changes::{SessionChanges, recorded_changes};
use halter_core::rewind_plan::Include;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, OpenSessionHandle, open};
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use crate::failed_snapshot::{TOKEN, failing_store, hanging_store, hidden_failure};
use crate::host_question::{SESSION, Scratch, clock, done, prompt_end, reply, resume_setup, send};
use crate::store::halter;
use crate::support::within_3_seconds;

/// A store of its own for the workspace of `scratch`.
pub(crate) async fn real_store(scratch: &Scratch, clock: &ManualClock) -> CheckpointStore {
    let store = scratch.0.join("store");
    make_store_folder(&store).expect("the scratch folder is writable");
    let paths = StorePaths {
        git: find_git().expect("git is installed"),
        store,
        workspace: scratch.0.join("work"),
    };
    let jobs = StoreJobs::new(StorePlace::Outside(halter().to_owned()), paths);
    let settings = CheckpointSettings::default();
    let store = CheckpointStore::open(
        jobs,
        "work-1".to_owned(),
        "program-1".to_owned(),
        &settings,
        clock,
    )
    .await;
    store.expect("the store opens")
}

/// A session with `checkpoints` whose prompts run one of `commands` each.
fn opened(scratch: &Scratch, checkpoints: CheckpointStore, commands: &[&str]) -> OpenSessionHandle {
    let mut setup = scratch.setup(Policy::default());
    let current = [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
    setup.os_sandbox = setup
        .os_sandbox
        .map(|sandbox| sandbox.hiding(&["CI_TOKEN".to_owned()], current));
    setup.checkpoints = CheckpointSetup::On(Box::new(checkpoints));
    let replies = commands.iter().zip(1..).flat_map(|(command, number)| {
        let call = Block::ToolCall {
            id: format!("call_{number}"),
            name: "shell".to_owned(),
            input: json!({"command": command}),
        };
        [reply(StopReason::ToolUse, vec![call]), done()]
    });
    let model = ScriptedModel::new(replies.collect());
    open(setup, model, None).expect("the session opens")
}

async fn prompt(session: &mut OpenSessionHandle) {
    send(session, Command::Message("go on".to_owned())).await;
    loop {
        // Each event has the time, since a busy machine starts the programs of a whole prompt slowly.
        let event = within_3_seconds(session.events.recv()).await;
        if let Event::Recorded(line) = event.expect("the prompt ends before the session")
            && matches!(line.entry, Entry::PromptEnded { .. })
        {
            return;
        }
    }
}

async fn changes(session: &mut OpenSessionHandle) -> Result<Box<SessionChanges>, FilesUntouched> {
    send(session, Command::ReadChanges).await;
    within_3_seconds(async {
        loop {
            match session.events.recv().await {
                Some(Event::Changes(changes)) => return changes,
                Some(_) => {}
                None => panic!("the session ended"),
            }
        }
    })
    .await
}

async fn close(session: OpenSessionHandle) {
    send(&session, Command::Close).await;
    let ended = within_3_seconds(session.finish()).await;
    ended.expect("the session ends cleanly");
}

fn text(text: &str) -> HeldFile {
    HeldFile::File {
        mode: 0o644,
        contents: FileContents::Text(text.to_owned()),
    }
}

#[tokio::test]
async fn a_session_tells_what_it_changed_since_it_began_whatever_was_rewound() {
    let scratch = Scratch::new();
    let write = |name: &str, contents: &str| {
        fs::write(scratch.0.join("work").join(name), contents).expect("the workspace is writable");
    };
    for name in ["list.txt", "notes.md", "old.txt", "later.txt"] {
        write(name, "pears\n");
    }
    // One byte over what a checkpoint holds of a file.
    fs::write(
        scratch.0.join("work/big.bin"),
        vec![0; 10 * 1024 * 1024 + 1],
    )
    .expect("the workspace is writable");
    for folder in ["objects", "refs"] {
        let folder = scratch.0.join("work/inner/.git").join(folder);
        fs::create_dir_all(folder).expect("the workspace is writable");
    }
    write("inner/.git/HEAD", "ref: refs/heads/main\n");
    let store = real_store(&scratch, &clock()).await;
    let first = format!(
        "echo {TOKEN} >> list.txt; echo x > new.txt; rm old.txt; echo a >> notes.md; \
         echo b >> big.bin"
    );
    let second = "echo more >> list.txt; echo more >> later.txt";

    let mut session = opened(&scratch, store, &[&first, second]);
    assert_eq!(changes(&mut session).await, Ok(Box::default()));
    prompt(&mut session).await;
    write("notes.md", "the user's\n");
    write("theirs.txt", "the user's\n");
    prompt(&mut session).await;
    write("later.txt", "the user's\n");
    let second = scratch
        .lines()
        .into_iter()
        .find_map(|line| match line.entry {
            Entry::PromptStarted { prompt: 2, .. } => line.parent,
            _ => None,
        });
    let to = RewindTo {
        target: second.expect("a second prompt has started"),
        kind: RewindKind::FilesAndConversation,
        include: Include::default(),
    };
    send(&session, Command::Rewind(to)).await;
    let lines = scratch.lines().len();
    let told = changes(&mut session).await;
    assert!(scratch.lines().len() > lines, "the rewind was done");
    let lines = scratch.lines().len();
    assert_eq!(changes(&mut session).await, told);
    assert_eq!(scratch.lines().len(), lines, "asking leaves no line");
    close(session).await;

    let changed = |path: &str, then, now| FileDifference {
        path: path.to_owned(),
        now,
        then,
    };
    let outside = |path: &str| LeftAlonePath {
        path: path.to_owned(),
        reason: LeftAloneReason::ChangedOutsideHalter,
    };
    let told = told.expect("the store has the files");
    assert_eq!(
        told.files.files,
        [
            changed(
                "list.txt",
                Some(text("pears\n")),
                Some(text("pears\n[CI_TOKEN]\n"))
            ),
            changed("new.txt", None, Some(text("x\n"))),
            changed("old.txt", Some(text("pears\n")), None),
        ]
    );
    assert_eq!(
        told.no_difference,
        [outside("later.txt"), outside("notes.md")]
    );
    assert_eq!(
        (told.files.more, told.more_no_difference),
        (0, 0),
        "{told:?}"
    );
    assert_eq!(told.calls_without_checkpoint, 0);
    let not_tracked = NotTracked {
        changed_large_files: vec!["big.bin".to_owned()],
        nested_repositories: vec!["inner".to_owned()],
        ..NotTracked::default()
    };
    assert_eq!(told.not_tracked, not_tracked);
}

#[tokio::test]
async fn a_file_that_changed_while_a_command_was_cut_off_is_only_named() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    for name in ["cut.txt", "whole.txt"] {
        fs::write(work.join(name), "pears\n").expect("the workspace is writable");
    }
    let store = real_store(&scratch, &clock()).await;
    let commands = ["echo plums >> whole.txt", "echo plums >> cut.txt"];
    let mut session = opened(&scratch, store, &commands);
    prompt(&mut session).await;
    prompt(&mut session).await;
    close(session).await;
    let started = |line: &Line| matches!(line.entry, Entry::ToolCallStarted { .. });
    let last = scratch.lines().iter().rposition(started);
    let last = last.expect("the second command has started");
    let record = scratch.sessions().join(SESSION).join("record.jsonl");
    let text = fs::read_to_string(&record).expect("the session has a record");
    let cut_off: String = text.split_inclusive('\n').take(last + 1).collect();
    fs::write(&record, cut_off).expect("the record can be cut");

    // Read as it is, the record can't say what the second command did.
    let lines = scratch.lines();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("the record starts with the manifest");
    };
    let store = real_store(&scratch, &clock()).await;
    let setup = CheckpointSetup::On(Box::new(store));
    let sessions = scratch.sessions();
    let told = recorded_changes(manifest, &lines, &sessions, &setup, None, &clock()).await;
    let told = told.expect("the store has the files");
    let named: Vec<&str> = told
        .files
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(
        (named, told.calls_without_checkpoint),
        (vec!["whole.txt"], 1)
    );
    let whole = recorded_changes(manifest, &lines[..last], &sessions, &setup, None, &clock()).await;
    let whole = whole.expect("the store has the files");
    assert_eq!(whole.calls_without_checkpoint, 0);

    let mut setup = resume_setup(&scratch, Policy::default(), WhenAsked::Refuse);
    let clock = setup.clock.clone();
    let store = real_store(&scratch, &clock).await;
    setup.checkpoints = CheckpointSetup::On(Box::new(store));
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("the record opens");
    let mut session =
        reopen(stopped, setup, ScriptedModel::new(vec![]), None).expect("the session opens again");
    let told = changes(&mut session).await;
    close(session).await;

    let told = told.expect("the store has the files");
    let named: Vec<&str> = told
        .files
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(named, ["whole.txt"]);
    let cut = LeftAlonePath {
        path: "cut.txt".to_owned(),
        reason: LeftAloneReason::CutOff,
    };
    assert_eq!(told.no_difference, [cut]);
}

#[tokio::test]
async fn a_credential_is_hidden_in_why_the_changes_cannot_be_told() {
    let scratch = Scratch::new();
    let store = failing_store(&scratch.0, scratch.0.join("work")).await;

    let mut session = opened(&scratch, store, &["echo x > new.txt"]);
    prompt(&mut session).await;
    let told = changes(&mut session).await;
    close(session).await;

    let failure = hidden_failure();
    assert_eq!(told, Err(FilesUntouched::SnapshotFailed { failure }));
}

/// The model's reply that runs `command`.
fn runs(command: &str) -> Result<ModelReply, ModelFailure> {
    let call = Block::ToolCall {
        id: "call_1".to_owned(),
        name: "shell".to_owned(),
        input: json!({"command": command}),
    };
    reply(StopReason::ToolUse, vec![call])
}

/// The model's reply that asks the advisor.
fn asks() -> Result<ModelReply, ModelFailure> {
    let call = Block::ToolCall {
        id: "call_2".to_owned(),
        name: ASK_ADVISOR.to_owned(),
        input: json!({"question": "Is that all?"}),
    };
    reply(StopReason::ToolUse, vec![call])
}

/// A session with `checkpoints` whose model gives `replies`, and the advisor that it can ask.
fn with_an_advisor(
    scratch: &Scratch,
    checkpoints: CheckpointStore,
    replies: Vec<Result<ModelReply, ModelFailure>>,
) -> (OpenSessionHandle, ScriptedModel) {
    let model = ScriptedModel::new(replies);
    let advisor = ScriptedModel::new(vec![done()]);
    let mut setup = scratch.setup(Policy::default());
    let current = [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
    setup.os_sandbox = setup
        .os_sandbox
        .map(|sandbox| sandbox.hiding(&["CI_TOKEN".to_owned()], current));
    setup.checkpoints = CheckpointSetup::On(Box::new(checkpoints));
    let shared = SharedModel::new(advisor.clone());
    setup.added_tools = vec![advisor_tool(setup.profile.clone(), shared)];
    let session = open(setup, model, None).expect("the session opens");
    (session, advisor)
}

/// What the advisor read.
fn read_by(advisor: &ScriptedModel) -> String {
    let requests = advisor.requests();
    let [Message::User { text, .. }] = requests[0].messages.as_slice() else {
        panic!("it gets one message");
    };
    text.clone()
}

#[tokio::test]
async fn the_advisor_gets_a_diff_of_the_sessions_changes_without_what_the_project_ignores() {
    let scratch = Scratch::new();
    let write = |name: &str, contents: &str| {
        fs::write(scratch.0.join("work").join(name), contents).expect("the workspace is writable");
    };
    write("list.txt", "pears\n");
    write(".gitignore", "*.env\n");
    write("made-up.env", "OLD=1\n");
    let store = real_store(&scratch, &clock()).await;
    let command = format!("echo {TOKEN} >> list.txt; echo x > new.txt; echo NEW=2 > made-up.env");
    let (mut session, advisor) =
        with_an_advisor(&scratch, store, vec![runs(&command), asks(), done()]);
    let words = format!("use {TOKEN}");
    send(&session, Command::Message(words)).await;
    within_3_seconds(prompt_end(&mut session.events)).await;
    close(session).await;

    let text = read_by(&advisor);
    let changed = "<what_changed>\n\
        --- a/list.txt\n+++ b/list.txt\n@@ -1 +1,2 @@\n pears\n+[CI_TOKEN]\n\
        --- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+x\n\
        Changed files that are left out, since the project ignores them: 1\n</what_changed>";
    assert!(text.contains(changed), "{text}");
    assert!(!text.contains(TOKEN), "{text}");
}

#[tokio::test]
async fn a_file_that_was_ignored_until_the_session_took_the_rule_away_is_only_named() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    fs::create_dir(work.join("app")).expect("the workspace is writable");
    for (name, contents) in [
        ("app/.gitignore", "*.env\n"),
        ("app/made-up.env", "KEY=1\n"),
        ("list.txt", "pears\n"),
    ] {
        fs::write(work.join(name), contents).expect("the workspace is writable");
    }
    let store = real_store(&scratch, &clock()).await;
    let command = "mv app backend; echo plums > list.txt";
    let (mut session, advisor) =
        with_an_advisor(&scratch, store, vec![runs(command), asks(), done()]);
    prompt(&mut session).await;
    close(session).await;

    let text = read_by(&advisor);
    assert!(!text.contains("KEY=1"), "{text}");
    assert!(
        text.contains("is not shown:\n    app/made-up.env\n"),
        "{text}"
    );
    assert!(text.contains("+plums"), "{text}");
}

#[tokio::test]
async fn an_ignore_file_that_the_user_changed_after_the_session_names_what_is_below_it() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    fs::create_dir(work.join("app")).expect("the workspace is writable");
    let write = |name: &str, contents: &str| {
        fs::write(work.join(name), contents).expect("the workspace is writable");
    };
    write("app/.gitignore", "*.env\n");
    write("app/made-up.env", "KEY=1\n");
    let store = real_store(&scratch, &clock()).await;
    let command = "echo log > app/.gitignore; echo KEY=2 > app/made-up.env";
    let replies = vec![runs(command), done(), asks(), done()];
    let (mut session, advisor) = with_an_advisor(&scratch, store, replies);
    prompt(&mut session).await;
    write("app/.gitignore", "log\nout/\n");
    prompt(&mut session).await;
    close(session).await;

    let text = read_by(&advisor);
    assert!(!text.contains("KEY=1"), "{text}");
    for told in [
        "whether the other agent did it:\n    app/.gitignore\n",
        "is not shown:\n    app/made-up.env\n",
    ] {
        assert!(text.contains(told), "{text}");
    }
}

#[tokio::test]
async fn a_cancel_ends_the_wait_for_what_the_advisor_is_to_read() {
    for work in [
        "",
        "*'\"job\":\"snapshot\"'*) echo '{\"answer\":{\"Ok\":\"0a\"}}';;",
    ] {
        let scratch = Scratch::new();
        let store = hanging_store(&scratch.0, scratch.0.join("work"), work).await;
        let (mut session, advisor) = with_an_advisor(&scratch, store, vec![asks(), done()]);
        send(&session, Command::Message("go on".to_owned())).await;
        within_3_seconds(async {
            while let Some(event) = session.events.recv().await {
                let asks = |entry: &Entry| matches!(entry, Entry::ToolCallStarted { name, .. } if name == ASK_ADVISOR);
                if matches!(&event, Event::Recorded(line) if asks(&line.entry)) {
                    break;
                }
            }
        })
        .await;
        send(&session, Command::Cancel).await;
        let end = within_3_seconds(prompt_end(&mut session.events)).await;
        close(session).await;

        assert_eq!(end, EndReason::Cancelled);
        assert_eq!(advisor.requests().len(), 0);
    }
}
