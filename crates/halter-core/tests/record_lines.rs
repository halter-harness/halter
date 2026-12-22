//! Reads made-up session records line by line and writes each line back.

use halter_core::approval::{DecidedBy, Decision, Finding, Question, ReviewAnswer};
use halter_core::event::{EndReason, Entry, Line, SCHEMA_VERSION, ToolStatus};
use halter_core::model::ModelFailure;
use halter_core::network_use::HostRefusal;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::when_asked::WhenAsked;

const RECORD: &str = include_str!("fixtures/record.jsonl");
/// A session in the os setting, with a command refused by a rule, a refused host the person
/// allowed, a resume, and a command the reviewer refused.
const BOUNDARY_RECORD: &str = include_str!("fixtures/boundary_record.jsonl");
/// A headless session in which the finish check asked the model to check its work.
const GUARD_RECORD: &str = include_str!("fixtures/guard_record.jsonl");
/// A session with checkpoints: a call that was cut off, a rewind, and a rewind that undoes it.
const REWOUND_RECORD: &str = include_str!("fixtures/rewound_record.jsonl");
/// A session that a build from before checkpoints wrote.
const VERSION_2_RECORD: &str = include_str!("fixtures/version_2_record.jsonl");

fn parse(text: &str) -> Line {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("{error} in line {text}"))
}

// The fixture writes the keys inside each tool input and provider message in sorted order,
// because that is the order a `serde_json::Value` writes them in.
#[test]
fn every_line_is_written_back_byte_for_byte() {
    for text in RECORD
        .lines()
        .chain(BOUNDARY_RECORD.lines())
        .chain(GUARD_RECORD.lines())
        .chain(REWOUND_RECORD.lines())
        .chain(VERSION_2_RECORD.lines())
    {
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
fn the_boundary_record_holds_its_settings_a_refused_call_and_the_hosts() {
    let lines: Vec<Line> = BOUNDARY_RECORD.lines().map(parse).collect();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is {:?}", lines[0].entry);
    };
    let boundary = manifest.boundary.as_ref().unwrap();
    assert_eq!(boundary.sandbox, SandboxSetting::Os);
    assert_eq!(boundary.when_asked, Some(WhenAsked::Review));
    assert_eq!(boundary.environment.held_back, ["EXAMPLE_TOKEN"]);
    assert_eq!(boundary.rules.len(), 4);
    assert!(boundary.loopback);

    assert!(matches!(
        lines[4].entry,
        Entry::ToolCallFinished {
            status: ToolStatus::RefusedByBoundary,
            ..
        }
    ));
    let Entry::ToolCallFinished {
        network: Some(network),
        ..
    } = &lines[8].entry
    else {
        panic!("line 8 is {:?}", lines[8].entry);
    };
    assert_eq!(network.reached, ["pypi.org", "files.pythonhosted.org"]);
    assert_eq!(network.refused[0].host, "metrics.example.org");
    assert_eq!(network.refused[0].reason, HostRefusal::NotAllowed);
    let Entry::SessionResumed {
        boundary: Some(resumed),
        ..
    } = &lines[9].entry
    else {
        panic!("line 9 is {:?}", lines[9].entry);
    };
    assert!(
        resumed
            .allowed_hosts
            .contains(&"metrics.example.org".to_owned())
    );
}

#[test]
fn the_boundary_record_holds_a_host_question_and_a_reviewed_command_question() {
    let lines: Vec<Line> = BOUNDARY_RECORD.lines().map(parse).collect();
    let Entry::ApprovalRequested {
        call_id,
        question: Question::Hosts { hosts },
        ..
    } = &lines[6].entry
    else {
        panic!("line 6 is {:?}", lines[6].entry);
    };
    assert_eq!(
        (call_id.as_str(), hosts.as_slice()),
        ("call_2", ["metrics.example.org".to_owned()].as_slice())
    );
    assert!(matches!(
        &lines[7].entry,
        Entry::ApprovalDecided {
            decision: Decision::Allowed,
            decided_by: DecidedBy::Person,
            waited_ms: 7_380,
            ..
        }
    ));

    let Entry::ApprovalRequested {
        question:
            Question::Command {
                findings,
                script_files,
                changed_beside,
                more_changed_beside,
                runs_unshown_code,
            },
        ..
    } = &lines[12].entry
    else {
        panic!("line 12 is {:?}", lines[12].entry);
    };
    assert_eq!(
        findings[1],
        Finding::Grant {
            name: "DEPLOY_TOKEN".to_owned()
        }
    );
    assert_eq!(script_files[0].path, "Makefile");
    assert!(!script_files[0].changed_in_session);
    assert_eq!(changed_beside, &["deploy/vars.mk"]);
    assert_eq!(*more_changed_beside, 2);
    assert!(*runs_unshown_code);
    let Entry::ApprovalReviewed {
        model,
        answer,
        usage,
        took_ms,
        ..
    } = &lines[13].entry
    else {
        panic!("line 13 is {:?}", lines[13].entry);
    };
    assert_eq!(
        (model.as_str(), *answer, usage.output_tokens, *took_ms),
        ("example-reviewer-1", ReviewAnswer::Deny, 12, 2_180)
    );
    assert!(matches!(
        &lines[14].entry,
        Entry::ApprovalDecided {
            decision: Decision::Refused,
            decided_by: DecidedBy::Reviewer,
            ..
        }
    ));
    assert!(matches!(
        &lines[15].entry,
        Entry::ToolCallFinished {
            status: ToolStatus::RefusedByBoundary,
            ..
        }
    ));
}

#[test]
fn a_boundary_written_before_the_answer_setting_reads_with_none_and_writes_back_the_same() {
    let mut line_0: serde_json::Value =
        serde_json::from_str(BOUNDARY_RECORD.lines().next().unwrap()).unwrap();
    line_0["boundary"]
        .as_object_mut()
        .unwrap()
        .remove("when_asked");
    let text = line_0.to_string();

    let line = parse(&text);
    let Entry::SessionStarted(manifest) = &line.entry else {
        panic!("line 0 is {:?}", line.entry);
    };
    assert_eq!(manifest.boundary.as_ref().unwrap().when_asked, None);
    assert!(!serde_json::to_string(&line).unwrap().contains("when_asked"));
}
