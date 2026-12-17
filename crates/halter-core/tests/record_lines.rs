//! Reads made-up session records line by line and writes each line back.

use halter_core::approval::{DecidedBy, Decision, Question};
use halter_core::boundary::{SandboxSetting, WhenAsked};
use halter_core::event::{EndReason, Entry, Line, SCHEMA_VERSION, ToolStatus};
use halter_core::model::ModelFailure;

const RECORD: &str = include_str!("fixtures/record.jsonl");
/// A session in the os setting, with a refused command, a refused host and a resume.
const BOUNDARY_RECORD: &str = include_str!("fixtures/boundary_record.jsonl");

fn parse(text: &str) -> Line {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("{error} in line {text}"))
}

// The fixture writes the keys inside each tool input and provider message in sorted order,
// because that is the order a `serde_json::Value` writes them in.
#[test]
fn every_line_is_written_back_byte_for_byte() {
    for text in RECORD.lines().chain(BOUNDARY_RECORD.lines()) {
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

#[test]
fn a_record_from_before_the_boundary_reads_with_none_and_writes_back_without_it() {
    let first = parse(RECORD.lines().next().unwrap());
    let Entry::SessionStarted(manifest) = &first.entry else {
        panic!("line 0 is {:?}", first.entry);
    };
    assert_eq!(manifest.boundary, None);
    assert!(!serde_json::to_string(&first).unwrap().contains("boundary"));
    let result = RECORD
        .lines()
        .map(parse)
        .find(|line| matches!(line.entry, Entry::ToolCallFinished { .. }))
        .unwrap();
    assert!(!serde_json::to_string(&result).unwrap().contains("network"));
}

#[test]
fn the_boundary_record_holds_its_settings_question_decision_and_refused_call() {
    let lines: Vec<Line> = BOUNDARY_RECORD.lines().map(parse).collect();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is {:?}", lines[0].entry);
    };
    let boundary = manifest.boundary.as_ref().unwrap();
    assert_eq!(boundary.sandbox, SandboxSetting::Os);
    assert_eq!(boundary.when_asked, WhenAsked::Ask);
    assert_eq!(boundary.environment.held_back, ["EXAMPLE_TOKEN"]);

    let Entry::ApprovalRequested {
        call_id, question, ..
    } = &lines[4].entry
    else {
        panic!("line 4 is {:?}", lines[4].entry);
    };
    assert_eq!(call_id, "call_1");
    assert!(matches!(question, Question::Command { findings } if findings.len() == 1));
    assert!(matches!(
        lines[5].entry,
        Entry::ApprovalDecided {
            decision: Decision::Refused,
            decided_by: DecidedBy::Person,
            waited_ms: 7490,
            ..
        }
    ));
    assert!(matches!(
        lines[6].entry,
        Entry::ToolCallFinished {
            status: ToolStatus::RefusedByBoundary,
            ..
        }
    ));
    let Entry::ToolCallFinished {
        network: Some(network),
        ..
    } = &lines[10].entry
    else {
        panic!("line 10 is {:?}", lines[10].entry);
    };
    assert_eq!(network.reached, ["pypi.org", "files.pythonhosted.org"]);
    assert_eq!(network.refused[0].host, "metrics.example.org");
}
