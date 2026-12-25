//! Checks that a credential the session was granted at its start stays hidden in a process that
//! was not granted it again.

use std::ffi::OsString;
use std::fs;

use halter_core::approval::Question;
use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::store_folder::make_store_folder;
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::checkpoints::CheckpointFailure;
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry};
use halter_core::model::{Block, StopReason};
use halter_core::policy::{CheckpointSettings, Policy, PolicyRule, SourcedRule};
use halter_core::receipt::RewindKind;
use halter_core::rewind::RewindTo;
use halter_core::rewind::differences::FileDifferences;
use halter_core::rewind_plan::Include;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, open};
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use halter_core::when_asked::WhenAsked;
use serde_json::json;
use tokio::sync::mpsc::Receiver;

use crate::failed_snapshot::{TOKEN, failing_store, hidden_failure};
use crate::host_question::{Scratch, allowing_reviewer, done, prompt_end, reply, send};
use crate::store::halter;
use crate::support::{while_it_goes_on, within_3_seconds, write_program};

#[tokio::test]
async fn a_credential_an_earlier_command_left_is_hidden_in_the_question_the_review_and_the_result()
{
    let scratch = Scratch::new();
    let write = |name: &str, contents: &str| {
        let path = scratch.0.join("work").join(name);
        fs::write(path, contents).expect("the workspace is writable");
    };
    write(&format!("held-{TOKEN}"), &format!("key {TOKEN}\n"));
    write("deploy.sh", &format!("# {TOKEN}\ncat held-*\n"));
    let mut setup = scratch.setup(Policy {
        rules: vec![SourcedRule {
            rule: PolicyRule::Ask(vec!["sh".to_owned()]),
            from: scratch.0.join("halter/policy.toml"),
        }],
        ..Policy::default()
    });
    // It started before the files were made, so they count as changed in the session.
    let started = "2020-01-10T09:00:00Z".parse();
    setup.clock = ManualClock::new(started.expect("the time is valid"));
    setup.when_asked = WhenAsked::Review;
    let current = [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
    setup.os_sandbox = setup
        .os_sandbox
        .map(|sandbox| sandbox.hiding(&["CI_TOKEN".to_owned()], current));
    let call = Block::ToolCall {
        id: "call_1".to_owned(),
        name: "shell".to_owned(),
        input: json!({"command": "sh deploy.sh"}),
    };
    let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, vec![call]), done()]);
    let (reviewer, reviewer_model) = allowing_reviewer(&scratch);

    let ended = while_it_goes_on(async {
        let mut session = open(setup, model, Some(reviewer)).expect("the session opens");
        send(&session, Command::Message("fetch the page".to_owned())).await;
        let ended = prompt_end(&mut session.events).await;
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        ended
    });
    assert_eq!(ended.await, EndReason::Completed);

    let review = format!("{:?}", reviewer_model.requests());
    assert!(review.contains("# [CI_TOKEN]"), "{review}");
    assert!(!review.contains(TOKEN), "{review}");
    let lines = scratch.lines();
    let beside = lines.iter().find_map(|line| match &line.entry {
        Entry::ApprovalRequested {
            question: Question::Command { changed_beside, .. },
            ..
        } => Some(changed_beside.clone()),
        _ => None,
    });
    assert_eq!(beside, Some(vec!["held-[CI_TOKEN]".to_owned()]));
    let result = lines.iter().find_map(|line| match &line.entry {
        Entry::ToolCallFinished { output, .. } => Some(output.as_str()),
        _ => None,
    });
    assert_eq!(result, Some("exit code 0\nkey [CI_TOKEN]\n"));
}

/// The next differences of a rewind that the session tells.
async fn differences_told(
    events: &mut Receiver<Event>,
) -> Result<Box<FileDifferences>, CheckpointFailure> {
    loop {
        match events.recv().await {
            Some(Event::RewindDifferences { differences, .. }) => return differences,
            Some(Event::RewindRefused { why, .. }) => panic!("the rewind is refused: {why:?}"),
            Some(_) => {}
            None => panic!("the session ended"),
        }
    }
}

#[tokio::test]
async fn a_credential_is_hidden_in_what_the_client_hears_of_the_store() {
    let scratch = Scratch::new();
    let store = failing_store(&scratch.0, scratch.0.join("work")).await;
    let mut setup = scratch.setup(Policy::default());
    let current = [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
    setup.os_sandbox = setup
        .os_sandbox
        .map(|sandbox| sandbox.hiding(&["CI_TOKEN".to_owned()], current));
    setup.checkpoints = CheckpointSetup::On(Box::new(store));

    let told = while_it_goes_on(async {
        let mut session = open(setup, ScriptedModel::new(Vec::new()), None).expect("it opens");
        let told = loop {
            match session.events.recv().await {
                Some(Event::CheckpointStore(told)) => break told,
                Some(_) => {}
                None => panic!("the session ended"),
            }
        };
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        told
    });

    assert_eq!(told.await, Err(hidden_failure()));
}

#[tokio::test]
async fn a_credential_is_hidden_in_what_a_rewind_would_change_and_in_why_that_cannot_be_read() {
    let scratch = Scratch::new();
    let left = scratch.0.join("work/left.txt");
    fs::write(left, format!("key {TOKEN}\n")).expect("the workspace is writable");
    let mut setup = scratch.setup(Policy::default());
    let current = [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
    setup.os_sandbox = setup
        .os_sandbox
        .map(|sandbox| sandbox.hiding(&["CI_TOKEN".to_owned()], current));
    let store = scratch.0.join("store");
    make_store_folder(&store).expect("the scratch folder is writable");
    let paths = StorePaths {
        git: find_git().expect("git is installed"),
        store,
        workspace: scratch.0.join("work"),
    };
    // It fails as the store does once there is a file `broken`.
    let (program, broken) = (scratch.0.join("snapshots"), scratch.0.join("broken"));
    let halter = halter().display();
    write_program(
        &program,
        &format!(
            "#!/bin/sh\nif [ -f '{}' ]; then echo 'cannot store {TOKEN}.txt' >&2; exit 1; else exec '{halter}' \"$@\"; fi\n",
            broken.display()
        ),
    );
    let jobs = StoreJobs::new(StorePlace::Outside(program), paths);
    let settings = CheckpointSettings::default();
    let store = CheckpointStore::open(
        jobs,
        "work-1".to_owned(),
        "program-1".to_owned(),
        &settings,
        &setup.clock,
    )
    .await;
    setup.checkpoints = CheckpointSetup::On(Box::new(store.expect("the store opens")));
    let call = Block::ToolCall {
        id: "call_1".to_owned(),
        name: "shell".to_owned(),
        input: json!({"command": "cp left.txt copied.txt"}),
    };
    let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, vec![call]), done()]);

    let mut session = open(setup, model, None).expect("the session opens");
    send(&session, Command::Message("copy the file".to_owned())).await;
    while_it_goes_on(prompt_end(&mut session.events)).await;
    let to = RewindTo {
        target: 0,
        kind: RewindKind::Files,
        include: Include::default(),
    };
    send(&session, Command::PreviewRewind(to)).await;
    send(&session, Command::ReadDifferences(to)).await;
    let told = while_it_goes_on(differences_told(&mut session.events)).await;
    fs::write(broken, "").expect("the scratch folder is writable");
    send(&session, Command::ReadDifferences(to)).await;
    assert_eq!(
        while_it_goes_on(differences_told(&mut session.events)).await,
        Err(hidden_failure())
    );
    send(&session, Command::Close).await;
    let ended = within_3_seconds(session.finish()).await;
    ended.expect("the session ends cleanly");

    let told = format!("{:?}", told.expect("the store has the files"));
    assert!(
        told.contains("copied.txt") && told.contains("key [CI_TOKEN]"),
        "{told}"
    );
    assert!(!told.contains(TOKEN), "{told}");
}

#[test]
fn a_short_credential_from_a_sessions_start_is_still_known_when_it_is_opened_again() {
    let scratch = Scratch::new();
    let sandbox = scratch.setup(Policy::default()).os_sandbox;
    let current = [(OsString::from("PIN"), OsString::from("4711"))];
    let sandbox = sandbox.map(|sandbox| sandbox.hiding(&["PIN".to_owned()], current));
    let granted = sandbox.expect("the setup has a sandbox").granted_values();
    assert!(granted.are_in("The door opens with 4711."));
}
