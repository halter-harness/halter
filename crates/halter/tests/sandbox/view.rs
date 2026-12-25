//! The tool that shows the model a picture or a PDF, with the real sandbox and the real decoders:
//! what a session shows, and that a path leads no further than it would for a command. A file that the
//! user picks for a message is held to the same.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use halter_core::event::{Entry, ToolStatus};
use halter_core::model::{Block, Message, StopReason};
use halter_core::picked_file::{FilePicker, NotPicked, Picked};
use halter_core::policy::Policy;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Event, start};
use halter_core::view_tool::{ViewPlace, view_tool};
use serde_json::{Value, json};

use crate::host_question::{SESSION, Scratch, clock, done, reply};
use crate::reader::{PDF, RED_PIXEL};
use crate::support::while_it_goes_on;

/// What a call with this input gave: how it ended, what the model reads and how many pictures.
type Shown = (ToolStatus, String, usize);

/// Runs a session whose model looks at each of `inputs`, one after the other. The file reader runs
/// in the session's sandbox, or without one in the `Outside` place.
async fn view(scratch: &Scratch, is_sandboxed: bool, inputs: &[Value]) -> Vec<Shown> {
    let mut setup = scratch.setup(Policy::default());
    setup.profile.model.reads_pictures = Some(true);
    let entry = PathBuf::from(env!("CARGO_BIN_EXE_halter"));
    let sandbox = setup
        .os_sandbox
        .as_ref()
        .expect("the scratch folder sets up a sandbox");
    let place = if is_sandboxed {
        ViewPlace::Sandbox(sandbox)
    } else {
        ViewPlace::Outside(&entry)
    };
    let session_folder = scratch.sessions().join(SESSION);
    let tool = view_tool(place, &setup.workspace, &session_folder, clock());
    setup.added_tools.push(tool);

    let calls = inputs.iter().enumerate().map(|(at, input)| {
        let call = Block::ToolCall {
            id: format!("call_{at}"),
            name: "view".to_owned(),
            input: input.clone(),
        };
        reply(StopReason::ToolUse, vec![call])
    });
    let model = ScriptedModel::new(calls.chain([done()]).collect());
    let mut handle = start(setup, "look".to_owned(), model.clone(), None).expect("it starts");
    let lines = while_it_goes_on(async {
        let mut lines = Vec::new();
        while let Some(event) = handle.events.recv().await {
            if let Event::Recorded(line) = event {
                lines.push(line);
            }
        }
        handle.finish().await.expect("the prompt ends well");
        lines
    })
    .await;

    let requests = model.requests();
    let sent = requests
        .last()
        .expect("the model was asked")
        .messages
        .iter();
    let sent = sent.filter_map(|message| match message {
        Message::ToolResults { results } => Some(results[0].pictures.len()),
        Message::User { .. } | Message::Assistant { .. } => None,
    });
    let results = lines.into_iter().filter_map(|line| match line.entry {
        Entry::ToolCallFinished { status, output, .. } => Some((status, output)),
        _ => None,
    });
    results
        .zip(sent)
        .map(|((status, text), pictures)| (status, text, pictures))
        .collect()
}

#[tokio::test]
async fn the_model_sees_a_picture_the_text_of_a_pdf_and_a_page_of_it() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    fs::write(work.join("red.png"), RED_PIXEL).unwrap();
    fs::write(work.join("bill.pdf"), PDF).unwrap();
    let inputs = [
        json!({"path": "red.png"}),
        json!({"path": work.join("bill.pdf")}),
        json!({"path": "bill.pdf", "page": 1}),
        json!({"path": "bill.pdf", "page": 1, "region": "0,0,300,150"}),
    ];
    for is_sandboxed in [true, false] {
        let shown = view(&scratch, is_sandboxed, &inputs).await;
        let pictures: Vec<usize> = shown.iter().map(|shown| shown.2).collect();
        assert_eq!(pictures, [1, 0, 1, 1], "{shown:?}");
        assert_eq!(shown[0].1, "red.png: picture, 1x1, shown to you at 1x1.");
        let text = &shown[1].1;
        assert!(
            text.ends_with("\n\n=== page 1 ===\nTotal due\n[not visible: secret]\n"),
            "{text}"
        );
        assert!(shown[2].1.starts_with("bill.pdf, page 1: shown to you at "));
        assert!(
            shown[3].1.contains("shown to you at 1568x784."),
            "{shown:?}"
        );
        fs::remove_dir_all(scratch.sessions().join(SESSION)).unwrap();
    }
}

#[tokio::test]
async fn a_picture_that_a_command_could_not_read_is_not_shown() {
    let scratch = Scratch::new();
    let home = scratch.0.join("home/.ssh");
    let sessions = scratch.sessions().join("another-session");
    let mut inputs = Vec::new();
    for (name, folder) in [("key", &home), ("record", &sessions)] {
        fs::create_dir_all(folder).unwrap();
        let hidden = folder.join("hidden.png");
        fs::write(&hidden, RED_PIXEL).unwrap();
        let link = scratch.0.join("work").join(name);
        symlink(&hidden, &link).unwrap();
        inputs.extend([json!({"path": hidden}), json!({"path": name})]);
    }
    // With no sandbox each path leads to the picture, so what stops them below is the sandbox.
    let open = view(&scratch, false, &inputs).await;
    let pictures: Vec<usize> = open.iter().map(|shown| shown.2).collect();
    assert_eq!(pictures, [1, 1, 1, 1], "{open:?}");
    fs::remove_dir_all(scratch.sessions().join(SESSION)).unwrap();

    let shown = view(&scratch, true, &inputs).await;
    assert_eq!(shown.len(), 4);
    for (status, text, pictures) in &shown {
        assert_eq!((status, *pictures), (&ToolStatus::Failed, 0), "{text}");
    }
}

#[tokio::test]
async fn a_picture_that_the_session_saved_is_shown_in_the_sandbox() {
    let scratch = Scratch::new();
    fs::write(scratch.0.join("work/red.png"), RED_PIXEL).unwrap();
    let first = view(&scratch, true, &[json!({"path": "red.png"})]).await;
    assert_eq!(first[0].2, 1);
    let session = scratch.sessions().join(SESSION);
    let saved = fs::read_dir(session.join("outputs")).unwrap();
    let saved = saved.map(|file| file.unwrap().file_name().into_string().unwrap());
    let name = saved.into_iter().find(|name| name.contains("-1.png"));
    let name = format!("$HALTER_OUTPUTS/{}", name.unwrap());
    fs::remove_dir_all(session).unwrap();

    // The same session again, so the first picture gets the same name.
    let inputs = [json!({"path": "red.png"}), json!({"path": name})];
    let again = view(&scratch, true, &inputs).await;
    assert_eq!(again[1].2, 1, "{again:?}");
}

#[tokio::test]
async fn a_file_picked_for_a_message_may_lie_anywhere_but_in_a_hidden_place() {
    let scratch = Scratch::new();
    let hidden = scratch.0.join("home/.ssh/hidden.png");
    let record = scratch.sessions().join("another-session/hidden.png");
    for hidden in [&hidden, &record] {
        fs::create_dir_all(hidden.parent().unwrap()).unwrap();
        fs::write(hidden, RED_PIXEL).unwrap();
    }
    let work = scratch.0.join("work");
    symlink(&hidden, work.join("link.png")).unwrap();
    let elsewhere = scratch.0.join("home/bill.pdf");
    fs::write(&elsewhere, PDF).unwrap();
    let setup = scratch.setup(Policy::default());
    let sandbox = setup.os_sandbox.as_ref().unwrap();
    let session_folder = scratch.sessions().join(SESSION);
    let files = FilePicker::sandboxed(sandbox, &session_folder, clock());

    while_it_goes_on(async {
        // The reader is tried out on this folder first, and nothing could get at one that is missing.
        let early = files.pick("scan.png", &elsewhere).await;
        assert!(matches!(early, Err(NotPicked::NotRead(_))), "{early:?}");
        fs::create_dir_all(&session_folder).unwrap();
        let picked = files.pick("scan.png", &elsewhere).await.unwrap();
        assert!(matches!(picked.what(), Picked::Pdf(_)), "{picked:?}");
        for (name, place) in [
            (hidden.to_str().unwrap(), &hidden),
            ("link.png", &hidden),
            (record.to_str().unwrap(), &record),
        ] {
            let place = fs::canonicalize(place).unwrap();
            assert!(files.hides(Path::new(name)), "the list leaves out {name}");
            assert_eq!(
                files.pick(name, Path::new(name)).await,
                Err(NotPicked::Hidden(place))
            );
        }
        assert!(!files.hides(&elsewhere));
    })
    .await;
}
