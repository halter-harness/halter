//! Runs sessions in the sandbox whose commands ask for a credential while a reviewer answers, and
//! checks who is asked about its first use and what each answer does.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;

use halter_core::approval::{DecidedBy, Decision, Finding, Question};
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, SessionChange};
use halter_core::grant_use::GrantUse;
use halter_core::model::{Block, ModelFailure, ModelReply, StopReason};
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::resume::{ResumeDecision, StoppedSession, resume};
use halter_core::reviewer::{Fallback, Reviewer};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, OpenSessionHandle, SessionError, SessionSetup, open};
use halter_core::used_words::WordsCount;
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use crate::failed_snapshot::TOKEN;
use crate::host_question::{
    SESSION, Scratch, allowing_reviewer, done, end_of, prompt_end, reply, resume_setup, send,
};
use crate::key_server::filling;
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
    setup_with(scratch, granting)
}

/// A session with a reviewer in the sandbox that `give` turns the usual one into.
fn setup_with(
    scratch: &Scratch,
    give: fn(SessionSandbox) -> SessionSandbox,
) -> SessionSetup<ManualClock> {
    let mut setup = scratch.setup(Policy::default());
    setup.os_sandbox = setup.os_sandbox.map(give);
    setup.when_asked = WhenAsked::Review;
    setup
}

/// A reviewer that allows each of `calls` commands, with what records what it is asked.
fn reviewer(
    scratch: &Scratch,
    calls: usize,
    fallback: Fallback,
) -> (Reviewer<ScriptedModel>, ScriptedModel) {
    let allows = || {
        let text = "allow\nquote: look at the build".to_owned();
        reply(StopReason::EndTurn, vec![Block::Text { text }])
    };
    let model = ScriptedModel::new((0..calls).map(|_| allows()).collect());
    let reviewer = Reviewer {
        model: model.clone(),
        fallback,
        words_count: WordsCount::Once,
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
        servers: BTreeMap::new(),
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

/// A call that gets a stand-in for the credential and names `server` for it.
fn with_a_stand_in(id: &str, server: &str) -> Result<ModelReply, ModelFailure> {
    let input = json!({"command": "echo done", "grants": [format!("{KEY}@{server}")]});
    let call = Block::ToolCall {
        id: id.to_owned(),
        name: "shell".to_owned(),
        input,
    };
    reply(StopReason::ToolUse, vec![call])
}

/// A sandbox whose commands get a stand-in for the credential, which they may use without a question.
fn giving_a_stand_in(sandbox: SessionSandbox) -> SessionSandbox {
    let granted = sandbox.granting(
        &[KEY.to_owned()],
        [(OsString::from(KEY), OsString::from(TOKEN))],
        &BTreeMap::from([(KEY.to_owned(), GrantUse::Free)]),
        &[],
    );
    let granted = granted.expect("the credential is granted");
    granted
        .giving_stand_ins(&BTreeMap::new(), &[], || Ok(filling("")))
        .expect("the credential can have a stand-in")
}

/// Checks that under `when_asked` the person is asked once about each server that only the model named
/// for a key, and that a second call for the same server runs without a question. A reviewer counts the
/// user's words by `words_count`.
async fn asks_once_for_each_server(when_asked: WhenAsked, words_count: WordsCount) {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let (mut reviewer, asked) = reviewer(&scratch, 2, Fallback::Person);
        reviewer.words_count = words_count;
        let mut setup = setup_with(&scratch, giving_a_stand_in);
        setup.when_asked = when_asked;
        let model = ScriptedModel::new(vec![
            with_a_stand_in("call_1", "ci.shop.example"),
            with_a_stand_in("call_2", "ci.shop.example"),
            with_a_stand_in("call_3", "files.shop.example"),
            done(),
        ]);
        let is_reviewed = when_asked == WhenAsked::Review;
        let reviewer = is_reviewed.then_some(reviewer);
        let mut session = open(setup, model, reviewer).expect("the session opens");
        send(&session, Command::Message("look at the build".to_owned())).await;

        for (call_id, server) in [
            ("call_1", "ci.shop.example"),
            ("call_3", "files.shop.example"),
        ] {
            let servers = vec![server.to_owned()];
            let finding = Finding::Grant {
                name: KEY.to_owned(),
                servers: servers.clone(),
            };
            match next_question(&mut session).await {
                Some(Question::Keys { servers: named, .. }) if is_reviewed => {
                    assert_eq!(named, BTreeMap::from([(KEY.to_owned(), servers)]));
                    answer(&session, call_id, Decision::Allowed).await;
                    // The reviewer then reads the command.
                    let next = next_question(&mut session).await;
                    assert!(matches!(next, Some(Question::Command { .. })), "{next:?}");
                }
                Some(Question::Command { findings, .. }) if !is_reviewed => {
                    assert_eq!(findings, [finding]);
                    answer(&session, call_id, Decision::Allowed).await;
                }
                other => panic!("{when_asked:?} {call_id}: {other:?}"),
            }
        }
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        assert_eq!(asked.requests().len(), if is_reviewed { 2 } else { 0 });
        assert_eq!(outputs(&scratch).len(), 3);
        for output in outputs(&scratch) {
            assert!(output.contains("done"), "{output}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_server_that_only_the_model_named_needs_one_yes_though_the_key_is_free_to_use() {
    asks_once_for_each_server(WhenAsked::Ask, WordsCount::Always).await;
}

#[tokio::test]
async fn in_the_mode_allow_the_person_says_yes_to_a_server_that_only_the_model_named() {
    asks_once_for_each_server(WhenAsked::Review, WordsCount::Once).await;
}

#[tokio::test]
async fn the_older_reviewer_setting_leaves_a_server_that_only_the_model_named_to_the_person() {
    asks_once_for_each_server(WhenAsked::Review, WordsCount::Always).await;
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
async fn what_the_user_wrote_right_after_a_no_counts_for_the_next_call_of_the_same_reply() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let (reviewer, _) = reviewer(&scratch, 1, Fallback::Person);
        let (mut both, second) = (
            with_the_key("call_1").expect("a reply"),
            with_the_key("call_2").expect("a reply"),
        );
        both.blocks.extend(second.blocks);
        let model = ScriptedModel::new(vec![Ok(both), done()]);
        let mut session = open(setup(&scratch), model, Some(reviewer)).expect("the session opens");
        send(&session, Command::Message("look at the build".to_owned())).await;

        assert_eq!(next_question(&mut session).await, Some(about_the_key()));
        answer(&session, "call_1", Decision::Refused).await;
        send(&session, Command::Message("use the token".to_owned())).await;
        assert_eq!(next_question(&mut session).await, Some(about_the_key()));
        answer(&session, "call_2", Decision::Allowed).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        let outputs = outputs(&scratch);
        assert!(outputs[1].contains("it is set."), "{}", outputs[1]);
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
async fn only_the_mode_allow_leaves_the_first_use_of_a_key_to_a_question_of_its_own() {
    while_it_goes_on(async {
        for (when_asked, words_count) in [
            (WhenAsked::Ask, WordsCount::Once),
            (WhenAsked::Review, WordsCount::Always),
        ] {
            let scratch = Scratch::new();
            let (reviewer, reviewing) = reviewer(&scratch, 1, Fallback::Refuse);
            let mut setup = setup(&scratch);
            setup.when_asked = when_asked;
            let model = ScriptedModel::new(vec![with_the_key("call_1"), done()]);
            let reviewer = Reviewer {
                words_count,
                ..reviewer
            };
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
async fn a_command_asked_about_before_the_mode_allow_still_needs_a_person_for_its_key() {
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
                let lines = scratch.lines();
                let asked_last = lines.iter().rev().find_map(|line| match &line.entry {
                    Entry::ApprovalRequested { question, .. } => Some(question),
                    _ => None,
                });
                assert_eq!(asked_last, Some(&about_the_key()));
            }
        }
    })
    .await;
}

#[tokio::test]
async fn a_server_that_the_model_named_before_a_resume_is_no_question_for_the_reviewer() {
    while_it_goes_on(async {
        for words_count in [WordsCount::Once, WordsCount::Always] {
            let scratch = Scratch::new();
            let mut setup = setup_with(&scratch, giving_a_stand_in);
            setup.when_asked = WhenAsked::Wait;
            let model = ScriptedModel::new(vec![with_a_stand_in("call_1", "ci.shop.example")]);
            let task = "look at the build".to_owned();
            let session =
                halter_core::session::start(setup, task, model, None).expect("the session starts");
            end_of(session).await.expect_err("the session waits");

            // The reviewer would let it run, so the test fails if it is asked.
            let (mut reviewer, asked) = reviewer(&scratch, 1, Fallback::Wait);
            reviewer.words_count = words_count;
            let stopped =
                StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
            let mut setup = resume_setup(&scratch, Policy::default(), WhenAsked::Review);
            setup.os_sandbox = setup.os_sandbox.map(giving_a_stand_in);
            let model = ScriptedModel::new(vec![done()]);
            let session =
                resume(stopped, setup, None, model, Some(reviewer)).expect("the session resumes");
            let end = end_of(session).await;
            assert!(
                matches!(&end, Err(SessionError::WaitingForDecision { .. })),
                "{words_count:?}: {end:?}"
            );
            assert_eq!(asked.requests().len(), 0, "{words_count:?}");
            assert_eq!(outputs(&scratch), [""; 0], "{words_count:?}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_yes_that_named_a_server_gives_no_command_the_key_itself_after_a_resume() {
    while_it_goes_on(async {
        for (servers, runs) in [("", true), (",\"servers\":[\"a.example\"]", false)] {
            let scratch = Scratch::new();
            let mut first = setup(&scratch);
            first.when_asked = WhenAsked::Wait;
            let model = ScriptedModel::new(vec![with_the_key("call_1")]);
            let task = "look at the build".to_owned();
            let session =
                halter_core::session::start(first, task, model, None).expect("the session starts");
            end_of(session).await.expect_err("the session waits");
            let record = scratch.sessions().join(SESSION).join("record.jsonl");
            let text = fs::read_to_string(&record).expect("the session has a record");
            let named = text.replace(
                "\"finding\":\"grant\",\"name\":\"CI_TOKEN\"",
                &format!("\"finding\":\"grant\",\"name\":\"CI_TOKEN\"{servers}"),
            );
            assert_eq!(named == text, runs);
            fs::write(&record, named).expect("the record is written");

            let stopped =
                StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
            let mut setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
            setup.os_sandbox = setup.os_sandbox.map(granting);
            setup.decision = Some(ResumeDecision {
                call_id: "call_1".to_owned(),
                decision: Decision::Allowed,
            });
            let model = ScriptedModel::new(vec![done()]);
            let session = resume(stopped, setup, None, model, None::<Reviewer<ScriptedModel>>)
                .expect("the session resumes");
            let end = end_of(session).await;
            if runs {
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

#[tokio::test]
async fn a_yes_to_a_server_holds_after_a_resume_only_for_the_script_it_showed() {
    while_it_goes_on(async {
        for (changed, said) in [(false, "deployed"), (true, "changed")] {
            let scratch = Scratch::new();
            let script = scratch.0.join("work/deploy.sh");
            fs::write(&script, "echo deployed\n").expect("the script is written");
            let mut first = setup_with(&scratch, giving_a_stand_in);
            first.when_asked = WhenAsked::Wait;
            let input = json!({"command": "sh deploy.sh",
                               "grants": [format!("{KEY}@ci.shop.example")]});
            let call = Block::ToolCall {
                id: "call_1".to_owned(),
                name: "shell".to_owned(),
                input,
            };
            let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, vec![call])]);
            let task = "look at the build".to_owned();
            let session =
                halter_core::session::start(first, task, model, None).expect("the session starts");
            end_of(session).await.expect_err("the session waits");
            if changed {
                fs::write(&script, "echo deployed twice\n").expect("the script is written");
            }

            let stopped =
                StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
            let mut setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
            setup.os_sandbox = setup.os_sandbox.map(giving_a_stand_in);
            setup.decision = Some(ResumeDecision {
                call_id: "call_1".to_owned(),
                decision: Decision::Allowed,
            });
            let model = ScriptedModel::new(vec![done()]);
            let session = resume(stopped, setup, None, model, None::<Reviewer<ScriptedModel>>)
                .expect("the session resumes");
            let end = end_of(session).await.expect("the prompt runs");
            assert_eq!(end, EndReason::Completed);
            let output = &outputs(&scratch)[0];
            assert!(output.contains(said), "{output}");
            assert_eq!(output.contains("deployed"), !changed, "{output}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_session_that_was_switched_to_the_mode_allow_asks_about_the_key_on_its_own_too() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let (allowing, _) = reviewer(&scratch, 1, Fallback::Person);
        let opened_by_the_older_setting = Reviewer {
            words_count: WordsCount::Always,
            ..allowing
        };
        let mut setup = setup(&scratch);
        setup.when_asked = WhenAsked::Ask;
        let model = ScriptedModel::new(vec![with_the_key("call_1"), done()]);
        let mut session =
            open(setup, model, Some(opened_by_the_older_setting)).expect("the session opens");
        let to_allow = SessionChange {
            when_asked: Some(WhenAsked::Review),
            ..SessionChange::default()
        };
        send(&session, Command::Change(to_allow)).await;
        send(&session, Command::Message("look at the build".to_owned())).await;
        assert_eq!(next_question(&mut session).await, Some(about_the_key()));
        answer(&session, "call_1", Decision::Refused).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
    })
    .await;
}
