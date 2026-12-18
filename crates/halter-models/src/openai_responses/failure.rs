//! Turns a Responses server's errors into Halter's failures.
//!
//! An error body and an error inside the stream both carry a `code` and a `message`. A few
//! codes say more than the HTTP status does, such as a 429 for an empty account, and an error
//! inside the stream has no status at all, so the code is read first.

use halter_core::model::ModelFailure;
use reqwest::Response;
use serde_json::Value;

use crate::api_key::ApiKey;
use crate::error_response::{ErrorResponse, failure_for_status};

/// The wording OpenAI and DeepSeek use for a prompt longer than the context window, for a host
/// that sends it without the code.
const CONTEXT_TOO_LONG_WORDING: &str = "maximum context length";

/// The failure for a response whose status is not a success. A known code or wording decides,
/// and the status decides the rest.
pub(super) async fn from_response(response: Response, key: &ApiKey) -> ModelFailure {
    let error = ErrorResponse::read(response, key).await;
    let details = &error.body["error"];
    let code = details["code"].as_str();
    let message = details["message"].as_str().unwrap_or_default();
    let failure = from_code(code, message, error.retry_after_ms).unwrap_or_else(|| {
        failure_for_status(error.status, with_code(code, message), error.retry_after_ms)
    });
    error.explain(failure)
}

/// The failure for an error inside a stream that started well: an `error` event, or the error
/// of a response that failed. A code with no case of its own, such as `invalid_prompt`, means
/// the host refused this request, so the same request would fail again.
pub(super) fn from_error(error: &Value) -> ModelFailure {
    let code = error["code"].as_str();
    let message = error["message"].as_str().unwrap_or_default();
    from_code(code, message, None).unwrap_or_else(|| ModelFailure::BadRequest {
        message: with_code(code, message),
    })
}

/// The failure a code or the message's wording names, when it names one.
fn from_code(
    code: Option<&str>,
    message: &str,
    retry_after_ms: Option<u64>,
) -> Option<ModelFailure> {
    match code {
        Some("insufficient_quota") => Some(ModelFailure::QuotaExhausted),
        Some("rate_limit_exceeded") => Some(ModelFailure::RateLimited { retry_after_ms }),
        Some("context_length_exceeded") => Some(ModelFailure::ContextTooLong),
        Some("model_not_found") => Some(ModelFailure::ModelNotFound {
            message: message.to_owned(),
        }),
        Some("server_error") => Some(ModelFailure::ServerError),
        _ if message.contains(CONTEXT_TOO_LONG_WORDING) => Some(ModelFailure::ContextTooLong),
        _ => None,
    }
}

/// The message with the code in front, so a failure the code does not name still shows it.
fn with_code(code: Option<&str>, message: &str) -> String {
    match code {
        Some(code) => format!("{code}: {message}"),
        None => message.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn error(code: &str, message: &str) -> Value {
        json!({"code": code, "message": message})
    }

    #[test]
    fn each_known_code_in_the_stream_is_its_failure() {
        for (code, failure) in [
            ("insufficient_quota", ModelFailure::QuotaExhausted),
            (
                "rate_limit_exceeded",
                ModelFailure::RateLimited {
                    retry_after_ms: None,
                },
            ),
            ("context_length_exceeded", ModelFailure::ContextTooLong),
            (
                "model_not_found",
                ModelFailure::ModelNotFound {
                    message: "x".to_owned(),
                },
            ),
            ("server_error", ModelFailure::ServerError),
        ] {
            assert_eq!(from_error(&error(code, "x")), failure, "{code}");
        }
    }

    #[test]
    fn another_code_in_the_stream_is_a_bad_request_that_names_it() {
        assert_eq!(
            from_error(&error("invalid_prompt", "Not allowed.")),
            ModelFailure::BadRequest {
                message: "invalid_prompt: Not allowed.".to_owned()
            }
        );
        assert_eq!(
            from_error(&json!({"message": "Something broke."})),
            ModelFailure::BadRequest {
                message: "Something broke.".to_owned()
            }
        );
    }

    #[test]
    fn a_prompt_over_the_window_is_context_too_long_by_its_wording() {
        let message = "This model's maximum context length is 131072 tokens.";
        assert_eq!(
            from_error(&json!({"message": message})),
            ModelFailure::ContextTooLong
        );
        assert_eq!(
            from_error(&error("invalid_request_error", message)),
            ModelFailure::ContextTooLong
        );
    }
}
