//! Checks the clearing rule on made-up records: when a batch of old tool output is due, and
//! which results it holds.

use halter_core::clearing::{Batch, batch_after_too_long, batch_before_turn};
use halter_core::event::{Entry, Guard, Line, SessionChange, ToolStatus};
use halter_core::extensions::{Extensions, OfferedSkill, SentNote, SkillPlace};
use halter_core::message_file::{MessageFile, MessageFileKind};
use halter_core::model::{Block, ModelFailure, Provider, ProviderContent, StopReason, Usage};
use halter_core::more_tools::MoreTools;
use halter_core::picture::SavedPicture;
use halter_core::profile::ContextSettings;
use halter_core::receipt::RewindKind;
use halter_core::request_estimate::conversation_tokens;
use halter_core::tool::ToolSpec;
use serde_json::json;

const RECORD: &str = include_str!("fixtures/record.jsonl");

/// Clears from 10,000 tokens, keeps the newest 2 results, and clears no batch under 1,000.
const SETTINGS: ContextSettings = ContextSettings {
    clear_at_tokens: 10_000,
    keep_results: 2,
    clear_at_least_tokens: 1_000,
};

const WINDOW: u64 = 20_000;

/// A record being written by hand.
struct Record {
    lines: Vec<Line>,
}

impl Record {
    /// Line 0 of the checked-in record, and prompt 1 started.
    fn new() -> Record {
        let line_0: Line =
            serde_json::from_str(RECORD.lines().next().expect("the fixture has line 0"))
                .expect("line 0 is valid");
        let mut record = Record {
            lines: vec![line_0],
        };
        record.push(Entry::PromptStarted {
            prompt: 1,
            text: "made-up task".to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        });
        record
    }

    fn push(&mut self, entry: Entry) -> u64 {
        let seq = self.lines.len() as u64;
        let ts = self.lines[0].ts;
        self.lines.push(Line {
            seq,
            parent: Some(seq - 1),
            ts,
            entry,
        });
        seq
    }

    /// A reply whose request the provider counted as `request_tokens`, with no output.
    fn reply(&mut self, request_tokens: Option<u64>) {
        self.reply_saying(request_tokens, "");
    }

    /// A reply that says `text`, whose request the provider counted as `request_tokens`.
    fn reply_saying(&mut self, request_tokens: Option<u64>, text: &str) {
        self.push(Entry::AssistantMessage {
            turn: 1,
            stop: StopReason::ToolUse,
            blocks: vec![Block::Text {
                text: text.to_owned(),
            }],
            usage: request_tokens.map(|tokens| Usage {
                input_tokens: tokens,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                output_tokens: 0,
            }),
            cost_usd: None,
            model: "example-model-1".to_owned(),
            backend: None,
            provider_content: Box::new(ProviderContent {
                provider: Provider::OpenaiCompatible,
                message: json!({"role": "assistant"}),
            }),
        });
    }

    /// A result whose output is `bytes` long. Returns its `seq`.
    fn result(&mut self, bytes: usize) -> u64 {
        self.push(Entry::ToolCallFinished {
            page: None,
            call_id: "call_1".to_owned(),
            status: ToolStatus::Completed,
            output: "x".repeat(bytes),
            exit_code: Some(0),
            duration_ms: Some(1),
            bytes_left_out: 0,
            output_file: None,
            network: None,
            workspace_after: None,
            closed_late: false,
            outside_text: false,
            addresses: Vec::new(),
            pictures: Vec::new(),
        })
    }

    /// A result with no text and one picture. Returns its `seq`.
    fn shown_picture(&mut self) -> u64 {
        let seq = self.result(0);
        if let Some(line) = self.lines.last_mut()
            && let Entry::ToolCallFinished { pictures, .. } = &mut line.entry
        {
            pictures.push(picture());
        }
        seq
    }

    fn too_long(&mut self, retry_in_ms: Option<u64>) {
        self.push(Entry::ModelCallFailed {
            turn: 1,
            attempt: 1,
            failure: ModelFailure::ContextTooLong,
            retry_in_ms,
            usage: None,
            cost_usd: None,
        });
    }

    fn cleared(&mut self, batch: Batch) {
        self.push(Entry::ContextCleared {
            through_seq: batch.through_seq,
            results: batch.results,
            bytes: batch.bytes,
        });
    }

    fn before_turn(&self) -> Option<Batch> {
        batch_before_turn(&self.lines, &SETTINGS, WINDOW)
    }
}

// The model reads results in the request after them, so in these records results come before
// the reply that reports the size of the request that carried them.

/// A picture that a result shows. It counts as 1,600 tokens.
fn picture() -> SavedPicture {
    serde_json::from_value(json!({
        "file": "outputs/1-1.png", "sha256": "a", "bytes": 9, "format": "png",
        "size": {"width": 9, "height": 9}, "source_sha256": "a",
    }))
    .expect("the picture is one the record can hold")
}

#[test]
fn a_new_picture_counts_and_a_cleared_one_no_longer_does() {
    for (tokens, cleared, is_due) in [
        (10_000 - 3_200, 0, true),
        (10_000 - 3_201, 0, false),
        (10_000 - 1_600, 1, true),
        (10_000 - 1_601, 1, false),
    ] {
        let mut record = Record::new();
        for _ in 0..4 {
            record.result(4_000);
        }
        record.reply(Some(tokens));
        let shown = record.shown_picture();
        record.push(Entry::UserMessage {
            prompt: 1,
            text: String::new(),
            attached: vec![MessageFile {
                path: "a.png".to_owned(),
                bytes: 9,
                sha256: "a".to_owned(),
                original: None,
                kind: MessageFileKind::Picture {
                    picture: Some(picture()),
                },
            }],
            pasted: Vec::new(),
        });
        record.push(Entry::PicturesCleared {
            through_seq: if cleared == 0 { 0 } else { shown },
            pictures: cleared,
        });
        assert_eq!(record.before_turn().is_some(), is_due, "{tokens}");
    }
}

#[test]
fn a_picture_that_an_earlier_clear_took_with_its_result_is_not_taken_off_again() {
    for (tokens, is_due) in [(9_999, false), (10_000, true)] {
        let mut record = Record::new();
        let shown = record.shown_picture();
        record.reply(Some(5_000));
        record.cleared(Batch {
            through_seq: shown,
            results: 1,
            bytes: 0,
        });
        for _ in 0..4 {
            record.result(4_000);
        }
        // This size has no picture in it any more.
        record.reply(Some(tokens));
        record.push(Entry::PicturesCleared {
            through_seq: shown,
            pictures: 1,
        });
        assert_eq!(record.before_turn().is_some(), is_due, "{tokens}");
    }
}

#[test]
fn a_clear_of_results_counts_their_pictures_as_freed() {
    // One picture frees 1,600 tokens, and a batch has to free 1,000. The newest two results stay.
    for (pictures, cleared_before, is_due) in
        [(1, false, true), (0, false, false), (1, true, false)]
    {
        let mut record = Record::new();
        let first = if pictures == 1 {
            record.shown_picture()
        } else {
            record.result(0)
        };
        record.result(4);
        record.result(4);
        if cleared_before {
            record.push(Entry::PicturesCleared {
                through_seq: first,
                pictures: 1,
            });
        }
        record.reply(Some(12_000));
        assert_eq!(record.before_turn().is_some(), is_due);
    }
}

#[test]
fn after_a_clear_of_results_their_pictures_are_off_the_estimate() {
    for (tokens, is_due) in [(12_600, true), (12_599, false)] {
        let mut record = Record::new();
        let first = record.shown_picture();
        for _ in 0..4 {
            record.result(4_000);
        }
        record.reply(Some(tokens));
        // It took the first result and the one after it: 1,600 and 1,000 tokens.
        record.cleared(Batch {
            through_seq: first + 1,
            results: 2,
            bytes: 4_000,
        });
        assert_eq!(record.before_turn().is_some(), is_due, "{tokens}");
    }
}

#[test]
fn nothing_is_cleared_under_the_threshold() {
    let mut record = Record::new();
    for _ in 0..4 {
        record.result(4_000);
    }
    record.reply(Some(9_999));
    assert_eq!(record.before_turn(), None);

    record.lines.pop();
    record.reply(Some(10_000));
    assert!(
        record.before_turn().is_some(),
        "10,000 tokens is the threshold"
    );
}

#[test]
fn the_replys_own_text_is_not_counted_again() {
    let mut record = Record::new();
    for _ in 0..4 {
        record.result(4_000);
    }
    // The text is in the size reported with it, so 20,000 bytes of it add nothing.
    record.reply_saying(Some(5_000), &"y".repeat(20_000));

    assert_eq!(record.before_turn(), None);
}

// One turn can add several large results, so a rule that read only the last call's size would
// clear a turn too late.
#[test]
fn the_estimate_counts_the_output_added_since_the_last_call() {
    let mut record = Record::new();
    record.result(4_000);
    let second = record.result(4_004);
    record.reply(Some(9_000));
    record.result(4_000);
    record.result(4_000);

    // 9,000 reported and 8,000 bytes since is 11,000 tokens, past 10,000.
    assert_eq!(
        record.before_turn(),
        Some(Batch {
            through_seq: second,
            results: 2,
            bytes: 8_004,
        })
    );
}

// A guard's message goes into the next request as the user's messages do, so its text counts.
#[test]
fn the_estimate_counts_a_guard_message_added_since_the_last_call() {
    let mut record = Record::new();
    for _ in 0..4 {
        record.result(4_000);
    }
    record.reply(Some(9_000));
    record.push(Entry::GuardMessage {
        prompt: 1,
        guard: Guard::FinishCheck,
        text: "z".repeat(3_996),
    });
    assert_eq!(record.before_turn(), None);

    record.lines.pop();
    record.push(Entry::GuardMessage {
        prompt: 1,
        guard: Guard::FinishCheck,
        text: "z".repeat(4_000),
    });
    // 9,000 reported and 4,000 bytes since is 10,000 tokens, the threshold.
    assert!(record.before_turn().is_some());
}

#[test]
fn the_estimate_counts_the_tools_added_since_the_last_call() {
    let tool = |bytes: usize| ToolSpec {
        name: "page".to_owned(),
        description: "x".repeat(bytes),
        input_schema: json!({}),
    };
    let more = |bytes: usize| MoreTools {
        specs: vec![tool(bytes)],
        ..MoreTools::default()
    };
    let around = serde_json::to_string(&[tool(0)]).unwrap().len();
    // 4 bytes count as one token.
    for (bytes, is_due) in [(4_000 - around, true), (3_996 - around, false)] {
        let mut record = four_results_then_a_reply(9_000);
        record.push(Entry::SessionChanged(Box::new(SessionChange {
            more_tools: Some(Box::new(more(bytes))),
            ..SessionChange::default()
        })));
        assert_eq!(record.before_turn().is_some(), is_due);
    }
}

#[test]
fn the_estimate_counts_what_a_rewind_told_the_model_since_the_last_call() {
    let mut record = Record::new();
    for _ in 0..4 {
        record.result(4_000);
    }
    record.reply(Some(9_000));
    let rewound = |message: Option<String>| Entry::Rewound {
        target: 0,
        kind: RewindKind::Files,
        receipt: Box::default(),
        message,
        workspace_after: None,
        closed_late: false,
    };
    record.push(rewound(None));
    assert_eq!(record.before_turn(), None);

    record.push(rewound(Some("x".repeat(4_000))));
    assert!(record.before_turn().is_some());
}

#[test]
fn a_batch_too_small_to_pay_for_the_cache_miss_is_not_cleared() {
    let mut record = Record::new();
    record.result(3_996);
    record.result(100);
    record.result(100);
    record.reply(Some(12_000));

    // The batch is the oldest result, 999 tokens, under the minimum of 1,000.
    assert_eq!(record.before_turn(), None);
    record.lines.truncate(2);
    record.result(4_000);
    record.result(100);
    record.result(100);
    record.reply(Some(12_000));
    assert!(record.before_turn().is_some(), "1,000 tokens is enough");
}

// A small clear is better than a request the provider refuses.
#[test]
fn past_the_whole_window_a_batch_of_any_size_is_cleared() {
    let mut record = Record::new();
    let oldest = record.result(4);
    record.result(4);
    record.result(4);
    record.reply(Some(20_001));

    let batch = record
        .before_turn()
        .expect("a batch is due past the window");
    assert_eq!(batch.through_seq, oldest);
    assert_eq!(batch.results, 1);

    // At exactly the window the minimum still holds.
    record.lines.pop();
    record.reply(Some(20_000));
    assert_eq!(record.before_turn(), None);
}

/// Four results of 4,000 bytes, then a reply reporting `request_tokens`.
fn four_results_then_a_reply(request_tokens: u64) -> Record {
    let mut record = Record::new();
    for _ in 0..4 {
        record.result(4_000);
    }
    record.reply(Some(request_tokens));
    record
}

#[test]
fn a_batch_is_written_once_and_not_again_on_the_next_turn() {
    let mut record = four_results_then_a_reply(10_000);
    let batch = record.before_turn().expect("a batch is due");
    record.cleared(batch);

    assert_eq!(record.before_turn(), None);
}

// Cleared output is no longer in the request, so the estimate takes it off again.
#[test]
fn output_cleared_since_the_last_call_is_taken_off_the_estimate() {
    let mut record = four_results_then_a_reply(10_000);
    let batch = record.before_turn().expect("a batch is due");
    record.cleared(batch);
    record.result(4);
    record.result(4);

    // 10,000 + 8 bytes added - 8,000 bytes cleared is 8,002 tokens. Counting the cleared bytes
    // would make it 10,002 and clear the two results kept before.
    assert_eq!(record.before_turn(), None);
    record.lines.pop();
    record.lines.pop();
    record.result(12_000);
    record.result(4);
    // 10,000 + 12,004 bytes - 8,000 bytes is 11,001 tokens: the two kept before go now.
    assert_eq!(record.before_turn().map(|batch| batch.results), Some(2));
}

#[test]
fn a_call_cut_off_before_its_request_was_counted_says_nothing_about_the_size() {
    let mut record = four_results_then_a_reply(10_000);
    record.push(Entry::ModelCallStopped {
        turn: 2,
        attempt: 1,
        usage: Some(Usage::default()),
        cost_usd: None,
    });

    // Still 10,000 tokens, from the reply before it.
    assert!(record.before_turn().is_some());
}

#[test]
fn with_no_size_reported_every_byte_from_line_0_is_counted() {
    let mut record = Record::new();
    for _ in 0..4 {
        record.result(10_000);
    }
    record.reply(None);

    // The four results alone are 10,000 tokens.
    assert!(record.before_turn().is_some());
    record.lines.truncate(2);
    for _ in 0..4 {
        record.result(4_000);
    }
    record.reply(None);
    // 4,000 tokens of results and a system prompt and tool specs far under 6,000.
    assert_eq!(record.before_turn(), None);

    let Entry::SessionStarted(manifest) = &mut record.lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    let note = SentNote {
        date: "2027-01-10".to_owned(),
        text: "a".repeat(300),
    };
    // The notes go with the first message, at more than 6,000 tokens here, and so do the skills.
    manifest.extensions = Some(Extensions {
        notes: vec![note; 80],
        ..Extensions::default()
    });
    assert!(record.before_turn().is_some());

    let Entry::SessionStarted(manifest) = &mut record.lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    let skill = OfferedSkill {
        name: "pdf".to_owned(),
        description: "a".repeat(1_000),
        from: SkillPlace::Home,
        pin_sha256: "0".repeat(64),
    };
    manifest.extensions = Some(Extensions {
        skills: vec![skill; 24],
        ..Extensions::default()
    });
    assert!(record.before_turn().is_some());
}

/// Three results of 4 bytes, then a reply reporting 1,000 tokens.
fn three_small_results_then_a_reply() -> (Record, u64) {
    let mut record = Record::new();
    let oldest = record.result(4);
    record.result(4);
    record.result(4);
    record.reply(Some(1_000));
    (record, oldest)
}

#[test]
fn a_request_refused_as_too_long_clears_without_the_minimum_and_only_once() {
    let (mut record, oldest) = three_small_results_then_a_reply();

    let batch = batch_after_too_long(&record.lines, &SETTINGS).expect("a result can go");
    assert_eq!(batch.through_seq, oldest);
    record.too_long(Some(0));
    assert_eq!(
        record.before_turn(),
        Some(batch),
        "the clear is due under the threshold and the minimum"
    );
    record.cleared(batch);
    record.push(Entry::TurnStarted {
        turn: 1,
        request_sha256: "0".repeat(64),
    });

    assert_eq!(batch_after_too_long(&record.lines, &SETTINGS), None);
}

#[test]
fn a_refusal_the_loop_gave_up_on_clears_nothing() {
    let (mut record, _) = three_small_results_then_a_reply();
    record.too_long(None);

    assert_eq!(record.before_turn(), None);
}

#[test]
fn with_only_the_newest_results_left_nothing_can_be_cleared_for_a_refusal() {
    let mut record = Record::new();
    record.result(4);
    record.result(4);
    record.reply(Some(1_000));

    assert_eq!(batch_after_too_long(&record.lines, &SETTINGS), None);
}

// A reply can ask for more calls than `keep_results`, and the request after it is the first to
// carry their results: clearing them first would hide output the model never read.
#[test]
fn results_the_model_has_not_read_are_never_cleared() {
    let keep_none = ContextSettings {
        keep_results: 0,
        ..SETTINGS
    };
    let mut record = Record::new();
    let read = record.result(4_000);
    record.reply(Some(10_000));
    for _ in 0..3 {
        record.result(4_000);
    }

    let batch = batch_before_turn(&record.lines, &keep_none, WINDOW).expect("a batch is due");
    assert_eq!(batch.through_seq, read);
    assert_eq!(batch.results, 1);
    let forced = batch_after_too_long(&record.lines, &keep_none).expect("one result was read");
    assert_eq!(forced.through_seq, read);
}

#[test]
fn a_conversation_is_as_long_as_the_branch_it_is_on() {
    let mut record = Record::new();
    assert_eq!(conversation_tokens(&record.lines), None);
    record.reply(Some(5_000));
    record.result(4_000);
    let kept = record.lines.len() as u64 - 1;
    assert_eq!(conversation_tokens(&record.lines), Some(6_000));

    record.reply(Some(300_000));
    assert_eq!(conversation_tokens(&record.lines), Some(300_000));
    let left = record.push(Entry::Rewound {
        target: kept,
        kind: RewindKind::Conversation,
        receipt: Box::default(),
        message: None,
        workspace_after: None,
        closed_late: false,
    });
    record.lines[usize::try_from(left).unwrap()].parent = Some(kept);

    assert_eq!(conversation_tokens(&record.lines), Some(6_000));
}
