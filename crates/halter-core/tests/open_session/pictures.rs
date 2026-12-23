//! Sends the pictures of a record with each request, from their copies in the session's folder.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use halter_core::context::{build_request, request_sha256};
use halter_core::event::{EndReason, Entry, Line};
use halter_core::model::{Message, ModelRequest, ToolResult};
use halter_core::picture::SavedPicture;
use halter_core::resume::{StoppedSession, resume};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::Command;
use halter_core::sha256::sha256_hex;
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use super::{
    Opened, SESSION, Scratch, done, kinds, reopened, resume_setup, shell, text_through,
    within_patience,
};

const FIRST: &[u8] = b"the first made-up picture";
const SECOND: &[u8] = b"the second one";

/// A closed session whose two calls gave back a picture each, with the copies in its folder.
async fn session_with_pictures() -> Scratch {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![
        shell("call_1", "true"),
        shell("call_2", "true"),
        done("seen"),
    ]);
    let mut session = Opened::new(&scratch, model);
    session
        .send(Command::Message("look at both".to_owned()))
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;

    fs::create_dir_all(copy(&scratch, "")).expect("the scratch folder is writable");
    let mut text = String::new();
    let mut left = vec![("2.png", SECOND), ("1.png", FIRST)];
    for mut line in scratch.lines() {
        if let Entry::ToolCallFinished { pictures, .. } = &mut line.entry {
            let (name, bytes) = left.pop().expect("there are two calls");
            fs::write(copy(&scratch, name), bytes).expect("the scratch folder is writable");
            pictures.push(saved(name, bytes));
        }
        text.push_str(&serde_json::to_string(&line).expect("a line converts to JSON"));
        text.push('\n');
    }
    fs::write(scratch.record_path(), text).expect("the scratch folder is writable");
    scratch
}

fn copy(scratch: &Scratch, name: &str) -> PathBuf {
    let record = scratch.record_path();
    let folder = record.parent().expect("the record is in a folder");
    folder.join("outputs").join(name)
}

fn saved(name: &str, bytes: &[u8]) -> SavedPicture {
    serde_json::from_value(json!({
        "file": format!("outputs/{name}"),
        "sha256": sha256_hex(bytes),
        "bytes": bytes.len(),
        "format": "png",
        "size": {"width": 640, "height": 480},
        "source_sha256": "a".repeat(64),
    }))
    .expect("the picture is one the record can hold")
}

/// Opens the session again, asks one more thing and closes it. Returns the request and the lines
/// that were added.
async fn ask_again(scratch: &Scratch) -> (ModelRequest, Vec<Line>) {
    let before = scratch.lines().len();
    let model = ScriptedModel::new(vec![done("yes")]);
    let mut session = reopened(scratch, model.clone());
    session
        .send(Command::Message("are they the same?".to_owned()))
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;
    let mut requests = model.requests();
    assert_eq!(requests.len(), 1);
    (requests.remove(0), scratch.lines().split_off(before))
}

fn results(request: &ModelRequest) -> Vec<&ToolResult> {
    request
        .messages
        .iter()
        .filter_map(|message| match message {
            Message::ToolResults { results } => Some(results),
            Message::User { .. } | Message::Assistant { .. } => None,
        })
        .flatten()
        .collect()
}

/// The bytes of each result's pictures.
fn bytes_sent(request: &ModelRequest) -> Vec<Vec<&[u8]>> {
    results(request)
        .into_iter()
        .map(|result| {
            let pictures = result.pictures.iter();
            pictures.map(|picture| picture.bytes.as_slice()).collect()
        })
        .collect()
}

#[tokio::test]
async fn a_request_holds_the_bytes_of_the_records_pictures() {
    let scratch = session_with_pictures().await;
    let (request, added) = ask_again(&scratch).await;

    assert_eq!(bytes_sent(&request), [[FIRST], [SECOND]]);
    assert!(!kinds(&added).contains(&"pictures_missing".to_owned()));
}

#[tokio::test]
async fn a_picture_whose_copy_is_gone_or_changed_gets_a_line_in_its_place() {
    type Harm = fn(&Scratch, &str);
    let gone: Harm = |scratch, name| fs::remove_file(copy(scratch, name)).unwrap();
    let as_long: Harm =
        |scratch, name| fs::write(copy(scratch, name), b"THE FIRST MADE-UP PICTURE").unwrap();
    let longer: Harm =
        |scratch, name| fs::write(copy(scratch, name), [FIRST, b"and more"].concat()).unwrap();
    // Halter would read the link's target outside any sandbox, so not even the same bytes count.
    let a_link: Harm = |scratch, name| {
        let target = scratch.0.join("target");
        fs::rename(copy(scratch, name), &target).unwrap();
        symlink(target, copy(scratch, name)).unwrap();
    };
    let a_pipe: Harm = |scratch, name| {
        let pipe = scratch.pipe("pipe");
        fs::rename(pipe, copy(scratch, name)).unwrap();
    };
    for harm in [gone, as_long, longer, a_link, a_pipe] {
        let scratch = session_with_pictures().await;
        harm(&scratch, "1.png");
        let (request, added) = ask_again(&scratch).await;

        assert_eq!(bytes_sent(&request), [vec![], vec![SECOND]]);
        assert!(results(&request)[0].output.ends_with(
            "\n[The saved copy of this picture is gone or was changed, so it can't be shown. \
             Open the file again if you need it.]"
        ));
        let missing: Vec<&Entry> = added
            .iter()
            .map(|line| &line.entry)
            .filter(|entry| matches!(entry, Entry::PicturesMissing { .. }))
            .collect();
        assert_eq!(
            missing,
            [&Entry::PicturesMissing {
                files: vec!["outputs/1.png".to_owned()]
            }]
        );
    }
}

#[tokio::test]
async fn a_session_killed_after_the_line_for_a_missing_copy_sends_the_same_request() {
    let scratch = session_with_pictures().await;
    fs::remove_file(copy(&scratch, "2.png")).unwrap();
    let (request, _) = ask_again(&scratch).await;

    let whole = fs::read_to_string(scratch.record_path()).unwrap();
    let cut = text_through(&whole, |entry| {
        matches!(entry, Entry::PicturesMissing { .. })
    });
    fs::write(scratch.record_path(), cut).unwrap();
    let before = scratch.lines().len();
    let model = ScriptedModel::new(vec![done("yes")]);
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let setup = resume_setup(WhenAsked::Ask);
    let mut handle = resume(stopped, setup, None, model.clone(), None).unwrap();
    let end = within_patience(async {
        while handle.events.recv().await.is_some() {}
        handle.finish().await
    })
    .await
    .unwrap();

    assert_eq!(end, EndReason::Completed);
    assert_eq!(model.requests(), [request]);
    let lines = scratch.lines();
    assert!(!kinds(&lines[before..]).contains(&"pictures_missing".to_owned()));
    let at = lines
        .iter()
        .rposition(|line| matches!(line.entry, Entry::TurnStarted { .. }))
        .expect("the model was called");
    let Entry::TurnStarted {
        request_sha256: recorded,
        ..
    } = &lines[at].entry
    else {
        unreachable!("the line was matched as turn_started");
    };
    assert_eq!(
        &request_sha256(&build_request(&lines[..at]).unwrap()),
        recorded
    );
}
