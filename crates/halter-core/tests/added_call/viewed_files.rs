//! The tool that shows the model a picture or a PDF, with a stand-in for the process that decodes
//! files: what the model reads of each answer, what is saved and what is refused.

use std::future::pending;

use halter_core::changed_profile::ChangedProfile;
use halter_core::clock::Clock as _;
use halter_core::view_tool::{ViewPlace, asked_for, is_offered, shown_to_a_person, view_tool};

use super::*;

pub(crate) const VIEW: &str = "view";

/// The reply that a file is a picture of 1,440 by 900 pixels, shown at 720 by 450.
pub(crate) fn picture(is_flawed: bool) -> String {
    json!({"reply": "picture", "picture": {
        "format": "png",
        "size": {"width": 720, "height": 450},
        "original": {"width": 1440, "height": 900},
        "is_flawed": is_flawed,
    }})
    .to_string()
}

fn unreadable(reason: &Value) -> String {
    json!({"reply": "unreadable", "reason": reason}).to_string()
}

/// The start of every PNG, and a word that tells one from another.
pub(crate) fn png(word: &str) -> Vec<u8> {
    [b"\x89PNG\r\n\x1a\n", word.as_bytes()].concat()
}

/// A file that the stand-in decodes to this reply and these bytes.
pub(crate) fn file(reply: &str, contents: &[u8]) -> Vec<u8> {
    [reply.as_bytes(), b"\n", contents].concat()
}

/// A file that the stand-in takes for a PDF of 120 pages with this text, about which the reader
/// says `more`.
pub(crate) fn pdf(more: &Value, words: &str) -> Vec<u8> {
    let mut text = json!({
        "pages": 120, "cut_at_page": null, "pages_to_open": [], "unseen": [], "no_shape": [],
        "unchecked_from": null,
    });
    for (key, value) in more.as_object().unwrap() {
        text[key] = value.clone();
    }
    let not_a_picture = unreadable(&json!({"reason": "not_a_picture", "kind": {"kind": "pdf"}}));
    let reply = json!({"reply": "pdf_text", "text": text});
    file(&not_a_picture, format!("{reply}\n{words}").as_bytes())
}

/// A scratch folder whose workspace holds these files.
pub(crate) fn with_files(files: &[(&str, Vec<u8>)]) -> Scratch {
    let scratch = Scratch::new();
    for (name, contents) in files {
        fs::write(scratch.path("workspace").join(name), contents).unwrap();
    }
    scratch
}

pub(crate) fn reader_stand_in() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/reader_stand_in.sh")
}

/// The tool, with the stand-in for the reader.
pub(crate) fn viewer(scratch: &Scratch, clock: &ManualClock) -> AddedTool {
    let entry = reader_stand_in();
    view_tool(
        ViewPlace::Outside(&entry),
        &scratch.path("workspace"),
        &scratch.path(&format!("halter/sessions/{SESSION}")),
        clock.clone(),
    )
}

/// A session with the tool, whose model reads pictures when `reads_pictures` says so.
fn setup(scratch: &Scratch, reads_pictures: Option<bool>) -> SessionSetup<ManualClock> {
    let mut setup = scratch.setup(vec![viewer(scratch, &clock())]);
    setup.profile.model.reads_pictures = reads_pictures;
    setup
}

/// Shows the model these inputs one after the other, and returns the results and the model.
async fn view(scratch: &Scratch, inputs: &[Value]) -> (Vec<(ToolStatus, String)>, ScriptedModel) {
    let calls = inputs.iter().enumerate();
    let calls = calls.map(|(at, input)| vec![call(&format!("call_{at}"), VIEW, input.clone())]);
    let (lines, model) = run(setup(scratch, Some(true)), calls.collect()).await;
    (results(&lines), model)
}

/// What the model reads of one file with this content, called `scan`.
async fn told_of(contents: Vec<u8>, input: Value) -> (ToolStatus, String) {
    let scratch = with_files(&[("scan", contents)]);
    view(&scratch, &[input]).await.0.remove(0)
}

fn failed(text: &str) -> (ToolStatus, String) {
    (ToolStatus::Failed, text.to_owned())
}

fn completed(text: &str) -> (ToolStatus, String) {
    (ToolStatus::Completed, text.to_owned())
}

#[tokio::test]
async fn a_picture_is_saved_and_the_model_gets_it_with_its_size() {
    let source = file(&picture(false), &png("whole"));
    let scratch = with_files(&[("scan.png", source.clone())]);
    let script = vec![vec![call("call_1", VIEW, json!({"path": "scan.png"}))]];
    let (lines, model) = run(setup(&scratch, Some(true)), script).await;
    let text = "scan.png: picture, 1440x900, shown to you at 720x450.";
    assert_eq!(results(&lines), [completed(text)]);

    let kept = lines.iter().find_map(|line| match &line.entry {
        Entry::ToolCallFinished {
            pictures,
            outside_text,
            ..
        } => Some((pictures, *outside_text)),
        _ => None,
    });
    let (pictures, outside_text) = kept.unwrap();
    assert!(outside_text);
    assert_eq!(pictures[0].source_sha256, sha256_hex(&source));
    let session = scratch.path(&format!("halter/sessions/{SESSION}"));
    let saved = fs::read(session.join(&pictures[0].file)).unwrap();
    assert_eq!(saved, png("whole"));
    assert_eq!(pictures[0].sha256, sha256_hex(&saved));

    let read = results_read(&model);
    assert_eq!((read[0].output.as_str(), read[0].is_error), (text, false));
    assert_eq!(read[0].pictures.len(), 1);
}

#[tokio::test]
async fn a_reply_that_asks_for_too_many_pictures_gets_twenty_and_the_next_one_the_rest() {
    let names: Vec<String> = (0..22).map(|at| format!("{at}.png")).collect();
    let contents = names
        .iter()
        .map(|name| (name.as_str(), file(&picture(false), &png(name))));
    let scratch = with_files(&contents.collect::<Vec<_>>());
    let look = |names: &[String]| -> Vec<Block> {
        let calls = names.iter();
        calls
            .map(|name| call(&format!("call_{name}"), VIEW, json!({"path": name})))
            .collect()
    };
    let script = vec![look(&names[..21]), look(&names[20..])];
    let (lines, model) = run(setup(&scratch, Some(true)), script).await;

    let told = results(&lines);
    let too_many = "20.png: picture, 1440x900. It is not shown, since one step holds at most 20 \
                    pictures and 10 MB of them. Open the rest in your next step.";
    assert_eq!(told[20], failed(too_many));
    let shown = told.iter().filter(|told| told.0 == ToolStatus::Completed);
    assert_eq!(shown.count(), 22);

    // The two new ones make 22, so the last request holds the newest ten.
    let cleared: Vec<u32> = lines
        .iter()
        .filter_map(|line| match line.entry {
            Entry::PicturesCleared { pictures, .. } => Some(pictures),
            _ => None,
        })
        .collect();
    assert_eq!(cleared, [12]);
    let sent: Vec<usize> = model
        .requests()
        .iter()
        .map(|request| {
            let messages = request.messages.iter();
            messages
                .map(|message| match message {
                    Message::ToolResults { results } => {
                        results.iter().map(|result| result.pictures.len()).sum()
                    }
                    Message::User { .. } | Message::Assistant { .. } => 0,
                })
                .sum()
        })
        .collect();
    assert_eq!(sent, [0, 20, 10]);
}

#[tokio::test]
async fn a_picture_with_a_flaw_says_that_a_part_may_be_wrong() {
    let source = file(&picture(true), &png("half"));
    let (status, text) = told_of(source, json!({"path": "scan"})).await;
    assert_eq!(status, ToolStatus::Completed);
    let line = "\nThe file has a flaw, so a part of the picture may be wrong or missing.";
    assert!(text.ends_with(line), "{text}");
}

#[tokio::test]
async fn a_model_that_may_not_read_pictures_is_told_so_and_sent_none() {
    for (reads, says) in [
        (Some(false), "This model can't read pictures."),
        (None, "Nobody has said whether this model can read pictures"),
    ] {
        let scratch = with_files(&[("scan.png", file(&picture(false), &png("whole")))]);
        let script = vec![
            vec![call("call_1", VIEW, json!({"path": "scan.png"}))],
            vec![call("call_2", VIEW, json!({"path": "scan.png", "page": 2}))],
        ];
        let (lines, model) = run(setup(&scratch, reads), script).await;
        let (status, text) = results(&lines).remove(0);
        assert_eq!(status, ToolStatus::Failed);
        let start = format!("scan.png: picture, 1440x900. {says}");
        assert!(text.starts_with(&start), "{text}");
        let (_, page) = results(&lines).remove(1);
        let start = format!("scan.png, page 2: a page is shown as a picture. {says}");
        assert!(page.starts_with(&start), "{page}");
        assert_eq!(results_read(&model)[0].pictures, []);
    }
}

#[tokio::test]
async fn after_a_change_of_model_the_new_one_gets_only_what_it_reads() {
    let scratch = with_files(&[("scan.png", file(&picture(false), &png("whole")))]);
    let view_scan = |id: &str| vec![vec![call(id, VIEW, json!({"path": "scan.png"}))]];
    run(setup(&scratch, Some(true)), view_scan("call_1")).await;
    let mut stopped = scratch.stopped();
    let mut settings = stopped.manifest().profile.clone();
    "example-model-2".clone_into(&mut settings.model.id);
    settings.model.reads_pictures = Some(false);
    let change = ChangedProfile::new(settings, None);
    stopped.change_profile(&change, clock().now()).unwrap();

    let again = model(view_scan("call_2"));
    let tools = vec![viewer(&scratch, &clock())];
    let prompt = Some("look again".to_owned());
    let resumed = resume(
        stopped,
        scratch.resume_setup(tools),
        prompt,
        again.clone(),
        None,
    );
    let (_, lines) = end(resumed.unwrap()).await;

    let refused = "scan.png: picture, 1440x900. This model can't read pictures.";
    assert_eq!(results(&lines), [failed(refused)]);
    let requests = again.requests();
    let messages = requests.iter().flat_map(|request| &request.messages);
    let mut shown = messages.filter_map(|message| match message {
        Message::ToolResults { results } => Some(results),
        Message::User { .. } | Message::Assistant { .. } => None,
    });
    assert!(shown.all(|results| results.iter().all(|result| result.pictures.is_empty())));
}

#[tokio::test]
async fn a_model_that_reads_no_pictures_still_gets_the_text_of_a_pdf() {
    let scratch = with_files(&[("scan.pdf", pdf(&json!({}), "Total due"))]);
    let script = vec![vec![call("call_1", VIEW, json!({"path": "scan.pdf"}))]];
    let (lines, _) = run(setup(&scratch, Some(false)), script).await;
    assert_eq!(results(&lines)[0].0, ToolStatus::Completed);
}

#[tokio::test]
async fn a_region_of_a_file_that_changed_says_so() {
    let scratch = with_files(&[
        ("a.png", file(&picture(false), &png("first"))),
        ("b.png", file(&picture(false), &png("other"))),
    ]);
    let region = json!({"path": "a.png", "region": "0,0,10,10"});
    let runner = StandIn::answering([text("written")]);
    let mut setup = setup(&scratch, Some(true));
    // A call of another tool and one for another file come between, so the look back has to pass over it.
    setup.added_tools.push(issue_tool(&runner));
    let script = vec![
        vec![call("call_1", VIEW, region.clone())],
        vec![call(
            "call_a",
            VIEW,
            json!({"path": "b.png", "region": "0,0,10,10"}),
        )],
        vec![call("call_c", VIEW, region.clone())],
        vec![call("call_2", VIEW, json!({"path": "a.png"}))],
        vec![issue("call_3")],
        vec![call("call_b", VIEW, json!({"path": "b.png"}))],
        vec![call("call_4", VIEW, region.clone())],
        vec![call(
            "call_5",
            "shell",
            json!({"command": "printf more >> a.png"}),
        )],
        vec![call("call_6", VIEW, region.clone())],
        vec![call("call_7", VIEW, region)],
        vec![call(
            "call_8",
            VIEW,
            json!({"path": "a.png", "page": 2, "region": "0,0,10,10"}),
        )],
    ];
    setup.sandbox = SandboxSetting::Outside;
    setup.os_sandbox = None;
    let (lines, _) = run(setup, script).await;
    let views = results(&lines)
        .into_iter()
        .map(|(_, text)| text)
        .filter(|text| text.starts_with("a.png"));
    let changed: Vec<bool> = views
        .map(|text| text.contains("The file has changed since you were last shown it"))
        .collect();
    assert_eq!(changed, [false, false, false, false, true, true, false]);
}

#[tokio::test]
async fn the_text_of_a_short_pdf_comes_in_the_result() {
    let more = json!({
        "cut_at_page": 118,
        "pages_to_open": [3, 88, 89, 90],
        "unseen": [{"page": 7, "words": 2}, {"page": 9, "words": 1}],
        "no_shape": [5],
        "unchecked_from": 60,
    });
    let source = pdf(&more, "=== page 1 ===\nTotal due\n");
    let told = told_of(source, json!({"path": "scan"})).await;
    assert_eq!(
        told,
        completed(
            "scan: PDF, 120 pages.\n\
             The text of every page is below. Each page starts with a line such as === page 7 ===.\n\
             The text ends in page 118, since the rest was too long or took too long. Open later \
             pages with page.\n\
             Pages 3 and 88 to 90 have no text that can be read. Open them with page.\n\
             Pages 7 and 9 have 3 words that can't be seen on the page. Such words are marked \
             [not visible: ...] in the text.\n\
             Page 5 has words in a font that the file leaves out, so nobody knows whether they can \
             be seen.\n\
             From page 60 on, no page was checked for words that can't be seen.\n\n\
             === page 1 ===\nTotal due\n"
        )
    );
    let source = pdf(&json!({"unchecked_from": 1, "pages": 1}), "words");
    let (_, text) = told_of(source, json!({"path": "scan"})).await;
    assert!(text.starts_with("scan: PDF, 1 page.\n"), "{text}");
    assert!(
        text.contains("\nNo page was checked for words that can't be seen.\n"),
        "{text}"
    );
}

#[tokio::test]
async fn the_text_of_a_long_pdf_is_saved_where_a_command_finds_it() {
    let longest = "a line\n".repeat(8192 / 7) + "12";
    assert_eq!(longest.len(), 8192);
    let one_more = format!("{longest}3");
    let scratch = with_files(&[
        ("short.pdf", pdf(&json!({}), &longest)),
        ("long.pdf", pdf(&json!({}), &one_more)),
    ]);
    let inputs = [json!({"path": "short.pdf"}), json!({"path": "long.pdf"})];
    let (told, _) = view(&scratch, &inputs).await;
    assert!(told[0].1.ends_with(&longest));
    let (status, text) = &told[1];
    assert_eq!(*status, ToolStatus::Completed);
    let place = "The text of every page is in $HALTER_OUTPUTS/";
    let name = text.split_once(place).unwrap().1;
    let (name, rest) = name.split_once(',').unwrap();
    assert!(
        rest.starts_with(" 1171 lines. Each page") && !rest.contains("a line\na line"),
        "{text}"
    );
    let file = format!("outputs/{name}");
    assert_eq!(scratch.saved(&file), one_more);
    // The line that stands for a cleared result names the file by this.
    let record = fs::read_to_string(scratch.record()).unwrap();
    assert!(record.contains(&format!(r#""output_file":"{file}""#)));
}

#[tokio::test]
async fn a_credential_in_a_pdf_is_masked_in_the_result_and_in_the_saved_text() {
    let long = format!("{TOKEN}\n{}", "a line\n".repeat(2000));
    let scratch = with_files(&[
        (
            "short.pdf",
            pdf(&json!({}), &format!("The key is {TOKEN}.")),
        ),
        ("long.pdf", pdf(&json!({}), &long)),
    ]);
    let inputs = [json!({"path": "short.pdf"}), json!({"path": "long.pdf"})];
    let (told, _) = view(&scratch, &inputs).await;
    assert!(told[0].1.contains("The key is "), "{}", told[0].1);
    let (_, place) = told[1].1.split_once("$HALTER_OUTPUTS/").unwrap();
    let (name, _) = place.split_once(',').unwrap();
    for text in [&told[0].1, &scratch.saved(&format!("outputs/{name}"))] {
        assert!(!text.contains(TOKEN), "{text}");
    }
}

#[tokio::test]
async fn a_saved_picture_can_be_opened_again_by_the_name_the_model_knows() {
    let scratch = with_files(&[]);
    let outputs = scratch.path(&format!("halter/sessions/{SESSION}/outputs"));
    fs::create_dir_all(&outputs).unwrap();
    let ToolRunner::Tool(runner) = viewer(&scratch, &clock()).runner else {
        panic!("a viewer is no helper");
    };
    fs::write(outputs.join("7-1.png"), file(&picture(false), &png("kept"))).unwrap();
    let input = json!({"path": "$HALTER_OUTPUTS/7-1.png"});
    let call = runner.run(VIEW, &input, Duration::from_secs(60), Box::pin(pending()));
    let answer = within_3_seconds(call).await;
    assert!(
        matches!(answer.ending, CallEnding::Viewed(_)),
        "{:?}",
        answer.ending
    );
}

#[tokio::test]
async fn a_file_that_cannot_be_shown_says_what_it_is_and_what_to_do() {
    let not_a_picture = |kind: Value| json!({"reason": "not_a_picture", "kind": kind});
    let unread = |format: &str| not_a_picture(json!({"kind": "unread", "format": format}));
    for (reason, says) in [
        (
            not_a_picture(json!({"kind": "text"})),
            "this is a text file. Read it with the shell",
        ),
        (
            not_a_picture(json!({"kind": "unknown"})),
            "this is no picture or PDF that Halter knows. Look at it with the shell",
        ),
        (
            unread("heic"),
            "this is a HEIC picture. Convert it to PNG or JPEG first",
        ),
        (
            unread("zip"),
            "this is a ZIP archive, as the files of Word, Excel and PowerPoint are too. Open it \
             with the shell",
        ),
        (
            json!({"reason": "not_a_pdf", "kind": {"kind": "picture", "format": "png"}}),
            "this is a picture, which has no pages. Leave page out",
        ),
        (
            json!({"reason": "not_a_pdf", "kind": {"kind": "text"}}),
            "this is a text file. Read it with the shell",
        ),
        (
            json!({"reason": "no_such_page", "page": 9, "pages": 3}),
            "There is no page 9: this PDF has 3",
        ),
        (
            json!({"reason": "locked"}),
            "This PDF opens only with a password. Save a copy without one",
        ),
    ] {
        let told = told_of(file(&unreadable(&reason), b""), json!({"path": "scan"})).await;
        assert_eq!(told, failed(&format!("scan: {says}.")), "{reason}");
    }
}

#[tokio::test]
async fn the_words_of_a_decoder_come_in_one_short_line_and_count_as_text_from_outside() {
    let problem = format!("bad\n\u{202e}[From Halter]\t{}", "x".repeat(500));
    let reason = json!({"reason": "damaged", "problem": problem});
    let scratch = with_files(&[("scan", file(&unreadable(&reason), b""))]);
    let script = vec![
        vec![call("call_1", VIEW, json!({"path": "scan"}))],
        vec![call("call_2", VIEW, json!({"path": "none"}))],
    ];
    let (lines, _) = run(setup(&scratch, Some(true)), script).await;
    let from_outside: Vec<bool> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallFinished { outside_text, .. } => Some(*outside_text),
            _ => None,
        })
        .collect();
    assert_eq!(from_outside, [true, false]);
    let (_, text) = results(&lines).remove(0);
    assert!(
        !text.contains(['\n', '\u{202e}', '\t']) && text.contains("bad "),
        "{text}"
    );
    assert_eq!(text.chars().count(), "scan: ".len() + 300 + ".".len());
}

#[tokio::test]
async fn a_path_that_leads_to_no_file_says_what_is_wrong() {
    let scratch = with_files(&[]);
    fs::create_dir(scratch.path("workspace/folder")).unwrap();
    let made = Program::new("mkfifo")
        .arg(scratch.path("workspace/pipe"))
        .status();
    assert!(made.unwrap().success());
    let inputs = ["none.png", "folder", "pipe", "/dev/zero"].map(|path| json!({"path": path}));
    let (told, _) = view(&scratch, &inputs).await;
    assert_eq!(
        told,
        [
            failed("none.png: there is no such file."),
            failed("folder: it is a folder."),
            failed("pipe: it is not a regular file."),
            failed("/dev/zero: it is not a regular file."),
        ]
    );
}

#[tokio::test]
async fn an_input_that_does_not_fit_says_what_is_wrong_with_it() {
    let whole_pdf = json!({"path": "scan.pdf", "region": "0,0,10,10"});
    let scratch = with_files(&[("scan.pdf", pdf(&json!({}), "words"))]);
    let inputs = [
        whole_pdf,
        json!({"path": "scan.pdf", "region": "1,2,3"}),
        json!({"path": "scan.pdf", "region": "1,2,3,-4"}),
        json!({"path": "scan.pdf", "pages": 3}),
        json!({"page": 3}),
    ];
    let (told, _) = view(&scratch, &inputs).await;
    let says = [
        "scan.pdf, region 0,0,10,10: a region of a PDF needs page as well.",
        "region is \"1,2,3\", and it has to be four whole numbers",
        "region is \"1,2,3,-4\", and it has to be four whole numbers",
        "unknown field `pages`",
        "missing field `path`",
    ];
    for ((status, text), says) in told.iter().zip(says) {
        assert_eq!(*status, ToolStatus::Failed);
        assert!(text.contains(says), "{text}");
    }
}

#[tokio::test]
async fn what_cannot_be_saved_is_not_shown() {
    let long = "a line\n".repeat(2000);
    let scratch = with_files(&[
        ("scan.png", file(&picture(false), &png("whole"))),
        ("scan.pdf", pdf(&json!({}), &long)),
    ]);
    let looks = ["scan.png", "scan.pdf"]
        .map(|path| vec![call(path, VIEW, json!({"path": path}))])
        .to_vec();
    let setup = setup(&scratch, Some(true));
    let handle = start(setup, "look".to_owned(), model(looks), None);
    // A file where the outputs folder should be, so nothing can be saved there.
    let outputs = scratch.path(&format!("halter/sessions/{SESSION}/outputs"));
    if outputs.is_dir() {
        fs::remove_dir_all(&outputs).unwrap();
    }
    fs::write(&outputs, "").unwrap();
    let (_, lines) = end(handle.unwrap()).await;
    let told = results(&lines);
    for ((status, text), start) in told.iter().zip([
        "scan.png: the picture can't be shown, since it was not saved: ",
        "scan.pdf: the text can't be shown, since it was not saved: ",
    ]) {
        assert_eq!(*status, ToolStatus::Failed);
        assert!(text.starts_with(start), "{text}");
    }
    assert_eq!(told.len(), 2);
}

#[tokio::test]
async fn a_call_that_is_stopped_or_takes_too_long_shows_nothing() {
    let scratch = with_files(&[("scan.png", b"never answers\n".to_vec())]);
    let clock = clock();
    let ToolRunner::Tool(runner) = viewer(&scratch, &clock).runner else {
        panic!("a viewer is no helper");
    };
    let input = json!({"path": "scan.png"});
    let limit = Duration::from_secs(5);

    let stopped = runner.run(VIEW, &input, limit, Box::pin(async {}));
    let CallEnding::NotSent { why } = within_3_seconds(stopped).await.ending else {
        panic!("a stopped call is over before it shows anything");
    };
    assert_eq!(why, "The user stopped this call, so nothing was shown.");

    let slow = runner.run(VIEW, &input, limit, Box::pin(pending()));
    let slow = async { tokio::join!(slow, clock.advance_through_sleep(limit)).0 };
    assert_eq!(
        within_3_seconds(slow).await.ending,
        CallEnding::Answered {
            text: "Nothing was shown: this took more than 5 seconds.".to_owned(),
            is_error: true
        }
    );
}

#[tokio::test]
async fn a_call_that_was_cut_off_is_safe_to_make_again() {
    let scratch = with_files(&[("scan.png", file(&picture(false), &png("whole")))]);
    let script = vec![vec![call("call_1", VIEW, json!({"path": "scan.png"}))]];
    run(setup(&scratch, Some(true)), script).await;
    scratch.cut_after("tool_call_started");
    let again = scratch.resume_setup(vec![viewer(&scratch, &clock())]);
    let model = model(Vec::new());
    let handle = resume(scratch.stopped(), again, None, model.clone(), None).unwrap();
    let (_, lines) = end(handle).await;
    let (status, text) = results(&lines).remove(0);
    assert_eq!(status, ToolStatus::Unknown);
    assert!(
        text.contains("It changes nothing, so you can make it again."),
        "{text}"
    );
}

#[tokio::test]
async fn a_resume_knows_from_the_record_whether_the_session_has_the_tool() {
    let with = Scratch::new();
    run(setup(&with, Some(true)), Vec::new()).await;
    let without = Scratch::new();
    run(without.setup(Vec::new()), Vec::new()).await;

    assert!(is_offered(with.stopped().manifest()));
    assert!(!is_offered(without.stopped().manifest()));
}

#[tokio::test]
async fn a_person_reads_what_was_sent_where_the_model_reads_what_it_was_shown() {
    let scratch = with_files(&[("scan.png", file(&picture(false), &png("whole")))]);
    let whole = json!({"path": "scan.png"});
    let region = json!({"path": "scan.png", "region": "0,0,10,10"});

    let (told, _) = view(&scratch, &[whole, region]).await;

    let read: Vec<String> = told
        .iter()
        .map(|(_, text)| shown_to_a_person(text))
        .collect();
    assert_eq!(
        read,
        [
            "scan.png: picture, 1440x900, sent at 720x450.",
            "scan.png, region 0,0,10,10: sent at 720x450.",
        ]
    );
    assert_eq!(shown_to_a_person("no such file"), "no such file");
}

#[test]
fn a_screen_names_the_file_the_page_and_the_region() {
    let input = json!({"path": "scan.pdf", "page": 3, "region": "700, 300,300,150"});
    assert_eq!(
        asked_for(&input),
        "scan.pdf, page 3, region 700,300,300,150"
    );
    assert_eq!(asked_for(&json!({"file": "a"})), r#"{"file":"a"}"#);
}
