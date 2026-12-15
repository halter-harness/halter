//! Reads a made-up session record line by line and writes each line back.

use halter_core::event::{EndReason, Entry, Line, SCHEMA_VERSION};
use halter_core::model::ModelFailure;

const RECORD: &str = include_str!("fixtures/record.jsonl");

fn parse(text: &str) -> Line {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("{error} in line {text}"))
}

// The fixture writes the keys inside each tool input and provider message in sorted order,
// because that is the order a `serde_json::Value` writes them in.
#[test]
fn every_line_is_written_back_byte_for_byte() {
    for text in RECORD.lines() {
        let line = parse(text);
        assert_eq!(serde_json::to_string(&line).unwrap(), text);
    }
}

#[test]
fn line_zero_holds_the_manifest_at_the_current_schema_version() {
    let first = parse(RECORD.lines().next().unwrap());
    assert_eq!(first.seq, 0);
    assert_eq!(first.parent, None);
    let Entry::SessionStarted(manifest) = first.entry else {
        panic!("line 0 is {:?}", first.entry);
    };
    assert_eq!(manifest.schema_version, SCHEMA_VERSION);
}

#[test]
fn a_model_error_names_its_failure_beside_the_reason() {
    let end = EndReason::ModelError {
        failure: ModelFailure::QuotaExhausted,
    };
    let written = r#"{"reason":"model_error","failure":{"kind":"quota_exhausted"}}"#;
    assert_eq!(serde_json::to_string(&end).unwrap(), written);
    assert_eq!(serde_json::from_str::<EndReason>(written).unwrap(), end);
}

#[test]
fn the_time_is_written_to_the_millisecond_even_when_it_is_zero() {
    let mut line = parse(RECORD.lines().nth(1).unwrap());
    line.ts = "2027-01-10T09:00:00Z".parse().unwrap();
    let text = serde_json::to_string(&line).unwrap();
    assert!(
        text.contains(r#""ts":"2027-01-10T09:00:00.000Z""#),
        "got {text}"
    );
}
