//! Runs sessions in the sandbox whose commands ask for a credential while a reviewer answers, and
//! checks who is asked about its first use and what each answer does.

use std::collections::BTreeMap;
use std::ffi::OsString;

use halter_core::approval::{DecidedBy, Decision, Finding, Question};
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry};
use halter_core::grant_use::GrantUse;
use halter_core::model::{Block, ModelFailure, ModelReply, StopReason};
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::resume::{ResumeDecision, StoppedSession, resume};
use halter_core::reviewer::{Fallback, ReviewForm, Reviewer};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, OpenSessionHandle, SessionError, SessionSetup, open};
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use crate::failed_snapshot::TOKEN;
use crate::host_question::{
    SESSION, Scratch, allowing_reviewer, done, end_of, prompt_end, reply, resume_setup, send,
};
use crate::support::while_it_goes_on;

const KEY: &str = "CI_TOKEN";

/// A call that is given the credential.
fn with_the_key(id: &str) -> Result<ModelReply, ModelFailure> {
    given_the_key(id, "echo \"${CI_TOKEN:+it is set}.\"")
}

/// A call of `command` that is given the credential.
fn given_the_key(id: &str, command: &str) -> Result<ModelReply, ModelFailure> {
    let input = json!({"command": command, "grants": [KEY]});
    let call = Block::ToolCall {
        id: id.to_owned(),
        name: "shell".to_owned(),
        input,
    };
    reply(StopReason::ToolUse, vec![call])
}

fn granting(sandbox: SessionSandbox) -> SessionSandbox {
    let granted = sandbox.granting(
        &[KEY.to_owned()],
        [(OsString::from(KEY), OsString::from(TOKEN))],
        &BTreeMap::from([(KEY.to_owned(), GrantUse::Ask)]),
        &[],
    );
    granted.expect("the credential is granted")
}

fn setup(scratch: &Scratch) -> SessionSetup<ManualClock> {
    let mut setup = scratch.setup(Policy::default());
    setup.os_sandbox = setup.os_sandbox.map(granting);
    setup.when_asked = WhenAsked::Review;
    setup
}

/// A reviewer whose table lets each of `calls` commands run, with what records what it is asked.
fn reviewer(
    scratch: &Scratch,
    calls: usize,
    fallback: Fallback,
) -> (Reviewer<ScriptedModel>, ScriptedModel) {
    let runs = || {
        let text = "does: only reads\nasked: in general".to_owned();
        reply(StopReason::EndTurn, vec![Block::Text { text }])
    };
    let model = ScriptedModel::new((0..calls).map(|_| runs()).collect());
    let reviewer = Reviewer {
        model: model.clone(),
        fallback,
        form: ReviewForm::TwoAnswers,
        ..allowing_reviewer(scratch).0
    };
    (reviewer, model)
}

/// The next question, or none when the prompt ended first.
async fn next_question(session: &mut OpenSessionHandle) -> Option<Question> {
    while let Some(event) = session.events.recv().await {
        if let Event::Recorded(line) = event {
            match line.entry {
                Entry::ApprovalRequested { question, .. } => return Some(question),
                Entry::PromptEnded { .. } => return None,
                _ => {}
            }
        }
    }
    None
}

async fn answer(session: &OpenSessionHandle, call_id: &str, decision: Decision) {
    let call_id = call_id.to_owned();
    send(session, Command::Decide { call_id, decision }).await;
}

fn about_the_key() -> Question {
    Question::Keys {
        names: vec![KEY.to_owned()],
    }
}

fn outputs(scratch: &Scratch) -> Vec<String> {
    let lines = scratch.lines().into_iter();
    lines
        .filter_map(|line| match line.entry {
            Entry::ToolCallFinished { output, .. } => Some(output),
            _ => None,
        })
        .collect()
}

fn deciders(scratch: &Scratch) -> Vec<DecidedBy> {
    let lines = scratch.lines().into_iter();
    lines
        .filter_map(|line| match line.entry {
            Entry::ApprovalDecided { decided_by, .. } => Some(decided_by),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_first_use_of_a_key_asks_the_person_and_then_the_command_is_reviewed() {
    while_it_goes_on(async {
        for (person, fallback, by) in [
            (PersonAt::Terminal, Fallback::Person, DecidedBy::Person),
            (
                PersonAt::PerhapsEditor("example-editor".to_owned()),
                Fallback::Refuse,
                DecidedBy::Editor,
            ),
        ] {
            let scratch = Scratch::new();
            let (reviewer, asked) = reviewer(&scratch, 2, fallback);
            let mut setup = setup(&scratch);
            setup.person = person;
            let model =
                ScriptedModel::new(vec![with_the_key("call_1"), with_the_key("call_2"), done()]);
            let mut session = open(setup, model, Some(reviewer)).expect("the session opens");
            send(&session, Command::Message("look at the build".to_owned())).await;

            assert_eq!(next_question(&mut session).await, Some(about_the_key()));
            assert_eq!(asked.requests().len(), 0);
            answer(&session, "call_1", Decision::Allowed).await;
            assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
            send(&session, Command::Close).await;
            session.finish().await.expect("the session ends cleanly");

            assert_eq!(asked.requests().len(), 2);
            assert_eq!(
                deciders(&scratch),
                [by, DecidedBy::Reviewer, DecidedBy::Reviewer]
            );
            for output in outputs(&scratch) {
                assert!(output.contains("it is set."), "{output}");
            }
        }
    })
    .await;
}

#[tokio::test]
async fn a_no_to_a_key_holds_until_the_user_writes_again() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let (reviewer, asked) = reviewer(&scratch, 1, Fallback::Person);
        let model = ScriptedModel::new(vec![
            with_the_key("call_1"),
            with_the_key("call_2"),
            done(),
            with_the_key("call_3"),
            done(),
        ]);
        let mut session = open(setup(&scratch), model, Some(reviewer)).expect("the session opens");
        send(&session, Command::Message("look at the build".to_owned())).await;

        assert_eq!(next_question(&mut session).await, Some(about_the_key()));
        answer(&session, "call_1", Decision::Refused).await;
        assert_eq!(next_question(&mut session).await, None);
        send(&session, Command::Message("use the token".to_owned())).await;
        assert_eq!(next_question(&mut session).await, Some(about_the_key()));
        answer(&session, "call_3", Decision::Allowed).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");

        assert_eq!(asked.requests().len(), 1);
        let outputs = outputs(&scratch);
        assert!(outputs[0].contains("credential CI_TOKEN"), "{}", outputs[0]);
        assert!(
            outputs[1].contains("said no to giving CI_TOKEN"),
            "{}",
            outputs[1]
        );
        assert!(outputs[2].contains("it is set."), "{}", outputs[2]);
    })
    .await;
}

#[tokio::test]
async fn a_key_is_refused_at_once_where_nobody_is_there_to_ask() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let (reviewer, asked) = reviewer(&scratch, 0, Fallback::Refuse);
        let mut setup = setup(&scratch);
        setup.person = PersonAt::Nowhere;
        let model = ScriptedModel::new(vec![with_the_key("call_1"), done()]);
        let task = "look at the build".to_owned();
        let session = halter_core::session::start(setup, task, model, Some(reviewer))
            .expect("the session starts");
        let end = end_of(session).await.expect("the prompt runs");
        assert_eq!(end, EndReason::Completed);
        assert_eq!(asked.requests().len(), 0);
        assert_eq!(deciders(&scratch), [DecidedBy::RefuseSetting]);
    })
    .await;
}

#[tokio::test]
async fn a_yes_to_a_key_in_a_resume_lets_no_command_run_that_the_reviewer_has_not_read() {
    while_it_goes_on(async {
        // An editor that starts such a session leaves the question to a resume too.
        let editor = PersonAt::PerhapsEditor("example-editor".to_owned());
        for (person, decision, reviews) in [
            (PersonAt::Nowhere, Decision::Allowed, 1),
            (editor, Decision::Refused, 0),
        ] {
            let scratch = Scratch::new();
            let (first, _) = reviewer(&scratch, 0, Fallback::Wait);
            let mut setup = setup(&scratch);
            setup.person = person;
            let model = ScriptedModel::new(vec![with_the_key("call_1")]);
            let task = "look at the build".to_owned();
            let session = halter_core::session::start(setup, task, model, Some(first))
                .expect("the session starts");
            let stopped = end_of(session).await;
            assert!(
                matches!(&stopped, Err(SessionError::WaitingForDecision { call_id, .. })
                    if call_id == "call_1"),
                "{stopped:?}"
            );

            // The first resume brings no answer, so the same question waits on.
            for given in [None, Some(decision)] {
                let answered = given.is_some();
                let (second, asked) = reviewer(&scratch, reviews, Fallback::Wait);
                let stopped =
                    StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
                let mut setup = resume_setup(&scratch, Policy::default(), WhenAsked::Review);
                setup.os_sandbox = setup.os_sandbox.map(granting);
                setup.decision = given.map(|decision| ResumeDecision {
                    call_id: "call_1".to_owned(),
                    decision,
                });
                let model = ScriptedModel::new(vec![done()]);
                let session =
                    resume(stopped, setup, None, model, Some(second)).expect("the session resumes");
                let end = end_of(session).await;
                if answered {
                    assert_eq!(end.expect("the prompt runs"), EndReason::Completed);
                    assert_eq!(asked.requests().len(), reviews);
                } else {
                    assert!(
                        matches!(&end, Err(SessionError::WaitingForDecision { .. })),
                        "{end:?}"
                    );
                    let lines = scratch.lines().into_iter();
                    let questions =
                        lines.filter(|line| matches!(line.entry, Entry::ApprovalRequested { .. }));
                    assert_eq!(questions.count(), 1);
                }
            }
            let ran = outputs(&scratch)[0].contains("it is set.");
            assert_eq!(ran, decision == Decision::Allowed);
        }
    })
    .await;
}

#[tokio::test]
async fn a_question_about_a_key_says_that_halter_cant_read_the_command_only_where_the_table_rules()
{
    while_it_goes_on(async {
        for form in [ReviewForm::TwoAnswers, ReviewForm::AllowOrDeny] {
            let scratch = Scratch::new();
            let is_by_the_table = form == ReviewForm::TwoAnswers;
            let reviewer = Reviewer {
                form,
                ..reviewer(&scratch, 1, Fallback::Person).0
            };
            let call = given_the_key("call_1", "\"$(printf echo)\" hello");
            let model = ScriptedModel::new(vec![call, done()]);
            let mut session =
                open(setup(&scratch), model, Some(reviewer)).expect("the session opens");
            send(&session, Command::Message("look at the build".to_owned())).await;
            if is_by_the_table {
                assert_eq!(next_question(&mut session).await, Some(about_the_key()));
                answer(&session, "call_1", Decision::Allowed).await;
            }
            let Some(Question::Command { findings, .. }) = next_question(&mut session).await else {
                panic!("the command is asked about");
            };
            let says_so = |finding: &Finding| matches!(finding, Finding::Unreadable { .. });
            assert_eq!(
                findings.iter().any(says_so),
                is_by_the_table,
                "{findings:?}"
            );
            send(&session, Command::Cancel).await;
            assert_eq!(prompt_end(&mut session.events).await, EndReason::Cancelled);
            send(&session, Command::Close).await;
            session.finish().await.expect("the session ends cleanly");
        }
    })
    .await;
}

#[tokio::test]
async fn only_the_table_leaves_the_first_use_of_a_key_to_a_question_of_its_own() {
    while_it_goes_on(async {
        for (when_asked, form) in [
            (WhenAsked::Ask, ReviewForm::TwoAnswers),
            (WhenAsked::Review, ReviewForm::AllowOrDeny),
        ] {
            let scratch = Scratch::new();
            let (reviewer, reviewing) = reviewer(&scratch, 1, Fallback::Refuse);
            let mut setup = setup(&scratch);
            setup.when_asked = when_asked;
            let model = ScriptedModel::new(vec![with_the_key("call_1"), done()]);
            let reviewer = Reviewer { form, ..reviewer };
            let mut session = open(setup, model, Some(reviewer)).expect("the session opens");
            send(&session, Command::Message("look at the build".to_owned())).await;
            let question = next_question(&mut session).await;
            assert!(
                matches!(question, Some(Question::Command { .. })),
                "{question:?}"
            );
            let is_reviewed = when_asked == WhenAsked::Review;
            if !is_reviewed {
                answer(&session, "call_1", Decision::Refused).await;
            }
            assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
            send(&session, Command::Close).await;
            session.finish().await.expect("the session ends cleanly");
            assert_eq!(reviewing.requests().len(), usize::from(is_reviewed));
        }
    })
    .await;
}

#[tokio::test]
async fn a_command_asked_about_before_the_table_ruled_still_needs_a_person_for_its_key() {
    while_it_goes_on(async {
        for answered in [None, Some(Decision::Allowed)] {
            let scratch = Scratch::new();
            let mut setup = setup(&scratch);
            setup.when_asked = WhenAsked::Wait;
            let model = ScriptedModel::new(vec![with_the_key("call_1")]);
            let task = "look at the build".to_owned();
            let session =
                halter_core::session::start(setup, task, model, None).expect("the session starts");
            let stopped = end_of(session).await;
            assert!(
                matches!(&stopped, Err(SessionError::WaitingForDecision { .. })),
                "{stopped:?}"
            );

            // The reviewer would let it run, so the test fails if it is asked.
            let (reviewer, asked) = reviewer(&scratch, 1, Fallback::Wait);
            let stopped =
                StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
            let mut setup = resume_setup(&scratch, Policy::default(), WhenAsked::Review);
            setup.os_sandbox = setup.os_sandbox.map(granting);
            setup.decision = answered.map(|decision| ResumeDecision {
                call_id: "call_1".to_owned(),
                decision,
            });
            let model = ScriptedModel::new(vec![done()]);
            let session =
                resume(stopped, setup, None, model, Some(reviewer)).expect("the session resumes");
            let end = end_of(session).await;

            assert_eq!(asked.requests().len(), 0);
            if answered.is_some() {
                assert_eq!(end.expect("the prompt runs"), EndReason::Completed);
                assert!(outputs(&scratch)[0].contains("it is set."));
            } else {
                assert!(
                    matches!(&end, Err(SessionError::WaitingForDecision { .. })),
                    "{end:?}"
                );
                assert_eq!(outputs(&scratch), [""; 0]);
            }
        }
    })
    .await;
}
