//! Turns a chat completions server's errors into Halter's failures.
//!
//! Servers agree on little beyond the HTTP status. OpenAI and DeepSeek send
//! `{"error": {"message", "type", "code"}}`, some local servers put those fields at the top
//! level or send the error as a bare string, and OpenRouter puts the HTTP status in `code`, also
//! for an error inside a stream that started with 200. So a few known names and wordings are
//! read first and the status decides the rest.

use halter_core::model::ModelFailure;
use reqwest::Response;
use serde_json::Value;

use crate::api_key::ApiKey;
use crate::error_response::{ErrorResponse, failure_for_status};

/// The failure for a response whose status is not a success.
pub(super) async fn from_response(response: Response, key: &ApiKey) -> ModelFailure {
    let error = ErrorResponse::read(response, key).await;
    error.explain(from_error(
        Some(error.status),
        &error.body,
        error.retry_after_ms,
    ))
}

/// The wordings servers use for a prompt longer than the context window, often with no code of
/// their own. Matching them is the one way to tell that case from a bug in the request.
const CONTEXT_TOO_LONG_WORDINGS: [&str; 3] = [
    // OpenAI, DeepSeek and vLLM.
    "maximum context length",
    // Gemini's OpenAI-style endpoint.
    "exceeds the maximum number of tokens",
    // llama.cpp's server.
    "exceeds the available context size",
];

/// The failure for an error object, from a response body or from a chunk of a stream.
pub(super) fn from_error(
    status: Option<u16>,
    body: &Value,
    retry_after_ms: Option<u64>,
) -> ModelFailure {
    let error = if body["error"].is_object() {
        &body["error"]
    } else {
        body
    };
    // Some servers send the error as a bare string, and some web frameworks put it in `detail`.
    let message = body["error"]
        .as_str()
        .or_else(|| error["message"].as_str())
        .or_else(|| error["detail"].as_str())
        .unwrap_or_default()
        .to_owned();
    if let Some(failure) = from_name(error["code"].as_str(), &message, retry_after_ms)
        .or_else(|| from_name(error["type"].as_str(), &message, retry_after_ms))
    {
        return failure;
    }
    if CONTEXT_TOO_LONG_WORDINGS
        .iter()
        .any(|wording| message.contains(wording))
    {
        return ModelFailure::ContextTooLong;
    }
    // A code too large for a u16 is no HTTP status, so it counts as none.
    let numeric_code = error["code"]
        .as_u64()
        .and_then(|code| u16::try_from(code).ok());
    match status.or(numeric_code) {
        Some(status) => failure_for_status(status, message, retry_after_ms),
        None => ModelFailure::BadReply {
            message: format!("the stream sent an error with no status: {message}"),
        },
    }
}

/// The failure an error's code or type names, for the names that say more than a status does.
/// An error inside a stream has no status, so for it the name is often all there is.
fn from_name(
    name: Option<&str>,
    message: &str,
    retry_after_ms: Option<u64>,
) -> Option<ModelFailure> {
    match name? {
        "insufficient_quota" => Some(ModelFailure::QuotaExhausted),
        "rate_limit_exceeded" => Some(ModelFailure::RateLimited { retry_after_ms }),
        "context_length_exceeded" | "exceed_context_size_error" => {
            Some(ModelFailure::ContextTooLong)
        }
        "model_not_found" => Some(ModelFailure::ModelNotFound {
            message: message.to_owned(),
        }),
        "invalid_api_key" => Some(ModelFailure::AuthFailed),
        "server_error" => Some(ModelFailure::ServerError),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn error_body(code: &str, message: &str) -> Value {
        json!({"error": {"message": message, "type": "example_error", "code": code}})
    }

    #[test]
    fn a_known_code_decides_whatever_the_status() {
        for (code, failure) in [
            ("insufficient_quota", ModelFailure::QuotaExhausted),
            (
                "rate_limit_exceeded",
                ModelFailure::RateLimited {
                    retry_after_ms: Some(3000),
                },
            ),
            ("context_length_exceeded", ModelFailure::ContextTooLong),
            (
                "model_not_found",
                ModelFailure::ModelNotFound {
                    message: "x".to_owned(),
                },
            ),
            ("invalid_api_key", ModelFailure::AuthFailed),
            ("server_error", ModelFailure::ServerError),
        ] {
            for status in [None, Some(400), Some(429)] {
                assert_eq!(
                    from_error(status, &error_body(code, "x"), Some(3000)),
                    failure,
                    "{code} with {status:?}"
                );
            }
        }
    }

    #[test]
    fn a_prompt_over_the_context_window_is_context_too_long_by_its_wording() {
        for message in [
            "This model's maximum context length is 131072 tokens. However, you requested 140000 tokens.",
            "The input token count (1048577) exceeds the maximum number of tokens allowed (1048576).",
            "the request exceeds the available context size, try increasing it",
        ] {
            let body = json!({"error": {"message": message, "type": "invalid_request_error"}});
            assert_eq!(
                from_error(Some(400), &body, None),
                ModelFailure::ContextTooLong,
                "{message}"
            );
        }
    }

    #[test]
    fn a_known_type_decides_when_the_code_says_nothing() {
        let server = json!({"error": {"message": "x", "type": "server_error", "code": null}});
        assert_eq!(from_error(None, &server, None), ModelFailure::ServerError);

        let too_long =
            json!({"error": {"code": 400, "message": "x", "type": "exceed_context_size_error"}});
        assert_eq!(
            from_error(Some(400), &too_long, None),
            ModelFailure::ContextTooLong
        );
    }

    #[test]
    fn an_error_given_as_a_bare_string_keeps_its_text() {
        let body = json!({"error": "model 'example' not found, try pulling it first"});
        assert_eq!(
            from_error(Some(400), &body, None),
            ModelFailure::BadRequest {
                message: "model 'example' not found, try pulling it first".to_owned()
            }
        );
    }

    #[test]
    fn an_unknown_code_goes_by_the_status_with_the_message_kept() {
        let body = error_body("invalid_parameter", "tools[0].function.name is invalid");
        assert_eq!(
            from_error(Some(422), &body, None),
            ModelFailure::BadRequest {
                message: "tools[0].function.name is invalid".to_owned()
            }
        );
        assert_eq!(
            from_error(Some(402), &body, None),
            ModelFailure::QuotaExhausted
        );
    }

    #[test]
    fn fields_at_the_top_level_are_read_too() {
        let body = json!({"object": "error", "message": "bad schema", "type": "BadRequestError", "code": 400});
        assert_eq!(
            from_error(Some(400), &body, None),
            ModelFailure::BadRequest {
                message: "bad schema".to_owned()
            }
        );
    }

    #[test]
    fn an_error_inside_a_stream_goes_by_the_status_in_its_code() {
        let body = json!({"error": {"code": 502, "message": "upstream went away"}});
        assert_eq!(from_error(None, &body, None), ModelFailure::ServerError);

        let without = json!({"error": {"message": "something broke"}});
        assert_eq!(
            from_error(None, &without, None),
            ModelFailure::BadReply {
                message: "the stream sent an error with no status: something broke".to_owned()
            }
        );
    }
}
