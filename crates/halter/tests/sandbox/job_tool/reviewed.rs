//! What the reviewer model is told of a job whose start it answers.

use halter_core::event::EndReason;
use halter_core::model::Message;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, SessionSetup, open};
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use super::call;
use super::pause::setup;
use super::ports::while_halter_looks;
use crate::host_question::{Scratch, allowing_reviewer, done, port, prompt_end, send};
use crate::support::within_3_seconds;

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
    let start = json!({"action": "start", "command": "echo deploy", "ports": [port]});
    let model = ScriptedModel::new(vec![call("job", start), done()]);
    let mut session = open(setup, model, Some(reviewer)).expect("the session opens");

    send(&session, Command::Message("fetch the page".to_owned())).await;
    let ended = while_halter_looks(&clock, prompt_end(&mut session.events));
    assert_eq!(within_3_seconds(ended).await, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");

    let requests = asked.requests();
    let [Message::User { text, .. }] = requests[0].messages.as_slice() else {
        panic!("a review is one user message: {requests:?}");
    };
    let told = format!(
        "\nIt starts as a background job, which runs on until it ends or the session closes. The \
         user's browser can open what it serves on port {port}.\n"
    );
    assert!(text.contains(&told), "{text}");
}
