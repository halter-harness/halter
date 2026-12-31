//! Sessions that outgrow the size they are kept under.

use std::sync::Arc;

use halter_core::context::build_request;
use halter_core::event::{CompactionCause, NotesFailure, RequestPart};
use tokio::sync::Notify;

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

fn two_turns_and_notes() -> Vec<Result<ModelReply, ModelFailure>> {
    let mut script = two_turns();
    script.push(done("Whole days are meant."));
    script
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
    script.extend([done("Whole days are meant."), done("done")]);
    let (ended, model, scratch) = run_with_window(Some(128_000), "fix the dates", script).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(compactions(&ended.lines), [(CompactionCause::Limit, 1, 1)]);
    let requests = model.requests();
    assert_eq!(requests.len(), 4);
    let number = ended
        .lines
        .iter()
        .find(|line| matches!(line.entry, Entry::ToolCallStarted { .. }))
        .unwrap()
        .seq;
    let [first, digest, words] = user_texts(&requests[3])[..] else {
        panic!("the request has other messages of the user's");
    };
    assert_eq!(first, "fix the dates");
    assert!(digest.starts_with("Digest 1. "), "{digest}");
    assert!(
        digest.contains(&format!("\n#{number} echo one → exit 0\n")),
        "{digest}"
    );
    assert!(!digest.contains("echo two"), "{digest}");
    assert!(
        digest.ends_with("the list is right.\n    Whole days are meant.\n"),
        "{digest}"
    );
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
async fn a_refused_request_shows_that_a_long_output_has_less_room_than_the_window_says() {
    let mut script = two_turns();
    script.extend([
        Err(ModelFailure::ContextTooLong),
        asks("call_3", "seq 1 20000", 1_000, 100),
        done("done"),
    ]);
    let (ended, _, _scratch) = run_with_window(Some(1_000_000), "fix the dates", script).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_kept(&ended.results().last().expect("three calls ran").2, 8192);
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
    let (ended, model, _scratch) =
        run_with_window(Some(128_000), &pasted, two_turns_and_notes()).await;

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
    assert_eq!(model.requests().len(), 3);
}

/// The notes lines: the text, the tokens and the cost of each, and why it holds none.
type Notes<'a> = (
    &'a str,
    Option<Usage>,
    Option<f64>,
    Option<&'a NotesFailure>,
);

fn notes(lines: &[Line]) -> Vec<Notes<'_>> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::NotesWritten {
                text,
                usage,
                cost_usd,
                failure,
                ..
            } => Some((text.as_str(), *usage, *cost_usd, failure.as_ref())),
            _ => None,
        })
        .collect()
}

fn digests(lines: &[Line]) -> Vec<&str> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::Compacted { digest, .. } => Some(digest.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_notes_are_asked_for_at_the_end_of_the_conversation_as_it_stands() {
    let mut script = two_turns_and_notes();
    script.push(done("done"));
    let (ended, model, _scratch) = run_with_window(Some(128_000), "fix the dates", script).await;

    let asked = &model.requests()[2];
    let at = ended
        .lines
        .iter()
        .position(|line| matches!(line.entry, Entry::NotesWritten { .. }))
        .unwrap();
    let mut before = build_request(&ended.lines[..at]).unwrap();
    let Some((Message::User { text, .. }, conversation)) = asked.messages.split_last() else {
        panic!("the request ends with what Halter asks");
    };
    assert!(text.contains("in at most 960 words"), "{text}");
    before.messages.truncate(conversation.len());
    assert_eq!(conversation, before.messages);
    before.messages = asked.messages.clone();
    assert_eq!(asked, &before);

    // It is billed, but it is no turn and nothing of it goes to the screen.
    let [(text, Some(_), Some(cost), None)] = notes(&ended.lines)[..] else {
        panic!("the record has one line with notes");
    };
    assert_eq!(text, "Whole days are meant.");
    assert!((cost - 0.000_98).abs() < 1e-12, "cost {cost}");
    let Entry::PromptEnded { prompt_totals, .. } = ended.last_entry() else {
        panic!("the last line is prompt_ended");
    };
    assert_eq!(prompt_totals.turns, 3);
    let streamed = |event: &Event| matches!(event, Event::MessageDelta { text, .. } if text.contains("Whole days"));
    assert!(!ended.events.iter().any(streamed));
}

#[tokio::test]
async fn notes_that_are_too_long_keep_both_their_ends() {
    let mut script = two_turns();
    script.extend([
        done(&format!("Goal first. {}Docs then.", "x".repeat(9_000))),
        done("done"),
    ]);
    let (ended, _, _scratch) = run_with_window(Some(128_000), "fix the dates", script).await;
    let text = notes(&ended.lines)[0].0;
    assert!(text.starts_with("Goal first. "), "{text}");
    assert!(text.ends_with("Docs then."), "{text}");
    assert_eq!(
        text.matches('x').count(),
        5_120 - "Goal first. Docs then.".len()
    );
}

#[tokio::test]
async fn without_notes_the_digest_says_so_and_the_session_goes_on() {
    let overloaded = ModelFailure::Overloaded;
    let refused = reply(StopReason::Refused, vec![say("I can't do that.")]);
    let only_a_call = reply(StopReason::ToolUse, vec![shell("call_3", "touch ran")]);
    for (answer, failure) in [
        (
            Err(overloaded.clone()),
            NotesFailure::ModelError {
                failure: overloaded,
            },
        ),
        (refused, NotesFailure::NoText),
        (only_a_call, NotesFailure::NoText),
    ] {
        let mut script = two_turns();
        script.extend([answer, done("done")]);
        let (ended, model, scratch) = run_with_window(Some(128_000), "fix the dates", script).await;
        assert_eq!(ended.end, EndReason::Completed);
        assert_eq!(model.requests().len(), 4);
        let [("", _, _, Some(why))] = notes(&ended.lines)[..] else {
            panic!("the record has one line on the notes");
        };
        assert_eq!(why, &failure);
        assert!(digests(&ended.lines)[0].ends_with("\nThe model wrote no notes on these turns.\n"));
        assert!(!scratch.workspace().join("ran").exists());
    }
}

#[tokio::test]
async fn no_notes_are_asked_for_when_the_window_has_no_room_for_the_conversation() {
    let compacted_with = async |window: u64| {
        let mut script = two_turns();
        script.extend([done("Whole days are meant."), done("done")]);
        let (ended, _, _scratch) = run_with_window(Some(window), "fix the dates", script).await;
        let size = ended.lines.iter().find_map(|line| match line.entry {
            Entry::Compacted { tokens_before, .. } => Some(tokens_before),
            _ => None,
        });
        (size.unwrap(), notes(&ended.lines).len())
    };
    let (size, calls) = compacted_with(128_000).await;
    assert_eq!(calls, 1);
    assert_eq!(compacted_with(size).await, (size, 1));
    assert_eq!(compacted_with(size - 1).await, (size, 0));
}

#[tokio::test]
async fn notes_that_use_up_the_cost_cap_end_the_prompt_before_the_compaction() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(two_turns_and_notes());
    // The two turns cost $0.0947 and the notes $0.00098.
    let capped = Limits {
        max_cost_usd: Some(0.095),
        wait_for_model_minutes: 0,
        ..limits()
    };
    let mut setup = setup(&scratch, capped, &clock());
    setup.profile.model.window_tokens = Some(128_000);
    let handle = start(setup, "fix the dates".to_owned(), model.clone(), None).unwrap();
    let ended = Running {
        handle,
        events: Vec::new(),
    }
    .end()
    .await;
    assert_eq!(ended.end, EndReason::CostCap);
    assert_eq!(notes(&ended.lines).len(), 1);
    assert_eq!(compactions(&ended.lines), []);
}

#[tokio::test]
async fn notes_that_are_written_as_peak_hours_begin_cost_their_price() {
    // The third call, for the notes, lasts from 09:04 to 09:06.
    for (from, factor) in [("09:05", 10.0), ("09:07", 1.0)] {
        let scratch = Scratch::new();
        let clock = clock();
        let mut script = two_turns_and_notes();
        script.push(done("Done."));
        let script = ScriptedModel::new(script);
        let mut setup = setup(&scratch, limits(), &clock);
        setup.profile = with_a_peak(from, "10:00");
        setup.profile.model.window_tokens = Some(128_000);
        let model = TwoMinutes { script, clock };
        let handle = start(setup, "fix the dates".to_owned(), model, None).unwrap();
        let ended = Running {
            handle,
            events: Vec::new(),
        }
        .end()
        .await;
        let cost = notes(&ended.lines)[0].2.unwrap();
        assert!(
            (cost - 0.000_98 * factor).abs() < 1e-12,
            "{cost} from {from}"
        );
    }
}

/// A model that goes by its script and then never answers, after it reported some tokens.
struct ThenSilent {
    script: ScriptedModel,
    answers: usize,
    silent: Arc<Notify>,
}

impl ModelClient for ThenSilent {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        if self.script.requests().len() < self.answers {
            return self.script.call(request, deltas).await;
        }
        deltas.report_usage(BILLED);
        self.silent.notify_one();
        std::future::pending().await
    }
}

/// A session whose model writes at its notes for ever, and what tells that it began.
fn stuck_at_the_notes(
    scratch: &Scratch,
    limits: Limits,
    clock: &ManualClock,
) -> (Running, Arc<Notify>) {
    let silent = Arc::new(Notify::new());
    let model = ThenSilent {
        script: ScriptedModel::new(two_turns()),
        answers: 2,
        silent: silent.clone(),
    };
    let mut setup = setup(scratch, limits, clock);
    setup.profile.model.window_tokens = Some(128_000);
    let handle = start(setup, "fix the dates".to_owned(), model, None).expect("the session starts");
    (
        Running {
            handle,
            events: Vec::new(),
        },
        silent,
    )
}

#[tokio::test]
async fn a_cancel_or_the_end_of_the_time_during_the_notes_compacts_nothing() {
    for (cancelled, end) in [(true, EndReason::Cancelled), (false, EndReason::TimeCap)] {
        let scratch = Scratch::new();
        let clock = clock();
        let short = Limits {
            max_seconds: 5,
            ..limits()
        };
        let (running, silent) = stuck_at_the_notes(&scratch, short, &clock);
        within_3_seconds(silent.notified()).await;
        if cancelled {
            running.handle.commands.send(Command::Cancel).await.unwrap();
        } else {
            within_3_seconds(clock.advance_through_sleep(Duration::from_secs(5))).await;
        }
        let ended = running.end().await;
        assert_eq!(ended.end, end);
        assert_eq!(
            notes(&ended.lines),
            [("", Some(BILLED), Some(0.0007), Some(&NotesFailure::Stopped))]
        );
        assert_eq!(compactions(&ended.lines), []);
    }
}

#[tokio::test]
async fn a_session_killed_at_any_line_of_a_compaction_is_compacted_once_with_one_set_of_notes() {
    let mut script = two_turns_and_notes();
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
    for (kept, asks_for_notes) in [(at - 1, true), (at, false), (at + 1, false)] {
        fs::write(&path, whole[..kept].join("\n") + "\n").unwrap();
        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let mut script = vec![done("done")];
        if asks_for_notes {
            script.insert(0, done("Whole days are meant."));
        }
        let requests = script.len();
        let model = ScriptedModel::new(script);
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
        assert_eq!(notes(&lines).len(), 1);
        assert_eq!(model.requests().len(), requests);
        assert_eq!(user_texts(&model.requests()[requests - 1]).len(), 3);
    }
}
