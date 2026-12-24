//! Files named with an `@` in a message on the screen, from the keys to what the model server gets.

use std::fs;
use std::os::unix::fs::symlink;

use halter_core::event::Entry;
use halter_core::message_file::{MessageFile, MessageFileKind};

use crate::model_change;
use crate::model_server::{ModelServer, text};
use crate::scratch::Scratch;
use crate::screen::{Last, OnTerminal, wait_for_the_prompts_end};
use crate::view::{RED_PIXEL, pictures, with_a_picture};
use crate::web_search::set_policy;

const UP: &str = "\u{1b}[A";

/// The words and the files of each prompt in the record.
fn prompts(scratch: &Scratch) -> Vec<(String, Vec<MessageFile>)> {
    let lines = scratch.lines().into_iter();
    lines
        .filter_map(|line| match line.entry {
            Entry::PromptStarted { text, attached, .. } => Some((text, attached)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_picture_picked_from_the_list_goes_with_the_message_and_again_when_that_comes_back() {
    let model = ModelServer::start(vec![text("A red picture."), text("Still red.")]);
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "[search]\nenabled = false");
    fs::write(scratch.workspace().join("a red one.png"), RED_PIXEL).unwrap();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("or @ to add a file");

    halter.press("what is in @one");
    halter.written.wait_for_a_row("  a red one.png  ");
    halter.press("\r");
    halter.written.wait_for_a_row("Goes with this message");
    halter
        .written
        .wait_for_a_row("a red one.png   Picture, 1x1, ~1 tokens");
    halter.press("\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.written.wait_for_a_row("a red one.png   sent at 1x1");
    halter.press(UP);
    halter.written.wait_for_a_row("Goes with this message");
    halter.press("\r");
    halter.written.wait_until("the second prompt's end", || {
        scratch.record().matches("prompt_ended").count() == 2
    });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(!written.contains("It is a link to"), "the file is no link");
    let requests = model.requests();
    let sent: Vec<usize> = requests.iter().map(|sent| pictures(&sent.body)).collect();
    assert_eq!(sent, [1, 2]);
    for (words, files) in prompts(&scratch) {
        assert!(words.starts_with("what is in @a red one.png"), "{words}");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "a red one.png");
        assert!(matches!(
            files[0].kind,
            MessageFileKind::Picture { picture: Some(_) }
        ));
    }
}

#[test]
fn a_link_named_in_a_message_says_where_it_leads() {
    let model = ModelServer::start(Vec::new());
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "[search]\nenabled = false");
    symlink("red.png", scratch.workspace().join("blue.png")).unwrap();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("or @ to add a file");

    halter.press("look at @blue.png and @nobody\u{1b}");
    halter.written.wait_for_a_row("It is a link to");
    let (ended, _) = halter.end_with(Last::Keys("\u{3}\u{4}"));

    assert_eq!(ended.status.code(), Some(0));
}

#[test]
fn a_name_typed_to_its_end_goes_with_the_message_that_waits_for_it() {
    let model = ModelServer::start(vec![text("Both are red.")]);
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "[search]\nenabled = false");
    let outside = scratch.path().join("outside.png");
    fs::write(&outside, RED_PIXEL).unwrap();
    let mut halter = model_change::start(&scratch, &[], &[]);
    halter.written.wait_for("or @ to add a file");

    halter.press(&format!(
        "compare @red.png, @{} and @nobody\u{1b}",
        outside.display()
    ));
    halter.written.wait_for_a_row("Goes with this message");
    halter.press("\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(pictures(&model.requests()[0].body), 2);
    let (_, files) = prompts(&scratch).remove(0);
    let names: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(names, ["red.png", outside.to_str().unwrap()]);
    // A first message with files counts as a use of the model, as one without does.
    let used = fs::read_to_string(scratch.path().join("home/.halter/models.toml")).unwrap();
    assert!(used.contains("example-model-1"), "{used}");
}
