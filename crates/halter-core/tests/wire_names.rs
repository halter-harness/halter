//! Pins the names every enum in the record is written with.
//!
//! Clients and the Python tools match on these names, so a rename is a change to the record
//! format. Each list names every variant, so a new one fails to compile until it is added here.

use std::collections::BTreeMap;

use halter_core::approval::{
    DecidedBy, Decision, Effect, Finding, NoAnswerReason, Question, ReviewAnswer, SettledBy,
    UnreadableReason,
};
use halter_core::boundary::Rule;
use halter_core::event::{CalledServer, EndReason, ToolStatus};
use halter_core::extensions::{HookEnding, HookTime, SearchService, SkillPlace};
use halter_core::model::{Block, Effort, ModelFailure, Provider, StopReason};
use halter_core::network_use::HostRefusal;
use halter_core::push::look::{KeyPlace, LeftOut};
use halter_core::push::push_facts::{Erased, PushFacts};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::tool_word::ToolWord;
use halter_core::when_asked::WhenAsked;
use serde::Serialize;
use serde_json::{Value, json};

fn written<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("the record's types hold only plain JSON values")
}

/// A push that has something in each of its facts.
fn made_up_push() -> PushFacts {
    PushFacts {
        repository: "acme/shop".to_owned(),
        branch: "fix".to_owned(),
        commit: "2".repeat(40),
        commits: 1,
        titles: vec!["Fix the total".to_owned()],
        is_new_branch: true,
        is_main_branch: false,
        ci_files: vec![".github/workflows/test.yml".to_owned()],
        may_hold_keys: vec![KeyPlace {
            place: "a.txt".to_owned(),
            what: "a GitHub token".to_owned(),
        }],
        not_searched: vec!["b.bin".to_owned()],
        lfs_pointers: 0,
        left_out: LeftOut {
            ci_files: 4,
            may_hold_keys: 5,
            not_searched: 6,
        },
        erases: Some(Erased {
            commits: 1,
            titles: vec!["Add the cart".to_owned()],
            others: vec!["ana".to_owned()],
            without_author: 1,
        }),
    }
}

#[test]
fn tool_statuses_are_written_in_snake_case() {
    for (status, name) in [
        (ToolStatus::Completed, "completed"),
        (ToolStatus::Failed, "failed"),
        (ToolStatus::TimedOut, "timed_out"),
        (ToolStatus::Cancelled, "cancelled"),
        (ToolStatus::NotRun, "not_run"),
        (ToolStatus::Rejected, "rejected"),
        (ToolStatus::Unknown, "unknown"),
        (ToolStatus::RefusedByBoundary, "refused"),
    ] {
        // A match with no catch-all arm, so a new status does not compile until it is listed.
        match status {
            ToolStatus::Completed
            | ToolStatus::Failed
            | ToolStatus::TimedOut
            | ToolStatus::Cancelled
            | ToolStatus::NotRun
            | ToolStatus::Rejected
            | ToolStatus::Unknown
            | ToolStatus::RefusedByBoundary => {}
        }
        assert_eq!(written(&status), json!(name));
    }
}

#[test]
fn end_reasons_are_written_under_reason() {
    let failure = ModelFailure::Overloaded;
    for (end, name) in [
        (EndReason::Completed, "completed"),
        (EndReason::TurnCap, "turn_cap"),
        (EndReason::TimeCap, "time_cap"),
        (EndReason::CostCap, "cost_cap"),
        (EndReason::CostUnknown, "cost_unknown"),
        (EndReason::Cancelled, "cancelled"),
        (EndReason::Refused, "refused"),
        (EndReason::OutputLimit, "output_limit"),
        (EndReason::NoUsableReply, "no_usable_reply"),
        (EndReason::ContextFull { largest: None }, "context_full"),
        (EndReason::CheckFailed, "check_failed"),
        (EndReason::CheckNotRun, "check_not_run"),
        (
            EndReason::ModelError {
                failure: failure.clone(),
            },
            "model_error",
        ),
    ] {
        match &end {
            EndReason::Completed
            | EndReason::TurnCap
            | EndReason::TimeCap
            | EndReason::CostCap
            | EndReason::CostUnknown
            | EndReason::Cancelled
            | EndReason::Refused
            | EndReason::OutputLimit
            | EndReason::NoUsableReply
            | EndReason::ContextFull { .. }
            | EndReason::CheckFailed
            | EndReason::CheckNotRun
            | EndReason::ModelError { .. } => {}
        }
        assert_eq!(written(&end)["reason"], json!(name));
    }
}

#[test]
fn model_failures_are_written_under_kind_with_their_details() {
    let message = || "made-up message".to_owned();
    for (failure, expected) in [
        (
            ModelFailure::RateLimited {
                retry_after_ms: Some(1500),
            },
            json!({"kind": "rate_limited", "retry_after_ms": 1500}),
        ),
        (ModelFailure::Overloaded, json!({"kind": "overloaded"})),
        (ModelFailure::ServerError, json!({"kind": "server_error"})),
        (
            ModelFailure::ConnectionLost,
            json!({"kind": "connection_lost"}),
        ),
        (ModelFailure::Stalled, json!({"kind": "stalled"})),
        (
            ModelFailure::QuotaExhausted,
            json!({"kind": "quota_exhausted"}),
        ),
        (ModelFailure::AuthFailed, json!({"kind": "auth_failed"})),
        (
            ModelFailure::ModelNotFound { message: message() },
            json!({"kind": "model_not_found", "message": "made-up message"}),
        ),
        (
            ModelFailure::ContextTooLong,
            json!({"kind": "context_too_long"}),
        ),
        (
            ModelFailure::CertificateRejected { message: message() },
            json!({"kind": "certificate_rejected", "message": "made-up message"}),
        ),
        (
            ModelFailure::BadRequest { message: message() },
            json!({"kind": "bad_request", "message": "made-up message"}),
        ),
        (
            ModelFailure::LocalModelStopped { message: message() },
            json!({"kind": "local_model_stopped", "message": "made-up message"}),
        ),
        (
            ModelFailure::UnexpectedStatus {
                status: 409,
                message: message(),
            },
            json!({"kind": "unexpected_status", "status": 409, "message": "made-up message"}),
        ),
        (
            ModelFailure::BadReply { message: message() },
            json!({"kind": "bad_reply", "message": "made-up message"}),
        ),
    ] {
        match &failure {
            ModelFailure::RateLimited { .. }
            | ModelFailure::Overloaded
            | ModelFailure::ServerError
            | ModelFailure::ConnectionLost
            | ModelFailure::Stalled
            | ModelFailure::QuotaExhausted
            | ModelFailure::AuthFailed
            | ModelFailure::ModelNotFound { .. }
            | ModelFailure::ContextTooLong
            | ModelFailure::CertificateRejected { .. }
            | ModelFailure::BadRequest { .. }
            | ModelFailure::LocalModelStopped { .. }
            | ModelFailure::UnexpectedStatus { .. }
            | ModelFailure::BadReply { .. } => {}
        }
        assert_eq!(written(&failure), expected);
        let read: ModelFailure = serde_json::from_value(expected).unwrap();
        assert_eq!(read, failure);
    }
}

#[test]
fn stop_reasons_efforts_and_providers_have_their_written_names() {
    for (stop, name) in [
        (StopReason::EndTurn, "end_turn"),
        (StopReason::ToolUse, "tool_use"),
        (StopReason::OutputLimit, "output_limit"),
        (StopReason::ContextFull, "context_full"),
        (StopReason::Refused, "refused"),
    ] {
        match stop {
            StopReason::EndTurn
            | StopReason::ToolUse
            | StopReason::OutputLimit
            | StopReason::ContextFull
            | StopReason::Refused => {}
        }
        assert_eq!(written(&stop), json!(name));
    }
    for (effort, name) in [
        (Effort::Low, "low"),
        (Effort::Medium, "medium"),
        (Effort::High, "high"),
        (Effort::XHigh, "xhigh"),
        (Effort::Max, "max"),
    ] {
        match effort {
            Effort::Low | Effort::Medium | Effort::High | Effort::XHigh | Effort::Max => {}
        }
        assert_eq!(written(&effort), json!(name));
    }
    for (provider, name) in [
        (Provider::Anthropic, "anthropic"),
        (Provider::OpenaiCompatible, "openai-compatible"),
        (Provider::OpenaiResponses, "openai-responses"),
        (Provider::Local, "local"),
    ] {
        match provider {
            Provider::Anthropic
            | Provider::OpenaiCompatible
            | Provider::OpenaiResponses
            | Provider::Local => {}
        }
        assert_eq!(written(&provider), json!(name));
    }
}

#[test]
fn a_malformed_tool_call_keeps_the_text_the_model_wrote() {
    let block = Block::MalformedToolCall {
        id: "call_9".to_owned(),
        name: "shell".to_owned(),
        arguments: r#"{"command": "pytest tes"#.to_owned(),
        error: "EOF while parsing a string at line 1 column 23".to_owned(),
    };
    let expected = json!({
        "type": "malformed_tool_call",
        "id": "call_9",
        "name": "shell",
        "arguments": "{\"command\": \"pytest tes",
        "error": "EOF while parsing a string at line 1 column 23",
    });
    assert_eq!(written(&block), expected);
    let read: Block = serde_json::from_value(expected).unwrap();
    assert_eq!(read, block);
}

#[test]
fn sandbox_settings_have_their_written_names() {
    for (sandbox, name) in [
        (SandboxSetting::Os, "os"),
        (SandboxSetting::Outside, "outside"),
    ] {
        match sandbox {
            SandboxSetting::Os | SandboxSetting::Outside => {}
        }
        assert_eq!(written(&sandbox), json!(name));
    }
}

#[test]
fn rules_are_written_under_rule_with_their_value() {
    let words = || vec!["npm".to_owned(), "publish".to_owned()];
    for (rule, expected) in [
        (
            Rule::Frozen {
                path: "/work/shop/Makefile".to_owned(),
            },
            json!({"rule": "frozen", "path": "/work/shop/Makefile"}),
        ),
        (
            Rule::RefusedHost {
                host: "*.example.net".to_owned(),
            },
            json!({"rule": "refused_host", "host": "*.example.net"}),
        ),
        (
            Rule::Refuse { words: words() },
            json!({"rule": "refuse", "words": ["npm", "publish"]}),
        ),
        (
            Rule::Ask { words: words() },
            json!({"rule": "ask", "words": ["npm", "publish"]}),
        ),
    ] {
        match &rule {
            Rule::Frozen { .. }
            | Rule::RefusedHost { .. }
            | Rule::Refuse { .. }
            | Rule::Ask { .. } => {}
        }
        assert_eq!(written(&rule), expected);
        let read: Rule = serde_json::from_value(expected).unwrap();
        assert_eq!(read, rule);
    }
}

#[test]
fn host_refusals_have_their_written_names() {
    for (refusal, name) in [
        (HostRefusal::BadForm, "bad_form"),
        (HostRefusal::Rule, "rule"),
        (HostRefusal::NotAllowed, "not_allowed"),
        (HostRefusal::PrivateAddress, "private_address"),
        (HostRefusal::LookupFailed, "lookup_failed"),
    ] {
        match refusal {
            HostRefusal::BadForm
            | HostRefusal::Rule
            | HostRefusal::NotAllowed
            | HostRefusal::PrivateAddress
            | HostRefusal::LookupFailed => {}
        }
        assert_eq!(written(&refusal), json!(name));
    }
}

#[test]
fn answer_settings_have_their_written_names() {
    for (setting, name) in [
        (WhenAsked::Ask, "ask"),
        (WhenAsked::Wait, "wait"),
        (WhenAsked::Refuse, "refuse"),
        (WhenAsked::Review, "review"),
        (WhenAsked::Allow, "allow"),
        (WhenAsked::Bypass, "bypass"),
    ] {
        match setting {
            WhenAsked::Ask
            | WhenAsked::Wait
            | WhenAsked::Refuse
            | WhenAsked::Review
            | WhenAsked::Allow
            | WhenAsked::Bypass => {}
        }
        assert_eq!(written(&setting), json!(name));
    }
}

#[test]
fn a_granted_key_is_written_with_the_servers_it_may_go_to() {
    for (finding, expected) in [
        (
            Finding::Grant {
                name: "SHOP_KEY".to_owned(),
                servers: vec!["api.shop.example".to_owned()],
            },
            json!({"finding": "grant", "name": "SHOP_KEY", "servers": ["api.shop.example"]}),
        ),
        (
            Finding::GrantAfterOutsideText {
                name: "READ_TOKEN".to_owned(),
                servers: Vec::new(),
            },
            json!({"finding": "grant_after_outside_text", "name": "READ_TOKEN"}),
        ),
    ] {
        assert_eq!(written(&finding), expected);
        let read: Finding = serde_json::from_value(expected).unwrap();
        assert_eq!(read, finding);
    }
}

#[test]
fn findings_are_written_under_finding_with_their_details() {
    for (finding, expected) in [
        (
            Finding::Grant {
                name: "DEPLOY_TOKEN".to_owned(),
                servers: Vec::new(),
            },
            json!({"finding": "grant", "name": "DEPLOY_TOKEN"}),
        ),
        (
            Finding::AskRule {
                words: vec!["make".to_owned(), "deploy".to_owned()],
                from: "/work/shop/.halter/policy.toml".to_owned(),
            },
            json!({"finding": "ask_rule", "words": ["make", "deploy"],
                   "from": "/work/shop/.halter/policy.toml"}),
        ),
        (
            Finding::Listed {
                effect: Effect::ClusterDelete,
                words: vec!["kubectl".to_owned(), "delete".to_owned()],
            },
            json!({"finding": "listed", "effect": "cluster_delete",
                   "words": ["kubectl", "delete"]}),
        ),
        (
            Finding::Unreadable {
                reason: UnreadableReason::TooDeep,
            },
            json!({"finding": "unreadable", "reason": "too_deep"}),
        ),
        (
            Finding::RepeatsCutOff {
                held: vec!["DEPLOY_TOKEN".to_owned()],
                started_at: "2026-03-04T14:02:03Z".parse().unwrap(),
            },
            json!({"finding": "repeats_cut_off", "held": ["DEPLOY_TOKEN"],
                   "started_at": "2026-03-04T14:02:03.000Z"}),
        ),
        (
            Finding::SharesCutOffGrant {
                names: vec!["DEPLOY_TOKEN".to_owned()],
                started_at: "2026-03-04T14:02:03Z".parse().unwrap(),
                command: "./deploy.sh".to_owned(),
            },
            json!({"finding": "shares_cut_off_grant", "names": ["DEPLOY_TOKEN"],
                   "started_at": "2026-03-04T14:02:03.000Z", "command": "./deploy.sh"}),
        ),
        (Finding::ToolAsks, json!({"finding": "tool_asks"})),
        (
            Finding::ToolAsksAfterOutsideText,
            json!({"finding": "tool_asks_after_outside_text"}),
        ),
        (
            Finding::SearchNotChosen,
            json!({"finding": "search_not_chosen"}),
        ),
        (
            Finding::AddressNotGiven,
            json!({"finding": "address_not_given"}),
        ),
        (
            Finding::CopiesOut { opens: None },
            json!({"finding": "copies_out"}),
        ),
        (Finding::RunsOutside, json!({"finding": "runs_outside"})),
        (
            Finding::RepeatsUnanswered {
                started_at: "2026-03-04T14:02:03Z".parse().unwrap(),
            },
            json!({"finding": "repeats_unanswered", "started_at": "2026-03-04T14:02:03.000Z"}),
        ),
    ] {
        match &finding {
            Finding::Grant { .. }
            | Finding::AskRule { .. }
            | Finding::Listed { .. }
            | Finding::Unreadable { .. }
            | Finding::RepeatsCutOff { .. }
            | Finding::SharesCutOffGrant { .. }
            | Finding::ToolAsks
            | Finding::ToolAsksAfterOutsideText
            | Finding::GrantAfterOutsideText { .. }
            | Finding::SearchNotChosen
            | Finding::AddressNotGiven
            | Finding::CopiesOut { .. }
            | Finding::Pushes(_)
            | Finding::Installs { .. }
            | Finding::RunsOutside
            | Finding::RepeatsUnanswered { .. } => {}
        }
        assert_eq!(written(&finding), expected);
        let read: Finding = serde_json::from_value(expected).unwrap();
        assert_eq!(read, finding);
    }
}

#[test]
fn an_install_is_written_with_its_plan() {
    let finding = Finding::Installs {
        plan: vec!["ripgrep 15.1.0".to_owned()],
    };
    let expected = json!({"finding": "installs", "plan": ["ripgrep 15.1.0"]});
    assert_eq!(written(&finding), expected);
    let read: Finding = serde_json::from_value(expected).unwrap();
    assert_eq!(read, finding);
}

#[test]
fn listed_effects_have_their_written_names() {
    for (effect, name) in [
        (Effect::InfrastructureTeardown, "infrastructure_teardown"),
        (Effect::ClusterDelete, "cluster_delete"),
        (Effect::CloudResourceDelete, "cloud_resource_delete"),
        (Effect::DatabaseWipe, "database_wipe"),
        (Effect::RemoteHistoryRewrite, "remote_history_rewrite"),
        (Effect::HttpDelete, "http_delete"),
        (Effect::WorkspaceLoss, "workspace_loss"),
        (Effect::LocalHistoryLoss, "local_history_loss"),
    ] {
        match effect {
            Effect::InfrastructureTeardown
            | Effect::ClusterDelete
            | Effect::CloudResourceDelete
            | Effect::DatabaseWipe
            | Effect::RemoteHistoryRewrite
            | Effect::HttpDelete
            | Effect::WorkspaceLoss
            | Effect::LocalHistoryLoss => {}
        }
        assert_eq!(written(&effect), json!(name));
    }
}

#[test]
fn unreadable_reasons_have_their_written_names() {
    for (reason, name) in [
        (UnreadableReason::DoesNotParse, "does_not_parse"),
        (UnreadableReason::TooLong, "too_long"),
        (UnreadableReason::TooDeep, "too_deep"),
        (UnreadableReason::WordNotLiteral, "word_not_literal"),
        (UnreadableReason::RunsBuiltText, "runs_built_text"),
        (
            UnreadableReason::WordsByAnotherPath,
            "words_by_another_path",
        ),
    ] {
        match reason {
            UnreadableReason::DoesNotParse
            | UnreadableReason::TooLong
            | UnreadableReason::TooDeep
            | UnreadableReason::WordNotLiteral
            | UnreadableReason::RunsBuiltText
            | UnreadableReason::WordsByAnotherPath => {}
        }
        assert_eq!(written(&reason), json!(name));
    }
}

#[test]
fn a_copy_names_the_folder_that_can_be_opened_instead() {
    let finding = Finding::CopiesOut {
        opens: Some("/home/user/Desktop".to_owned()),
    };
    assert_eq!(
        written(&finding),
        json!({"finding": "copies_out", "opens": "/home/user/Desktop"})
    );
}

#[test]
fn questions_are_written_under_kind() {
    let hosts = Question::Hosts {
        hosts: vec!["cdn.example.org".to_owned()],
    };
    assert_eq!(
        written(&hosts),
        json!({"kind": "hosts", "hosts": ["cdn.example.org"]})
    );
    let keys = Question::Keys {
        names: vec!["DEPLOY_TOKEN".to_owned()],
        servers: BTreeMap::new(),
    };
    assert_eq!(
        written(&keys),
        json!({"kind": "keys", "names": ["DEPLOY_TOKEN"]})
    );
    let servers = vec!["api.shop.example".to_owned()];
    let keys = Question::Keys {
        names: vec!["DEPLOY_TOKEN".to_owned(), "SHOP_KEY".to_owned()],
        servers: BTreeMap::from([("SHOP_KEY".to_owned(), servers)]),
    };
    let expected = json!({"kind": "keys", "names": ["DEPLOY_TOKEN", "SHOP_KEY"],
                          "servers": {"SHOP_KEY": ["api.shop.example"]}});
    assert_eq!(written(&keys), expected);
    assert_eq!(serde_json::from_value::<Question>(expected).unwrap(), keys);
    let folder = Question::Folder {
        folder: "/home/user/Desktop".to_owned(),
    };
    assert_eq!(
        written(&folder),
        json!({"kind": "folder", "folder": "/home/user/Desktop"})
    );
    let command = Question::Command {
        findings: Vec::new(),
        script_files: Vec::new(),
        changed_beside: Vec::new(),
        more_changed_beside: 0,
        runs_unshown_code: false,
    };
    assert_eq!(
        written(&command),
        json!({"kind": "command", "findings": [], "script_files": []})
    );
    let noted = Question::Command {
        findings: Vec::new(),
        script_files: Vec::new(),
        changed_beside: vec!["lib/util.py".to_owned()],
        more_changed_beside: 4,
        runs_unshown_code: true,
    };
    assert_eq!(
        written(&noted),
        json!({"kind": "command", "findings": [], "script_files": [],
            "changed_beside": ["lib/util.py"], "more_changed_beside": 4,
            "runs_unshown_code": true})
    );
    let tool_call = Question::ToolCall {
        name: "github__create_issue".to_owned(),
        server: Some(CalledServer {
            name: "github".to_owned(),
            tool: "create_issue".to_owned(),
            host: None,
        }),
        findings: vec![Finding::ToolAsks],
    };
    assert_eq!(
        written(&tool_call),
        json!({"kind": "tool_call", "name": "github__create_issue",
            "server": {"name": "github", "tool": "create_issue"},
            "findings": [{"finding": "tool_asks"}]})
    );
    match command {
        Question::Command { .. }
        | Question::Keys { .. }
        | Question::Hosts { .. }
        | Question::Folder { .. }
        | Question::ToolCall { .. } => {}
    }
}

#[test]
fn review_answers_are_written_under_answer() {
    for (answer, expected) in [
        (ReviewAnswer::Allow, json!({"answer": "allow"})),
        (ReviewAnswer::Deny, json!({"answer": "deny"})),
        (
            ReviewAnswer::None {
                reason: NoAnswerReason::TimedOut,
            },
            json!({"answer": "none", "reason": "timed_out"}),
        ),
        (
            ReviewAnswer::None {
                reason: NoAnswerReason::ModelFailed,
            },
            json!({"answer": "none", "reason": "model_failed"}),
        ),
        (
            ReviewAnswer::None {
                reason: NoAnswerReason::NotAnAnswer,
            },
            json!({"answer": "none", "reason": "not_an_answer"}),
        ),
        (
            ReviewAnswer::None {
                reason: NoAnswerReason::Dropped,
            },
            json!({"answer": "none", "reason": "dropped"}),
        ),
        (
            ReviewAnswer::None {
                reason: NoAnswerReason::QuoteNotFound,
            },
            json!({"answer": "none", "reason": "quote_not_found"}),
        ),
        (
            ReviewAnswer::None {
                reason: NoAnswerReason::QuoteUsedBefore,
            },
            json!({"answer": "none", "reason": "quote_used_before"}),
        ),
    ] {
        match answer {
            ReviewAnswer::Allow
            | ReviewAnswer::Deny
            | ReviewAnswer::None {
                reason:
                    NoAnswerReason::TimedOut
                    | NoAnswerReason::ModelFailed
                    | NoAnswerReason::NotAnAnswer
                    | NoAnswerReason::Dropped
                    | NoAnswerReason::QuoteNotFound
                    | NoAnswerReason::QuoteUsedBefore,
            } => {}
        }
        assert_eq!(written(&answer), expected);
    }
}

#[test]
fn decisions_and_who_decided_have_their_written_names() {
    for (decision, name) in [
        (Decision::Allowed, "allowed"),
        (Decision::Refused, "refused"),
    ] {
        match decision {
            Decision::Allowed | Decision::Refused => {}
        }
        assert_eq!(written(&decision), json!(name));
    }
    for (decided_by, name) in [
        (DecidedBy::Person, "person"),
        (DecidedBy::Editor, "editor"),
        (DecidedBy::Unanswered, "unanswered"),
        (DecidedBy::Reviewer, "reviewer"),
        (DecidedBy::RefuseSetting, "refuse_setting"),
        (DecidedBy::AllowSetting, "allow_setting"),
        (DecidedBy::BypassSetting, "bypass_setting"),
        (DecidedBy::ResumeFlag, "resume_flag"),
        (DecidedBy::Cancel, "cancel"),
    ] {
        match decided_by {
            DecidedBy::Person
            | DecidedBy::Editor
            | DecidedBy::Unanswered
            | DecidedBy::Reviewer
            | DecidedBy::RefuseSetting
            | DecidedBy::AllowSetting
            | DecidedBy::BypassSetting
            | DecidedBy::ResumeFlag
            | DecidedBy::Cancel => {}
        }
        assert_eq!(written(&decided_by), json!(name));
    }
}

#[test]
fn the_checks_that_settle_a_command_have_their_written_names() {
    for (check, name) in [
        (SettledBy::NothingToDecide, "nothing_to_decide"),
        (SettledBy::EarlierAnswer, "earlier_answer"),
        (SettledBy::Question, "question"),
    ] {
        match check {
            SettledBy::NothingToDecide | SettledBy::EarlierAnswer | SettledBy::Question => {}
        }
        assert_eq!(written(&check), json!(name));
    }
}

#[test]
fn what_an_extension_is_and_how_a_hook_ended_have_their_written_names() {
    for (word, name) in [
        (ToolWord::Read, "read"),
        (ToolWord::Ask, "ask"),
        (ToolWord::Free, "free"),
        (ToolWord::Off, "off"),
    ] {
        match word {
            ToolWord::Read | ToolWord::Ask | ToolWord::Free | ToolWord::Off => {}
        }
        assert_eq!(written(&word), json!(name));
        // The policy file is read with the same names.
        assert_eq!(
            serde_json::from_value::<ToolWord>(json!(name)).unwrap(),
            word
        );
    }
    for (when, name) in [
        (HookTime::BeforeCall, "before_call"),
        (HookTime::AfterCall, "after_call"),
    ] {
        match when {
            HookTime::BeforeCall | HookTime::AfterCall => {}
        }
        assert_eq!(written(&when), json!(name));
    }
    for (place, name) in [
        (SkillPlace::Workspace, "workspace"),
        (SkillPlace::Home, "home"),
        (SkillPlace::Halter, "halter"),
    ] {
        match place {
            SkillPlace::Workspace | SkillPlace::Home | SkillPlace::Halter => {}
        }
        assert_eq!(written(&place), json!(name));
    }
    match SearchService::Parallel {
        SearchService::Parallel => {}
    }
    assert_eq!(written(&SearchService::Parallel), json!("parallel"));
    for (ending, expected) in [
        (
            HookEnding::Exited { code: 2 },
            json!({"kind": "exited", "code": 2}),
        ),
        (
            HookEnding::Signalled { signal: 11 },
            json!({"kind": "signalled", "signal": 11}),
        ),
        (HookEnding::TimedOut, json!({"kind": "timed_out"})),
        (HookEnding::Cancelled, json!({"kind": "cancelled"})),
        (
            HookEnding::NotStarted {
                reason: "the file is missing".to_owned(),
            },
            json!({"kind": "not_started", "reason": "the file is missing"}),
        ),
    ] {
        match &ending {
            HookEnding::Exited { .. }
            | HookEnding::Signalled { .. }
            | HookEnding::TimedOut
            | HookEnding::Cancelled
            | HookEnding::NotStarted { .. } => {}
        }
        assert_eq!(written(&ending), expected);
        assert_eq!(
            serde_json::from_value::<HookEnding>(expected).unwrap(),
            ending
        );
    }
}

#[test]
fn a_push_is_written_with_each_fact_that_the_user_is_shown() {
    let finding = Finding::Pushes(Box::new(made_up_push()));
    let written = serde_json::to_value(&finding).unwrap();
    assert_eq!(
        written,
        json!({
            "finding": "pushes", "repository": "acme/shop", "branch": "fix",
            "commit": "2222222222222222222222222222222222222222", "commits": 1,
            "titles": ["Fix the total"], "is_new_branch": true, "is_main_branch": false,
            "ci_files": [".github/workflows/test.yml"],
            "may_hold_keys": [{"place": "a.txt", "what": "a GitHub token"}],
            "not_searched": ["b.bin"], "lfs_pointers": 0,
            "left_out": {"ci_files": 4, "may_hold_keys": 5, "not_searched": 6},
            "erases": {"commits": 1, "titles": ["Add the cart"], "others": ["ana"], "without_author": 1}
        })
    );
    assert_eq!(serde_json::from_value::<Finding>(written).unwrap(), finding);
    let plain = PushFacts {
        erases: None,
        ..made_up_push()
    };
    let written = serde_json::to_value(plain).unwrap();
    assert_eq!(written.get("erases"), None);
}
