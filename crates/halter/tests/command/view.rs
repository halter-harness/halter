//! Sessions whose model looks at a picture or a PDF, from the command line to the bytes the model
//! server gets.

use std::fs;

use halter_core::event::ToolStatus;
use serde_json::{Value, json};

use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output, statuses};
use crate::web_search::{offered, set_policy};

/// A picture of one red pixel.
pub(crate) const RED_PIXEL: &[u8] =
    b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\
    \x90wS\xde\0\0\0\x0cIDATx\x9cc\xf8\xcf\xc0\0\0\x03\x01\x01\0\xc9\xfe\x92\xef\0\0\0\0IEND\
    \xaeB`\x82";

/// A workspace with a picture, and a model that reads pictures.
pub(crate) fn with_a_picture(model: &ModelServer) -> Scratch {
    let scratch = Scratch::on_disk(&model.base_url);
    fs::write(scratch.workspace().join("red.png"), RED_PIXEL).unwrap();
    let profile = scratch.path().join("profile.toml");
    let text = fs::read_to_string(&profile).unwrap();
    let text = text.replace("[model]\n", "[model]\nreads_pictures = true\n");
    assert!(text.contains("reads_pictures"));
    fs::write(profile, text).unwrap();
    scratch
}

fn look(id: &str) -> Reply {
    tool_call(id, "view", &json!({"path": "red.png"}))
}

/// How many pictures a request holds.
pub(crate) fn pictures(body: &Value) -> usize {
    body.to_string()
        .matches("data:image/png;base64,iVBOR")
        .count()
}

#[test]
fn a_picture_the_model_asks_for_is_in_its_next_request_also_after_a_resume() {
    let model = ModelServer::start(vec![
        look("c1"),
        text("A red picture."),
        look("c2"),
        text("Still red."),
    ]);
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "[search]\nenabled = false");

    let done = output(scratch.run("What is in red.png?", &["--sandbox", "os"]));
    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
    let done = output(scratch.resume(&["And now?"]));
    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));

    let requests = model.requests();
    let sent: Vec<usize> = requests.iter().map(|sent| pictures(&sent.body)).collect();
    assert_eq!(sent, [0, 1, 1, 2]);
    assert_eq!(
        statuses(&scratch.lines()),
        [ToolStatus::Completed, ToolStatus::Completed]
    );
}

#[test]
fn a_session_with_no_sandbox_shows_files_only_while_the_policy_says_so() {
    let model = ModelServer::start(vec![
        look("c1"),
        text("A red picture."),
        look("c2"),
        text("I can't look."),
    ]);
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "view_in_container = true");

    let done = output(scratch.run("What is in red.png?", &["--sandbox", "outside"]));
    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
    set_policy(&scratch, "");
    let done = output(scratch.resume(&["And now?"]));
    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));

    let requests = model.requests();
    assert_eq!(offered(&requests[0].body), ["shell", "edit", "view"]);
    let sent: Vec<usize> = requests.iter().map(|sent| pictures(&sent.body)).collect();
    assert_eq!(sent, [0, 1, 1, 1]);
    assert_eq!(statuses(&scratch.lines())[0], ToolStatus::Completed);
    assert_eq!(statuses(&scratch.lines())[1], ToolStatus::RefusedByBoundary);
}

#[test]
fn a_session_that_began_without_the_tool_gets_none_later() {
    let model = ModelServer::start(vec![text("Hello."), look("c1"), text("I can't look.")]);
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "");
    let done = output(scratch.run("Say hello.", &["--sandbox", "outside"]));
    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
    set_policy(&scratch, "view_in_container = true");
    let done = output(scratch.resume(&["What is in red.png?"]));
    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));

    let requests = model.requests();
    assert_eq!(offered(&requests[1].body), ["shell", "edit"]);
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::Rejected]);
}
