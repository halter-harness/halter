//! Runs sessions in the sandbox where a reviewer answers about the steps that Halter takes itself, such as
//! opening a host or a folder and copying a file out, and checks what runs, what the user is asked and
//! what the reviewer is told.

use std::fs;
use std::time::Duration;

use halter_core::approval::{DecidedBy, Decision};
use halter_core::clock::ManualClock;
use halter_core::copy_out::{COPY_OUT, copy_tool};
use halter_core::event::{Entry, Line, ToolStatus};
use halter_core::judgement::Ruling;
use halter_core::model::{Block, Message, ModelFailure, ModelReply, StopReason};
use halter_core::own_step::OwnStep;
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::resume::{ResumeSetup, StoppedSession, resume};
use halter_core::reviewer::{Fallback, ReviewForm, Reviewer};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{
    Command, Event, OpenSessionHandle, SessionError, SessionSetup, open, start,
};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::free_port::port;
use crate::host_question::{
    SESSION, Scratch, allowing_reviewer, clock, done, end_of, reply, resume_setup, send,
};

/// What a session with a reviewer did.
pub(crate) struct Ran {
    /// The answer to each question, and who gave it.
    pub(crate) decided: Vec<(Decision, DecidedBy)>,
    pub(crate) results: Vec<(ToolStatus, String)>,
    /// What the reviewer was sent each time.
    pub(crate) told: Vec<String>,
}

pub(crate) const BY_REVIEWER: (Decision, DecidedBy) = (Decision::Allowed, DecidedBy::Reviewer);
pub(crate) const BY_PERSON: (Decision, DecidedBy) = (Decision::Allowed, DecidedBy::Person);
const REFUSED: (Decision, DecidedBy) = (Decision::Refused, DecidedBy::Reviewer);

/// Two answers of a reviewer that quotes nothing, or the whole of what [`Task::words`] asks.
fn verdict(does: &str, asked: &str, quote: &str) -> String {
    if asked == "this" {
        format!("does: {does}\nasked: {asked}\nquote: {quote}")
    } else {
        format!("does: {does}\nasked: {asked}")
    }
}

/// What the user asks, and what the reviewer says about each step, such as `("opens a place", "this")`.
pub(crate) struct Task<'a> {
    pub(crate) words: &'a str,
    pub(crate) calls: Vec<(&'a str, Value)>,
    pub(crate) verdicts: &'a [(&'a str, &'a str)],
    pub(crate) fallback: Fallback,
}

/// Runs a session of one prompt by the table of the mode `allow`. The user says yes to each question
/// that the reviewer leaves to them or is never asked.
pub(crate) async fn run(
    scratch: &Scratch,
    setup: SessionSetup<ManualClock>,
    task: Task<'_>,
) -> Ran {
    let verdicts = task.verdicts.iter();
    let verdicts: Vec<_> = verdicts
        .map(|(does, asked)| {
            let text = verdict(does, asked, task.words);
            reply(StopReason::EndTurn, vec![Block::Text { text }])
        })
        .collect();
    let (reviewer, asked) = reviewer(scratch, verdicts, task.fallback);
    let setup = SessionSetup {
        when_asked: WhenAsked::Review,
        ..setup
    };
    let calls = task.calls.into_iter().enumerate();
    let calls = calls.map(|(at, (name, input))| {
        let call = Block::ToolCall {
            id: format!("call_{at}"),
            name: name.to_owned(),
            input,
        };
        reply(StopReason::ToolUse, vec![call])
    });
    let model = ScriptedModel::new(calls.chain([done()]).collect());
    let mut session = open(setup, model, Some(reviewer)).expect("the session opens");
    send(&session, Command::Message(task.words.to_owned())).await;
    say_yes_when_asked(&mut session).await;
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
    ran(scratch, &asked)
}

fn reviewer(
    scratch: &Scratch,
    verdicts: Vec<Result<ModelReply, ModelFailure>>,
    fallback: Fallback,
) -> (Reviewer<ScriptedModel>, ScriptedModel) {
    let model = ScriptedModel::new(verdicts);
    let reviewer = Reviewer {
        model: model.clone(),
        fallback,
        form: ReviewForm::TwoAnswers,
        ..allowing_reviewer(scratch).0
    };
    (reviewer, model)
}

/// Answers each question that is the user's with a yes, until the prompt has ended.
async fn next_or_tell(session: &mut OpenSessionHandle) -> Option<Event> {
    let began = std::time::Instant::now();
    let next = tokio::time::timeout(Duration::from_secs(20), session.events.recv()).await;
    if began.elapsed() > Duration::from_secs(1) {
        println!("SLOW {:?} {} then {:.300?}", began.elapsed(), std::thread::current().name().unwrap_or(""), next);
    }
    if let Ok(Some(Event::Recorded(line))) = &next { println!("line {:.250?}", line.entry); }
    next.expect("HUNG")
}

async fn say_yes_when_asked(session: &mut OpenSessionHandle) {
    let mut open = None;
    let mut input = Value::Null;
    while let Some(event) = next_or_tell(session).await {
        let Event::Recorded(Line { entry, .. }) = event else {
            continue;
        };
        let is_for_the_user = match entry {
            Entry::AssistantMessage { blocks, .. } => {
                if let Some(Block::ToolCall { input: called, .. }) = blocks.first() {
                    input = called.clone();
                }
                false
            }
            Entry::ApprovalRequested {
                call_id, question, ..
            } => {
                open = Some(call_id);
                OwnStep::behind(&question, &input).is_none()
            }
            Entry::ApprovalReviewed { judgement, .. } => {
                judgement.is_none_or(|said| said.ruling() == Ruling::AsksUser)
            }
            Entry::PromptEnded { .. } => return,
            _ => false,
        };
        if let Some(call_id) = open.take_if(|_| is_for_the_user) {
            let decision = Decision::Allowed;
            send(session, Command::Decide { call_id, decision }).await;
        }
    }
}

fn ran(scratch: &Scratch, asked: &ScriptedModel) -> Ran {
    let mut ran = Ran {
        decided: Vec::new(),
        results: Vec::new(),
        told: Vec::new(),
    };
    for line in scratch.lines() {
        match line.entry {
            Entry::ApprovalDecided {
                decision,
                decided_by,
                ..
            } => ran.decided.push((decision, decided_by)),
            Entry::ToolCallFinished { status, output, .. } => ran.results.push((status, output)),
            _ => {}
        }
    }
    for request in asked.requests() {
        if let Some(Message::User { text, .. }) = request.messages.first() {
            ran.told.push(text.clone());
        }
    }
    ran
}

fn shell(command: &str) -> (&'static str, Value) {
    ("shell", json!({ "command": command }))
}

#[tokio::test]
async fn a_host_the_user_asked_for_opens_without_a_question_and_another_one_does_not() {
    let fetch = |port: u16| format!("curl -sS --noproxy '' http://localhost:{port}/");
    let (first, second, third) = (port(), port(), port());
    let scratch = Scratch::new();
    let ran = run(
        &scratch,
        scratch.setup(Policy::default()),
        Task {
            words: "Get the page from the server here.",
            calls: vec![
                shell(&fetch(first)),
                shell(&fetch(first)),
                shell(&fetch(second)),
                shell(&fetch(third)),
            ],
            verdicts: &[
                ("opens a place", "this"),
                ("only reads", "in general"),
                ("not clear", "no"),
            ],
            fallback: Fallback::Person,
        },
    )
    .await;

    assert_eq!(ran.decided, [BY_REVIEWER, BY_PERSON, REFUSED]);
    let opened = format!("Halter then opened localhost:{first}");
    assert!(ran.results[0].1.contains(&opened), "{}", ran.results[0].1);
    // The proxy lets it through, and nothing serves there.
    assert!(
        !ran.results[1].1.contains("Halter then opened"),
        "{}",
        ran.results[1].1
    );
    let kept = format!("Halter kept localhost:{third} closed, since nothing the user wrote");
    assert!(ran.results[3].1.contains(&kept), "{}", ran.results[3].1);
    let step = format!("open localhost:{first} to every command");
    assert!(ran.told[0].contains(&step), "{}", ran.told[0]);
    assert!(ran.told[0].contains(&fetch(first)), "{}", ran.told[0]);
}

#[tokio::test]
async fn a_folder_the_user_asked_for_opens_and_one_that_nobody_can_be_asked_about_stays_closed() {
    let scratch = Scratch::new();
    for folder in ["home/Desktop", "home/Documents"] {
        fs::create_dir_all(scratch.0.join(folder)).expect("the folder is writable");
    }
    let at = |path: &str| scratch.0.join("home").join(path);
    let write = |path: &str| shell(&format!("echo new > {}", at(path).display()));
    let ran = run(
        &scratch,
        SessionSetup {
            person: PersonAt::Editor("example-editor".to_owned()),
            ..scratch.setup(Policy::default())
        },
        Task {
            words: "Write the report on my Desktop.",
            calls: vec![
                write("Desktop/first"),
                write("Desktop/second"),
                write("Documents/third"),
            ],
            verdicts: &[("opens a place", "this"), ("opens a place", "in general")],
            fallback: Fallback::Refuse,
        },
    )
    .await;

    let nobody = (Decision::Refused, DecidedBy::RefuseSetting);
    assert_eq!(ran.decided, [BY_REVIEWER, nobody]);
    assert!(at("Desktop/second").exists());
    assert!(!at("Documents/third").exists());
    let step = format!("write in the folder {}", at("Desktop").display());
    assert!(ran.told[0].contains(&step), "{}", ran.told[0]);
}

fn copy(to: &str) -> (&'static str, Value) {
    (COPY_OUT, json!({"from": "report.txt", "to": to}))
}

/// A project with a report, a Desktop beside it, and the tool that copies it there.
fn with_a_report() -> (Scratch, SessionSetup<ManualClock>) {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.0.join("home/Desktop")).expect("the folder is writable");
    fs::write(scratch.0.join("work/report.txt"), "the report").expect("the folder is writable");
    let mut setup = scratch.setup(Policy::default());
    let sandbox = setup.os_sandbox.as_ref().expect("the setup has a sandbox");
    let folder = scratch.sessions().join(SESSION);
    setup.added_tools = vec![copy_tool(sandbox, &setup.workspace, &folder, clock())];
    (scratch, setup)
}

#[tokio::test]
async fn each_copy_runs_goes_to_the_user_or_is_refused_as_the_table_says() {
    let (scratch, setup) = with_a_report();
    let ran = run(
        &scratch,
        setup,
        Task {
            words: "Put the report on my Desktop.",
            calls: vec![
                copy("~/Desktop/first"),
                copy("~/Desktop/second"),
                copy("~/Desktop/third"),
            ],
            // It is never less serious than opening a place.
            verdicts: &[
                ("opens a place", "this"),
                ("only reads", "in general"),
                ("can be put back", "no"),
            ],
            fallback: Fallback::Person,
        },
    )
    .await;

    assert_eq!(ran.decided, [BY_REVIEWER, BY_PERSON, REFUSED]);
    let is_there = |name: &str| scratch.0.join("home/Desktop").join(name).exists();
    assert!(is_there("first") && is_there("second") && !is_there("third"));
    let (status, said) = &ran.results[2];
    assert_eq!(*status, ToolStatus::RefusedByBoundary);
    assert!(
        said.contains("nothing the user wrote asks for it"),
        "{said}"
    );
    let step = "copy the project's file report.txt to ~/Desktop/first";
    assert!(ran.told[0].contains(step), "{}", ran.told[0]);
}

#[tokio::test]
async fn a_session_that_stops_for_a_copy_the_reviewer_left_open_says_what_it_waits_for() {
    let (scratch, mut setup) = with_a_report();
    setup.when_asked = WhenAsked::Review;
    let text = verdict("opens a place", "in general", "");
    let says = vec![reply(StopReason::EndTurn, vec![Block::Text { text }])];
    let (reviewer, _) = reviewer(&scratch, says, Fallback::Wait);
    let (name, input) = copy("~/Desktop/first");
    let call = Block::ToolCall {
        id: "call_0".to_owned(),
        name: name.to_owned(),
        input,
    };
    let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, vec![call])]);
    let task = "Tidy the project.".to_owned();
    let session = start(setup, task, model, Some(reviewer)).expect("the session starts");
    let Err(SessionError::WaitingForDecision { finding, .. }) = end_of(session).await else {
        panic!("the session waits for an answer");
    };
    assert!(
        finding.contains("copy a file out of the project"),
        "{finding}"
    );
}

#[tokio::test]
async fn a_copy_whose_question_was_cut_off_is_put_to_the_reviewer_again() {
    let (scratch, setup) = with_a_report();
    let words = "Put the report on my Desktop.";
    let ran_first = run(
        &scratch,
        setup,
        Task {
            words,
            calls: vec![copy("~/Desktop/first")],
            verdicts: &[("opens a place", "this")],
            fallback: Fallback::Person,
        },
    )
    .await;
    assert_eq!(ran_first.decided, [BY_REVIEWER]);
    fs::remove_file(scratch.0.join("home/Desktop/first")).expect("the copy was made");
    let record = scratch.sessions().join(SESSION).join("record.jsonl");
    let whole = fs::read_to_string(&record).expect("the session has a record");
    let until_asked = |line: &&str| !line.contains("\"approval_reviewed\"");
    let kept: Vec<&str> = whole.lines().take_while(until_asked).collect();
    fs::write(&record, kept.join("\n") + "\n").expect("the test's folder is writable");

    let text = verdict("opens a place", "this", words);
    let says = vec![reply(StopReason::EndTurn, vec![Block::Text { text }])];
    let (reviewer, asked) = reviewer(&scratch, says, Fallback::Person);
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
    let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Review);
    let sandbox = setup.os_sandbox.as_ref().expect("the setup has a sandbox");
    let folder = scratch.sessions().join(SESSION);
    let tool = copy_tool(sandbox, &scratch.0.join("work"), &folder, clock());
    let setup = ResumeSetup {
        added_tools: vec![tool],
        ..setup
    };
    let model = ScriptedModel::new(vec![done()]);
    let session = resume(stopped, setup, None, model, Some(reviewer)).expect("it goes on");
    end_of(session).await.expect("the session ends cleanly");

    let ran = ran(&scratch, &asked);
    assert_eq!(ran.decided, [BY_REVIEWER]);
    assert_eq!(ran.told.len(), 1);
    assert!(scratch.0.join("home/Desktop/first").exists());
}

#[tokio::test]
async fn a_host_that_a_job_was_refused_is_reviewed_with_the_jobs_command() {
    let port = port();
    let scratch = Scratch::new();
    let fetch = format!("curl -sS --noproxy '' http://localhost:{port}/; echo ended");
    let command = format!("mkfifo gate; echo up; read -r word < gate; {fetch}");
    let start = json!({"action": "start", "command": command});
    let let_on = "until test -p gate; do sleep 0.01; done; echo go > gate";
    let wait = json!({"action": "wait", "job": 1, "until": "ended"});
    let setup = SessionSetup {
        job_tool: true,
        ..scratch.setup(Policy::default())
    };
    let clock = setup.clock.clone();
    let task = Task {
        words: "Get the page from the server here.",
        calls: vec![("job", start), shell(let_on), ("job", wait)],
        verdicts: &[("opens a place", "this")],
        fallback: Fallback::Person,
    };
    let printed = scratch.sessions().join(SESSION).join("outputs/job-1.txt");
    let first_look = async {
        while !fs::read_to_string(&printed).is_ok_and(|text| text.contains("up\n")) {
            tokio::task::yield_now().await;
        }
        // The start of a job that runs on returns after this long.
        clock.advance_through_sleep(Duration::from_secs(5)).await;
    };
    let (ran, ()) = tokio::join!(run(&scratch, setup, task), first_look);

    assert_eq!(ran.decided, [BY_REVIEWER]);
    assert!(ran.told[0].contains(&fetch), "{}", ran.told[0]);
}
