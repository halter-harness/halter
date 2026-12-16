//! Pins the names every enum in the record is written with.
//!
//! Clients and the Python tools match on these names, so a rename is a change to the record
//! format. Each list names every variant, so a new one fails to compile until it is added here.

use halter_core::event::{EndReason, ToolStatus};
use halter_core::model::{Block, Effort, ModelFailure, Provider, StopReason};
use serde::Serialize;
use serde_json::{Value, json};

fn written<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("the record's types hold only plain JSON values")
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
    ] {
        // A match with no catch-all arm, so a new status does not compile until it is listed.
        match status {
            ToolStatus::Completed
            | ToolStatus::Failed
            | ToolStatus::TimedOut
            | ToolStatus::Cancelled
            | ToolStatus::NotRun
            | ToolStatus::Rejected
            | ToolStatus::Unknown => {}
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
        (EndReason::ContextFull, "context_full"),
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
            | EndReason::ContextFull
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
    ] {
        match provider {
            Provider::Anthropic | Provider::OpenaiCompatible => {}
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
