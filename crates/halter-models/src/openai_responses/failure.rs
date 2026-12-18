//! Turns a Responses server's errors into Halter's failures.

use halter_core::model::ModelFailure;
use reqwest::Response;
use serde_json::Value;

use crate::error_response::{ErrorResponse, failure_for_status};

/// The failure for a response whose status is not a success. The status decides, and the
/// server's message is kept.
pub(super) async fn from_response(response: Response) -> ModelFailure {
    let error = ErrorResponse::read(response).await;
    let message = error.body["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    error.explain(failure_for_status(
        error.status,
        message,
        error.retry_after_ms,
    ))
}

/// The failure for an error inside a stream that started well: an `error` event, or the error
/// of a response that failed. It has no status, so its code and message are all there is.
pub(super) fn from_error(error: &Value) -> ModelFailure {
    let code = error["code"].as_str().unwrap_or("none given");
    let message = error["message"].as_str().unwrap_or_default();
    ModelFailure::BadReply {
        message: format!("the response failed with code {code}: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_error_in_the_stream_names_its_code_and_message() {
        assert_eq!(
            from_error(&json!({"code": "invalid_prompt", "message": "Not allowed."})),
            ModelFailure::BadReply {
                message: "the response failed with code invalid_prompt: Not allowed.".to_owned()
            }
        );
        assert_eq!(
            from_error(&Value::Null),
            ModelFailure::BadReply {
                message: "the response failed with code none given: ".to_owned()
            }
        );
    }
}
