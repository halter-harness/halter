//! Sessions that outgrow the size they are kept under.

use halter_core::event::{CompactionCause, RequestPart};

use super::*;

/// A reply that asks for `command`, with the tokens that its request and it had.
fn asks(id: &str, command: &str, request: u64, output: u64) -> Result<ModelReply, ModelFailure> {
    let mut asked = reply(StopReason::ToolUse, vec![shell(id, command)])?;
    asked.usage = Some(Usage {
        input_tokens: request,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        output_tokens: output,
    });
    Ok(asked)
}

/// Two turns, of which only the second one fits in what stays, and which are over 40,000 tokens.
fn two_turns() -> Vec<Result<ModelReply, ModelFailure>> {
    vec![
        asks("call_1", "echo one", 5_000, 100),
        asks("call_2", "echo two", 100_000, 21_000),
    ]
}

/// Runs a session of one prompt with a model of this window.
async fn run_with_window(
    window: Option<u64>,
    prompt: &str,
    script: Vec<Result<ModelReply, ModelFailure>>,
) -> (Ended, ScriptedModel, Scratch) {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(script);
    let mut setup = setup(&scratch, limits(), &clock());
    setup.profile.model.window_tokens = window;
    let handle = start(setup, prompt.to_owned(), model.clone(), None).expect("the session starts");
    let running = Running {
        handle,
        events: Vec::new(),
    };
    (running.end().await, model, scratch)
}

/// The compactions in `lines`: what made each due, how many calls left and how many messages of the
/// user's its block holds.
fn compactions(lines: &[Line]) -> Vec<(CompactionCause, u32, u32)> {
    let compacted = |line: &Line| match line.entry {
        Entry::Compacted {
            because,
            calls,
            user_messages,
            ..
        } => Some((because, calls, user_messages)),
        _ => None,
    };
    lines.iter().filter_map(compacted).collect()
}

fn user_texts(request: &ModelRequest) -> Vec<&str> {
    request
        .messages
        .iter()
        .filter_map(|message| match message {
            Message::User { text, .. } => Some(text.as_str()),
            Message::Assistant { .. } | Message::ToolResults { .. } => None,
        })
        .collect()
}

#[tokio::test]
async fn a_session_over_its_limit_goes_on_from_a_digest_and_the_saved_results() {
    let mut script = two_turns();
    script.push(done("done"));
    let (ended, model, scratch) = run_with_window(Some(128_000), "fix the dates", script).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(compactions(&ended.lines), [(CompactionCause::Limit, 1, 1)]);
    let requests = model.requests();
    assert_eq!(requests.len(), 3);
    let number = ended
        .lines
        .iter()
        .find(|line| matches!(line.entry, Entry::ToolCallStarted { .. }))
        .unwrap()
        .seq;
    let [first, digest, words] = user_texts(&requests[2])[..] else {
        panic!("the request has other messages of the user's");
    };
    assert_eq!(first, "fix the dates");
    assert!(digest.starts_with("Digest 1. "), "{digest}");
    assert!(
        digest.contains(&format!("\n#{number} echo one\n")),
        "{digest}"
    );
    assert!(!digest.contains("echo two"), "{digest}");
    assert!(words.contains("fix the dates"), "{words}");
    let folder = scratch.sessions().join(SESSION).join("outputs");
    let saved = fs::read_to_string(folder.join(format!("{number}.txt"))).unwrap();
    assert!(saved.contains("one"), "{saved}");
    assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
}

#[tokio::test]
async fn a_session_under_its_limit_is_not_compacted() {
    let mut script = two_turns();
    script.push(done("done"));
    let (ended, model, scratch) = run_with_window(Some(1_000_000), "fix the dates", script).await;

    assert_eq!(compactions(&ended.lines), []);
    assert_eq!(user_texts(&model.requests()[2]), ["fix the dates"]);
    assert!(!scratch.sessions().join(SESSION).join("outputs").exists());
}

#[tokio::test]
async fn a_request_refused_as_too_long_is_compacted_and_tried_once_more() {
    let too_long = || Err(ModelFailure::ContextTooLong);
    let mut script = two_turns();
    script.extend([too_long(), done("done")]);
    let (ended, model, _scratch) = run_with_window(None, "fix the dates", script).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(
        ended.failures(),
        [(1, ModelFailure::ContextTooLong, Some(0))]
    );
    assert_eq!(
        compactions(&ended.lines),
        [(CompactionCause::TooLong, 1, 1)]
    );
    assert_eq!(model.requests().len(), 4);
    assert_eq!(user_texts(&model.requests()[3]).len(), 3);

    let mut script = two_turns();
    script.extend([too_long(), too_long()]);
    let (ended, model, _scratch) = run_with_window(None, "fix the dates", script).await;

    let EndReason::ContextFull {
        largest: Some(largest),
    } = ended.end
    else {
        panic!("the prompt ended with {:?}", ended.end);
    };
    assert_eq!(largest.part, RequestPart::Reply);
    assert_eq!(
        ended.failures(),
        [
            (1, ModelFailure::ContextTooLong, Some(0)),
            (1, ModelFailure::ContextTooLong, None)
        ]
    );
    assert_eq!(compactions(&ended.lines).len(), 1);
    assert_eq!(model.requests().len(), 4);
}

#[tokio::test]
async fn a_request_refused_as_too_long_with_no_older_turn_ends_the_prompt() {
    let script = vec![
        asks("call_1", "echo one", 100_000, 100),
        Err(ModelFailure::ContextTooLong),
    ];
    let (ended, model, _scratch) = run_with_window(None, "fix the dates", script).await;
    assert_eq!(ended.end, EndReason::ContextFull { largest: None });
    assert_eq!(ended.failures(), [(1, ModelFailure::ContextTooLong, None)]);
    assert_eq!(model.requests().len(), 2);
}

#[tokio::test]
async fn a_message_stands_whole_after_a_compaction_up_to_a_tenth_of_the_limit() {
    // A window of 50,000 tokens has a limit of 40,000, and a token counts as four characters.
    for (characters, is_whole) in [(16_000, true), (16_001, false)] {
        let message = "a".repeat(characters);
        let mut script = two_turns();
        script.push(done("done"));
        let (_, model, _scratch) = run_with_window(Some(50_000), &message, script).await;
        let requests = model.requests();
        let [_, _, words] = user_texts(&requests[2])[..] else {
            panic!("the request has other messages of the user's");
        };
        assert_eq!(words.contains(&message), is_whole, "{characters}");
    }
}

#[tokio::test]
async fn a_request_that_stays_over_the_limit_ends_the_prompt_and_names_its_largest_part() {
    let pasted = "a long log\n".repeat(50_000);
    let (ended, model, _scratch) = run_with_window(Some(128_000), &pasted, two_turns()).await;

    let EndReason::ContextFull {
        largest: Some(largest),
    } = ended.end
    else {
        panic!("the prompt ended with {:?}", ended.end);
    };
    assert_eq!(
        (largest.part, largest.seq),
        (RequestPart::UserMessage, Some(1))
    );
    assert_eq!(largest.tokens, 137_500);
    assert_eq!(compactions(&ended.lines).len(), 1);
    assert_eq!(model.requests().len(), 2);
}

#[tokio::test]
async fn a_session_killed_on_either_side_of_a_compaction_is_compacted_once() {
    let mut script = two_turns();
    script.push(done("done"));
    let (ended, _, scratch) = run_with_window(Some(128_000), "fix the dates", script).await;
    let whole = scratch.record();
    let whole: Vec<&str> = whole.lines().collect();
    let at = ended
        .lines
        .iter()
        .position(|line| matches!(line.entry, Entry::Compacted { .. }))
        .unwrap();
    let path = scratch.sessions().join(SESSION).join("record.jsonl");
    let compacted: Line = serde_json::from_str(whole[at]).unwrap();
    for kept in [at, at + 1] {
        fs::write(&path, whole[..kept].join("\n") + "\n").unwrap();
        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let model = ScriptedModel::new(vec![done("done")]);
        let handle = resume(stopped, resume_setup(limits()), None, model.clone(), None).unwrap();
        let running = Running {
            handle,
            events: Vec::new(),
        };
        assert_eq!(running.end().await.end, EndReason::Completed);

        let lines: Vec<Line> = scratch
            .record()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let again: Vec<&Entry> = lines
            .iter()
            .map(|line| &line.entry)
            .filter(|entry| matches!(entry, Entry::Compacted { .. }))
            .collect();
        assert_eq!(again, [&compacted.entry], "{kept} lines kept");
        assert_eq!(user_texts(&model.requests()[0]).len(), 3);
    }
}
