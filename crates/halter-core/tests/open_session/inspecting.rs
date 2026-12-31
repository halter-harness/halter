//! Inspections that a client asks an open session for, between its prompts.

use std::path::Path;
use std::pin::pin;

use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::checkpoints::CheckpointFailure;
use halter_core::helper::{Helper, SharedModel};
use halter_core::inspection::Fault;
use halter_core::inspector::inspector;
use halter_core::policy::CheckpointSettings;
use halter_core::session::InspectionEnd;
use halter_core::session_checkpoints::CheckpointStore;

use super::*;

const TASK: &str = "Count the days. One day counts as 1.";

const POINTS: &str = "- one day gives 1\n  words: One day counts as 1.";

const TRIES: &str = "echo 'got 0'";

/// Settings with a stand-in for the checkpoint store, which keeps no copies.
async fn with_checkpoints(scratch: &Scratch) -> SessionSetup<ManualClock> {
    fs::create_dir_all(scratch.0.join("store/answers")).expect("the scratch folder is writable");
    fs::write(scratch.0.join("workspace/state.txt"), "start\n").expect("it is writable");
    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store_stand_in.sh");
    let paths = StorePaths {
        git: "/usr/bin/git".into(),
        store: scratch.0.join("store"),
        workspace: scratch.0.join("workspace"),
    };
    let jobs = StoreJobs::new(StorePlace::Outside(program), paths);
    let settings = CheckpointSettings::default();
    let names = ("workspace-1".to_owned(), "program-1".to_owned());
    let clock = clock();
    let store = CheckpointStore::open(jobs, names.0, names.1, &settings, &clock);
    let store = within_patience(store).await.expect("the store opens");
    SessionSetup {
        checkpoints: CheckpointSetup::On(Box::new(store)),
        ..setup(scratch)
    }
}

fn inspector_with(model: &ScriptedModel) -> Command {
    let profile = Profile::from_toml(PROFILE).expect("the test profile is valid");
    let inspector: Helper = inspector(profile, SharedModel::new(model.clone()));
    Command::Inspect(Box::new(inspector))
}

/// An inspector that lists its points, runs `command` and then goes on with `then`.
fn that_runs(command: &str, then: Vec<Result<ModelReply, ModelFailure>>) -> ScriptedModel {
    let begins = [done(POINTS), shell("try", command)];
    ScriptedModel::new(begins.into_iter().chain(then).collect())
}

fn reports_a_fault() -> Result<ModelReply, ModelFailure> {
    let fault = json!({
        "problem": "One day gives 0.",
        "task_words": "One day counts as 1.",
        "command": TRIES,
        "printed": "got 0",
    });
    reply(
        StopReason::ToolUse,
        vec![Block::ToolCall {
            id: "report".to_owned(),
            name: "report_finding".to_owned(),
            input: fault,
        }],
    )
}

/// Waits for `work`, and fails when neither it nor the session's programs get anywhere for 3 seconds.
/// The session tells nothing while its store and its inspector work, and a busy machine starts their
/// many programs slowly. Work that goes on without an end fails after ten times that.
async fn while_it_works<T>(scratch: &Scratch, work: impl Future<Output = T>) -> T {
    let mut work = pin!(work);
    let mut bytes_before = bytes_of_work(scratch);
    for _ in 0..10 {
        if let Ok(done) = tokio::time::timeout(PATIENCE, &mut work).await {
            return done;
        }
        let bytes = bytes_of_work(scratch);
        assert!(bytes > bytes_before, "nothing happened for 3 seconds");
        bytes_before = bytes;
    }
    panic!("the work goes on and on");
}

/// How much the store has been asked and the inspector has recorded so far. Both only grow.
fn bytes_of_work(scratch: &Scratch) -> u64 {
    let inspector = scratch
        .sessions()
        .join(SESSION)
        .join("helpers/1/record.jsonl");
    [scratch.0.join("store/jobs"), inspector]
        .iter()
        .map(|path| fs::metadata(path).map_or(0, |file| file.len()))
        .sum()
}

/// What a client hears of an inspection.
struct Heard {
    end: InspectionEnd,
    /// The counts of model calls that it was told of while the inspector worked.
    calls: Vec<(u32, u32)>,
}

/// Reads what the session tells until its inspection is done.
async fn until_inspected(session: &mut Opened, scratch: &Scratch) -> Heard {
    let mut calls = Vec::new();
    loop {
        let event = while_it_works(scratch, session.handle.events.recv()).await;
        match event.expect("the session goes on") {
            Event::Recorded(line) => session.lines.push(line),
            Event::HelperProgress {
                helper,
                calls: made,
            } => calls.push((helper, made)),
            Event::InspectionDone(end) => return Heard { end, calls },
            _ => {}
        }
    }
}

/// The faults on the only `inspected` line.
fn faults(lines: &[Line]) -> Vec<Fault> {
    let mut found = lines.iter().filter_map(|line| match &line.entry {
        Entry::Inspected { findings, .. } => Some(findings.clone()),
        _ => None,
    });
    let faults = found.next().expect("the inspection has its line");
    assert!(found.next().is_none());
    faults
}

/// A session under `setup` that did `TASK` in its first prompt, and its model, which goes on with
/// `then`.
async fn worked(
    setup: SessionSetup<ManualClock>,
    then: Vec<Result<ModelReply, ModelFailure>>,
) -> (Opened, ScriptedModel) {
    let first = [shell("c1", "echo counted > dates"), done("It counts days.")];
    let model = ScriptedModel::new(first.into_iter().chain(then).collect());
    let mut session = Opened {
        handle: open(setup, model.clone(), None).expect("the session opens"),
        lines: Vec::new(),
    };
    session.send(Command::Message(TASK.to_owned())).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    (session, model)
}

/// Why the inspection that was `heard` of ended. The stand-in for the store has no diff to give.
fn end_of(heard: &Heard) -> EndReason {
    match &heard.end {
        InspectionEnd::Ended { end, .. } => end.clone(),
        InspectionEnd::Stopped { end } => panic!("it was over before it started: {end:?}"),
        InspectionEnd::NotStarted { why } => panic!("it did not start: {why}"),
    }
}

#[tokio::test]
async fn an_inspection_between_prompts_is_recorded_and_the_model_never_hears_of_it() {
    let scratch = Scratch::new();
    let (mut session, model) = worked(
        with_checkpoints(&scratch).await,
        vec![done("You are welcome.")],
    )
    .await;
    let inspector = that_runs(TRIES, vec![reports_a_fault(), done("That is all.")]);

    session.send(inspector_with(&inspector)).await;
    let heard = until_inspected(&mut session, &scratch).await;

    assert_eq!(end_of(&heard), EndReason::Completed);
    assert_eq!(heard.calls, [(1, 1), (1, 2), (1, 3), (1, 4)]);
    let told = format!("{:?}", inspector.requests()[1]);
    assert!(told.contains("echo counted > dates"), "{told}");
    let problems: Vec<String> = faults(&session.lines)
        .into_iter()
        .map(|fault| fault.problem)
        .collect();
    assert_eq!(problems, ["One day gives 0."]);

    session.send(Command::Message("Thanks.".to_owned())).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    let last = model.requests().pop().expect("the model was asked");
    assert!(!format!("{last:?}").contains("One day gives 0."));
    session.close().await;
}

#[tokio::test]
async fn a_message_that_comes_during_an_inspection_starts_the_next_prompt_after_it() {
    let scratch = Scratch::new();
    let (mut session, _model) = worked(
        with_checkpoints(&scratch).await,
        vec![done("Leap years count.")],
    )
    .await;
    let (ready, go) = (scratch.pipe("ready"), scratch.pipe("go"));
    let is_ready = writer_of(&ready);
    let inspector = that_runs(&held_command(&ready, &go), vec![done("All points hold.")]);
    session.send(inspector_with(&inspector)).await;
    while_it_works(&scratch, is_ready)
        .await
        .expect("the command got as far as its pipe");

    session.send(Command::Message(MESSAGE.to_owned())).await;
    session.send(Command::Compact { keep: None }).await;
    release(&go);
    let heard = until_inspected(&mut session, &scratch).await;

    assert_eq!(end_of(&heard), EndReason::Completed);
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    let prompts: Vec<String> = session
        .lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::PromptStarted { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(prompts, [TASK, MESSAGE]);
    assert!(
        !session
            .lines
            .iter()
            .any(|line| is_user_message(&line.entry))
    );
    session.close().await;
}

#[tokio::test]
async fn a_cancel_stops_the_inspection_and_not_the_message_that_waits() {
    let scratch = Scratch::new();
    let (mut session, _model) = worked(
        with_checkpoints(&scratch).await,
        vec![done("Leap years count.")],
    )
    .await;
    let ready = scratch.pipe("ready");
    let is_ready = writer_of(&ready);
    let inspector = that_runs(&sleeping_command(&ready), Vec::new());
    session.send(inspector_with(&inspector)).await;
    while_it_works(&scratch, is_ready)
        .await
        .expect("the command got as far as its pipe");

    session.send(Command::Message(MESSAGE.to_owned())).await;
    session.send(Command::Cancel).await;
    session.send(Command::Cancel).await;
    let heard = until_inspected(&mut session, &scratch).await;

    assert_eq!(end_of(&heard), EndReason::Cancelled);
    assert_eq!(faults(&session.lines), []);
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;
}

#[tokio::test]
async fn a_cancel_that_was_meant_for_the_last_prompt_stops_no_inspection() {
    let scratch = Scratch::new();
    let mut answer: Vec<Block> = (0..70).map(|n| say(&format!("piece {n} "))).collect();
    answer.push(say("done"));
    let model = ScriptedModel::new(vec![reply(StopReason::EndTurn, answer)]);
    let mut session = Opened {
        handle: open(with_checkpoints(&scratch).await, model, None).expect("the session opens"),
        lines: Vec::new(),
    };
    session.send(Command::Message(TASK.to_owned())).await;
    // The client reads nothing, so the session waits to pass on the answer after writing it.
    on_disk(&scratch, "assistant_message").await;
    session.send(Command::Cancel).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);

    let inspector = that_runs(TRIES, vec![done("All points hold.")]);
    session.send(inspector_with(&inspector)).await;
    let heard = until_inspected(&mut session, &scratch).await;
    assert_eq!(end_of(&heard), EndReason::Completed);
    session.close().await;
}

#[tokio::test]
async fn a_message_that_waits_for_an_inspection_is_in_the_record_when_the_session_closes() {
    let scratch = Scratch::new();
    let (mut session, _model) = worked(with_checkpoints(&scratch).await, Vec::new()).await;
    let ready = scratch.pipe("ready");
    let is_ready = writer_of(&ready);
    let inspector = that_runs(&sleeping_command(&ready), Vec::new());
    session.send(inspector_with(&inspector)).await;
    while_it_works(&scratch, is_ready)
        .await
        .expect("the command got as far as its pipe");

    session.send(Command::Message(MESSAGE.to_owned())).await;
    session.send(Command::Close).await;
    while while_it_works(&scratch, session.handle.events.recv())
        .await
        .is_some()
    {}
    within_patience(session.handle.finish())
        .await
        .expect("the session ends without an error");

    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("it can be read");
    let model = ScriptedModel::new(vec![done("Leap years count.")]);
    let mut again = Opened {
        handle: reopen(stopped, resume_setup(WhenAsked::Ask), model.clone(), None)
            .expect("the session opens"),
        lines: Vec::new(),
    };
    again.send(Command::Message("Go on.".to_owned())).await;
    assert_eq!(again.prompt_end().await, EndReason::Completed);
    let asked = format!("{:?}", model.requests()[0].messages);
    assert!(asked.contains(MESSAGE), "{asked}");
    again.close().await;
}

#[tokio::test]
async fn nothing_is_inspected_before_the_first_prompt() {
    let scratch = Scratch::new();
    let inspector = ScriptedModel::new(Vec::new());
    let mut session = Opened {
        handle: open(
            with_checkpoints(&scratch).await,
            ScriptedModel::new(Vec::new()),
            None,
        )
        .expect("the session opens"),
        lines: Vec::new(),
    };
    session.send(inspector_with(&inspector)).await;
    let heard = until_inspected(&mut session, &scratch).await;
    let InspectionEnd::NotStarted { why } = heard.end else {
        panic!("there is nothing to inspect");
    };
    assert!(why.contains("you have asked for nothing yet"), "{why}");
    session.close().await;
    assert_eq!(inspector.requests(), []);
}

#[tokio::test]
async fn nothing_is_inspected_when_no_checkpoint_could_put_the_work_back() {
    let off = Scratch::new();
    let fails = Scratch::new();
    let failing = with_checkpoints(&fails).await;
    let answer = json!({"answer": {"Err": CheckpointFailure::DiskFull}});
    for snapshot in 1..9 {
        let answers = fails.0.join(format!("store/answers/{snapshot}"));
        fs::write(answers, format!("echo '{answer}'")).expect("it is writable");
    }
    for (setup, scratch) in [(setup(&off), &off), (failing, &fails)] {
        let (mut session, _model) = worked(setup, Vec::new()).await;
        let inspector = ScriptedModel::new(Vec::new());
        session.send(inspector_with(&inspector)).await;
        let InspectionEnd::NotStarted { why } = until_inspected(&mut session, scratch).await.end
        else {
            panic!("nothing could put the work back");
        };
        assert!(why.contains("Halter needs a checkpoint"), "{why}");
        session.close().await;
        assert_eq!(inspector.requests(), []);
    }
}

#[tokio::test]
async fn nothing_is_inspected_when_only_the_checkpoint_right_before_it_fails() {
    let scratch = Scratch::new();
    let (mut session, _model) = worked(with_checkpoints(&scratch).await, Vec::new()).await;
    let seen = fs::read_to_string(scratch.0.join("store/seen")).expect("snapshots were taken");
    // The first one is for the diff that the inspector gets.
    let right_before = seen.lines().count() + 2;
    let answer = json!({"answer": {"Err": CheckpointFailure::DiskFull}});
    let answers = scratch.0.join(format!("store/answers/{right_before}"));
    fs::write(answers, format!("echo '{answer}'")).expect("it is writable");

    let inspector = ScriptedModel::new(Vec::new());
    session.send(inspector_with(&inspector)).await;
    let end = until_inspected(&mut session, &scratch).await.end;
    assert!(matches!(end, InspectionEnd::NotStarted { .. }), "{end:?}");
    assert_eq!(inspector.requests(), []);
    session.close().await;
}

#[tokio::test]
async fn a_session_that_was_inspected_can_be_opened_again() {
    let scratch = Scratch::new();
    let (mut session, _model) = worked(with_checkpoints(&scratch).await, Vec::new()).await;
    let inspector = that_runs(TRIES, vec![done("All points hold.")]);
    session.send(inspector_with(&inspector)).await;
    until_inspected(&mut session, &scratch).await;
    session.close().await;

    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("it can be read");
    let model = ScriptedModel::new(vec![done("You are welcome.")]);
    let mut again = Opened {
        handle: reopen(stopped, resume_setup(WhenAsked::Ask), model, None)
            .expect("the session opens"),
        lines: Vec::new(),
    };
    again.send(Command::Message("Thanks.".to_owned())).await;
    assert_eq!(again.prompt_end().await, EndReason::Completed);
    again.close().await;
}

#[test]
fn two_inspectors_are_the_same_only_with_one_client() {
    let one = SharedModel::new(ScriptedModel::new(Vec::new()));
    let another = SharedModel::new(ScriptedModel::new(Vec::new()));
    assert_eq!(one, one.clone());
    assert_ne!(one, another);
}
