//! Titles for the parts of the work, which a model writes beside that work.

use halter_core::event::TitleFailure;
use halter_core::helper::SharedModel;
use halter_core::model::Effort;
use halter_core::profile::Prices;

use super::rewinding::{before_prompt, conversation};
use super::*;

/// How long a call for a title may take.
const TITLE_TIME: Duration = Duration::from_secs(60);

fn titles_from(model: &(impl ModelClient + Clone + Send + Sync + 'static)) -> Command {
    Command::TitleParts(Some(SharedModel::new(model.clone())))
}

/// An answer with this title, and the number of the step that a new part begins with, if one does.
fn title(from: Option<u32>, title: &str) -> Result<ModelReply, ModelFailure> {
    let answer = json!({"new_part_from": from, "title": title, "line": "It counts from 0."});
    let mut reply = done(&answer.to_string())?;
    reply.usage = Some(tokens(1_000_000));
    Ok(reply)
}

fn tokens(input_tokens: u64) -> Usage {
    Usage {
        input_tokens,
        ..Usage::default()
    }
}

/// A prompt with so many steps and an answer.
fn steps(count: usize) -> Vec<Result<ModelReply, ModelFailure>> {
    let steps = (1..=count).map(|step| {
        shell(
            &format!("call_{step}"),
            &format!("touch {step} && echo {step}"),
        )
    });
    steps.chain([done("It is fixed.")]).collect()
}

/// A session whose `titles` are written beside the prompts of `work`, each until it has ended.
async fn worked(
    setup: SessionSetup<ManualClock>,
    work: &ScriptedModel,
    titles: &ScriptedModel,
) -> Opened {
    let mut session = Opened {
        handle: open(setup, work.clone(), None).expect("the session opens"),
        lines: Vec::new(),
    };
    session.send(titles_from(titles)).await;
    session
        .send(Command::Message("Fix the dates.".to_owned()))
        .await;
    session.prompt_end().await;
    session
}

fn is_title(entry: &Entry) -> bool {
    matches!(entry, Entry::PartTitled { .. })
}

/// What each title line of `lines` says: the number of the last step that it is about, of the one that
/// begins a part, the title, and why there is none.
fn titled(lines: &[Line]) -> Vec<(usize, Option<usize>, String, Option<TitleFailure>)> {
    let started = lines
        .iter()
        .filter_map(|line| matches!(line.entry, Entry::ToolCallStarted { .. }).then_some(line.seq));
    let started: Vec<_> = started.collect();
    let number = |seq: u64| {
        1 + started
            .iter()
            .position(|it| *it == seq)
            .expect("it is a step")
    };
    let titles = lines.iter().filter_map(|line| match &line.entry {
        Entry::PartTitled {
            through_seq,
            new_part_from,
            title,
            failure,
            ..
        } => Some((
            number(*through_seq),
            new_part_from.map(number),
            title.clone(),
            failure.clone(),
        )),
        _ => None,
    });
    titles.collect()
}

/// The text of the request for a title.
fn asked(request: &ModelRequest) -> &str {
    match &request.messages[..] {
        [Message::User { text, .. }] => text,
        other => panic!("the request has other messages: {other:?}"),
    }
}

#[tokio::test]
async fn titles_come_every_six_steps_and_at_the_end_and_the_working_model_never_sees_them() {
    let scratch = Scratch::new();
    let work = ScriptedModel::new(steps(8));
    let titles = ScriptedModel::new(vec![
        title(Some(1), "Find the wrong date"),
        title(Some(8), "Mend the date"),
    ]);
    let mut session = worked(setup(&scratch), &work, &titles).await;
    session.until(is_title).await;
    let lines = session.close().await;

    assert_eq!(
        titled(&lines),
        [
            (6, Some(1), "Find the wrong date".to_owned(), None),
            (8, Some(8), "Mend the date".to_owned(), None),
        ]
    );
    let requests = titles.requests();
    assert_eq!(requests.len(), 2);
    assert!(
        asked(&requests[0]).starts_with(
            "Task:\nFix the dates.\n\nHeadings so far:\nnone\n\nNewest steps:\n1. $ touch 1 && echo 1 -> 1\n"
        ),
        "{}",
        asked(&requests[0])
    );
    assert!(asked(&requests[0]).ends_with("\n6. $ touch 6 && echo 6 -> 6"));
    assert_eq!(
        asked(&requests[1]),
        "Task:\nFix the dates.\n\nHeadings so far:\n1. \"Find the wrong date\" from step 1. It \
         counts from 0. (current)\n\nNewest steps:\n7. $ touch 7 && echo 7 -> 7\n8. $ touch 8 && echo 8 -> 8"
    );
    for request in &requests {
        assert_eq!(request.effort, Some(Effort::Low));
        assert_eq!(request.max_output_tokens, 4_000);
        assert_eq!(request.tools, []);
    }

    let scratch = Scratch::new();
    let untitled = ScriptedModel::new(steps(8));
    let mut session = Opened::new(&scratch, untitled.clone());
    session
        .send(Command::Message("Fix the dates.".to_owned()))
        .await;
    session.prompt_end().await;
    assert_eq!(titled(&session.close().await), []);
    let without_the_folder = |model: &ScriptedModel| {
        let requests = model.requests().into_iter();
        let messages = requests.map(|request| (request.messages, request.tools, request.effort));
        messages.collect::<Vec<_>>()
    };
    assert_eq!(without_the_folder(&work), without_the_folder(&untitled));
}

#[tokio::test]
async fn a_call_that_still_runs_when_the_prompt_ends_is_followed_by_one_for_the_rest() {
    let scratch = Scratch::new();
    let work = ScriptedModel::new(steps(8));
    let titles = HeldModel {
        script: ScriptedModel::new(vec![title(None, "Find it"), title(None, "Mend it")]),
        permits: Arc::new(Semaphore::new(0)),
        called: Arc::new(Semaphore::new(0)),
    };
    let mut session = Opened::new(&scratch, work);
    session.send(titles_from(&titles)).await;
    session
        .send(Command::Message("Fix the dates.".to_owned()))
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    assert_eq!(titled(&session.lines), []);

    titles.permits.add_permits(2);
    session.until(is_title).await;
    session.until(is_title).await;

    let lines = session.close().await;
    assert_eq!(
        titled(&lines),
        [
            (6, Some(1), "Find it".to_owned(), None),
            (8, None, "Mend it".to_owned(), None),
        ]
    );
}

#[tokio::test]
async fn a_prompt_that_was_rewound_leaves_no_call_to_the_one_before_it() {
    let scratch = Scratch::new();
    let failed = vec![shell("call_1", "true"), Err(ModelFailure::AuthFailed)];
    let work = ScriptedModel::new([failed, steps(6)].concat());
    let titles = HeldModel {
        script: ScriptedModel::new(vec![title(None, "Find it"), title(None, "Mend it")]),
        permits: Arc::new(Semaphore::new(0)),
        called: Arc::new(Semaphore::new(0)),
    };
    let mut session = Opened::new(&scratch, work);
    session.send(titles_from(&titles)).await;
    let first = session.prompt("Look at the dates.").await;
    assert_ne!(first, EndReason::Completed);
    assert_eq!(session.prompt("Fix the dates.").await, EndReason::Completed);

    let to = conversation(before_prompt(&session.lines, 2));
    session.send(Command::Rewind(to)).await;
    session.rewound().await;
    titles.permits.add_permits(2);
    session.until(is_title).await;

    assert_eq!(titled(&session.close().await).len(), 1);
    assert_eq!(titles.script.requests().len(), 1);
}

#[tokio::test]
async fn no_title_is_asked_for_after_a_cancel_or_a_cap_or_once_nobody_wants_one() {
    let scratch = Scratch::new();
    let titles = ScriptedModel::new(vec![title(None, "Find it")]);
    let mut capped = setup(&scratch);
    capped.limits.max_turns = 2;
    let session = worked(capped, &ScriptedModel::new(steps(3)), &titles).await;
    assert_eq!(titled(&session.close().await), []);

    let scratch = Scratch::new();
    let ready = scratch.pipe("ready");
    let cancelled = vec![
        shell("call_1", "true"),
        shell("call_2", &sleeping_command(&ready)),
    ];
    let pipe = written(&ready);
    let mut session = Opened::new(&scratch, ScriptedModel::new(cancelled));
    session.send(titles_from(&titles)).await;
    session
        .send(Command::Message("Fix the dates.".to_owned()))
        .await;
    within_patience(pipe).await;
    session.send(Command::Cancel).await;
    assert_eq!(session.prompt_end().await, EndReason::Cancelled);
    assert_eq!(titled(&session.close().await), []);

    let scratch = Scratch::new();
    let mut session = Opened::new(&scratch, ScriptedModel::new(steps(7)));
    session.send(titles_from(&titles)).await;
    session.send(Command::TitleParts(None)).await;
    session
        .send(Command::Message("Fix the dates.".to_owned()))
        .await;
    session.prompt_end().await;
    assert_eq!(titled(&session.close().await), []);

    assert_eq!(titles.requests().len(), 0);
}

/// A model that reports what it has used and then never answers.
#[derive(Clone)]
struct SilentModel(Arc<Semaphore>);

impl ModelClient for SilentModel {
    async fn call(
        &self,
        _request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        deltas.report_usage(tokens(2_000_000));
        self.0.add_permits(1);
        std::future::pending().await
    }
}

fn a_dollar_for_a_million_tokens() -> Prices {
    Prices {
        input: 1.0,
        output: 1.0,
        cache_read: 1.0,
        cache_write: 1.0,
        long_prompts: Vec::new(),
        peak_hours: Vec::new(),
    }
}

#[tokio::test]
async fn a_call_that_is_stopped_by_a_close_or_takes_too_long_is_paid_for_in_its_line() {
    for takes_too_long in [false, true] {
        let scratch = Scratch::new();
        let mut setup = setup(&scratch);
        setup.profile.price_usd_per_million_tokens = Some(a_dollar_for_a_million_tokens());
        let clock = setup.clock.clone();
        let mut session = Opened {
            handle: open(setup, ScriptedModel::new(steps(1)), None).expect("the session opens"),
            lines: Vec::new(),
        };
        let silent = SilentModel(Arc::new(Semaphore::new(0)));
        session.send(titles_from(&silent)).await;
        session
            .send(Command::Message("Fix the dates.".to_owned()))
            .await;
        session.prompt_end().await;
        let called = silent.0.acquire();
        let _permit = within_patience(called).await.expect("it stays open");
        if takes_too_long {
            within_patience(clock.advance_through_sleep(TITLE_TIME)).await;
            session.until(is_title).await;
        }

        let lines = session.close().await;

        let last = lines.iter().rfind(|line| is_title(&line.entry));
        let Some(Entry::PartTitled {
            usage,
            cost_usd,
            failure,
            ..
        }) = last.map(|line| &line.entry)
        else {
            panic!("the call has no line: {lines:?}");
        };
        assert_eq!(*failure, Some(TitleFailure::Stopped));
        assert_eq!((*usage, *cost_usd), (Some(tokens(2_000_000)), Some(2.0)));
    }
}

#[tokio::test]
async fn a_title_counts_in_the_cost_of_the_session_and_none_is_asked_for_past_its_cap() {
    let scratch = Scratch::new();
    let mut setup = setup(&scratch);
    setup.profile.price_usd_per_million_tokens = Some(a_dollar_for_a_million_tokens());
    setup.limits.max_cost_usd = Some(1.0);
    let work = ScriptedModel::new(steps(8));
    let titles = ScriptedModel::new(vec![title(None, "Find it"), title(None, "Mend it")]);

    let session = worked(setup, &work, &titles).await;

    let lines = session.close().await;
    let Some(Entry::PromptEnded {
        end,
        prompt_totals,
        session_totals,
        ..
    }) = lines.last().map(|line| &line.entry)
    else {
        panic!("the prompt's end is not the last line: {lines:?}");
    };
    assert_eq!(*end, EndReason::CostCap);
    for totals in [prompt_totals, session_totals] {
        assert_eq!(totals.cost_usd, Some(1.0));
        assert_eq!(totals.usage.input_tokens, 1_000_000);
    }
    assert_eq!(titled(&lines).len(), 1);
    // The steps up to the title, and the one that ran beside it.
    assert!(prompt_totals.turns <= 7, "{prompt_totals:?}");
}

#[tokio::test]
async fn after_three_failures_in_a_row_the_prompt_goes_on_without_titles_and_the_next_one_tries_again()
 {
    let scratch = Scratch::new();
    let refused = || {
        Err(ModelFailure::BadRequest {
            message: "this model takes no effort".to_owned(),
        })
    };
    let titles = ScriptedModel::new(vec![
        refused(),
        done("I can't say."),
        title(None, " "),
        title(None, "Find it"),
    ]);
    let work = ScriptedModel::new([steps(25), steps(1)].concat());
    let mut setup = setup(&scratch);
    setup.limits.max_turns = 40;
    let mut session = worked(setup, &work, &titles).await;
    assert_eq!(titles.requests().len(), 3);
    session
        .send(Command::Message("And the leap years.".to_owned()))
        .await;
    session.until(is_title).await;

    let lines = session.close().await;

    let all = titled(&lines);
    let failures: Vec<_> = all
        .iter()
        .map(|(through, _, _, why)| (*through, why))
        .collect();
    assert!(
        matches!(
            failures[..],
            [
                (6, Some(TitleFailure::ModelError { .. })),
                (12, Some(TitleFailure::NotUsable)),
                (18, Some(TitleFailure::NotUsable)),
                (26, None),
            ]
        ),
        "{failures:?}"
    );
    let requests = titles.requests();
    // Each one is told of the steps that no title covers yet.
    assert!(asked(&requests[2]).contains("\n1. $ touch 1 && echo 1 -> 1\n"));
    let efforts: Vec<_> = requests.iter().map(|request| request.effort).collect();
    assert_eq!(efforts, [Some(Effort::Low), None, None, None]);
}

#[tokio::test]
async fn a_session_of_one_prompt_stops_its_call_for_a_title_when_it_ends() {
    let scratch = Scratch::new();
    let work = ScriptedModel::new(steps(7));
    let mut handle = start(setup(&scratch), "Fix the dates.".to_owned(), work, None)
        .expect("the session starts");
    let silent = SilentModel(Arc::new(Semaphore::new(0)));
    handle
        .commands
        .send(titles_from(&silent))
        .await
        .expect("the session takes commands");
    let mut lines = Vec::new();
    while let Some(event) = within_patience(handle.events.recv()).await {
        if let Event::Recorded(line) = event {
            lines.push(line);
        }
    }
    let end = within_patience(handle.finish()).await;
    assert_eq!(end.expect("the session ends"), EndReason::Completed);
    let stopped = (6, None, String::new(), Some(TitleFailure::Stopped));
    assert_eq!(titled(&lines), [stopped]);
}
