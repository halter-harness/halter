//! The notes that a model writes before the session changes to one that sees less of it.

use halter_core::changed_profile::ChangedProfile;
use halter_core::clock::Clock;
use halter_core::compaction::due_after_change;
use halter_core::event::NotesFailure;
use halter_core::profile::{ContextSettings, Prices};

use super::*;

/// A command whose output comes to about 4,000 tokens.
const LONG_OUTPUT: &str = "head -c 16000 /dev/zero | tr '\\0' x";

/// The change to another model, whose window holds `tokens`.
fn to_a_window_of(tokens: u64) -> ChangedProfile {
    let mut settings = Profile::from_toml(PROFILE).expect("the test profile is valid");
    settings.model.id = String::from("example-model-2");
    settings.model.window_tokens = Some(tokens);
    ChangedProfile::new(settings, None)
}

/// A short prompt, then one with four turns of long output, and what comes after.
fn long_prompt(
    then: Vec<Result<ModelReply, ModelFailure>>,
) -> Vec<Result<ModelReply, ModelFailure>> {
    let calls = ["call_1", "call_2", "call_3", "call_4"];
    [done("What is wrong with them?")]
        .into_iter()
        .chain(calls.iter().map(|id| shell(id, LONG_OUTPUT)))
        .chain([done("ok")])
        .chain(then)
        .collect()
}

/// A session whose second prompt came with about 50,000 tokens and has ended.
async fn after_a_long_prompt(
    setup: SessionSetup<ManualClock>,
    model: impl ModelClient + Send + Sync + 'static,
) -> Opened {
    let mut session = Opened {
        handle: open(setup, model, None).expect("the session opens"),
        lines: Vec::new(),
    };
    for message in ["Fix the dates.".to_owned(), "p".repeat(200_000)] {
        session.send(Command::Message(message)).await;
        assert_eq!(session.prompt_end().await, EndReason::Completed);
    }
    session
}

/// The lines that come until the notes are done.
async fn until_notes_are_done(session: &mut Opened) -> Vec<Line> {
    within_patience(async {
        let mut lines = Vec::new();
        loop {
            match session
                .handle
                .events
                .recv()
                .await
                .expect("the session still runs")
            {
                Event::Recorded(line) => lines.push(line),
                Event::NotesDone => return lines,
                other => panic!("another event came first: {other:?}"),
            }
        }
    })
    .await
}

#[tokio::test]
async fn notes_written_before_a_change_to_a_smaller_model_are_in_the_digest_after_it() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(long_prompt(vec![done("The dates are fixed.")]));
    let mut session = after_a_long_prompt(setup(&scratch), model.clone()).await;
    let change = to_a_window_of(50_000);
    let ask = Command::WriteNotesFor(Box::new(change.clone()));
    session.send(ask).await;
    let lines = until_notes_are_done(&mut session).await;
    let [
        Entry::NotesWritten {
            model: by, text, ..
        },
    ] = &lines
        .iter()
        .map(|line| line.entry.clone())
        .collect::<Vec<_>>()[..]
    else {
        panic!("other lines came: {lines:?}");
    };
    assert_eq!(
        (by.as_str(), text.as_str()),
        ("example-model-1", "The dates are fixed.")
    );
    let requests = model.requests();
    assert_eq!(requests.len(), 7);
    assert_eq!(requests[6].messages.len(), requests[5].messages.len() + 2);

    // Asked again, the notes that wait are enough.
    session
        .send(Command::WriteNotesFor(Box::new(change.clone())))
        .await;
    assert_eq!(until_notes_are_done(&mut session).await, []);
    session.close().await;

    let mut stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    stopped.change_profile(&change, clock().now()).unwrap();
    let smaller = ScriptedModel::new(vec![done("Yes.")]);
    let mut session = Opened {
        handle: reopen(stopped, resume_setup(WhenAsked::Ask), smaller.clone(), None).unwrap(),
        lines: Vec::new(),
    };
    session
        .send(Command::Message("Are the dates fixed?".to_owned()))
        .await;
    session.prompt_end().await;
    let lines = session.close().await;
    let digest = lines.iter().find_map(|line| match &line.entry {
        Entry::Compacted { digest, .. } => Some(digest),
        _ => None,
    });
    assert!(
        digest.unwrap().contains("The dates are fixed."),
        "{digest:?}"
    );
    // The model that sees less wrote no notes of its own.
    assert_eq!(smaller.requests().len(), 1);
}

#[tokio::test]
async fn no_notes_are_written_when_there_is_no_use_or_no_room_for_them() {
    // The model of now has a window that the conversation is past, no turn leaves for the next one, and
    // the most that the session may cost is reached.
    for (window, next, most_usd) in [
        (Some(20_000), 50_000, None),
        (None, 1_000_000, None),
        (None, 50_000, Some(0.02)),
    ] {
        let scratch = Scratch::new();
        let mut setup = setup(&scratch);
        setup.profile.model.window_tokens = window;
        setup.limits.max_cost_usd = most_usd;
        setup.profile.price_usd_per_million_tokens = Some(Prices {
            input: 1.0,
            output: 1.0,
            cache_read: 1.0,
            cache_write: 1.0,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        });
        let mut script = long_prompt(Vec::new());
        if let Some(Ok(last)) = script.last_mut() {
            last.usage = Some(Usage {
                input_tokens: 30_000,
                ..Usage::default()
            });
        }
        let model = ScriptedModel::new(script);
        let mut session = after_a_long_prompt(setup, model.clone()).await;
        let ask = Command::WriteNotesFor(Box::new(to_a_window_of(next)));
        session.send(ask).await;
        assert_eq!(
            until_notes_are_done(&mut session).await,
            [],
            "{window:?} {next}"
        );
        session.close().await;
    }
}

#[tokio::test]
async fn what_the_last_prompt_used_of_its_turns_and_time_stops_no_notes() {
    let scratch = Scratch::new();
    let mut setup = setup(&scratch);
    // As many as the long prompt takes.
    setup.limits.max_turns = 5;
    let (clock, most) = (setup.clock.clone(), setup.limits.max_seconds);
    let model = ScriptedModel::new(long_prompt(vec![done("The dates are fixed.")]));
    let mut session = after_a_long_prompt(setup, model).await;
    clock.advance(Duration::from_secs(2 * most));
    let ask = Command::WriteNotesFor(Box::new(to_a_window_of(50_000)));
    session.send(ask).await;
    let lines = until_notes_are_done(&mut session).await;
    assert!(
        matches!(
            &lines[..],
            [Line { entry: Entry::NotesWritten { failure: None, text, .. }, .. }]
                if text == "The dates are fixed."
        ),
        "{lines:?}"
    );
    session.close().await;
}

#[tokio::test]
async fn a_cancel_stops_the_notes_and_what_came_meanwhile_is_done_after_them() {
    let scratch = Scratch::new();
    let model = HeldModel {
        script: ScriptedModel::new(long_prompt(vec![done("second")])),
        permits: Arc::new(Semaphore::new(6)),
        called: Arc::new(Semaphore::new(0)),
    };
    let mut session = after_a_long_prompt(setup(&scratch), model.clone()).await;
    let ask = Command::WriteNotesFor(Box::new(to_a_window_of(50_000)));
    session.send(ask).await;
    within_patience(model.called.acquire_many(7))
        .await
        .unwrap()
        .forget();
    session
        .send(Command::Message("second prompt".to_owned()))
        .await;
    session.send(Command::Cancel).await;
    let lines = until_notes_are_done(&mut session).await;
    assert!(
        matches!(
            &lines[..],
            [Line { entry: Entry::NotesWritten { failure: Some(NotesFailure::Stopped), text, .. }, .. }]
                if text.is_empty()
        ),
        "{lines:?}"
    );
    model.permits.add_permits(1);
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    let requests = model.script.requests();
    assert_eq!(
        requests.last().unwrap().messages.last(),
        Some(&user("second prompt"))
    );
    session.close().await;
}

#[tokio::test]
async fn a_message_sent_during_the_notes_is_answered_though_no_sender_is_left() {
    let scratch = Scratch::new();
    let model = HeldModel {
        script: ScriptedModel::new(long_prompt(vec![done("the notes"), done("second")])),
        permits: Arc::new(Semaphore::new(6)),
        called: Arc::new(Semaphore::new(0)),
    };
    let session = after_a_long_prompt(setup(&scratch), model.clone()).await;
    let ask = Command::WriteNotesFor(Box::new(to_a_window_of(50_000)));
    session.send(ask).await;
    within_patience(model.called.acquire_many(7))
        .await
        .unwrap()
        .forget();
    session
        .send(Command::Message("second prompt".to_owned()))
        .await;
    let model_goes_on = async {
        // The session sees that no sender is left before its notes are there.
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        model.permits.add_permits(2);
    };
    let (ended, ()) =
        within_patience(async { tokio::join!(session.handle.finish(), model_goes_on) }).await;
    ended.unwrap();
    let requests = model.script.requests();
    assert_eq!(
        requests.last().unwrap().messages.last(),
        Some(&user("second prompt"))
    );
}

#[tokio::test]
async fn a_close_stops_the_notes_and_ends_the_session() {
    let scratch = Scratch::new();
    let model = HeldModel {
        script: ScriptedModel::new(long_prompt(Vec::new())),
        permits: Arc::new(Semaphore::new(6)),
        called: Arc::new(Semaphore::new(0)),
    };
    let session = after_a_long_prompt(setup(&scratch), model.clone()).await;
    let ask = Command::WriteNotesFor(Box::new(to_a_window_of(50_000)));
    session.send(ask).await;
    within_patience(model.called.acquire_many(7))
        .await
        .unwrap()
        .forget();
    let lines = session.close().await;
    assert_eq!(kinds(&lines).last().unwrap(), "notes_written");
}

#[tokio::test]
async fn output_that_the_next_model_clears_first_can_make_a_compaction_unneeded() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(long_prompt(Vec::new()));
    let session = after_a_long_prompt(setup(&scratch), model).await;
    let lines = session.close().await;
    let mut change = to_a_window_of(75_000);
    // 50,000 tokens of the message and 16,000 of output, with a limit of 56,250.
    let whole = due_after_change(&lines, &change);
    assert!(whole.is_some_and(|due| due.limit == 56_250), "{whole:?}");
    change.settings.context = Some(ContextSettings {
        clear_at_tokens: 50_000,
        clear_at_least_tokens: 1_000,
        keep_results: 0,
    });
    assert_eq!(due_after_change(&lines, &change), None);
}
