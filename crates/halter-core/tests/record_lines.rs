//! Reads made-up session records line by line and writes each line back.

use halter_core::approval::{DecidedBy, Decision, Finding, Question, ReviewAnswer};
use halter_core::event::{
    CalledServer, CheckSetting, CompactionCause, EndReason, Entry, Line, NotesFailure,
    SCHEMA_VERSION, SessionChange, ShortenedDigest, ToolStatus,
};
use halter_core::extensions::{HookEnding, HookTime, SearchService, SkillPlace};
use halter_core::helper_run::{HelperOutcome, HelperRole};
use halter_core::inspection::{Broken, NotShown};
use halter_core::job_ending::JobEnding;
use halter_core::model::ModelFailure;
use halter_core::network_use::HostRefusal;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::session::switched_since_opened;
use halter_core::tool_word::ToolWord;
use halter_core::when_asked::WhenAsked;

const RECORD: &str = include_str!("fixtures/record.jsonl");
/// A session in the os setting, with a command refused by a rule, a refused host the person
/// allowed, a resume, and a command the reviewer refused.
const BOUNDARY_RECORD: &str = include_str!("fixtures/boundary_record.jsonl");
/// A headless session in which the finish check asked the model to check its work.
const GUARD_RECORD: &str = include_str!("fixtures/guard_record.jsonl");
/// A session with checkpoints: a call that was cut off, a rewind, and a rewind that undoes it.
const REWOUND_RECORD: &str = include_str!("fixtures/rewound_record.jsonl");
/// A session with an MCP server, web search, hooks, skills and a note: a call to the server, a
/// search, an edit with a hook after it and a command a hook refused.
const EXTENSION_RECORD: &str = include_str!("fixtures/extension_record.jsonl");
/// A session that looked at a picture and at a part of it, and whose copy of the first went missing.
const PICTURE_RECORD: &str = include_str!("fixtures/picture_record.jsonl");
/// A session whose older turns were compacted for each reason and whose check never passed.
const LONG_RUN_RECORD: &str = include_str!("fixtures/long_run_record.jsonl");
/// A session with ten background jobs, each ended in its own way, the last by a cut-off.
const JOB_RECORD: &str = include_str!("fixtures/job_record.jsonl");
/// A session with an explorer, two inspections of its work and an advisor that was cut off.
const HELPER_RECORD: &str = include_str!("fixtures/helper_record.jsonl");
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
        .chain(EXTENSION_RECORD.lines())
        .chain(PICTURE_RECORD.lines())
        .chain(LONG_RUN_RECORD.lines())
        .chain(JOB_RECORD.lines())
        .chain(HELPER_RECORD.lines())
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
            editor: None,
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
            name: "DEPLOY_TOKEN".to_owned(),
            servers: Vec::new(),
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

#[test]
fn line_zero_names_every_extension_with_its_pin() {
    let first = parse(EXTENSION_RECORD.lines().next().unwrap());
    let Entry::SessionStarted(manifest) = first.entry else {
        panic!("line 0 is {:?}", first.entry);
    };
    let extensions = manifest.extensions.unwrap();
    let github = &extensions.servers[0];
    assert_eq!(
        (github.name.as_str(), github.pin_sha256.as_str()),
        ("github", "5".repeat(64).as_str())
    );
    let words: Vec<_> = github
        .tools
        .iter()
        .map(|tool| (tool.name.as_str(), tool.tool.as_str(), tool.word))
        .collect();
    assert_eq!(
        words,
        [
            ("github__get_issue", "get_issue", ToolWord::Read),
            ("github__create_issue", "create_issue", ToolWord::Ask),
        ]
    );
    assert_eq!(extensions.search, Some(SearchService::Parallel));
    assert_eq!(extensions.hooks[1].when, HookTime::AfterCall);
    assert_eq!(extensions.hooks[1].tools, ["edit"]);
    assert_eq!(extensions.skills[1].from, SkillPlace::Home);
    assert_eq!(extensions.notes[0].date, "2026-12-20");
}

#[test]
fn a_call_to_a_server_and_a_search_say_where_their_text_came_from() {
    let lines: Vec<Line> = EXTENSION_RECORD.lines().map(parse).collect();
    let Entry::ToolCallStarted { server, .. } = &lines[4].entry else {
        panic!("line 4 is {:?}", lines[4].entry);
    };
    let expected = CalledServer {
        name: "github".to_owned(),
        tool: "get_issue".to_owned(),
        host: None,
    };
    assert_eq!(server.as_ref(), Some(&expected));
    let Entry::ToolCallFinished {
        network: Some(network),
        outside_text: true,
        ..
    } = &lines[5].entry
    else {
        panic!("line 5 is {:?}", lines[5].entry);
    };
    assert_eq!(network.reached, ["api.github.com"]);
    let Entry::ToolCallFinished {
        outside_text: true,
        addresses,
        ..
    } = &lines[9].entry
    else {
        panic!("line 9 is {:?}", lines[9].entry);
    };
    assert_eq!(
        addresses,
        &[
            "https://docs.example.org/http/413",
            "https://blog.example.net/uploads?page=2"
        ]
    );
}

#[test]
fn a_hook_has_its_line_before_the_call_it_refused_or_before_the_result_it_followed() {
    let lines: Vec<Line> = EXTENSION_RECORD.lines().map(parse).collect();
    let ran: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::HookFinished {
                call_id,
                when,
                ending,
                duration_ms,
                ..
            } => Some((
                line.seq,
                call_id.as_str(),
                *when,
                ending.clone(),
                *duration_ms,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        ran,
        [
            (
                13,
                "call_3",
                HookTime::AfterCall,
                HookEnding::Exited { code: 0 },
                120
            ),
            (
                17,
                "call_4",
                HookTime::BeforeCall,
                HookEnding::Exited { code: 2 },
                15
            ),
        ]
    );
}

#[test]
fn a_session_with_nothing_set_up_writes_no_word_about_extensions() {
    for text in RECORD
        .lines()
        .chain(BOUNDARY_RECORD.lines())
        .chain(REWOUND_RECORD.lines())
    {
        let written = serde_json::to_string(&parse(text)).unwrap();
        for field in ["extensions", "\"server\"", "outside_text", "addresses"] {
            assert!(!written.contains(field), "{field} is in {written}");
        }
    }
}

#[test]
fn the_long_run_record_holds_what_the_model_reads_in_place_of_older_turns() {
    let lines: Vec<Line> = LONG_RUN_RECORD.lines().map(parse).collect();
    let compacted: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::Compacted {
                because,
                through_seq,
                shortened,
                ..
            } => Some((line.seq, *because, *through_seq, shortened.as_slice())),
            _ => None,
        })
        .collect();
    let shortened = [ShortenedDigest {
        seq: 14,
        digest: "Digest 1, shortened. 1 command that worked.\n".to_owned(),
    }];
    assert_eq!(
        compacted,
        [
            (14, CompactionCause::Limit, 8, [].as_slice()),
            (20, CompactionCause::TooLong, 14, shortened.as_slice()),
            (34, CompactionCause::Asked, 25, [].as_slice()),
        ]
    );
}

#[test]
fn the_long_run_record_holds_why_a_call_for_notes_gave_none() {
    let failures: Vec<_> = LONG_RUN_RECORD
        .lines()
        .filter_map(|text| match parse(text).entry {
            Entry::NotesWritten { text, failure, .. } => Some((text.is_empty(), failure)),
            _ => None,
        })
        .collect();
    let overloaded = NotesFailure::ModelError {
        failure: ModelFailure::Overloaded,
    };
    assert_eq!(
        failures,
        [
            (false, None),
            (true, Some(NotesFailure::NoText)),
            (true, Some(overloaded)),
            (true, Some(NotesFailure::Stopped)),
        ]
    );
}

#[test]
fn the_long_run_record_holds_the_check_its_runs_and_how_each_prompt_ended() {
    let lines: Vec<Line> = LONG_RUN_RECORD.lines().map(parse).collect();
    let set: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::SessionChanged(change) => change.check.clone(),
            _ => None,
        })
        .collect();
    let command = CheckSetting::Command("make test".to_owned());
    assert_eq!(set, [command, CheckSetting::Off]);
    let ran: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::CheckFinished {
                status, exit_code, ..
            } => Some((*status, *exit_code)),
            _ => None,
        })
        .collect();
    let failed = (ToolStatus::Completed, Some(2));
    assert_eq!(ran, [failed, failed, failed, (ToolStatus::TimedOut, None)]);
    let ends: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::PromptEnded { end, .. } => Some(end.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ends, [EndReason::CheckFailed, EndReason::CheckNotRun]);
}

#[test]
fn the_helper_record_holds_each_role_and_how_each_helper_ended() {
    let lines: Vec<Line> = HELPER_RECORD.lines().map(parse).collect();
    let started: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::HelperStarted {
                helper,
                role,
                record,
                workspace_before,
                ..
            } => Some((*helper, *role, record.as_str(), workspace_before.is_some())),
            _ => None,
        })
        .collect();
    assert_eq!(
        started,
        [
            (1, HelperRole::Explorer, "helpers/1/record.jsonl", false),
            (2, HelperRole::Inspector, "helpers/2/record.jsonl", true),
            (3, HelperRole::Inspector, "helpers/3/record.jsonl", true),
            (4, HelperRole::Advisor, "helpers/4/record.jsonl", false),
        ]
    );
    let ended: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::HelperEnded {
                helper,
                outcome,
                used,
                ..
            } => Some((*helper, outcome.clone(), used.turns)),
            _ => None,
        })
        .collect();
    let end = |end| HelperOutcome::Ended { end };
    assert_eq!(
        ended,
        [
            (1, end(EndReason::Completed), 3),
            (2, end(EndReason::Completed), 9),
            (3, end(EndReason::TurnCap), 20),
            (4, HelperOutcome::CutOff, 1),
        ]
    );
}

#[test]
fn a_helper_that_a_model_error_ended_is_written_back_the_same() {
    let outcome = HelperOutcome::Ended {
        end: EndReason::ModelError {
            failure: ModelFailure::QuotaExhausted,
        },
    };
    let written =
        r#"{"outcome":"ended","reason":"model_error","failure":{"kind":"quota_exhausted"}}"#;
    assert_eq!(serde_json::to_string(&outcome).unwrap(), written);
    assert_eq!(
        serde_json::from_str::<HelperOutcome>(written).unwrap(),
        outcome
    );
}

#[test]
fn the_helper_record_holds_what_each_inspection_showed_and_what_stayed_open() {
    let lines: Vec<Line> = HELPER_RECORD.lines().map(parse).collect();
    let inspections: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::Inspected {
                findings, dropped, ..
            } => Some((findings, dropped)),
            _ => None,
        })
        .collect();
    let [(first, dropped), (second, _)] = inspections.as_slice() else {
        panic!("the record holds {} inspections", inspections.len());
    };
    let words = Broken::Words("never a negative number".to_owned());
    assert_eq!(
        (&first[0].broken, first[0].printed.as_str()),
        (&words, "-1")
    );
    assert_eq!(dropped[0].because, NotShown::WordsNotInTask);
    let test = Broken::TestFile("tests/test_dates.py".to_owned());
    assert_eq!(second[0].broken, test);
    let open: Vec<_> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::PromptEnded { open_findings, .. } => Some(open_findings.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(open, [(*second).clone(), Vec::new()]);
}

#[test]
fn the_job_record_holds_every_way_a_job_can_end() {
    let ended: Vec<_> = JOB_RECORD
        .lines()
        .filter_map(|text| match parse(text).entry {
            Entry::JobEnded { job, ending, .. } => Some((job, ending)),
            _ => None,
        })
        .collect();
    let exited = |exit_code, signal| JobEnding::Exited { exit_code, signal };
    let reason = "no such folder: /home/dev/dates\u{1b}\n\tjob 9 ended".to_owned();
    let path = "/home/dev/dates/.env".to_owned();
    assert_eq!(
        ended,
        [
            (2, exited(Some(1), None)),
            (1, JobEnding::StoppedByModel),
            (3, JobEnding::FailedToStart { reason }),
            (4, JobEnding::StoppedByUser),
            (5, exited(None, Some(9))),
            (6, JobEnding::DiskLimit),
            (7, JobEnding::ClosedFileOpened { path }),
            (8, JobEnding::Rewound),
            (9, JobEnding::SessionClosed),
            (11, JobEnding::PausedJobMoved { paused_job: 10 }),
            (10, JobEnding::CutOff),
        ]
    );
}

#[test]
fn what_was_switched_is_kept_from_the_last_opening_alone() {
    let changed = |changes: fn(&mut SessionChange)| {
        let text = EXTENSION_RECORD.lines().nth(22).unwrap();
        let mut line = parse(text);
        let Entry::SessionChanged(change) = &mut line.entry else {
            panic!("line 22 is {:?}", line.entry);
        };
        changes(change);
        line
    };
    let named = |name: &str, word| [(name.to_owned(), word)].into();
    let resumed = parse(RECORD.lines().nth(10).unwrap());
    assert!(matches!(resumed.entry, Entry::SessionResumed { .. }));
    let before = changed(|_| {});
    let tool = changed(|change| {
        change.tools = [("tracker__find".to_owned(), ToolWord::Free)].into();
        change.hooks.clear();
    });
    let hook = changed(|change| {
        change.tools.clear();
        change.hooks[0].on = true;
    });
    let to_allow = changed(|change| {
        *change = SessionChange {
            when_asked: Some(WhenAsked::Review),
            ..SessionChange::default()
        }
    });
    let to_ask = changed(|change| {
        *change = SessionChange {
            when_asked: Some(WhenAsked::Ask),
            ..SessionChange::default()
        }
    });
    let Entry::SessionChanged(last) = &hook.entry else {
        panic!("it is {:?}", hook.entry);
    };
    let hooks = last.hooks.clone();

    let switched = switched_since_opened(&[
        before.clone(),
        to_allow.clone(),
        resumed.clone(),
        to_allow.clone(),
        to_ask,
        tool,
        hook,
    ]);

    let expected = SessionChange {
        tools: named("tracker__find", ToolWord::Free),
        hooks,
        when_asked: Some(WhenAsked::Ask),
        ..SessionChange::default()
    };
    assert_eq!(switched, expected);
    let whole = switched_since_opened(&[before, to_allow.clone()]);
    assert_eq!(whole.when_asked, Some(WhenAsked::Review));
    let opened_again = switched_since_opened(&[to_allow, resumed]);
    assert_eq!(opened_again, SessionChange::default());
    assert_eq!(whole.tools, named("github__get_issue", ToolWord::Ask));
    assert_eq!(whole.hooks.len(), 1);
}
