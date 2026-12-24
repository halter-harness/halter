//! When older turns leave the model's view, and which.

use halter_core::clearing::batch_after_too_long;
use halter_core::compaction::{Compaction, Due, due_before_turn, due_when_asked};
use halter_core::event::{CompactionCause, RequestPart};
use halter_core::profile::ContextSettings;
use halter_core::request_estimate::conversation_tokens;
use halter_core::tool_findings::has_outside_text;
use serde_json::{Value, json};

use crate::made_up_record::Record;

const NO_TABLE: Value = Value::Null;

/// What is due, when that is a compaction.
#[track_caller]
fn compaction(record: &Record) -> Compaction {
    match due_before_turn(&record.lines) {
        Some(Due::Compact(compaction)) => compaction,
        other => panic!("no compaction is due, but {other:?}"),
    }
}

/// A session of three turns whose last request and reply come to `tokens`, and the line that ends
/// each turn. Only the last turn fits in what stays, and its result is as good as empty, so that
/// nothing is added to the reported size.
fn three_turns(window: Option<u64>, table: &Value, tokens: u64) -> (Record, [u64; 3]) {
    let mut record = Record::with_profile(window, table);
    record.prompt("Fix the dates.");
    let ends = [
        record.turn(10_000, 100, 90_000),
        record.turn(40_000, 100, 90_000),
        record.turn(tokens - 100, 100, 3),
    ];
    (record, ends)
}

/// Runs a turn whose reply is almost all reasoning, as Anthropic sends it.
fn think(record: &mut Record, request: u64) -> u64 {
    let end = record.turn(request, 36_000, 40);
    record.change(end - 2, |line| {
        line["provider_content"]["provider"] = json!("anthropic");
    });
    end
}

/// Has the session go on with `model`, at another effort than before and not known to read pictures.
fn change_model(record: &mut Record, model: &str) {
    let first = serde_json::to_value(&record.lines[0]).expect("a line converts to JSON");
    let mut settings = first["profile"].clone();
    settings["model"]["id"] = json!(model);
    settings["model"]["effort"] = json!("low");
    let change = json!({"sha256": "made-up", "settings": settings});
    record.add("session_changed", json!({"profile": change}));
}

#[test]
fn a_compaction_is_due_from_80_percent_of_the_window_and_400_000_tokens_at_most() {
    for (window, limit) in [
        (50_000, 40_000),
        (128_000, 102_400),
        (500_000, 400_000),
        (1_000_000, 400_000),
    ] {
        let (below, _) = three_turns(Some(window), &NO_TABLE, limit - 1);
        assert_eq!(due_before_turn(&below.lines), None, "window {window}");
        let (at, _) = three_turns(Some(window), &NO_TABLE, limit);
        let due = compaction(&at);
        assert_eq!(due.because, CompactionCause::Limit);
        assert_eq!((due.limit, due.tokens_before), (limit, limit));
    }
}

#[test]
fn the_limit_leaves_room_for_the_longest_reply_down_to_40_000_tokens() {
    for (window, longest_reply, limit) in [
        (128_000, 25_600, 102_400),
        (128_000, 25_601, 102_399),
        (128_000, 64_000, 64_000),
        (100_000, 64_000, 40_000),
        (50_000, 64_000, 40_000),
    ] {
        let (mut record, _) = three_turns(Some(window), &NO_TABLE, limit);
        record.change(0, |first| {
            first["profile"]["model"]["max_output_tokens"] = json!(longest_reply);
        });
        assert_eq!(compaction(&record).limit, limit, "{window} {longest_reply}");
    }
}

#[test]
fn nothing_is_compacted_with_a_limit_below_40_000_or_when_the_profile_says_so() {
    let (small, _) = three_turns(Some(49_999), &NO_TABLE, 49_000);
    assert_eq!(due_before_turn(&small.lines), None);
    let (off, _) = three_turns(Some(128_000), &json!({"on": false}), 127_000);
    assert_eq!(due_before_turn(&off.lines), None);
    let (unknown, _) = three_turns(None, &NO_TABLE, 900_000);
    assert_eq!(due_before_turn(&unknown.lines), None);
}

#[test]
fn a_limit_of_the_profiles_own_is_kept_as_long_as_the_window_has_room_for_a_reply_beside_it() {
    let table = json!({"on": true, "limit_tokens": 60_000});
    let (below, _) = three_turns(Some(1_000_000), &table, 59_999);
    assert_eq!(due_before_turn(&below.lines), None);
    let (at, _) = three_turns(Some(1_000_000), &table, 60_000);
    assert_eq!(compaction(&at).limit, 60_000);
    let (no_window, _) = three_turns(None, &table, 60_000);
    assert_eq!(compaction(&no_window).limit, 60_000);
    for (window, limit) in [(68_000, 60_000), (67_999, 59_999), (40_000, 40_000)] {
        let (small_window, _) = three_turns(Some(window), &table, limit);
        assert_eq!(compaction(&small_window).limit, limit, "{window}");
    }
}

#[test]
fn a_refusal_as_too_long_is_followed_by_a_compaction_and_shows_the_window() {
    let (mut record, _) = three_turns(None, &NO_TABLE, 100_000);
    record.refused_as_too_long(true);
    let due = compaction(&record);
    assert_eq!(due.because, CompactionCause::TooLong);
    assert_eq!((due.limit, due.tokens_before), (80_000, 100_000));

    record.compact(due.through_seq, "Digest 1.", "");
    record.turn(79_800, 100, 3);
    assert_eq!(due_before_turn(&record.lines), None);
    record.turn(50_000, 100, 90_000);
    record.turn(79_900, 100, 3);
    let next = compaction(&record);
    assert_eq!(next.because, CompactionCause::Limit);
    assert_eq!(next.limit, 80_000);
}

#[test]
fn a_refusal_turns_no_compaction_off_that_the_profile_has_room_for() {
    // Text that is dense in tokens is refused at a size that Halter takes for a small one.
    for (window, table) in [
        (Some(100_000), NO_TABLE),
        (None, json!({"on": true, "limit_tokens": 90_000})),
    ] {
        let (mut record, ends) = three_turns(window, &table, 48_000);
        record.refused_as_too_long(true);
        let due = compaction(&record);
        assert_eq!((due.because, due.limit), (CompactionCause::TooLong, 40_000));
        assert_eq!(due.through_seq, ends[1]);
    }
    let (mut unknown, _) = three_turns(None, &NO_TABLE, 48_000);
    unknown.refused_as_too_long(true);
    assert_eq!(due_before_turn(&unknown.lines), None);
}

#[test]
fn turns_that_already_left_give_nothing_more_to_take_out() {
    let (mut record, ends) = three_turns(Some(50_000), &NO_TABLE, 40_000);
    record.compact(ends[2], "Digest 1.", "");
    record.turn(45_000, 100, 90_000);
    assert_eq!(due_before_turn(&record.lines), None);
    record.turn(60_000, 100, 3);
    assert_eq!(compaction(&record).after_seq, ends[2]);
}

#[test]
fn a_refusal_says_nothing_about_the_window_of_another_model() {
    let (mut record, _) = three_turns(None, &NO_TABLE, 100_000);
    record.refused_as_too_long(false);
    assert!(due_before_turn(&record.lines).is_some());
    change_model(&mut record, "example-model-2");
    assert_eq!(due_before_turn(&record.lines), None);
}

#[test]
fn the_size_that_a_new_model_refused_is_counted_from_the_text() {
    let (mut record, _) = three_turns(None, &NO_TABLE, 200_000);
    change_model(&mut record, "example-model-2");
    record.prompt(&"p".repeat(60_000));
    record.refused_as_too_long(true);
    // The texts come to about 60,000 tokens, and the count of the model before to 215,000.
    let due = compaction(&record);
    assert!((55_000..65_000).contains(&due.tokens_before), "{due:?}");
    assert_eq!(due.limit, due.tokens_before * 80 / 100);
}

#[test]
fn the_newest_turns_stay_up_to_a_quarter_of_the_limit_and_20_000_tokens() {
    // Each turn is a reply of 1,000 tokens and about 1,000 more of output, and what the lines
    // around them hold is a few bytes.
    for (table, turns_kept) in [
        (json!({"on": true, "limit_tokens": 40_000}), 4),
        (json!({"on": true, "limit_tokens": 400_000}), 9),
    ] {
        let mut record = Record::with_profile(Some(1_000_000), &table);
        record.prompt("Fix the dates.");
        let ends: Vec<u64> = (0..12)
            .map(|_| record.turn(400_000, 1_000, 4_004))
            .collect();
        let due = compaction(&record);
        assert_eq!(due.through_seq, ends[11 - turns_kept], "{table}");
        assert_eq!(due.after_seq, 0);
    }
}

#[test]
fn the_last_turn_stays_however_large_it_is_and_with_no_older_one_nothing_is_due() {
    let mut record = Record::with_profile(Some(128_000), &NO_TABLE);
    record.prompt("Fix the dates.");
    let first = record.turn(5_000, 100, 40);
    record.turn(6_000, 100, 500_000);
    assert_eq!(compaction(&record).through_seq, first);

    let mut one_turn = Record::with_profile(Some(128_000), &NO_TABLE);
    one_turn.prompt("Fix the dates.");
    one_turn.turn(6_000, 100, 500_000);
    assert_eq!(due_before_turn(&one_turn.lines), None);
}

#[test]
fn a_message_that_the_first_turn_that_stays_answers_is_not_taken_from_its_place() {
    let mut record = Record::with_profile(Some(128_000), &NO_TABLE);
    record.prompt("Fix the dates.");
    record.turn(5_000, 100, 40);
    let end = record.end_prompt();
    record.prompt("Now the docs.");
    record.add("user_message", json!({"prompt": 1, "text": "In English."}));
    record.turn(6_000, 100, 500_000);
    assert_eq!(compaction(&record).through_seq, end);
}

#[test]
fn a_call_that_fails_right_after_a_compaction_causes_no_other() {
    let (mut record, ends) = three_turns(Some(128_000), &NO_TABLE, 120_000);
    let due = compaction(&record);
    assert_eq!(due.through_seq, ends[1]);
    record.compact(due.through_seq, "Digest 1.", "");
    assert_eq!(due_before_turn(&record.lines), None);
    record.starts_turn();
    let failed = json!({"turn": 1, "attempt": 1, "failure": {"kind": "overloaded"},
        "retry_in_ms": null, "usage": null, "cost_usd": null});
    record.add("model_call_failed", failed);
    assert_eq!(due_before_turn(&record.lines), None);
}

#[test]
fn the_size_after_a_compaction_is_counted_from_what_stays() {
    // The texts of the request come to 40,000 tokens but for a few, with the digest at 30,000.
    let table = json!({"on": true, "limit_tokens": 40_000});
    let sized = |digest_bytes: usize| {
        let mut record = Record::with_profile(Some(128_000), &table);
        record.prompt("Fix the dates.");
        let through = record.turn(100_000, 100, 400_000);
        record.turn(200_000, 5_000, 4);
        record.compact(through, &"d".repeat(digest_bytes), "");
        due_before_turn(&record.lines)
    };
    assert_eq!(sized(120_000), None);
    let Some(Due::TooLarge(Some(largest))) = sized(160_000) else {
        panic!("the request is still too large");
    };
    assert_eq!((largest.part, largest.seq), (RequestPart::Digests, None));
    assert_eq!(largest.tokens, 40_000);
}

#[test]
fn a_request_over_the_limit_still_goes_when_only_the_newest_turns_put_it_there() {
    let after_a_compaction = |window: Option<u64>, output: usize| {
        let table = json!({"on": true, "limit_tokens": 60_000});
        let mut record = Record::with_profile(window, &table);
        record.prompt("Fix the dates.");
        let through = record.turn(5_000, 100, 40);
        record.turn(6_000, 100, output);
        assert_eq!(compaction(&record).through_seq, through);
        record.compact(through, "Digest 1.", "");
        due_before_turn(&record.lines)
    };
    assert_eq!(after_a_compaction(Some(100_000), 390_000), None);
    assert_eq!(after_a_compaction(None, 390_000), None);
    let Some(Due::TooLarge(Some(largest))) = after_a_compaction(Some(100_000), 400_000) else {
        panic!("the request is as large as the window");
    };
    assert_eq!(largest.part, RequestPart::ToolResult);
}

#[test]
fn newest_turns_that_are_larger_than_their_text_says_do_not_end_the_prompt() {
    let table = json!({"on": true, "limit_tokens": 60_000});
    let mut record = Record::with_profile(Some(200_000), &table);
    record.prompt("Fix the dates.");
    let through = record.turn(5_000, 100, 40);
    record.turn(6_000, 100, 260_000);
    record.compact(through, "Digest 1.", "");
    record.starts_turn();
    let usage = json!({"input_tokens": 130_000, "cache_read_tokens": 0, "cache_write_tokens": 0,
        "output_tokens": 0});
    record.add(
        "model_call_stopped",
        json!({"turn": 1, "attempt": 1, "usage": usage, "cost_usd": 0.0}),
    );
    assert_eq!(due_before_turn(&record.lines), None);
}

#[test]
fn a_request_as_large_as_one_that_was_refused_does_not_go_after_a_compaction() {
    let after_a_refusal_of = |tokens: u64| {
        let (mut record, ends) = three_turns(Some(128_000), &NO_TABLE, tokens);
        record.refused_as_too_long(true);
        record.compact(ends[1], "Digest 1.", "");
        record.prompt(&"p".repeat(320_000));
        due_before_turn(&record.lines)
    };
    assert_eq!(after_a_refusal_of(90_000), None);
    assert!(matches!(after_a_refusal_of(80_000), Some(Due::TooLarge(_))));
}

#[test]
fn a_first_message_that_reaches_the_limit_by_itself_is_too_large_after_a_compaction() {
    for (bytes, is_too_large) in [(420_000, true), (400_000, false)] {
        let mut record = Record::with_profile(Some(128_000), &NO_TABLE);
        record.prompt(&"p".repeat(bytes));
        let end = record.turn(110_000, 100, 90_000);
        record.compact(end, "Digest 1.", "");
        let due = due_before_turn(&record.lines);
        assert_eq!(
            matches!(due, Some(Due::TooLarge(_))),
            is_too_large,
            "{due:?}"
        );
    }
}

#[test]
fn a_request_that_stays_too_large_names_its_largest_part() {
    let mut record = Record::with_profile(Some(128_000), &NO_TABLE);
    record.prompt("Fix the dates.");
    let through = record.turn(5_000, 100, 40);
    record.turn(6_000, 100, 40);
    let pasted = record.prompt(&"p".repeat(520_000));
    let due = compaction(&record);
    assert_eq!(due.through_seq, through);
    record.compact(due.through_seq, "Digest 1.", "");
    let Some(Due::TooLarge(Some(largest))) = due_before_turn(&record.lines) else {
        panic!("the request is still too large");
    };
    assert_eq!(
        (largest.part, largest.seq),
        (RequestPart::UserMessage, Some(pasted))
    );
    assert_eq!(largest.tokens, 130_000);
    assert_eq!(
        largest.to_string(),
        "one of your messages, about 130K tokens"
    );
}

#[test]
fn what_halter_wrote_to_the_model_counts_and_can_be_the_largest_part() {
    let (mut record, [_, through, _]) = three_turns(Some(128_000), &NO_TABLE, 110_000);
    record.compact(through, "Digest 1.", "");
    let text = "g".repeat(520_000);
    let guard = json!({"prompt": 1, "guard": "check", "text": text});
    let guard = record.add("guard_message", guard);
    let Some(Due::TooLarge(Some(largest))) = due_before_turn(&record.lines) else {
        panic!("the request is too large");
    };
    assert_eq!(
        (largest.part, largest.seq, largest.tokens),
        (RequestPart::HalterMessage, Some(guard), 130_000)
    );
}

#[test]
fn the_lines_that_leave_are_counted_once_and_without_the_first_message() {
    let mut record = Record::with_profile(Some(128_000), &NO_TABLE);
    record.prompt(&"p".repeat(1_000));
    record.turn(5_000, 100, 10_000);
    record.turn(110_000, 100, 90_000);
    let first = compaction(&record);
    // The call itself is about a hundred bytes.
    assert!((10_000..10_200).contains(&first.bytes_removed), "{first:?}");
    record.compact(first.through_seq, "Digest 1.", "");
    record.turn(120_000, 100, 10);
    let next = compaction(&record);
    assert_eq!(next.after_seq, first.through_seq);
    assert!((90_000..90_200).contains(&next.bytes_removed), "{next:?}");
}

#[test]
fn a_result_that_a_compaction_took_is_not_cleared_too() {
    let settings = ContextSettings {
        clear_at_tokens: 1,
        keep_results: 1,
        clear_at_least_tokens: 0,
    };
    let mut record = Record::with_profile(Some(128_000), &NO_TABLE);
    record.prompt("Fix the dates.");
    let first = record.turn(5_000, 100, 400);
    let second = record.turn(5_000, 100, 30);
    record.turn(5_000, 100, 40);
    record.compact(first, "Digest 1.", "");
    let batch = batch_after_too_long(&record.lines, &settings).unwrap();
    assert_eq!((batch.through_seq, batch.results), (second, 1));
    assert_eq!(batch.bytes, 30);
}

#[test]
fn text_from_outside_still_counts_once_it_has_left_the_view() {
    let mut record = Record::with_profile(Some(128_000), &NO_TABLE);
    record.prompt("Fix the dates.");
    let through = record.turn(5_000, 100, 40);
    let result = record.lines.last_mut().unwrap();
    let mut from_outside = serde_json::to_value(&*result).unwrap();
    from_outside["outside_text"] = json!(true);
    *result = serde_json::from_value(from_outside).unwrap();
    record.turn(5_000, 100, 40);
    record.compact(through, "Digest 1.", "");
    assert!(has_outside_text(&record.lines));
}

#[test]
fn a_reply_with_no_count_of_its_own_counts_by_its_text_when_it_goes_back() {
    let table = json!({"on": true, "limit_tokens": 40_000});
    for (stop, goes_back) in [("end_turn", true), ("output_limit", false)] {
        let mut record = Record::with_profile(Some(1_000_000), &table);
        record.prompt("Fix the dates.");
        record.turn(5_000, 100, 40);
        record.turn(5_100, 100, 40);
        record.starts_turn();
        record.reply(
            stop,
            &json!([{"type": "text", "text": "r".repeat(240_000)}]),
        );
        change_model(&mut record, "example-model-2");
        let due = due_before_turn(&record.lines);
        assert_eq!(due.is_some(), goes_back, "{stop}: {due:?}");
    }
}

#[test]
fn a_reply_that_was_cut_off_is_not_counted_and_takes_the_place_of_no_turn() {
    let (mut record, ends) = three_turns(Some(128_000), &NO_TABLE, 50_000);
    record.starts_turn();
    record.reply("output_limit", &json!([{"type": "text", "text": "Now I"}]));
    record.count_last(50_100, 60_000);
    assert_eq!(due_before_turn(&record.lines), None);

    record.prompt(&"p".repeat(300_000));
    let due = compaction(&record);
    assert_eq!((due.through_seq, due.tokens_before), (ends[1], 125_100));
    record.compact(due.through_seq, "Digest 1.", "");
    assert_eq!(due_before_turn(&record.lines), None);
}

#[test]
fn a_reply_of_reasoning_alone_is_not_counted_and_takes_the_place_of_no_turn() {
    let (mut record, ends) = three_turns(Some(128_000), &NO_TABLE, 50_000);
    record.starts_turn();
    record.reply("end_turn", &json!([]));
    record.count_last(50_100, 25_000);
    record.end_prompt();
    record.prompt(&"p".repeat(300_000));
    let due = compaction(&record);
    assert_eq!((due.through_seq, due.tokens_before), (ends[1], 125_100));
}

#[test]
fn a_size_that_another_model_reported_says_nothing_about_the_next_request() {
    let (mut record, _) = three_turns(Some(128_000), &NO_TABLE, 110_000);
    assert_eq!(compaction(&record).tokens_before, 110_000);
    change_model(&mut record, "example-model-2");
    // The texts alone come to about 45,000 tokens.
    assert_eq!(due_before_turn(&record.lines), None);
    change_model(&mut record, "example-model-1");
    assert_eq!(compaction(&record).tokens_before, 110_000);
}

#[test]
fn a_call_that_another_model_did_not_answer_says_nothing_about_it_either() {
    for kind in ["model_call_failed", "model_call_stopped"] {
        let (mut record, _) = three_turns(Some(128_000), &NO_TABLE, 50_000);
        record.starts_turn();
        let usage = json!({"input_tokens": 110_000, "cache_read_tokens": 0,
            "cache_write_tokens": 0, "output_tokens": 0});
        let mut call = json!({"turn": 1, "attempt": 1, "usage": usage, "cost_usd": 0.0});
        if kind == "model_call_failed" {
            call["failure"] = json!({"kind": "overloaded"});
            call["retry_in_ms"] = Value::Null;
        }
        record.add(kind, call);
        assert_eq!(compaction(&record).tokens_before, 110_000, "{kind}");
        change_model(&mut record, "example-model-2");
        assert_eq!(due_before_turn(&record.lines), None, "{kind}");
    }
}

#[test]
fn reasoning_counts_again_once_the_session_is_back_on_the_model_that_gave_it() {
    let thinks_and_leaves = |record: &mut Record| {
        for request in [5_000, 41_000, 77_000] {
            think(record, request);
        }
        change_model(record, "example-model-2");
        record.turn(6_000, 100, 40);
        change_model(record, "example-model-1");
    };
    let mut record = Record::with_profile(Some(128_000), &NO_TABLE);
    record.prompt("Fix the dates.");
    thinks_and_leaves(&mut record);
    // 108,000 tokens of the three replies, and a few of the rest.
    let due = compaction(&record);
    assert!((108_000..108_400).contains(&due.tokens_before), "{due:?}");

    let mut compacted = Record::with_profile(Some(128_000), &NO_TABLE);
    compacted.prompt("Fix the dates.");
    let through = think(&mut compacted, 5_000);
    compacted.compact(through, "Digest 1.", "");
    thinks_and_leaves(&mut compacted);
    let due = compaction(&compacted);
    assert!((108_000..108_400).contains(&due.tokens_before), "{due:?}");
}

#[test]
fn the_oldest_turn_leaves_alone_when_only_reasoning_that_goes_with_it_takes_the_room() {
    let table = json!({"on": true, "limit_tokens": 40_000});
    let after = |turns: u64| {
        let mut record = Record::with_profile(Some(200_000), &table);
        record.prompt("Fix the dates.");
        let ends: Vec<u64> = (0..turns)
            .map(|turn| think(&mut record, 5_000 + turn * 36_000))
            .collect();
        (record, ends)
    };
    let (three, ends) = after(3);
    assert_eq!(compaction(&three).through_seq, ends[0]);
    let (one, _) = after(1);
    assert_eq!(due_before_turn(&one.lines), None);

    // A turn that left before is not one of those that fit, also when a reply was its last line.
    let mut again = Record::with_profile(Some(200_000), &table);
    again.prompt("Fix the dates.");
    let left = again.says("Done.");
    again.compact(left, "Digest 1.", "");
    let ends = [5_000, 41_000, 77_000].map(|request| think(&mut again, request));
    assert_eq!(compaction(&again).through_seq, ends[0]);

    // Here the room is taken by what no compaction takes out.
    let mut full = Record::with_profile(Some(200_000), &table);
    full.prompt(&"p".repeat(200_000));
    full.turn(50_000, 100, 4_000);
    full.turn(52_000, 100, 4_000);
    assert_eq!(due_before_turn(&full.lines), None);
}

#[test]
fn a_reply_from_before_pictures_were_cleared_or_tools_came_goes_back_with_no_reasoning() {
    let due_after = |change: Option<(&str, &Value)>, is_counted_anew: bool| {
        let mut record = Record::with_profile(Some(128_000), &NO_TABLE);
        record.prompt("Fix the dates.");
        for request in [5_000, 41_000, 77_000] {
            think(&mut record, request);
        }
        if let Some((kind, fields)) = change {
            record.add(kind, fields.clone());
        }
        if is_counted_anew {
            change_model(&mut record, "example-model-2");
            record.turn(6_000, 100, 40);
            change_model(&mut record, "example-model-1");
        }
        due_before_turn(&record.lines)
    };
    let cleared = json!({"through_seq": 9, "pictures": 1});
    let more_tools = json!({"more_tools": {"specs": [], "prompt_end": "You have a page tool."}});
    for is_counted_anew in [true, false] {
        assert!(due_after(None, is_counted_anew).is_some());
        for change in [
            ("pictures_cleared", &cleared),
            ("session_changed", &more_tools),
        ] {
            assert_eq!(due_after(Some(change), is_counted_anew), None, "{change:?}");
        }
    }
}

#[test]
fn a_rewind_brings_back_no_reasoning_of_the_model_before() {
    let table = json!({"on": true, "limit_tokens": 40_000});
    let mut record = Record::with_profile(Some(45_000), &table);
    record.prompt("Fix the dates.");
    let through = record.turn(5_000, 100, 90_000);
    let last = record.turn(6_000, 45_000, 40);
    record.change(last - 2, |line| {
        line["provider_content"]["provider"] = json!("openai-compatible");
    });
    change_model(&mut record, "example-model-2");
    record.rewind_conversation(last);
    record.compact(through, "Digest 1.", "");
    assert_eq!(due_before_turn(&record.lines), None);
}

#[test]
fn pictures_that_a_request_leaves_out_are_not_counted() {
    let with_pictures = |then: &dyn Fn(&mut Record)| {
        let table = json!({"on": true, "limit_tokens": 40_000});
        let mut record = Record::with_profile(Some(128_000), &table);
        record.prompt("Look at these.");
        let through = record.turn(5_000, 100, 90_000);
        let last = record.turn(50_000, 100, 40);
        let picture = |number: usize| {
            json!({"file": format!("outputs/{number}.png"), "sha256": "a", "bytes": 9,
                "format": "png", "size": {"width": 9, "height": 9}, "source_sha256": "b"})
        };
        record.change(last, |line| {
            line["pictures"] = (0..20).map(picture).collect();
        });
        record.compact(through, &"d".repeat(120_000), "");
        then(&mut record);
        record.prompt(&"p".repeat(280_000));
        due_before_turn(&record.lines)
    };
    // 30,000 tokens of the digest, 32,000 of pictures and 70,000 of the last message.
    assert!(matches!(with_pictures(&|_| {}), Some(Due::TooLarge(_))));
    assert_eq!(
        with_pictures(&|record| change_model(record, "example-model-2")),
        None
    );
    let all_missing = |record: &mut Record| {
        let files: Vec<String> = (0..20)
            .map(|number| format!("outputs/{number}.png"))
            .collect();
        record.add("pictures_missing", json!({"files": files}));
    };
    assert_eq!(with_pictures(&all_missing), None);
    let one_missing = |record: &mut Record| {
        record.add("pictures_missing", json!({"files": ["outputs/3.png"]}));
    };
    assert!(matches!(
        with_pictures(&one_missing),
        Some(Due::TooLarge(_))
    ));
}

#[test]
fn reasoning_that_no_longer_goes_back_is_not_counted_after_a_compaction() {
    let table = json!({"on": true, "limit_tokens": 40_000});
    let after_a_compaction = |provider: &str, models: &[&str]| {
        let mut record = Record::with_profile(Some(45_000), &table);
        record.prompt("Fix the dates.");
        let through = record.turn(5_000, 100, 180_000);
        let last = record.turn(6_000, 45_000, 40);
        for reply in [through - 2, last - 2] {
            record.change(reply, |line| {
                line["provider_content"]["provider"] = json!(provider);
            });
        }
        for model in models {
            change_model(&mut record, model);
        }
        assert_eq!(compaction(&record).through_seq, through);
        record.compact(through, "Digest 1.", "");
        due_before_turn(&record.lines)
    };
    let (same, other) = ("example-model-1", "example-model-2");
    assert_eq!(after_a_compaction("anthropic", &[]), None);
    assert_eq!(after_a_compaction("openai-compatible", &[other]), None);
    for models in [&[][..], &[same], &[other, same]] {
        let due = after_a_compaction("openai-compatible", models);
        let Some(Due::TooLarge(Some(largest))) = due else {
            panic!("the reply goes back with its reasoning after {models:?}");
        };
        assert_eq!((largest.part, largest.tokens), (RequestPart::Reply, 45_000));
    }
}

#[test]
fn the_size_falls_by_the_reasoning_alone_when_tools_come() {
    let mut record = Record::with_profile(Some(1_000_000), &NO_TABLE);
    record.prompt("Fix the dates.");
    think(&mut record, 5_000);
    record.turn(41_000, 9_000, 40);
    // Another format keeps its reasoning whatever tools there are.
    assert_eq!(conversation_tokens(&record.lines), Some(50_010));
    let more_tools = json!({"specs": [], "prompt_end": ""});
    record.add("session_changed", json!({"more_tools": more_tools}));
    let tokens = conversation_tokens(&record.lines).expect("a call reported its size");
    assert!((14_010..14_100).contains(&tokens), "{tokens}");
    // The next report holds none of it any more.
    record.turn(15_000, 100, 40);
    assert_eq!(conversation_tokens(&record.lines), Some(15_110));
}

#[test]
fn more_turns_stay_when_their_reasoning_does_not_go_back() {
    let mut record = Record::with_profile(Some(128_000), &NO_TABLE);
    record.prompt("Fix the dates.");
    let ends = [90_000, 4, 4, 4].map(|output| record.turn(100_000, 9_000, output));
    assert_eq!(compaction(&record).through_seq, ends[1]);
    for end in &ends[1..] {
        record.change(end - 2, |line| {
            line["provider_content"]["provider"] = json!("anthropic");
        });
    }
    assert_eq!(compaction(&record).through_seq, ends[0]);
}

#[test]
fn the_projects_instructions_and_what_comes_with_added_tools_count_too() {
    let table = json!({"on": true, "limit_tokens": 40_000});
    let fixed_part = |instructions: usize, prompt_end: usize, is_rewound: bool| {
        let mut record = Record::with_profile(Some(128_000), &table);
        record.change(0, |first| {
            first["project_instructions"] = json!({"status": "read",
                "text": "i".repeat(instructions), "sha256": "made-up", "bytes_cut": 0});
        });
        let tools = json!({"specs": [], "prompt_end": "e".repeat(prompt_end)});
        record.add("session_changed", json!({"more_tools": tools}));
        if is_rewound {
            record.rewind_conversation(0);
        }
        record.prompt("Fix the dates.");
        let through = record.turn(5_000, 100, 40);
        record.turn(50_000, 100, 40);
        record.compact(through, "Digest 1.", "");
        match due_before_turn(&record.lines) {
            Some(Due::TooLarge(largest)) => largest.map(|largest| largest.part),
            other => panic!("the request is still too large, but {other:?}"),
        }
    };
    assert_eq!(fixed_part(160_000, 0, false), Some(RequestPart::Fixed));
    assert_eq!(fixed_part(0, 160_000, false), Some(RequestPart::Fixed));
    assert_eq!(fixed_part(0, 160_000, true), Some(RequestPart::Fixed));
}

#[test]
fn tools_that_came_after_the_last_reported_size_count_also_once_they_were_rewound() {
    let (mut record, ends) = three_turns(Some(128_000), &NO_TABLE, 100_000);
    let tools = json!({"specs": [], "prompt_end": "e".repeat(9_595)});
    record.add("session_changed", json!({"more_tools": tools}));
    // With the three bytes of the last result and the two of an empty list of tools.
    assert_eq!(compaction(&record).tokens_before, 102_400);
    record.rewind_conversation(ends[2]);
    assert_eq!(compaction(&record).tokens_before, 102_400);
}

#[test]
fn a_user_can_ask_for_a_compaction_under_any_limit_and_in_any_window() {
    for (window, table, limit) in [
        (Some(1_000_000), NO_TABLE, 400_000),
        (Some(128_000), json!({"on": false}), 102_400),
        (
            Some(1_000_000),
            json!({"on": true, "limit_tokens": 60_000}),
            60_000,
        ),
        (Some(20_000), NO_TABLE, 40_000),
        (None, NO_TABLE, 40_000),
    ] {
        let (mut record, ends) = three_turns(window, &table, 9_000);
        record.change(ends[2], |line| line["output"] = json!("x".repeat(90_000)));
        assert_eq!(due_before_turn(&record.lines), None, "{window:?} {table}");
        let due = due_when_asked(&record.lines).expect("an older turn can leave");
        assert_eq!(due.because, CompactionCause::Asked);
        assert_eq!(
            (due.limit, due.through_seq),
            (limit, ends[1]),
            "{window:?} {table}"
        );
    }
}

#[test]
fn a_refusal_as_too_long_stays_the_reason_when_the_user_asks_too() {
    for (tries_again, because) in [
        (true, CompactionCause::TooLong),
        (false, CompactionCause::Asked),
    ] {
        let (mut record, _) = three_turns(None, &NO_TABLE, 100_000);
        record.refused_as_too_long(tries_again);
        let due = due_when_asked(&record.lines).expect("an older turn can leave");
        assert_eq!(due.because, because);
    }
}

#[test]
fn nothing_is_compacted_on_request_twice_with_no_turn_between() {
    let (mut record, ends) = three_turns(Some(1_000_000), &NO_TABLE, 9_000);
    record.change(ends[2], |line| line["output"] = json!("x".repeat(90_000)));
    let due = due_when_asked(&record.lines).expect("an older turn can leave");
    record.compact(due.through_seq, "Digest 1.", "");
    assert_eq!(due_when_asked(&record.lines), None);
}
