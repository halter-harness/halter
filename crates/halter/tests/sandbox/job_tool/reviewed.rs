//! What the reviewer model is told of a job whose start it answers.

use halter_core::event::EndReason;
use halter_core::model::Message;
use halter_core::resume::resume;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, SessionError, SessionSetup, open, start};
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use super::killed::stopped;
use super::pause::setup;
use super::ports::while_halter_looks;
use super::{Reply, call};
use crate::free_port::port;
use crate::host_question::{Scratch, allowing_reviewer, done, prompt_end, resume_setup, send};
use crate::support::within_3_seconds;

/// The model's start of a job that serves `port` and that the policy of [`setup`] asks about.
fn deploy(port: u16) -> Reply {
    let start = json!({"action": "start", "command": "echo deploy", "ports": [port]});
    call("job", start)
}

/// Checks that `reviewer` was told of the job that serves `port`.
fn was_told_of_the_job(reviewer: &ScriptedModel, port: u16) {
    let requests = reviewer.requests();
    let [Message::User { text, .. }] = requests[0].messages.as_slice() else {
        panic!("a review is one user message: {requests:?}");
    };
    let told = format!(
        "\nIt starts as a background job, which runs on until it ends or the session closes. The \
         user's browser can open what it serves on port {port}.\n"
    );
    assert!(text.contains(&told), "{text}");
}

#[tokio::test]
async fn the_reviewer_is_told_that_a_command_starts_as_a_job_and_which_ports_it_serves() {
    let scratch = Scratch::new();
    let port = port();
    let (reviewer, asked) = allowing_reviewer(&scratch);
    let setup = SessionSetup {
        when_asked: WhenAsked::Review,
        ..setup(&scratch)
    };
    let clock = setup.clock.clone();
    let model = ScriptedModel::new(vec![deploy(port), done()]);
    let mut session = open(setup, model, Some(reviewer)).expect("the session opens");

    send(&session, Command::Message("fetch the page".to_owned())).await;
    let ended = while_halter_looks(&clock, prompt_end(&mut session.events));
    assert_eq!(within_3_seconds(ended).await, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");

    was_told_of_the_job(&asked, port);
}

#[tokio::test]
async fn the_reviewer_that_answers_on_a_resume_is_told_so_too() {
    let scratch = Scratch::new();
    let port = port();
    let setup = SessionSetup {
        when_asked: WhenAsked::Wait,
        ..setup(&scratch)
    };
    let policy = setup.policy.clone();
    let model = ScriptedModel::new(vec![deploy(port)]);
    let session = start(setup, "fetch the page".to_owned(), model, None);
    let ended = within_3_seconds(session.expect("the session starts").finish()).await;
    let waits = matches!(ended, Err(SessionError::WaitingForDecision { .. }));
    assert!(waits, "{ended:?}");

    let (reviewer, asked) = allowing_reviewer(&scratch);
    let setup = resume_setup(&scratch, policy, WhenAsked::Review);
    let clock = setup.clock.clone();
    let model = ScriptedModel::new(vec![done()]);
    let session = resume(stopped(&scratch), setup, None, model, Some(reviewer));
    let session = session.expect("the session resumes");
    let ended = while_halter_looks(&clock, session.finish());
    let ended = within_3_seconds(ended).await;

    assert_eq!(ended.expect("nothing stops it"), EndReason::Completed);
    was_told_of_the_job(&asked, port);
}
