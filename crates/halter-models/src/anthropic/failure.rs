//! Turns the Messages API's errors into Halter's failures.
//!
//! An error can arrive as an HTTP status with a JSON body, or inside a stream that already
//! started with 200. Both carry the same error object, so both go through `from_error`, which
//! reads the error's type first and the HTTP status second.

use halter_core::model::ModelFailure;
use reqwest::Response;
use serde_json::Value;

use crate::api_key::ApiKey;
use crate::error_response::{ErrorResponse, failure_for_status};

/// The error codes that mean a spending limit is used up. The API sends them with a 429, which
/// would otherwise read as a rate limit and be retried for nothing.
const SPEND_LIMIT_CODES: [&str; 3] = [
    "enforced_spend_limit_reached",
    "contract_spend_limit_reached",
    "linked_organization_spend_limit_reached",
];

/// The failure for a response whose status is not a success.
pub(super) async fn from_response(response: Response, key: &ApiKey) -> ModelFailure {
    let error = ErrorResponse::read(response, key).await;
    error.explain(from_error(
        Some(error.status),
        &error.body,
        error.retry_after_ms,
    ))
}

/// The failure for an error object, from a response body or from an `error` event in a stream.
pub(super) fn from_error(
    status: Option<u16>,
    body: &Value,
    retry_after_ms: Option<u64>,
) -> ModelFailure {
    let error = &body["error"];
    let kind = error["type"].as_str().unwrap_or_default();
    let code = error["details"]["error_code"].as_str().unwrap_or_default();
    let message = error["message"].as_str().unwrap_or_default().to_owned();
    match kind {
        "rate_limit_error" if SPEND_LIMIT_CODES.contains(&code) => ModelFailure::QuotaExhausted,
        "rate_limit_error" => ModelFailure::RateLimited { retry_after_ms },
        "billing_error" => ModelFailure::QuotaExhausted,
        "overloaded_error" => ModelFailure::Overloaded,
        "api_error" | "timeout_error" => ModelFailure::ServerError,
        "authentication_error" | "permission_error" => ModelFailure::AuthFailed,
        "not_found_error" => ModelFailure::ModelNotFound { message },
        // Read as the 413 it comes with, for the reason given there.
        "request_too_large" => ModelFailure::ContextTooLong,
        "invalid_request_error" => invalid_request(message),
        _ => from_status(status, kind, message, retry_after_ms),
    }
}

fn invalid_request(message: String) -> ModelFailure {
    // The API gives a prompt longer than the context window no error code of its own, only this
    // wording in a 400. Matching it is the one way to tell it from a bug in the request.
    if message.contains("prompt is too long") {
        ModelFailure::ContextTooLong
    } else {
        ModelFailure::BadRequest { message }
    }
}

/// The failure for an error whose type is missing or new, going by the HTTP status alone.
fn from_status(
    status: Option<u16>,
    kind: &str,
    message: String,
    retry_after_ms: Option<u64>,
) -> ModelFailure {
    match status {
        Some(400) => invalid_request(message),
        Some(status) => failure_for_status(status, message, retry_after_ms),
        // An error event in a stream with a type this adapter does not know.
        None => ModelFailure::BadReply {
            message: format!("the stream sent an error of unknown type {kind:?}: {message}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn error_body(kind: &str, message: &str) -> Value {
        json!({"type": "error", "error": {"type": kind, "message": message}})
    }

    #[test]
    fn each_error_type_maps_to_its_failure_whatever_the_status() {
        for (kind, failure) in [
            (
                "rate_limit_error",
                ModelFailure::RateLimited {
                    retry_after_ms: Some(2000),
                },
            ),
            ("billing_error", ModelFailure::QuotaExhausted),
            ("overloaded_error", ModelFailure::Overloaded),
            ("api_error", ModelFailure::ServerError),
            ("timeout_error", ModelFailure::ServerError),
            ("authentication_error", ModelFailure::AuthFailed),
            ("permission_error", ModelFailure::AuthFailed),
            (
                "not_found_error",
                ModelFailure::ModelNotFound {
                    message: "x".to_owned(),
                },
            ),
            ("request_too_large", ModelFailure::ContextTooLong),
        ] {
            for status in [None, Some(200), Some(500)] {
                assert_eq!(
                    from_error(status, &error_body(kind, "x"), Some(2000)),
                    failure,
                    "{kind} with {status:?}"
                );
            }
        }
    }

    #[test]
    fn a_spend_limit_on_a_429_is_an_exhausted_quota_not_a_rate_limit() {
        for code in SPEND_LIMIT_CODES {
            let body = json!({"type": "error", "error": {
                "type": "rate_limit_error", "message": "x", "details": {"error_code": code},
            }});
            assert_eq!(
                from_error(Some(429), &body, None),
                ModelFailure::QuotaExhausted
            );
        }
    }

    #[test]
    fn a_prompt_too_long_is_context_too_long_and_another_invalid_request_is_a_bad_request() {
        let long = error_body(
            "invalid_request_error",
            "prompt is too long: 1048577 tokens > 1048576 maximum",
        );
        assert_eq!(
            from_error(Some(400), &long, None),
            ModelFailure::ContextTooLong
        );

        let other = error_body("invalid_request_error", "messages: roles must alternate");
        assert_eq!(
            from_error(Some(400), &other, None),
            ModelFailure::BadRequest {
                message: "messages: roles must alternate".to_owned()
            }
        );
    }

    #[test]
    fn an_invalid_request_inside_a_stream_is_a_bad_request() {
        let body = error_body("invalid_request_error", "tools.0: bad schema");
        assert_eq!(
            from_error(None, &body, None),
            ModelFailure::BadRequest {
                message: "tools.0: bad schema".to_owned()
            }
        );
    }

    #[test]
    fn without_a_known_type_the_status_decides() {
        for (status, failure) in [
            (
                429,
                ModelFailure::RateLimited {
                    retry_after_ms: Some(1000),
                },
            ),
            (402, ModelFailure::QuotaExhausted),
            (503, ModelFailure::Overloaded),
            (529, ModelFailure::Overloaded),
            (401, ModelFailure::AuthFailed),
            (403, ModelFailure::AuthFailed),
            (
                404,
                ModelFailure::ModelNotFound {
                    message: String::new(),
                },
            ),
            (413, ModelFailure::ContextTooLong),
            (500, ModelFailure::ServerError),
            (502, ModelFailure::ServerError),
            (504, ModelFailure::ServerError),
            (
                400,
                ModelFailure::BadRequest {
                    message: String::new(),
                },
            ),
            (
                409,
                ModelFailure::UnexpectedStatus {
                    status: 409,
                    message: String::new(),
                },
            ),
        ] {
            assert_eq!(
                from_error(Some(status), &Value::Null, Some(1000)),
                failure,
                "{status}"
            );
        }
    }

    #[test]
    fn an_unknown_error_type_in_a_stream_is_a_bad_reply_that_names_it() {
        let body = error_body("brand_new_error", "something");
        assert_eq!(
            from_error(None, &body, None),
            ModelFailure::BadReply {
                message: "the stream sent an error of unknown type \"brand_new_error\": something"
                    .to_owned()
            }
        );
    }
}
