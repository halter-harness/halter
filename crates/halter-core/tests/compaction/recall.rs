//! What a model is asked about a recorded session, and what comes back.

use std::future::pending;
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::context::build_request;
use halter_core::event::Entry;
use halter_core::model::{
    Block, DeltaSink, Message, ModelClient, ModelFailure, ModelReply, ModelRequest,
    ProviderContent, StopReason, Usage,
};
use halter_core::peak_hours::{Day, PeakHours, TimeOfDay};
use halter_core::profile::Profile;
use halter_core::recall::{Asked, RecallError, RecallFailure, RecalledSession, RecalledView};
use halter_core::scripted_model::ScriptedModel;
use halter_core::tool::output_file::OutputLimits;
use serde_json::{Value, json};

use crate::made_up_record::Record;
use crate::saved_results::SessionFolder;

const USED: Usage = Usage {
    input_tokens: 1_000,
    cache_read_tokens: 0,
    cache_write_tokens: 0,
    output_tokens: 100,
};

/// A session of three turns. Only the last one stays when it is compacted.
fn session() -> Record {
    let mut record = Record::with_profile(Some(128_000), &Value::Null);
    record.prompt("Fix the dates.");
    record.turn(10_000, 100, 90_000);
    record.turn(40_000, 100, 90_000);
    record.turn(110_000, 100, 40);
    record
}

/// The profile of `record`, for the model `id`.
fn profile(record: &Record, id: &str) -> Profile {
    let Entry::SessionStarted(started) = &record.lines[0].entry else {
        panic!("a record starts with its manifest");
    };
    let mut profile = started.profile.clone();
    id.clone_into(&mut profile.model.id);
    profile
}

/// The session as the model that ran it sees it.
fn opened(record: &Record, folder: &SessionFolder) -> RecalledSession {
    let profile = profile(record, "example-model-1");
    let outputs = folder.outputs(OutputLimits::DEFAULT.per_session);
    RecalledSession::open(record.lines.clone(), &profile, &outputs).expect("older turns leave")
}

fn digest(notes: Option<&str>) -> RecalledView {
    RecalledView::Digest {
        notes: notes.map(str::to_owned),
    }
}

fn question() -> Asked {
    Asked::Message("What failed?".to_owned())
}

fn user_texts(request: &ModelRequest) -> Vec<&str> {
    let texts = request.messages.iter().filter_map(|message| match message {
        Message::User { text, .. } => Some(text.as_str()),
        Message::Assistant { .. } | Message::ToolResults { .. } => None,
    });
    texts.collect()
}

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a script holds replies and failures side by side, so a reply comes as a Result"
)]
fn reply(blocks: Vec<Block>) -> Result<ModelReply, ModelFailure> {
    let content = ProviderContent {
        provider: halter_core::model::Provider::OpenaiCompatible,
        message: Value::Null,
    };
    Ok(ModelReply {
        blocks,
        stop: StopReason::EndTurn,
        usage: Some(USED),
        provider_content: content,
        model: "example-model-1".to_owned(),
        backend: None,
    })
}

fn says(text: &str) -> Block {
    Block::Text {
        text: text.to_owned(),
    }
}

#[test]
fn a_whole_session_is_sent_as_it_would_go_on_with_the_question_last() {
    let record = session();
    let folder = SessionFolder::new("recall-whole");
    let request = opened(&record, &folder)
        .request(&RecalledView::Whole, &question())
        .unwrap();
    let mut expected = build_request(&record.lines).unwrap();
    expected.messages.push(Message::User {
        text: "What failed?".to_owned(),
        pictures: Vec::new(),
    });
    assert_eq!(request, expected);
}

#[test]
fn a_digest_stands_for_the_older_turns_with_its_notes_or_without() {
    let record = session();
    let folder = SessionFolder::new("recall-digest");
    let session = opened(&record, &folder);
    let request = session.request(&digest(None), &question()).unwrap();
    let [first, without, words, asked] = user_texts(&request)[..] else {
        panic!("the request has other messages of the user's: {request:?}");
    };
    assert_eq!((first, asked), ("Fix the dates.", "What failed?"));
    assert!(without.starts_with("Digest 1. "), "{without}");
    assert!(words.contains("Fix the dates."), "{words}");
    assert!(!without.contains("The day is wrong."), "{without}");
    assert!(!without.contains("could not be saved"), "{without}");
    assert_eq!(folder.files().len(), 2);

    let notes = digest(Some("The day is wrong."));
    let request = session.request(&notes, &question()).unwrap();
    let with = user_texts(&request)[1];
    assert!(
        with.contains("The model's own notes, written at #13."),
        "{with}"
    );
    assert!(with.ends_with("The day is wrong.\n"), "{with}");
}

#[test]
fn a_summary_changes_nothing_but_the_digest() {
    let record = session();
    let folder = SessionFolder::new("recall-summary");
    let session = opened(&record, &folder);
    let summary = RecalledView::Summary {
        text: "All is well.".to_owned(),
    };
    let summary = session.request(&summary, &question()).unwrap();
    let mut digest = session.request(&digest(None), &question()).unwrap();
    let Message::User { text, .. } = &mut digest.messages[1] else {
        panic!("the digest is a message of the user's");
    };
    "All is well.".clone_into(text);
    assert_eq!(summary, digest);
}

#[test]
fn another_model_gets_none_of_the_first_ones_reasoning() {
    let record = session();
    let folder = SessionFolder::new("recall-model");
    let outputs = folder.outputs(OutputLimits::DEFAULT.per_session);
    let other = profile(&record, "example-model-2");
    let session = RecalledSession::open(record.lines, &other, &outputs).unwrap();
    let request = session.request(&RecalledView::Whole, &question()).unwrap();
    for message in &request.messages {
        if let Message::Assistant {
            provider_content, ..
        } = message
        {
            assert_eq!(provider_content, &None);
        }
    }
}

#[test]
fn a_session_whose_turns_all_stay_has_no_other_view() {
    let mut record = Record::with_profile(Some(128_000), &Value::Null);
    record.prompt("Fix the dates.");
    record.turn(1_000, 100, 40);
    let folder = SessionFolder::new("recall-nothing");
    let profile = profile(&record, "example-model-1");
    let outputs = folder.outputs(OutputLimits::DEFAULT.per_session);
    let error = RecalledSession::open(record.lines, &profile, &outputs).unwrap_err();
    assert!(matches!(error, RecallError::NothingLeaves), "{error}");
}

#[tokio::test]
async fn an_answer_comes_with_its_text_its_calls_and_its_cost() {
    let record = session();
    let folder = SessionFolder::new("recall-answer");
    let input = json!({"command": "cat $HALTER_OUTPUTS/4.txt"});
    let call = Block::ToolCall {
        id: "c1".to_owned(),
        name: "shell".to_owned(),
        input: input.clone(),
    };
    let malformed = Block::MalformedToolCall {
        id: "c2".to_owned(),
        name: "shell".to_owned(),
        arguments: "{\"com".to_owned(),
        error: "EOF".to_owned(),
    };
    let model = ScriptedModel::new(vec![
        reply(vec![says("1: B"), says("2: C")]),
        reply(vec![says(" "), call, malformed]),
        Err(ModelFailure::ContextTooLong),
    ]);
    let session = opened(&record, &folder);
    let profile = profile(&record, "example-model-1");
    let mut answers = Vec::new();
    for view in [RecalledView::Whole, digest(None), digest(None)] {
        let answer = session
            .ask(&model, &clock(), &profile, &view, &question())
            .await
            .unwrap();
        answers.push(answer);
    }
    assert_eq!(answers[0].text.as_deref(), Some("1: B\n2: C"));
    assert_eq!(answers[0].calls, [] as [Value; 0]);
    assert_eq!((answers[0].usage, &answers[0].failure), (USED, &None));
    // 1,000 tokens in at $0.50 and 100 out at $2.00 per million.
    let cost = answers[0].cost_usd.unwrap();
    assert!((cost - 0.0007).abs() < 1e-12, "{cost}");
    assert_eq!(answers[1].text, None);
    assert_eq!(answers[1].calls, [input, json!("{\"com")]);
    let failure = ModelFailure::ContextTooLong;
    assert_eq!(
        answers[2].failure,
        Some(RecallFailure::ModelError { failure })
    );
    assert_eq!((&answers[2].text, answers[2].cost_usd), (&None, Some(0.0)));
    assert_eq!(
        model.requests()[0],
        session.request(&RecalledView::Whole, &question()).unwrap()
    );
}

#[tokio::test]
async fn a_refusal_is_a_failure_with_its_cost_and_none_of_its_text() {
    let record = session();
    let folder = SessionFolder::new("recall-refused");
    let refused = reply(vec![says("The tests")]).map(|reply| ModelReply {
        stop: StopReason::Refused,
        ..reply
    });
    let answer = opened(&record, &folder)
        .ask(
            &ScriptedModel::new(vec![refused]),
            &clock(),
            &profile(&record, "example-model-1"),
            &RecalledView::Whole,
            &question(),
        )
        .await
        .unwrap();
    assert_eq!(answer.failure, Some(RecallFailure::Refused));
    assert_eq!((answer.text, answer.usage), (None, USED));
    assert!(answer.cost_usd.is_some_and(|cost| cost > 0.0));
}

#[tokio::test]
async fn notes_are_asked_for_and_cut_as_before_a_compaction() {
    let record = session();
    let folder = SessionFolder::new("recall-notes");
    let long = format!("Start.{}End.", "x".repeat(20_000));
    let model = ScriptedModel::new(vec![reply(vec![says(&long)])]);
    let answer = opened(&record, &folder)
        .ask(
            &model,
            &clock(),
            &profile(&record, "example-model-1"),
            &RecalledView::Whole,
            &Asked::Notes,
        )
        .await
        .unwrap();
    let requests = model.requests();
    let asked = user_texts(&requests[0]);
    assert!(asked[1].contains("notes"), "{}", asked[1]);
    let text = answer.text.unwrap();
    assert!(
        text.starts_with("Start.") && text.ends_with("End."),
        "{text}"
    );
    assert!(text.contains(" characters left out]"), "{text}");
}

/// A model that reports what it used and never replies.
struct Silent;

impl ModelClient for Silent {
    async fn call(&self, _: &ModelRequest, deltas: &DeltaSink) -> Result<ModelReply, ModelFailure> {
        deltas.report_usage(USED);
        pending().await
    }
}

#[tokio::test]
async fn a_reply_that_takes_over_15_minutes_is_dropped_and_keeps_its_cost() {
    let record = session();
    let folder = SessionFolder::new("recall-late");
    let session = opened(&record, &folder);
    let mut profile = profile(&record, "example-model-1");
    // The reply is awaited from 09:00 to 09:15 on a Sunday, so its end is in these hours.
    let prices = profile.price_usd_per_million_tokens.as_mut().unwrap();
    prices.peak_hours.push(PeakHours {
        days: vec![Day::Sun],
        from: "09:10".to_owned().try_into().unwrap(),
        to: TimeOfDay::END,
        factor: 10.0,
    });
    let clock = clock();
    let asked = question();
    let asking = session.ask(&Silent, &clock, &profile, &RecalledView::Whole, &asked);
    let late = Duration::from_mins(15);
    let both = async { tokio::join!(asking, clock.advance_through_sleep(late)) };
    let (answer, ()) = tokio::time::timeout(Duration::from_secs(3), both)
        .await
        .expect("the wait ends with the clock");
    let answer = answer.unwrap();
    assert_eq!(answer.failure, Some(RecallFailure::TimedOut));
    assert_eq!((answer.usage, answer.took_ms), (USED, 900_000));
    let cost = answer.cost_usd.unwrap();
    assert!((cost - 0.007).abs() < 1e-12, "{cost}");
}
