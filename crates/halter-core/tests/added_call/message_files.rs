//! Pictures and PDFs that the user adds to a message: how they are opened, what is saved of them and
//! what the model gets.

use halter_core::attached_files::own_words;
use halter_core::called_skill::with_skill;
use halter_core::file_reader::request::PdfText;
use halter_core::message_file::{MessageFile, MessageFileKind};
use halter_core::model::{ModelFailure, ModelReply, ModelRequest};
use halter_core::picked_file::{FilePicker, NotPicked, Picked, PickedFile};

use super::viewed_files::{VIEW, file, pdf, picture, png, reader_stand_in, viewer, with_files};
use super::*;

fn picker(scratch: &Scratch) -> FilePicker<ManualClock> {
    FilePicker::outside(
        &reader_stand_in(),
        &scratch.path("workspace"),
        &session_folder(scratch),
        clock(),
    )
}

fn session_folder(scratch: &Scratch) -> PathBuf {
    scratch.path(&format!("halter/sessions/{SESSION}"))
}

async fn pick(scratch: &Scratch, name: &str) -> Result<PickedFile, NotPicked> {
    within_3_seconds(picker(scratch).pick(name, Path::new(name))).await
}

fn setup(scratch: &Scratch, reads_pictures: Option<bool>) -> SessionSetup<ManualClock> {
    let mut setup = scratch.setup(vec![viewer(scratch, &clock())]);
    setup.profile.model.reads_pictures = reads_pictures;
    setup
}

fn done() -> Result<ModelReply, ModelFailure> {
    let text = "done".to_owned();
    reply(StopReason::EndTurn, vec![Block::Text { text }])
}

/// Sends each message with the files it names to a session of its own prompt after prompt, and
/// returns the session's lines and the requests the model got.
async fn sent(
    scratch: &Scratch,
    reads_pictures: Option<bool>,
    messages: &[(&str, &[&str])],
) -> (Vec<Line>, Vec<ModelRequest>) {
    let model = ScriptedModel::new(messages.iter().map(|_| done()).collect());
    let mut session = open(setup(scratch, reads_pictures), model.clone(), None).unwrap();
    let mut lines = Vec::new();
    for (text, names) in messages {
        let mut files = Vec::new();
        for name in *names {
            files.push(pick(scratch, name).await.unwrap());
        }
        let kept = session.files.keep((*text).to_owned(), files).await;
        let message = Command::MessageWithFiles(kept);
        session.commands.send(message).await.unwrap();
        lines.extend(within_3_seconds(until_the_prompt_ends(&mut session.events)).await);
    }
    session.commands.send(Command::Close).await.unwrap();
    within_3_seconds(session.finish()).await.unwrap();
    (lines, model.requests())
}

/// The lines up to the end of the running prompt.
async fn until_the_prompt_ends(events: &mut tokio::sync::mpsc::Receiver<Event>) -> Vec<Line> {
    let mut lines = Vec::new();
    while let Some(event) = events.recv().await {
        if let Event::Recorded(line) = event {
            let is_end = matches!(line.entry, Entry::PromptEnded { .. });
            lines.push(line);
            if is_end {
                break;
            }
        }
    }
    lines
}

/// The lines of the record as they are on disk.
fn recorded(scratch: &Scratch) -> Vec<Line> {
    let text = fs::read_to_string(scratch.record()).unwrap();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The text and the files of each message that started a prompt.
fn prompts(lines: &[Line]) -> Vec<(&str, &[MessageFile])> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::PromptStarted { text, attached, .. } => {
                Some((text.as_str(), attached.as_slice()))
            }
            _ => None,
        })
        .collect()
}

/// The number of pictures in each user message of a request.
fn pictures_in(request: &ModelRequest) -> Vec<usize> {
    request
        .messages
        .iter()
        .filter_map(|message| match message {
            Message::User { pictures, .. } => Some(pictures.len()),
            Message::Assistant { .. } | Message::ToolResults { .. } => None,
        })
        .collect()
}

#[tokio::test]
async fn a_picked_file_says_what_it_is_and_where_its_link_leads() {
    let shot = file(&picture(false), &png("shot"));
    let scratch = with_files(&[
        ("shot.png", shot.clone()),
        ("bill.pdf", pdf(&json!({}), "Total due")),
    ]);
    let link = scratch.path("workspace/link.png");
    std::os::unix::fs::symlink(scratch.path("workspace/shot.png"), link).unwrap();

    let picked = pick(&scratch, "link.png").await.unwrap();
    assert_eq!(picked.name(), "link.png");
    assert_eq!(picked.place(), Some(&*scratch.path("workspace/shot.png")));
    assert_eq!(picked.size(), shot.len() as u64);
    let Picked::Picture(found) = picked.what() else {
        panic!("{picked:?}");
    };
    assert_eq!(found.original.width, 1440);

    let picked = pick(&scratch, "bill.pdf").await.unwrap();
    assert!(matches!(picked.what(), Picked::Pdf(text) if text.pages == 120));
}

#[tokio::test]
async fn a_file_that_cannot_go_with_a_message_says_why() {
    let text = json!({"reply": "unreadable", "reason": {
        "reason": "not_a_picture", "kind": {"kind": "text"},
    }});
    let locked = json!({"reply": "unreadable", "reason": {"reason": "locked"}});
    let scratch = with_files(&[
        ("notes.md", file(&text.to_string(), b"")),
        ("locked.pdf", file(&locked.to_string(), b"")),
    ]);
    let words = |name: &'static str| {
        let scratch = &scratch;
        async move { pick(scratch, name).await.unwrap_err() }
    };
    assert!(matches!(
        words("notes.md").await,
        NotPicked::AnotherKind(halter_core::file_reader::request::FileKind::Text)
    ));
    for (name, says) in [
        (
            "locked.pdf",
            "This PDF opens only with a password. Save a copy without one",
        ),
        ("none.png", "there is no such file"),
        (".", "it is a folder"),
    ] {
        assert_eq!(words(name).await, NotPicked::NotRead(says.to_owned()));
    }
}

#[tokio::test]
async fn a_picture_goes_out_with_the_message_and_is_saved_with_the_file_it_came_from() {
    let source = file(&picture(false), &png("shown"));
    let scratch = with_files(&[("shot.png", source.clone())]);
    let (lines, requests) = sent(
        &scratch,
        Some(true),
        &[
            ("What is wrong in shot.png?", &["shot.png"]),
            ("And now?", &[]),
        ],
    )
    .await;

    let (text, attached) = prompts(&lines)[0];
    assert_eq!(own_words(text), "What is wrong in shot.png?");
    let [shot] = attached else {
        panic!("{attached:?}");
    };
    let MessageFileKind::Picture {
        picture: Some(shown),
    } = &shot.kind
    else {
        panic!("{shot:?}");
    };
    let folder = session_folder(&scratch);
    assert_eq!(fs::read(folder.join(&shown.file)).unwrap(), png("shown"));
    let ending = Path::new(&shown.file).extension();
    assert_eq!(ending.and_then(|ending| ending.to_str()), Some("png"));
    let original = shot.original.as_deref().unwrap();
    assert_eq!(fs::read(folder.join(original)).unwrap(), source);
    assert_eq!(
        (shot.path.as_str(), shot.bytes),
        ("shot.png", source.len() as u64)
    );
    assert_eq!(
        (&shot.sha256, &shown.source_sha256),
        (&sha256_hex(&source), &shot.sha256)
    );

    let place = scratch.path("workspace/shot.png");
    let name = original.strip_prefix("outputs/").unwrap();
    assert_eq!(
        text,
        format!(
            "What is wrong in shot.png?\n\n<attached_files>\n\
             [1] \"shot.png\" at \"{}\"\n\
             <file number=\"1\">\n\
             shot.png: picture, 1440x900, shown to you at 720x450.\n\
             For a part of it at full size, view $HALTER_OUTPUTS/{name} with a region.\n\
             </file>\n</attached_files>",
            place.display()
        )
    );
    assert_eq!(pictures_in(&requests[0]), [1]);
    assert_eq!(pictures_in(&requests[1]), [1, 0]);
    let Message::User { pictures, .. } = &requests[0].messages[0] else {
        panic!("{:?}", requests[0]);
    };
    assert_eq!(pictures[0].bytes.as_slice(), png("shown"));
}

#[tokio::test]
async fn a_file_that_comes_twice_is_saved_once_and_named_once_when_it_is_missing() {
    let scratch = with_files(&[("shot.png", file(&picture(false), &png("shown")))]);
    let twice: &[(&str, &[&str])] = &[("Look.", &["shot.png"]), ("Again.", &["shot.png"])];
    let (lines, _) = sent(&scratch, Some(true), twice).await;
    let outputs = session_folder(&scratch).join("outputs");
    assert_eq!(fs::read_dir(&outputs).unwrap().count(), 2);
    let MessageFileKind::Picture {
        picture: Some(shown),
    } = &prompts(&lines)[1].1[0].kind
    else {
        panic!("{lines:?}");
    };
    fs::remove_file(session_folder(&scratch).join(&shown.file)).unwrap();

    let model = model(Vec::new());
    let again = scratch.resume_setup(Vec::new());
    let next = Some("And now?".to_owned());
    let handle = resume(scratch.stopped(), again, next, model.clone(), None).unwrap();
    let (_, lines) = end(handle).await;
    let missing = lines.iter().find_map(|line| match &line.entry {
        Entry::PicturesMissing { files } => Some(files.clone()),
        _ => None,
    });
    assert_eq!(missing, Some(vec![shown.file.clone()]));
    let requests = model.requests();
    assert_eq!(pictures_in(&requests[0]), [0, 0, 0]);
    let Message::User { text, .. } = &requests[0].messages[0] else {
        panic!("{:?}", requests[0]);
    };
    let line = "\n\"shot.png\": [The saved copy of this picture is gone or was changed";
    assert!(text.contains(line), "{text}");
}

#[tokio::test]
async fn a_picture_that_comes_again_after_its_copy_was_lost_or_torn_is_saved_again() {
    let scratch = with_files(&[("shot.png", file(&picture(false), &png("shown")))]);
    let look: &[(&str, &[&str])] = &[("Look.", &["shot.png"])];
    let (lines, _) = sent(&scratch, Some(true), look).await;
    let MessageFileKind::Picture {
        picture: Some(shown),
    } = &prompts(&lines)[0].1[0].kind
    else {
        panic!("{lines:?}");
    };
    let copy = session_folder(&scratch).join(&shown.file);
    fs::write(&copy, "torn").unwrap();

    let model = ScriptedModel::new(vec![done(), done()]);
    let again = scratch.resume_setup(Vec::new());
    let mut session =
        halter_core::resume::reopen(scratch.stopped(), again, model.clone(), None).unwrap();
    for (text, names) in [("And now?", vec![]), ("Again.", vec!["shot.png"])] {
        let mut files = Vec::new();
        for name in names {
            files.push(pick(&scratch, name).await.unwrap());
        }
        let kept = session.files.keep(text.to_owned(), files).await;
        let message = Command::MessageWithFiles(kept);
        session.commands.send(message).await.unwrap();
        within_3_seconds(until_the_prompt_ends(&mut session.events)).await;
    }
    assert_eq!(fs::read(copy).unwrap(), png("shown"));
    let requests = model.requests();
    assert_eq!(pictures_in(&requests[0]), [0, 0]);
    // The first message keeps its line, so what the model read before stays as it was.
    assert_eq!(pictures_in(&requests[1]), [0, 0, 1]);
}

#[tokio::test]
async fn a_region_of_a_file_that_changed_since_it_came_with_a_message_says_so() {
    let scratch = with_files(&[("shot.png", file(&picture(false), &png("one")))]);
    let shot = pick(&scratch, "shot.png").await.unwrap();
    let mut setup = scratch.setup(vec![viewer(&scratch, &clock())]);
    setup.profile.model.reads_pictures = Some(true);
    let look = |id: &str, input: Value| reply(StopReason::ToolUse, vec![call(id, VIEW, input)]);
    let model = ScriptedModel::new(vec![
        done(),
        look(
            "call_1",
            json!({"path": "shot.png", "region": "0,0,9,9", "page": 2}),
        ),
        look("call_2", json!({"path": "other.png", "region": "0,0,9,9"})),
        look("call_3", json!({"path": "shot.png", "region": "0,0,9,9"})),
        done(),
    ]);
    let mut session = open(setup, model, None).unwrap();
    let kept = session.files.keep("Look.".to_owned(), vec![shot]).await;
    let first = Command::MessageWithFiles(kept);
    let mut told = Vec::new();
    for message in [first, Command::Message("And now?".to_owned())] {
        session.commands.send(message).await.unwrap();
        let lines = within_3_seconds(until_the_prompt_ends(&mut session.events)).await;
        told.extend(results(&lines).into_iter().map(|(_, text)| text));
        for name in ["shot.png", "other.png"] {
            let place = scratch.path("workspace").join(name);
            fs::write(place, file(&picture(false), &png("two"))).unwrap();
        }
    }
    let changed = told
        .iter()
        .map(|text| text.contains("The file has changed"));
    assert_eq!(changed.collect::<Vec<_>>(), [false, false, true]);
}

#[tokio::test]
async fn a_pdf_goes_out_as_text_with_no_credential_in_it() {
    let words = format!("Total due\nKey: {TOKEN}\n");
    let long = words.repeat(400);
    let scratch = with_files(&[
        ("short.pdf", pdf(&json!({}), &words)),
        ("long.pdf", pdf(&json!({}), &long)),
    ]);
    let both: &[(&str, &[&str])] = &[("Read both.", &["short.pdf", "long.pdf"])];
    let (lines, requests) = sent(&scratch, Some(true), both).await;
    let (text, attached) = prompts(&lines)[0];
    let kinds: Vec<_> = attached
        .iter()
        .map(|file| match &file.kind {
            MessageFileKind::Pdf { pages, text_file } => (*pages, text_file.clone()),
            MessageFileKind::Picture { .. } => panic!("{file:?}"),
        })
        .collect();
    let [(120, None), (120, Some(text_file))] = kinds.as_slice() else {
        panic!("{kinds:?}");
    };
    let saved = scratch.saved(text_file);
    assert!(saved.starts_with("Total due\n"));
    for text in [text, &saved] {
        assert!(!text.contains(TOKEN), "{text}");
    }
    assert!(text.contains("\n\nTotal due\n"), "{text}");
    let name = attached[1].original.as_deref().unwrap();
    let name = name.strip_prefix("outputs/").unwrap();
    let line = format!("To see a page of this PDF, view $HALTER_OUTPUTS/{name} with page.\n");
    assert!(text.contains(&line), "{text}");
    assert_eq!(pictures_in(&requests[0]), [0]);
}

#[tokio::test]
async fn a_model_that_may_not_read_pictures_gets_the_path_alone_and_nothing_is_saved() {
    for (reads, says) in [
        (Some(false), "This model can't read pictures."),
        (None, "Nobody has said whether this model can read pictures"),
    ] {
        let scratch = with_files(&[("shot.png", file(&picture(false), &png("shown")))]);
        let (lines, requests) = sent(&scratch, reads, &[("Look.", &["shot.png"])]).await;
        let (text, attached) = prompts(&lines)[0];
        assert!(text.contains(&format!("picture, 1440x900. {says}")));
        assert_eq!(attached[0].original, None);
        let MessageFileKind::Picture { picture: None } = attached[0].kind else {
            panic!("{attached:?}");
        };
        assert_eq!(pictures_in(&requests[0]), [0]);
        assert!(!session_folder(&scratch).join("outputs").exists());
    }
}

#[tokio::test]
async fn a_model_that_reads_no_pictures_is_not_sent_to_the_pages_of_a_pdf() {
    let scratch = with_files(&[("bill.pdf", pdf(&json!({}), "Total due"))]);
    let look: &[(&str, &[&str])] = &[("Read it.", &["bill.pdf"])];
    let (lines, _) = sent(&scratch, Some(false), look).await;
    let (text, attached) = prompts(&lines)[0];
    assert!(text.contains("\n\nTotal due\n"), "{text}");
    assert!(!text.contains("To see a page"), "{text}");
    assert_eq!(attached[0].original, None);
}

#[tokio::test]
async fn a_model_without_the_view_tool_is_told_of_no_file_to_view() {
    let scratch = with_files(&[
        ("shot.png", file(&picture(false), &png("shown"))),
        ("bill.pdf", pdf(&json!({}), "Total due")),
    ]);
    let mut setup = setup(&scratch, Some(true));
    setup.added_tools.clear();
    let model = ScriptedModel::new(vec![done()]);
    let mut session = open(setup, model.clone(), None).unwrap();
    let mut files = Vec::new();
    for name in ["shot.png", "bill.pdf"] {
        files.push(pick(&scratch, name).await.unwrap());
    }
    let kept = session.files.keep("See both.".to_owned(), files).await;
    let message = Command::MessageWithFiles(kept);
    session.commands.send(message).await.unwrap();
    let lines = within_3_seconds(until_the_prompt_ends(&mut session.events)).await;

    let (text, attached) = prompts(&lines)[0];
    assert!(!text.contains("$HALTER_OUTPUTS"), "{text}");
    assert!(attached.iter().all(|file| file.original.is_none()));
    assert_eq!(pictures_in(&model.requests()[0]), [1]);
}

#[tokio::test]
async fn a_file_is_kept_whole_up_to_16_mb() {
    let scratch = Scratch::new();
    let session = open(setup(&scratch, Some(true)), model(Vec::new()), None).unwrap();
    let text = PdfText {
        pages: 1,
        cut_at_page: None,
        pages_to_open: Vec::new(),
        unseen: Vec::new(),
        no_shape: Vec::new(),
        unchecked_from: None,
    };
    let of_megabytes = |count: usize| {
        let bytes = vec![b'x'; count * 1024 * 1024];
        PickedFile::pdf("a.pdf", Path::new("/a.pdf"), bytes, text.clone(), "Due")
    };
    for (megabytes, is_kept) in [(2, true), (17, false)] {
        let files = vec![of_megabytes(megabytes)];
        let kept = session.files.keep("Read it.".to_owned(), files).await;
        let line = "To see a page of this PDF, view $HALTER_OUTPUTS/";
        assert_eq!(
            format!("{kept:?}").contains(line),
            is_kept,
            "{megabytes} MB"
        );
    }
}

#[tokio::test]
async fn a_file_that_cannot_be_saved_is_named_with_the_reason_and_the_message_goes_out() {
    let scratch = with_files(&[("shot.png", file(&picture(false), &png("shown")))]);
    let shot = pick(&scratch, "shot.png").await.unwrap();
    let model = model(Vec::new());
    let mut session = open(setup(&scratch, Some(true)), model.clone(), None).unwrap();
    fs::write(session_folder(&scratch).join("outputs"), "").unwrap();
    let kept = session.files.keep("Look.".to_owned(), vec![shot]).await;
    let message = Command::MessageWithFiles(kept);
    session.commands.send(message).await.unwrap();
    let lines = within_3_seconds(until_the_prompt_ends(&mut session.events)).await;
    let (text, _) = prompts(&lines)[0];
    let line = "shot.png: the picture can't be shown, since it was not saved: ";
    assert!(text.contains(line), "{text}");
    assert_eq!(pictures_in(&model.requests()[0]), [0]);
}

#[tokio::test]
async fn a_picture_sent_while_a_call_runs_follows_the_calls_result() {
    let scratch = with_files(&[("shot.png", file(&picture(false), &png("shown")))]);
    let shot = pick(&scratch, "shot.png").await.unwrap();
    let runner = Arc::new(StandIn {
        answers: Mutex::new(vec![text("open")]),
        waits_for_the_stop: true,
        ..StandIn::default()
    });
    let mut setup = scratch.setup(vec![issue_tool(&runner)]);
    setup.profile.model.reads_pictures = Some(true);
    let script = model(vec![vec![issue("call_1")]]);
    let mut session = open(setup, script, None).unwrap();
    let prompt = Command::Message("read issue 413".to_owned());
    session.commands.send(prompt).await.unwrap();
    within_3_seconds(runner.begun.notified()).await;
    let words = "It looks like this.";
    let kept = session.files.keep(words.to_owned(), vec![shot]).await;
    for command in [Command::MessageWithFiles(kept), Command::Cancel] {
        session.commands.send(command).await.unwrap();
    }
    let _ = within_3_seconds(until_the_prompt_ends(&mut session.events)).await;
    drop(session);
    let request = halter_core::context::build_request(&recorded(&scratch)).unwrap();
    assert_eq!(pictures_in(&request), [0, 1]);
    assert!(matches!(
        request.messages.last(),
        Some(Message::User { text, .. }) if own_words(text) == words
    ));
}

#[tokio::test]
async fn a_skill_called_with_a_picture_keeps_both_and_the_users_words() {
    let scratch = with_files(&[("shot.png", file(&picture(false), &png("shown")))]);
    let called = with_skill("/review shot.png", "review", "Be strict.");
    let (lines, _) = sent(&scratch, Some(true), &[(&called, &["shot.png"])]).await;
    let (text, _) = prompts(&lines)[0];
    assert_eq!(own_words(text), "/review shot.png");
    assert!(text.contains("[1] \"shot.png\" at ") && text.ends_with("\n</called_skill>"));
}

#[tokio::test]
async fn a_message_with_too_many_pictures_goes_out_with_twenty_and_names_the_rest() {
    let names: Vec<String> = (0..21).map(|at| format!("{at}.png")).collect();
    let contents = names
        .iter()
        .map(|name| (name.as_str(), file(&picture(false), &png(name))));
    let scratch = with_files(&contents.collect::<Vec<_>>());
    let picked: Vec<&str> = names.iter().map(String::as_str).collect();
    let (lines, requests) = sent(&scratch, Some(true), &[("Compare them.", &picked)]).await;
    assert_eq!(pictures_in(&requests[0]), [20]);
    let (text, attached) = prompts(&lines)[0];
    // The file itself may be gone by the time the model looks, so a copy is saved all the same.
    let original = attached[20].original.as_deref().unwrap();
    let saved = fs::read(session_folder(&scratch).join(original)).unwrap();
    assert_eq!(saved, file(&picture(false), &png("20.png")));
    let line = format!(
        "20.png: picture, 1440x900. It was not sent, since one message holds at most 20 pictures \
         and 10 MB of them.\nView $HALTER_{} if you need it.\n",
        original.replace("outputs/", "OUTPUTS/")
    );
    assert!(text.contains(&line), "{text}");
}

#[tokio::test]
async fn a_picture_from_the_clipboard_is_saved_and_named_by_its_copy_whoever_reads_pictures() {
    for reads_pictures in [Some(true), Some(false), None] {
        let shot = file(&picture(false), &png("shot"));
        let scratch = with_files(&[]);
        let opener = picker(&scratch);
        let picked = opener.pick_from_memory("clipboard-1.png", shot.clone());
        let picked = within_3_seconds(picked).await.unwrap();
        assert_eq!((picked.name(), picked.place()), ("clipboard-1.png", None));
        let model = ScriptedModel::new(vec![done()]);
        let mut session = open(setup(&scratch, reads_pictures), model, None).unwrap();

        let kept = session.files.keep("See this".to_owned(), vec![picked]);
        let message = Command::MessageWithFiles(kept.await);
        session.commands.send(message).await.unwrap();
        let lines = within_3_seconds(until_the_prompt_ends(&mut session.events)).await;
        session.commands.send(Command::Close).await.unwrap();
        within_3_seconds(session.finish()).await.unwrap();

        let [(text, [attached])] = prompts(&lines)[..] else {
            panic!("one prompt with one file: {lines:?}");
        };
        let original = attached.original.as_deref().unwrap();
        let name = original.strip_prefix("outputs/").unwrap();
        let place = format!("[1] \"clipboard-1.png\" at \"$HALTER_OUTPUTS/{name}\"");
        assert!(text.contains(&place), "{reads_pictures:?}: {text}");
        let saved = fs::read(scratch.record().with_file_name("outputs").join(name));
        assert_eq!(saved.unwrap(), shot);
        let can_look_closer = text.contains("region");
        assert_eq!(can_look_closer, reads_pictures == Some(true), "{text}");
    }
}

#[tokio::test]
async fn a_picture_without_a_file_has_the_size_limit_of_one() {
    let scratch = with_files(&[]);
    let bytes = vec![0; 50 * 1024 * 1024 + 1];
    let picked = picker(&scratch).pick_from_memory("picture-1", bytes).await;
    assert_eq!(picked.unwrap_err().to_string(), "it is larger than 50 MB");
}
