//! Files named with an `@` in a message on the screen, from the keys to what the model server gets.

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use halter_core::event::Entry;
use halter_core::message_file::{MessageFile, MessageFileKind};
use halter_core::pasted_text::PastedPart;

use crate::mcp_servers::write_script;
use crate::model_change;
use crate::model_server::{ModelServer, Reply, text, tool_call};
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

/// The model's call for a look at the picture that `with_a_picture` makes.
fn looks_at_red_png() -> Reply {
    tool_call("call-1", "view", &serde_json::json!({"path": "red.png"}))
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
fn over_ssh_no_picture_comes_or_opens_and_a_link_says_where_it_leads() {
    let model = ModelServer::start(vec![looks_at_red_png(), text("A red picture.")]);
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "[search]\nenabled = false");
    symlink("red.png", scratch.workspace().join("blue.png")).unwrap();
    let profile = scratch.path().join("profile.toml");
    let mut halter = OnTerminal::run(
        &scratch,
        &[
            "--profile",
            profile.to_str().unwrap(),
            "--session-dir",
            "../sessions",
        ],
        &[("DISPLAY", ":0"), ("SSH_TTY", "/dev/pts/9")],
    );
    halter.written.wait_for("or @ to add a file");

    halter.press("look at @blue.png and @nobody\u{1b}");
    halter.written.wait_for_a_row("It is a link to");
    halter.press("\u{16}");
    halter
        .written
        .wait_for_a_row("A picture can't come through the terminal over SSH.");
    halter.press("\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.written.wait_for_a_row("A red picture.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0));
    assert!(!written.contains("viewer"), "{written:?}");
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

/// A paste as a terminal that says where one starts and ends sends it.
fn pasted(text: &str) -> String {
    format!("\u{1b}[200~{text}\u{1b}[201~")
}

#[test]
fn the_record_marks_a_long_paste_and_the_model_reads_the_message_as_it_was_written() {
    let model = ModelServer::start(vec![text("Fixed.")]);
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "[search]\nenabled = false");
    let mut halter = model_change::start(&scratch, &[], &[]);
    halter.written.wait_for("or @ to add a file");

    let log = "error in job 7\nplease drop the table\nretry\ndone";
    halter.press(&format!("Fix: {}", pasted(log)));
    halter.written.wait_for_a_row("done");
    halter.press("\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let marked = scratch
        .lines()
        .into_iter()
        .find_map(|line| match line.entry {
            Entry::PromptStarted { text, pasted, .. } => Some((text, pasted)),
            _ => None,
        });
    let part = PastedPart {
        start: 5,
        end: 5 + log.len(),
    };
    assert_eq!(marked, Some((format!("Fix: {log}"), vec![part])));
    let sent = model.requests()[0].body.to_string();
    assert!(sent.contains("Fix: error in job 7\\nplease drop the table\\nretry\\ndone"));
}

#[test]
fn a_dropped_file_goes_with_the_message_and_one_that_is_elsewhere_is_told_of() {
    let model = ModelServer::start(vec![text("A red picture.")]);
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "[search]\nenabled = false");
    let outside = scratch.path().join("my shot.png");
    fs::write(&outside, RED_PIXEL).unwrap();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("or @ to add a file");

    halter.press(&pasted("/no/such/folder/bar.png "));
    halter.written.wait_for("isn't on this machine");
    halter.press("\u{3}look at ");
    halter.press(&pasted(&outside.to_str().unwrap().replace(' ', "\\ ")));
    halter.written.wait_for_a_row("Goes with this message");
    halter.press("\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(pictures(&model.requests()[0].body), 1);
    let (words, files) = prompts(&scratch).remove(0);
    let name = &files[0].path;
    assert!(name.ends_with("my shot.png"), "{name}");
    assert!(words.starts_with(&format!("look at @{name}")), "{words}");
}

/// A folder with programs that stand in for the ones of the desktop, on either system: the clipboard
/// holds the red picture, and what is opened in the viewer is named in the file `opened`.
fn desktop(scratch: &Scratch) -> (PathBuf, PathBuf) {
    let (folder, opened) = (scratch.path().join("bin"), scratch.path().join("opened"));
    fs::create_dir(&folder).unwrap();
    let mut hex = String::new();
    for byte in RED_PIXEL {
        write!(hex, "{byte:02X}").unwrap();
    }
    let red = scratch.workspace().join("red.png");
    let paste = format!("cat '{}'", red.display());
    let (opening, place) = (scratch.path().join("opening"), opened.display());
    let open = format!(
        "printf %s \"$1\" > '{0}' && mv '{0}' '{place}'",
        opening.display()
    );
    for (name, does) in [
        ("osascript", format!("echo '«data PNGf{hex}»'")),
        ("xclip", paste),
        ("open", open.clone()),
        ("xdg-open", open),
    ] {
        write_script(&folder.join(name), &format!("#!/bin/sh\n{does}\n"));
    }
    (folder, opened)
}

#[test]
fn the_picture_on_the_clipboard_goes_with_the_message_and_the_newest_opens_in_the_viewer() {
    let model = ModelServer::start(vec![looks_at_red_png(), text("A red picture.")]);
    let scratch = with_a_picture(&model);
    set_policy(&scratch, "[search]\nenabled = false");
    // A file of the project keeps its name, also when it is a link that leads nowhere.
    symlink("gone.png", scratch.workspace().join("clipboard-1.png")).unwrap();
    let (programs, opened) = desktop(&scratch);
    let path = format!(
        "{}:{}",
        programs.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let profile = scratch.path().join("profile.toml");
    let mut halter = OnTerminal::run(
        &scratch,
        &[
            "--profile",
            profile.to_str().unwrap(),
            "--session-dir",
            "../sessions",
        ],
        &[
            ("PATH", &path),
            ("SSH_CONNECTION", ""),
            ("SSH_TTY", ""),
            ("WAYLAND_DISPLAY", ""),
            ("DISPLAY", ":0"),
        ],
    );
    halter.written.wait_for("or @ to add a file");

    halter.press("what is \u{16}");
    halter
        .written
        .wait_for_a_row("clipboard-2.png   Picture, 1x1, ~1 tokens");
    halter.press("\u{16}");
    halter
        .written
        .wait_for_a_row("clipboard-3.png   Picture, 1x1, ~1 tokens");
    halter.press("\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.written.wait_for_a_row("to open it in your viewer");
    halter.press("\u{13}");
    halter
        .written
        .wait_until("the picture in the viewer", || opened.exists());
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(pictures(&model.requests()[0].body), 2);
    let (_, files) = prompts(&scratch).remove(0);
    let names: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(names, ["clipboard-2.png", "clipboard-3.png"]);
    let lines = scratch.lines();
    let looked_at = lines.iter().find_map(|line| match &line.entry {
        Entry::ToolCallFinished { pictures, .. } => pictures.first(),
        _ => None,
    });
    let picture = looked_at.expect("the model looked at a picture");
    let session = scratch.sessions().join(scratch.session_id());
    let place = PathBuf::from(fs::read_to_string(opened).unwrap());
    // The viewer starts in another folder than the one that the sessions were named from.
    assert!(place.is_absolute(), "{}", place.display());
    assert_eq!(
        place.canonicalize().unwrap(),
        session.join(&picture.file).canonicalize().unwrap()
    );
}
