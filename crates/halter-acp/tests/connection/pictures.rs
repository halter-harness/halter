//! Prompts with pictures in them, and the pictures the editor is shown.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use halter_acp::{CallableSkill, ReadsPicture};
use halter_core::file_reader::request::{PictureFormat, PixelSize, WrittenPicture};
use halter_core::model::Message;
use halter_core::picked_file::PickedFile;
use halter_core::resume::{ResumeSetup, StoppedSession, reopen};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::*;

const PNG_START: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Bytes that start as a PNG does, which nothing here decodes.
fn png(words: &str) -> Vec<u8> {
    [PNG_START, words.as_bytes()].concat()
}

fn image(bytes: &[u8]) -> Value {
    json!({"type": "image", "mimeType": "image/png", "data": STANDARD.encode(bytes)})
}

/// Takes PNGs for what they are, refuses the rest, and never comes to an end with `png("slow")`. It
/// says on `began` when it starts on one.
fn reader(began: UnboundedSender<String>) -> ReadsPicture {
    Arc::new(move |name, bytes| {
        // A test that doesn't listen misses nothing.
        let _ = began.send(name.clone());
        let size = PixelSize {
            width: 8,
            height: 8,
        };
        let picture = WrittenPicture {
            format: PictureFormat::Png,
            size,
            original: size,
            is_flawed: false,
        };
        Box::pin(async move {
            if bytes == png("slow") {
                pending::<()>().await;
            }
            if !bytes.starts_with(PNG_START) {
                return Err("this is no picture".to_owned());
            }
            let place = Path::new("/shots").join(&name);
            Ok(PickedFile::picture(&name, &place, picture, bytes))
        })
    })
}

fn with_pictures(scratch: &Scratch, session: OpenedSession, reads: ReadsPicture) -> OpenedSession {
    OpenedSession {
        folder: scratch.0.join("sessions").join(&session.id),
        reads_picture: reads,
        ..session
    }
}

/// An editor whose session runs on `model`, which reads pictures as `reads_pictures` says. The names
/// of the pictures that Halter starts to read come from the receiver.
fn editor_with(
    scratch: &Arc<Scratch>,
    model: &ScriptedModel,
    reads_pictures: Option<bool>,
    skills: Vec<CallableSkill>,
) -> (Editor, UnboundedReceiver<String>) {
    let (began, reading) = unbounded_channel();
    let (scratch, model) = (Arc::clone(scratch), model.clone());
    let open_one = move |opening: Opening| {
        let mut setup = setup(&scratch, "s1", opening.workspace);
        setup.profile.model.reads_pictures = reads_pictures;
        let handle = open(setup, model.clone(), None).unwrap();
        let mut session = with_pictures(&scratch, new_session("s1", handle), reader(began.clone()));
        session.skills.clone_from(&skills);
        std::future::ready(Ok(session))
    };
    (Editor::new(open_one, pending()), reading)
}

fn blocks(blocks: &Value) -> Value {
    json!({"sessionId": "s1", "prompt": blocks})
}

/// The text of the last user message `model` was sent, and how many pictures came with it.
fn last_sent(model: &ScriptedModel) -> (String, usize) {
    match model.requests().pop().unwrap().messages.pop() {
        Some(Message::User { text, pictures }) => (text, pictures.len()),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn pictures_go_to_the_model_by_their_number_and_a_loaded_session_shows_them_again() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![Ok(done("Alike."))]);
    let (mut editor, _) = editor_with(&scratch, &model, Some(true), Vec::new());
    editor.open(&scratch).await;
    let mut named = image(&png("one"));
    named["uri"] = json!("file:///shots/as%20wanted.png");
    let mut unnamed = image(&png("two"));
    unnamed["uri"] = json!("data:image/png;base64,abc/def");
    let prompt = blocks(&json!([
        {"type": "text", "text": "Compare "}, named,
        {"type": "text", "text": " with "},
        {"type": "resource_link", "name": "a.md", "uri": "file:///work/a.md"},
        {"type": "text", "text": " and "}, unnamed,
    ]));
    let (updates, answer) = editor.ask("session/prompt", prompt).await;
    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    assert_eq!(updates, [message("1.1.1", "Alike.")]);
    editor.leave().await;

    let (text, pictures) = last_sent(&model);
    let start =
        "Compare [1] with [2] and [3]\n\n<attached_files>\n[1] \"/shots/as wanted.png\" at ";
    assert!(text.starts_with(start), "{text}");
    assert!(text.contains("\n[2] \"a.md\" at \"file:///work/a.md\"\n[3] \"picture-3\" at "));
    assert_eq!(pictures, 2);

    // The second picture's copy is deleted before the editor loads the session.
    let Entry::PromptStarted { attached, .. } = &scratch.entries("s1")[1] else {
        panic!("the prompt comes second");
    };
    let copies: Vec<_> = halter_core::message_file::sent_as_pictures(attached)
        .map(|(_, saved)| scratch.0.join("sessions/s1").join(&saved.file))
        .collect();
    fs::remove_file(&copies[1]).unwrap();
    let mut editor = Editor::new(loader(&scratch, &ScriptedModel::new(Vec::new())), pending());
    editor.greet().await;
    let params = json!({"sessionId": "s1", "cwd": scratch.work(), "mcpServers": []});
    let (shown, _) = editor.ask("session/load", params).await;
    editor.leave().await;
    let of_the_user: Vec<&Value> = shown
        .iter()
        .filter(|update| update["sessionUpdate"] == "user_message_chunk")
        .collect();
    assert!(
        of_the_user
            .iter()
            .all(|update| update["messageId"] == "user.1")
    );
    let contents: Vec<&Value> = of_the_user
        .iter()
        .map(|update| &update["content"])
        .collect();
    assert_eq!(contents.len(), 3, "{contents:?}");
    assert_eq!(contents[1], &image(&png("one")));
    assert_eq!(
        contents[2]["text"],
        "[The saved copy of this picture is gone.]"
    );
}

/// Opens the session `s1` again, on `model`.
fn loader(
    scratch: &Arc<Scratch>,
    model: &ScriptedModel,
) -> impl Fn(Opening) -> std::future::Ready<Result<OpenedSession, String>> + Send + Sync + 'static {
    let (scratch, model) = (Arc::clone(scratch), model.clone());
    move |_| {
        let stopped = StoppedSession::open(&scratch.0.join("sessions"), "s1").unwrap();
        let earlier = stopped.lines().to_vec();
        let new = setup(&scratch, "s1", scratch.work());
        let setup = ResumeSetup {
            refuses_unreadable: false,
            limits: new.limits,
            halter: new.halter,
            clock: new.clock,
            policy: new.policy,
            when_asked: new.when_asked,
            environment_names: Vec::new(),
            gate_environment: new.gate_environment,
            os_sandbox: None,
            checkpoints: new.checkpoints,
            skills: None,
            person: PersonAt::Nowhere,
            decision: None,
            check: None,
            added_tools: Vec::new(),
            hooks: Vec::new(),
        };
        let handle = reopen(stopped, setup, model.clone(), None).unwrap();
        let session = OpenedSession {
            earlier,
            ..new_session("s1", handle)
        };
        let (began, _) = unbounded_channel();
        std::future::ready(Ok(with_pictures(&scratch, session, reader(began))))
    }
}

#[tokio::test]
async fn a_skill_can_be_called_with_a_picture() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![Ok(done("HERON."))]);
    let skill = CallableSkill {
        name: "ocr".to_owned(),
        description: "Reads signs.".to_owned(),
        instructions: "Read each word.".to_owned(),
    };
    let (mut editor, _) = editor_with(&scratch, &model, Some(true), vec![skill]);
    editor.open(&scratch).await;
    let prompt = blocks(&json!([{"type": "text", "text": "/ocr "}, image(&png("sign"))]));
    editor.ask("session/prompt", prompt).await;
    editor.leave().await;
    let (text, pictures) = last_sent(&model);
    assert!(text.starts_with("/ocr [1]\n\n<attached_files>\n"), "{text}");
    assert!(text.ends_with("Read each word.\n</called_skill>"), "{text}");
    assert_eq!(pictures, 1);
}

#[tokio::test]
async fn a_cancel_or_a_close_stops_the_reading_of_a_picture_and_nothing_is_sent() {
    for how in ["cancel", "close", "leave"] {
        let scratch = Arc::new(Scratch::new());
        let model = ScriptedModel::new(vec![Ok(done("Here."))]);
        let (mut editor, mut reading) = editor_with(&scratch, &model, Some(true), Vec::new());
        editor.open(&scratch).await;
        let slow = blocks(&json!([image(&png("slow"))]));
        let asked = editor.send("session/prompt", slow).await;
        assert_eq!(within_patience(reading.recv()).await.unwrap(), "picture-1");
        match how {
            "cancel" => {
                let cancel = json!({
                    "jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s1"},
                });
                editor.write(cancel).await;
            }
            "close" => {
                editor
                    .send("session/close", json!({"sessionId": "s1"}))
                    .await;
            }
            _ => {
                let Editor {
                    to_halter,
                    mut from_halter,
                    served,
                    ..
                } = editor;
                drop(to_halter);
                let line = within_patience(from_halter.next_line()).await.unwrap();
                let answer: Value = serde_json::from_str(&line.unwrap()).unwrap();
                assert_eq!(answer["id"], asked);
                assert_eq!(answer["result"]["stopReason"], "cancelled", "{answer}");
                within_patience(served).await.unwrap().unwrap();
                assert_eq!(model.requests().len(), 0);
                continue;
            }
        }
        let (updates, answer) = editor.answer(asked).await;
        assert_eq!(updates, Vec::<Value>::new());
        assert_eq!(
            answer["result"]["stopReason"], "cancelled",
            "{how}: {answer}"
        );
        assert_eq!(model.requests().len(), 0);
        if how == "cancel" {
            // The session takes the next prompt as if nothing had come.
            let (_, answer) = editor.ask("session/prompt", prompt("s1", "Hi")).await;
            assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
            assert_eq!(last_sent(&model), ("Hi".to_owned(), 0));
        } else {
            let (_, closed) = editor.answer(asked + 1).await;
            assert_eq!(closed["result"], json!({}), "{closed}");
        }
        editor.leave().await;
    }
}

#[tokio::test]
async fn a_cancel_that_comes_twice_leaves_the_prompt_of_an_earlier_process_alone() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![Ok(shell("echo listed")), Ok(done("Done."))]);
    let (mut editor, _) = editor_with(&scratch, &model, Some(true), Vec::new());
    editor.open(&scratch).await;
    editor
        .ask("session/prompt", prompt("s1", "List them."))
        .await;
    editor.leave().await;
    super::sessions::cut_after(&scratch, |entry| {
        matches!(entry, Entry::ToolCallFinished { .. })
    });

    let model = ScriptedModel::new(vec![Ok(done("Here."))]);
    let mut editor = Editor::new(loader(&scratch, &model), pending());
    editor.greet().await;
    let params = json!({"sessionId": "s1", "cwd": scratch.work(), "mcpServers": []});
    editor.ask("session/resume", params).await;
    let slow = blocks(&json!([image(&png("slow"))]));
    let asked = editor.send("session/prompt", slow).await;
    let cancel = json!({
        "jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s1"},
    });
    editor.write(cancel.clone()).await;
    editor.write(cancel).await;
    let (_, answer) = editor.answer(asked).await;
    assert_eq!(answer["result"]["stopReason"], "cancelled", "{answer}");

    // The next message carries the earlier prompt on, so it is a message of that one.
    let (_, answer) = editor.ask("session/prompt", prompt("s1", "Go on.")).await;
    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    editor.leave().await;
    let carried_on = scratch
        .entries("s1")
        .iter()
        .any(|entry| matches!(entry, Entry::UserMessage { text, .. } if text == "Go on."));
    assert!(carried_on);
}

#[tokio::test]
async fn a_second_prompt_is_refused_while_the_pictures_of_the_first_are_read() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(Vec::new());
    let (mut editor, mut reading) = editor_with(&scratch, &model, Some(true), Vec::new());
    editor.open(&scratch).await;
    let slow = blocks(&json!([image(&png("slow"))]));
    editor.send("session/prompt", slow).await;
    within_patience(reading.recv()).await.unwrap();
    let (_, answer) = editor.ask("session/prompt", prompt("s1", "Hi")).await;
    let problem = "a prompt already runs in this session; cancel it first";
    assert_eq!(answer["error"]["message"], problem);
    editor.leave().await;
}

#[tokio::test]
async fn a_picture_that_can_not_be_read_fails_its_prompt_with_the_reason() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![Ok(done("Here."))]);
    let (mut editor, _) = editor_with(&scratch, &model, Some(true), Vec::new());
    editor.open(&scratch).await;
    let torn = json!({"type": "image", "mimeType": "image/png", "data": "a"});
    for (picture, problem) in [
        (
            image(b"hello"),
            "picture-2 can't be read: this is no picture",
        ),
        (torn, "picture-2 can't be read: its data is no base64: "),
    ] {
        let prompt = blocks(&json!([image(&png("one")), picture]));
        let (_, answer) = editor.ask("session/prompt", prompt).await;
        let said = answer["error"]["message"].as_str().unwrap();
        assert!(said.starts_with(problem), "{said}");
        assert_eq!(answer["error"]["code"], -32602);
    }
    let (_, answer) = editor.ask("session/prompt", prompt("s1", "Hi")).await;
    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    assert_eq!(model.requests().len(), 1);
    editor.leave().await;
}

#[tokio::test]
async fn the_user_is_told_of_each_picture_that_the_model_gets_no_more_of_than_its_name() {
    let unknown = "Halter doesn't know whether it reads pictures. Say it with reads_pictures in \
                   the profile.";
    let too_many = "One message holds at most 20 pictures and 10 MB of them.";
    for (reads_pictures, count, name, why) in [
        (Some(false), 1, "picture-1", "It can't read pictures."),
        (None, 1, "picture-1", unknown),
        (Some(true), 21, "picture-21", too_many),
    ] {
        let scratch = Arc::new(Scratch::new());
        let model = ScriptedModel::new(vec![Ok(done("Hm."))]);
        let (mut editor, _) = editor_with(&scratch, &model, reads_pictures, Vec::new());
        editor.open(&scratch).await;
        let pictures: Vec<Value> = (0..count)
            .map(|number| image(&png(&number.to_string())))
            .collect();
        let (updates, _) = editor.ask("session/prompt", blocks(&json!(pictures))).await;
        let notice = said(&format!("The model gets only the name of {name}. {why}"));
        assert!(updates.contains(&notice), "{updates:?}");
        assert_eq!(updates.len(), 2, "{updates:?}");
        assert_eq!(last_sent(&model).1, count - 1);
        editor.leave().await;
    }
}

#[tokio::test]
async fn the_user_is_told_of_a_picture_that_could_not_be_saved() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![Ok(done("Hm."))]);
    let (mut editor, _) = editor_with(&scratch, &model, Some(true), Vec::new());
    editor.open(&scratch).await;
    fs::write(scratch.0.join("sessions/s1/outputs"), "").unwrap();
    let prompt = blocks(&json!([image(&png("one"))]));
    let (updates, _) = editor.ask("session/prompt", prompt).await;
    let notice =
        said("The model gets only the name of picture-1. Halter could not save the picture.");
    assert!(updates.contains(&notice), "{updates:?}");
    editor.leave().await;
}
