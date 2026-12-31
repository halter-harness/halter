//! Works out the meter's rows for made-up records and checks them against numbers worked out by
//! hand.

use std::time::Duration;

use halter_core::changed_profile::{ChangedProfile, profile_now};
use halter_core::event::{CompactionCause, Entry, Line, SessionChange, Totals};
use halter_core::helper_run::HelperOutcome;
use halter_core::meter::{
    CacheUse, CallOutcome, ColdCache, MeterRow, cache_in_use, meter_now, meter_rows,
};
use halter_core::model::{ModelFailure, Provider, ProviderContent, StopReason, Usage};
use halter_core::profile::{Prices, Profile};
use halter_core::receipt::RewindKind;
use jiff::Timestamp;
use serde_json::json;

const RECORD: &str = include_str!("fixtures/record.jsonl");

/// A record being written by hand: its lines and the time the next one gets.
struct Record {
    lines: Vec<Line>,
    now: Timestamp,
}

impl Record {
    /// Line 0 of the checked-in record, with the window set, and prompt 1 started.
    fn new(window_tokens: Option<u64>) -> Record {
        let mut line_0: Line =
            serde_json::from_str(RECORD.lines().next().expect("the fixture has line 0"))
                .expect("line 0 is valid");
        let Entry::SessionStarted(manifest) = &mut line_0.entry else {
            panic!("line 0 starts the session");
        };
        manifest.profile.model.window_tokens = window_tokens;
        let now = line_0.ts;
        let mut record = Record {
            lines: vec![line_0],
            now,
        };
        record.push(Entry::PromptStarted {
            prompt: 1,
            text: "made-up task".to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        });
        record
    }

    fn without_prices(mut self) -> Record {
        let Entry::SessionStarted(manifest) = &mut self.lines[0].entry else {
            panic!("line 0 starts the session");
        };
        manifest.profile.price_usd_per_million_tokens = None;
        self
    }

    /// Changes the session's model to one with these settings.
    fn change_model(&mut self, change: impl FnOnce(&mut Profile)) {
        let mut profile = profile_now(&self.lines)
            .expect("line 0 starts the session")
            .clone();
        change(&mut profile);
        self.push(Entry::SessionChanged(Box::new(SessionChange {
            profile: Some(Box::new(ChangedProfile::new(profile, None))),
            ..SessionChange::default()
        })));
    }

    fn wait(&mut self, duration: Duration) {
        self.now += duration;
    }

    fn push(&mut self, entry: Entry) {
        let seq = self.lines.len() as u64;
        self.lines.push(Line {
            seq,
            parent: Some(seq - 1),
            ts: self.now,
            entry,
        });
    }

    fn turn(&mut self, turn: u32) {
        self.push(Entry::TurnStarted {
            turn,
            request_sha256: "0".repeat(64),
        });
    }

    fn reply(&mut self, turn: u32, usage: Option<Usage>, cost_usd: Option<f64>) {
        self.push(Entry::AssistantMessage {
            turn,
            stop: StopReason::ToolUse,
            blocks: Vec::new(),
            usage,
            cost_usd,
            model: "example-model-1".to_owned(),
            backend: None,
            provider_content: Box::new(ProviderContent {
                provider: Provider::OpenaiCompatible,
                message: json!({"role": "assistant"}),
            }),
        });
    }

    fn failed(&mut self, turn: u32, retry_in_ms: u64, usage: Option<Usage>, cost: Option<f64>) {
        self.push(Entry::ModelCallFailed {
            turn,
            attempt: 1,
            failure: ModelFailure::Overloaded,
            retry_in_ms: Some(retry_in_ms),
            usage,
            cost_usd: cost,
        });
    }

    fn rewound(&mut self, kind: RewindKind) {
        self.push(Entry::Rewound {
            target: 1,
            kind,
            receipt: Box::default(),
            message: None,
            workspace_after: None,
            closed_late: false,
        });
    }

    fn rows(&self) -> Vec<MeterRow> {
        meter_rows(&self.lines)
    }
}

fn usage(input: u64, cache_read: u64, cache_write: u64, output: u64) -> Usage {
    Usage {
        input_tokens: input,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        output_tokens: output,
    }
}

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_secs(60);

// The numbers are picked so every share is exact in binary: 8,000 of a 16,000 window is 0.5.
#[test]
fn rows_match_a_table_worked_out_by_hand() {
    let mut record = Record::new(Some(16_000));
    record.turn(1);
    record.wait(2 * SECOND);
    record.reply(1, Some(usage(2_000, 0, 6_000, 300)), Some(0.25));
    record.wait(SECOND);
    record.turn(2);
    record.wait(2 * SECOND);
    record.failed(2, 1_000, None, None);
    record.wait(2 * SECOND);
    record.reply(2, Some(usage(1_000, 6_000, 1_000, 500)), Some(0.5));
    record.push(Entry::PromptStarted {
        prompt: 2,
        text: "made-up follow-up".to_owned(),
        attached: Vec::new(),
        pasted: Vec::new(),
    });
    record.turn(1);
    record.wait(2 * SECOND);
    record.reply(1, Some(usage(0, 12_000, 0, 100)), Some(0.125));

    let rows = record.rows();
    let table: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.seq,
                row.prompt,
                row.turn,
                row.outcome,
                row.request_tokens,
                row.cache_read_share,
                row.cost_usd,
                row.session_cost_usd,
                row.window_share,
                row.cold,
            )
        })
        .collect();
    let reply = CallOutcome::Reply;
    assert_eq!(
        table,
        [
            (
                3,
                1,
                1,
                reply,
                Some(8_000),
                Some(0.0),
                Some(0.25),
                Some(0.25),
                Some(0.5),
                None
            ),
            (
                5,
                1,
                2,
                CallOutcome::Failed,
                None,
                None,
                None,
                Some(0.25),
                None,
                None
            ),
            (
                6,
                1,
                2,
                reply,
                Some(8_000),
                Some(0.75),
                Some(0.5),
                Some(0.75),
                Some(0.5),
                None
            ),
            (
                9,
                2,
                1,
                reply,
                Some(12_000),
                Some(1.0),
                Some(0.125),
                Some(0.875),
                Some(0.75),
                None
            ),
        ]
    );
    assert_eq!(rows[0].usage, Some(usage(2_000, 0, 6_000, 300)));
}

#[test]
fn a_cold_call_shows_the_pause_since_the_previous_request_started() {
    let mut record = Record::new(None);
    record.turn(1);
    record.wait(3 * SECOND);
    record.reply(1, Some(usage(100, 9_000, 900, 50)), None);
    record.wait(Duration::from_secs(7 * 60 - 3));
    record.turn(2);
    record.wait(4 * SECOND);
    // Under half of the 10,000 tokens of the request before.
    record.reply(2, Some(usage(10_100, 4_999, 0, 50)), None);

    let rows = record.rows();
    assert_eq!(rows[0].cold, None);
    assert_eq!(
        rows[1].cold,
        Some(ColdCache {
            pause: 7 * MINUTE,
            after_clear: false,
        })
    );
}

#[test]
fn a_cold_call_after_a_clear_is_named_for_it_and_the_call_after_is_not() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(100, 9_000, 900, 50)), None);
    record.push(Entry::ContextCleared {
        through_seq: 1,
        results: 1,
        bytes: 4_000,
    });
    record.wait(4 * SECOND);
    record.turn(2);
    record.reply(2, Some(usage(6_000, 1_000, 0, 50)), None);
    record.turn(3);
    record.reply(3, Some(usage(100, 1_000, 0, 50)), None);

    let rows = record.rows();
    assert_eq!(
        rows[1].cold,
        Some(ColdCache {
            pause: 4 * SECOND,
            after_clear: true,
        })
    );
    assert_eq!(rows[2].cold.map(|cold| cold.after_clear), Some(false));
}

#[test]
fn a_cold_call_after_a_picture_was_left_out_is_no_fault_of_the_cache() {
    for entry in [
        Entry::PicturesMissing {
            files: vec!["outputs/4-1.png".to_owned()],
        },
        Entry::PicturesCleared {
            through_seq: 1,
            pictures: 11,
        },
    ] {
        let mut record = Record::new(None);
        record.turn(1);
        record.reply(1, Some(usage(100, 9_000, 900, 50)), None);
        record.push(entry);
        record.turn(2);
        record.reply(2, Some(usage(6_000, 1_000, 0, 50)), None);

        let rows = record.rows();
        assert_eq!(rows[1].cold.map(|cold| cold.after_clear), Some(true));
    }
}

#[test]
fn a_shorter_conversation_after_a_rewind_is_no_cold_call() {
    for (rewound, is_cold) in [
        (RewindKind::Conversation, false),
        (RewindKind::FilesAndConversation, false),
        // The next request still starts with the last one, so its cache must hold.
        (RewindKind::Files, true),
    ] {
        let mut record = Record::new(None);
        record.turn(1);
        record.reply(1, Some(usage(100, 9_000, 900, 50)), None);
        record.rewound(rewound);
        record.wait(4 * SECOND);
        record.turn(1);
        record.reply(1, Some(usage(4_900, 100, 0, 50)), None);
        record.turn(2);
        record.reply(2, Some(usage(5_100, 0, 0, 50)), None);

        let rows = record.rows();
        assert_eq!(rows[1].cold.is_some(), is_cold, "{rewound:?}");
        // The call after that is measured against this one again.
        assert!(rows[2].cold.is_some(), "{rewound:?}");
    }
}

#[test]
fn a_cache_read_of_half_the_previous_request_is_warm() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(100, 9_000, 900, 50)), None);
    record.turn(2);
    record.reply(2, Some(usage(10_100, 5_000, 0, 50)), None);

    assert_eq!(record.rows()[1].cold, None);
}

#[test]
fn a_previous_request_under_4096_tokens_is_not_checked() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(95, 4_000, 0, 50)), None);
    record.turn(2);
    record.reply(2, Some(usage(4_200, 0, 0, 50)), None);
    record.turn(3);
    record.reply(3, Some(usage(0, 4_096, 0, 50)), None);
    record.turn(4);
    record.reply(4, Some(usage(8_000, 2_047, 0, 50)), None);

    let cold: Vec<_> = record.rows().iter().map(|row| row.cold.is_some()).collect();
    assert_eq!(cold, [false, false, false, true]);
}

#[test]
fn no_call_is_cold_when_the_provider_never_reports_a_cache_read() {
    let mut record = Record::new(None);
    for turn in 1..=3 {
        record.turn(turn);
        record.reply(turn, Some(usage(u64::from(turn) * 10_000, 0, 0, 50)), None);
    }

    assert!(record.rows().iter().all(|row| row.cold.is_none()));
}

// The retry starts once its wait is over, so the pause runs from the first call's start to the
// end of the wait, not to the turn's start.
#[test]
fn a_failed_attempt_with_no_tokens_is_passed_over_as_the_previous_request() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(0, 20_000, 0, 50)), None);
    record.wait(MINUTE);
    record.turn(2);
    record.wait(SECOND);
    record.failed(2, 2_000, None, None);
    record.wait(5 * SECOND);
    record.reply(2, Some(usage(20_000, 0, 0, 50)), None);

    let rows = record.rows();
    assert_eq!(rows[1].cold, None);
    assert_eq!(
        rows[2].cold,
        Some(ColdCache {
            pause: MINUTE + 3 * SECOND,
            after_clear: false,
        })
    );
}

#[test]
fn tokens_of_failed_attempts_are_counted() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(0, 20_000, 0, 50)), Some(0.5));
    record.turn(2);
    record.failed(2, 1_000, Some(usage(0, 30_000, 0, 0)), Some(0.25));
    // Half of the failed attempt's 30,000 tokens, which is now the previous request.
    record.reply(2, Some(usage(16_000, 14_999, 0, 50)), Some(1.0));

    let rows = record.rows();
    assert_eq!(rows[1].usage, Some(usage(0, 30_000, 0, 0)));
    assert_eq!(rows[1].request_tokens, Some(30_000));
    assert_eq!(rows[1].session_cost_usd, Some(0.75));
    assert_eq!(rows[2].session_cost_usd, Some(1.75));
    assert!(rows[2].cold.is_some());
}

#[test]
fn a_reply_with_no_tokens_makes_the_session_cost_unknown() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(1_000, 0, 0, 50)), Some(0.5));
    record.turn(2);
    record.reply(2, None, None);
    record.turn(3);
    record.reply(3, Some(usage(1_000, 0, 0, 50)), Some(0.5));

    let costs: Vec<_> = record
        .rows()
        .iter()
        .map(|row| row.session_cost_usd)
        .collect();
    assert_eq!(costs, [Some(0.5), None, None]);
}

#[test]
fn with_no_cost_in_the_record_the_costs_are_empty() {
    let mut record = Record::new(None).without_prices();
    record.turn(1);
    record.reply(1, Some(usage(1_000, 0, 0, 50)), None);

    let rows = record.rows();
    assert_eq!(rows[0].cost_usd, None);
    assert_eq!(rows[0].session_cost_usd, None);
    assert_eq!(rows[0].window_share, None);
}

#[test]
fn the_checked_in_record_gets_a_row_for_every_attempt() {
    let lines: Vec<Line> = RECORD
        .lines()
        .map(|text| serde_json::from_str(text).expect("the fixture's lines are valid"))
        .collect();

    let rows = meter_rows(&lines);
    let calls: Vec<_> = rows
        .iter()
        .map(|row| (row.seq, row.prompt, row.turn, row.outcome))
        .collect();
    assert_eq!(
        calls,
        [
            (3, 1, 1, CallOutcome::Failed),
            (4, 1, 1, CallOutcome::Reply),
            (8, 1, 2, CallOutcome::Reply),
            (13, 1, 3, CallOutcome::Reply),
            (17, 2, 1, CallOutcome::Failed),
            (19, 2, 1, CallOutcome::Stopped),
        ]
    );
}

#[test]
fn an_empty_request_has_no_cache_read_share() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(0, 0, 0, 50)), None);

    let rows = record.rows();
    assert_eq!(rows[0].request_tokens, Some(0));
    assert_eq!(rows[0].cache_read_share, None);
}

impl Record {
    fn notes(&mut self, usage: Option<Usage>, cost_usd: Option<f64>) {
        self.push(Entry::NotesWritten {
            model: "example-model-1".to_owned(),
            text: "Next: the docs.".to_owned(),
            usage,
            cost_usd,
            failure: None,
            asked_to_keep: None,
        });
    }

    fn title(&mut self, usage: Option<Usage>, cost_usd: Option<f64>) {
        self.push(Entry::PartTitled {
            model: "example-model-1".to_owned(),
            through_seq: 1,
            new_part_from: None,
            title: "Mend the dates".to_owned(),
            so_far: String::new(),
            usage,
            cost_usd,
            failure: None,
        });
    }

    fn review(&mut self, usage: Usage, cost_usd: Option<f64>) {
        self.push(Entry::ApprovalReviewed {
            call_id: "call_1".to_owned(),
            profile: "/home/example/.halter/reviewer.toml".to_owned(),
            model: "example-reviewer-1".to_owned(),
            answer: halter_core::approval::ReviewAnswer::Allow,
            quotes: vec!["rebuild the example cache".to_owned()],
            usage,
            cost_usd,
            took_ms: 900,
        });
    }
}

#[test]
fn a_review_gets_its_own_row_adds_its_cost_and_leaves_the_cache_check_alone() {
    let mut record = Record::new(Some(16_000));
    record.turn(1);
    record.reply(1, Some(usage(4_000, 4_000, 0, 50)), Some(0.5));
    // A reviewer that reads nothing from a cache, and a later call that reads all of the
    // session's previous request: the review must not count as that previous request.
    record.review(usage(20_000, 0, 0, 5), Some(0.25));
    record.turn(2);
    record.reply(2, Some(usage(0, 8_000, 0, 50)), Some(0.125));
    record.review(usage(100, 0, 0, 5), None);

    let rows = record.rows();
    let shown: Vec<_> = rows
        .iter()
        .map(|row| (row.turn, row.outcome, row.session_cost_usd))
        .collect();
    assert_eq!(
        shown,
        [
            (1, CallOutcome::Reply, Some(0.5)),
            (1, CallOutcome::Review, Some(0.75)),
            (2, CallOutcome::Reply, Some(0.875)),
            (2, CallOutcome::Review, None),
        ]
    );
    assert_eq!(rows[1].request_tokens, Some(20_000));
    assert_eq!(rows[1].window_share, None);
    assert_eq!(rows[2].cold, None);
}

#[test]
fn a_call_for_notes_gets_its_own_row_and_the_compaction_after_it_explains_a_cold_call() {
    let mut record = Record::new(Some(16_000));
    record.turn(1);
    record.reply(1, Some(usage(4_000, 4_000, 0, 50)), Some(0.5));
    record.wait(4 * SECOND);
    record.notes(Some(usage(200, 7_800, 0, 40)), Some(0.25));
    record.push(Entry::Compacted {
        because: CompactionCause::Limit,
        through_seq: 1,
        digest: "Digest 1.".to_owned(),
        user_words: String::new(),
        shortened: Vec::new(),
        calls: 1,
        user_messages: 0,
        tokens_before: 8_000,
        bytes_removed: 9_000,
    });
    record.turn(2);
    record.reply(2, Some(usage(2_000, 0, 0, 50)), Some(0.125));
    record.notes(None, None);

    let rows = record.rows();
    let shown: Vec<_> = rows
        .iter()
        .map(|row| {
            let share = (row.cache_read_share, row.window_share);
            (
                row.prompt,
                row.turn,
                row.outcome,
                row.session_cost_usd,
                share,
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (1, 1, CallOutcome::Reply, Some(0.5), (Some(0.5), Some(0.5))),
            (
                1,
                1,
                CallOutcome::Notes,
                Some(0.75),
                (Some(0.975), Some(0.5))
            ),
            (
                1,
                2,
                CallOutcome::Reply,
                Some(0.875),
                (Some(0.0), Some(0.125))
            ),
            (1, 2, CallOutcome::Notes, None, (None, None)),
        ]
    );
    assert_eq!(rows[1].cost_usd, Some(0.25));
    assert_eq!(rows[1].cold, None);
    assert_eq!(
        rows[2].cold,
        Some(ColdCache {
            pause: 4 * SECOND,
            after_clear: true,
        })
    );
}

#[test]
fn a_call_for_a_title_has_its_cost_and_no_share_of_the_window_or_of_what_the_meter_shows() {
    let mut record = Record::new(Some(16_000));
    record.turn(1);
    record.reply(1, Some(usage(4_000, 4_000, 0, 50)), Some(0.5));
    record.title(Some(usage(900, 100, 0, 20)), Some(0.25));

    let rows = record.rows();
    assert_eq!(rows[1].outcome, CallOutcome::Title);
    assert_eq!((rows[1].prompt, rows[1].turn), (1, 1));
    assert_eq!(rows[1].request_tokens, Some(1_000));
    assert_eq!(rows[1].session_cost_usd, Some(0.75));
    assert_eq!(rows[1].window_share, None);

    let now = meter_now(&record.lines).expect("there was a call");
    assert_eq!(now.outcome, CallOutcome::Reply);
    assert_eq!(now.window_share, Some(0.5));
    assert_eq!(now.session_cost_usd, Some(0.75));

    record.turn(2);
    record.reply(2, Some(usage(100, 8_000, 0, 50)), Some(0.125));
    let rows = record.rows();
    assert_eq!(rows[2].cold, None);
    let now = meter_now(&record.lines).expect("there was a call");
    assert_eq!((now.turn, now.session_cost_usd), (2, Some(0.875)));
}

#[test]
fn a_helper_gets_one_row_for_all_its_calls_and_no_share_of_the_sessions_window() {
    let mut record = Record::new(Some(16_000));
    record.turn(1);
    record.reply(1, Some(usage(4_000, 4_000, 0, 50)), Some(0.5));
    record.push(Entry::HelperEnded {
        helper: 1,
        outcome: HelperOutcome::CutOff,
        used: Totals {
            turns: 7,
            usage: usage(1_000, 3_000, 0, 90),
            cost_usd: Some(0.25),
        },
        outside_text: false,
        network: None,
    });
    record.turn(2);
    record.reply(2, Some(usage(100, 8_000, 0, 50)), Some(0.125));

    let rows = record.rows();
    assert_eq!(rows.len(), 3);
    let helper = &rows[1];
    assert_eq!((helper.turn, helper.outcome), (1, CallOutcome::Helper));
    assert_eq!(helper.request_tokens, Some(4_000));
    assert_eq!(helper.cache_read_share, Some(0.75));
    assert_eq!((helper.cost_usd, helper.window_share), (Some(0.25), None));
    assert_eq!(rows[2].session_cost_usd, Some(0.875));
    assert_eq!(rows[2].cold, None);

    record.lines.truncate(5);
    let now = meter_now(&record.lines).unwrap();
    assert_eq!((now.outcome, now.window_share), (CallOutcome::Helper, None));
}

const PRICES: Prices = Prices {
    input: 1.0,
    output: 1.0,
    cache_read: 1.0,
    cache_write: 1.0,
    long_prompts: Vec::new(),
    peak_hours: Vec::new(),
};

#[test]
fn each_call_is_measured_against_the_window_of_the_model_that_got_it() {
    let mut record = Record::new(Some(1_000_000));
    record.turn(1);
    record.reply(1, Some(usage(100_000, 0, 0, 50)), Some(0.5));
    record.change_model(|profile| profile.model.window_tokens = Some(200_000));
    record.turn(2);
    record.reply(2, Some(usage(100_000, 0, 0, 50)), Some(0.5));

    let shares: Vec<_> = record.rows().iter().map(|row| row.window_share).collect();
    assert_eq!(shares, [Some(0.1), Some(0.5)]);
}

#[test]
fn a_new_models_empty_cache_is_not_a_cold_one() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(20_000, 0, 0, 50)), None);
    record.turn(2);
    record.reply(2, Some(usage(0, 20_000, 0, 50)), None);
    record.change_model(|profile| "example-model-2".clone_into(&mut profile.model.id));
    record.turn(3);
    record.reply(3, Some(usage(20_000, 0, 0, 50)), None);
    // This model has served nothing from its cache yet, so it may have none.
    record.turn(4);
    record.reply(4, Some(usage(20_000, 0, 0, 50)), None);
    record.turn(5);
    record.reply(5, Some(usage(0, 20_000, 0, 50)), None);
    record.turn(6);
    record.reply(6, Some(usage(20_000, 0, 0, 50)), None);

    let cold: Vec<_> = record.rows().iter().map(|row| row.cold.is_some()).collect();
    assert_eq!(cold, [false, false, false, false, false, true]);
}

#[test]
fn other_settings_of_the_same_model_leave_the_cache_check_as_it_is() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(0, 20_000, 0, 50)), None);
    record.change_model(|profile| profile.model.max_output_tokens = 9_000);
    let now = meter_now(&record.lines).expect("a call was made");
    assert_eq!(now.cache_read_share, Some(1.0));
    record.turn(2);
    record.reply(2, Some(usage(20_000, 0, 0, 50)), None);

    assert!(record.rows()[1].cold.is_some());
}

#[test]
fn the_same_model_at_another_address_or_in_another_file_has_a_cache_of_its_own() {
    let at_another_address: fn(&mut Profile) =
        |profile| profile.model.base_url = Some("https://other.example.com/v1".to_owned());
    let in_another_file: fn(&mut Profile) =
        |profile| profile.model.file_sha256 = Some("a".repeat(64));
    for change in [at_another_address, in_another_file] {
        let mut record = Record::new(None);
        record.turn(1);
        record.reply(1, Some(usage(0, 20_000, 0, 50)), None);
        record.change_model(change);
        record.turn(2);
        record.reply(2, Some(usage(20_000, 0, 0, 50)), None);

        assert_eq!(record.rows()[1].cold, None);
    }
}

#[test]
fn a_session_keeps_its_cost_until_a_model_without_prices_answers() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(1_000, 0, 0, 50)), Some(0.5));
    record.change_model(|profile| profile.price_usd_per_million_tokens = None);
    record.turn(2);
    record.failed(2, 1_000, None, None);
    record.reply(2, Some(usage(1_000, 0, 0, 50)), None);
    // A model with prices again doesn't bring back what the one before it cost.
    record.change_model(|profile| profile.price_usd_per_million_tokens = Some(PRICES));
    record.turn(3);
    record.reply(3, Some(usage(1_000, 0, 0, 50)), Some(0.5));

    let costs: Vec<_> = record.rows().iter().map(|r| r.session_cost_usd).collect();
    assert_eq!(costs, [Some(0.5), Some(0.5), None, None]);
}

#[test]
fn a_session_with_no_paid_call_yet_costs_nothing_once_its_model_has_prices() {
    let mut record = Record::new(None).without_prices();
    record.turn(1);
    record.failed(1, 1_000, None, None);
    record.change_model(|profile| profile.price_usd_per_million_tokens = Some(PRICES));
    record.turn(2);
    record.failed(2, 1_000, None, None);

    let costs: Vec<_> = record.rows().iter().map(|r| r.session_cost_usd).collect();
    assert_eq!(costs, [None, Some(0.0)]);
}

#[test]
fn the_meter_now_measures_the_last_request_against_the_new_model() {
    let mut record = Record::new(Some(1_000_000));
    assert_eq!(meter_now(&record.lines), None);
    record.turn(1);
    record.reply(1, Some(usage(0, 100_000, 0, 50)), Some(0.5));
    record.turn(2);
    record.reply(2, Some(usage(100_000, 0, 0, 50)), Some(0.5));
    let before = record.rows().pop();
    assert!(before.as_ref().is_some_and(|row| row.cold.is_some()));
    record.push(Entry::SessionChanged(Box::default()));
    assert_eq!(meter_now(&record.lines), before);

    record.change_model(|profile| {
        "example-model-2".clone_into(&mut profile.model.id);
        profile.model.window_tokens = Some(200_000);
    });
    let now = meter_now(&record.lines).expect("a call was made");
    assert_eq!(now.window_share, Some(0.5));
    assert_eq!((now.cache_read_share, now.cold), (None, None));
    assert_eq!(now.session_cost_usd, Some(1.0));

    record.change_model(|profile| profile.model.window_tokens = None);
    let unknown = meter_now(&record.lines).expect("a call was made");
    assert_eq!(unknown.window_share, None);

    record.review(usage(1_000, 0, 0, 50), Some(0.5));
    record.change_model(|profile| profile.model.window_tokens = Some(200_000));
    let review = meter_now(&record.lines).expect("a call was made");
    assert_eq!(review.window_share, None);
}

#[test]
fn the_cache_is_used_from_the_start_of_the_last_request() {
    let mut record = Record::new(None);
    assert_eq!(cache_in_use(&record.lines), None);
    record.wait(SECOND);
    record.turn(1);
    record.wait(4 * MINUTE);
    record.reply(1, Some(usage(100, 9_000, 900, 50)), None);
    record.wait(MINUTE);

    let first = CacheUse {
        started: record.lines[0].ts + SECOND,
        request_tokens: 10_000,
    };
    assert_eq!(cache_in_use(&record.lines), Some(first));

    // A call that the server answered with an error may never have reached the model.
    record.turn(2);
    record.wait(SECOND);
    record.failed(2, 2_000, None, None);
    assert_eq!(cache_in_use(&record.lines), Some(first));

    let retried = record.now + 2 * SECOND;
    record.wait(10 * SECOND);
    record.reply(2, Some(usage(100, 10_000, 0, 50)), None);
    let second = CacheUse {
        started: retried,
        request_tokens: 10_100,
    };
    assert_eq!(cache_in_use(&record.lines), Some(second));
}

#[test]
fn a_cache_counts_as_used_once_a_call_reported_a_read_or_a_write() {
    for (first, is_used) in [
        (usage(20_000, 0, 0, 50), false),
        (usage(20_000, 0, 1, 50), true),
        (usage(20_000, 1, 0, 50), true),
    ] {
        let mut record = Record::new(None);
        record.turn(1);
        record.reply(1, Some(first), None);
        assert_eq!(cache_in_use(&record.lines).is_some(), is_used, "{first:?}");
    }

    // A provider that reports no writes read from its cache before, so it caches this request too.
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(0, 20_000, 0, 50)), None);
    record.turn(2);
    record.reply(2, Some(usage(20_000, 0, 0, 50)), None);
    assert!(cache_in_use(&record.lines).is_some());
}

#[test]
fn a_cache_that_the_next_request_cannot_read_is_not_in_use() {
    type Change = fn(&mut Record);
    let changes: [(&str, Change, bool); 9] = [
        (
            "the conversation is rewound",
            |record| record.rewound(RewindKind::Conversation),
            false,
        ),
        (
            "only files are rewound",
            |record| record.rewound(RewindKind::Files),
            true,
        ),
        (
            "old output is cleared",
            |record| {
                record.push(Entry::ContextCleared {
                    through_seq: 1,
                    results: 1,
                    bytes: 4_000,
                });
            },
            false,
        ),
        (
            "the model is changed",
            |record| {
                record.change_model(|profile| "example-model-2".clone_into(&mut profile.model.id));
            },
            false,
        ),
        (
            "new tools come",
            |record| {
                record.push(Entry::SessionChanged(Box::new(SessionChange {
                    more_tools: Some(Box::default()),
                    ..SessionChange::default()
                })));
            },
            false,
        ),
        (
            "the effort is changed",
            |record| record.change_model(|profile| profile.model.effort = None),
            false,
        ),
        (
            "the model wrote notes",
            |record| record.notes(Some(usage(200, 19_800, 0, 40)), None),
            false,
        ),
        (
            "no call for notes came through",
            |record| record.notes(None, None),
            true,
        ),
        (
            "a setting of the model is changed",
            |record| record.change_model(|profile| profile.model.max_output_tokens = 9_000),
            true,
        ),
    ];
    for (what, change, stays) in changes {
        let mut record = Record::new(None);
        record.turn(1);
        record.reply(1, Some(usage(0, 10_000, 10_000, 50)), None);
        change(&mut record);
        assert_eq!(cache_in_use(&record.lines).is_some(), stays, "{what}");

        record.turn(2);
        record.reply(2, Some(usage(0, 5_000, 10_000, 50)), None);
        assert!(cache_in_use(&record.lines).is_some(), "{what}, then a call");
    }
}

#[test]
fn what_another_model_wrote_says_nothing_of_the_new_models_cache() {
    let mut record = Record::new(None);
    record.turn(1);
    record.reply(1, Some(usage(0, 10_000, 10_000, 50)), None);
    record.change_model(|profile| "example-model-2".clone_into(&mut profile.model.id));
    record.turn(2);
    record.reply(2, Some(usage(20_000, 0, 0, 50)), None);

    assert_eq!(cache_in_use(&record.lines), None);
}
