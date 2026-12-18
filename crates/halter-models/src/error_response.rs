//! What an HTTP response with an error status says, read the same way for every provider.

use halter_core::model::ModelFailure;
use reqwest::Response;
use serde_json::Value;

use crate::api_key::ApiKey;
use crate::client::{STALL_LIMIT, retry_after_ms};

/// The most bytes of an error body that are read. A real error body is a few hundred bytes.
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;

/// The most characters of a body that is not JSON kept as the failure's message.
const MAX_TEXT_CHARS: usize = 200;

/// A response whose status is not a success, with as much of its body as could be read.
pub(crate) struct ErrorResponse {
    pub(crate) status: u16,
    /// How long the server asked to wait, when it said.
    pub(crate) retry_after_ms: Option<u64>,
    /// The body as JSON, or `Null` when it stalled, broke off or is not JSON, so the status
    /// alone decides and a 529 still reads as overloaded.
    pub(crate) body: Value,
    /// The start of a body that is not JSON, such as a web server's "404 page not found".
    text: String,
}

impl ErrorResponse {
    /// Reads the status, the retry-after header and the body.
    ///
    /// The key is taken out of a body that is not JSON before its start is cut off, since a
    /// cut through the key would leave part of it that no later check can recognise.
    pub(crate) async fn read(response: Response, key: &ApiKey) -> Self {
        let status = response.status().as_u16();
        let retry_after_ms = retry_after_ms(response.headers());
        let bytes = read_body(response).await;
        let (body, text) = if let Ok(body) = serde_json::from_slice::<Value>(&bytes) {
            (body, String::new())
        } else {
            let text = key.hide(String::from_utf8_lossy(&bytes).trim().to_owned());
            (Value::Null, text.chars().take(MAX_TEXT_CHARS).collect())
        };
        Self {
            status,
            retry_after_ms,
            body,
            text,
        }
    }

    /// Gives a 404 with no message of its own the body's text, which tells a wrong base URL,
    /// whose server answers with a page of its own, from a model the provider does not know.
    pub(crate) fn explain(&self, failure: ModelFailure) -> ModelFailure {
        if let ModelFailure::ModelNotFound { message } = &failure
            && message.is_empty()
        {
            return ModelFailure::ModelNotFound {
                message: self.text.clone(),
            };
        }
        failure
    }
}

/// As much of the body as arrives in one piece of at most 64 KiB, waiting no longer than the
/// stall limit for each chunk.
async fn read_body(mut response: Response) -> Vec<u8> {
    let mut body = Vec::new();
    while body.len() < MAX_ERROR_BODY_BYTES {
        match tokio::time::timeout(STALL_LIMIT, response.chunk()).await {
            Ok(Ok(Some(chunk))) => body.extend_from_slice(&chunk),
            Ok(Ok(None)) => break,
            // A body that breaks off or stalls part way is not JSON, so nothing of it is kept.
            Ok(Err(_)) | Err(_) => return Vec::new(),
        }
    }
    body
}

/// The failure an HTTP status means when the error body names nothing more precise.
///
/// A 400 or a 422 is a bad request here. Each adapter first checks its provider's wording for a prompt
/// that is too long, which arrives as a 400 too. Any status with no case of its own, such as a
/// redirect, 408 or 409, is an unexpected status, so it is never taken for a request Halter
/// built wrong.
pub(crate) fn failure_for_status(
    status: u16,
    message: String,
    retry_after_ms: Option<u64>,
) -> ModelFailure {
    match status {
        429 => ModelFailure::RateLimited { retry_after_ms },
        402 => ModelFailure::QuotaExhausted,
        503 | 529 => ModelFailure::Overloaded,
        401 | 403 => ModelFailure::AuthFailed,
        404 => ModelFailure::ModelNotFound { message },
        // A request over a server's size limit holds far more than any context window, so a
        // retry cannot pass either way, and shortening the history is the fix for both.
        413 => ModelFailure::ContextTooLong,
        // Servers such as vLLM answer 422 when the request body fails their checks.
        400 | 422 => ModelFailure::BadRequest { message },
        500..=599 => ModelFailure::ServerError,
        other => ModelFailure::UnexpectedStatus {
            status: other,
            message,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures_util::stream::{self, StreamExt};
    use reqwest::Body;

    use super::*;

    /// A response with this status and a retry-after of 5 seconds, whose body sends `start` and
    /// then nothing more, without ending.
    fn stalling(status: u16, start: &'static str) -> Response {
        let body = stream::iter([Ok::<_, std::io::Error>(start)]).chain(stream::pending());
        let response = http::Response::builder()
            .status(status)
            .header("retry-after", "5")
            .body(Body::wrap_stream(body))
            .expect("the parts make a valid response");
        Response::from(response)
    }

    // No socket is involved, so the paused clock can only jump once the body has stalled.
    #[tokio::test(start_paused = true)]
    async fn a_body_that_stalls_part_way_still_gives_its_status_and_retry_after() {
        let started = tokio::time::Instant::now();

        let error =
            ErrorResponse::read(stalling(429, "{\"type\":\"error\","), &ApiKey::new("")).await;

        assert_eq!(error.status, 429);
        assert_eq!(error.retry_after_ms, Some(5000));
        assert_eq!(error.body, Value::Null);
        assert_eq!(error.text, "");
        assert_eq!(started.elapsed(), Duration::from_secs(300));
    }

    #[test]
    fn each_status_maps_to_its_failure() {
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
                    message: "bad".to_owned(),
                },
            ),
            (413, ModelFailure::ContextTooLong),
            (500, ModelFailure::ServerError),
            (502, ModelFailure::ServerError),
            (504, ModelFailure::ServerError),
            (599, ModelFailure::ServerError),
            (
                400,
                ModelFailure::BadRequest {
                    message: "bad".to_owned(),
                },
            ),
            (
                307,
                ModelFailure::UnexpectedStatus {
                    status: 307,
                    message: "bad".to_owned(),
                },
            ),
            (
                408,
                ModelFailure::UnexpectedStatus {
                    status: 408,
                    message: "bad".to_owned(),
                },
            ),
            (
                409,
                ModelFailure::UnexpectedStatus {
                    status: 409,
                    message: "bad".to_owned(),
                },
            ),
            (
                422,
                ModelFailure::BadRequest {
                    message: "bad".to_owned(),
                },
            ),
        ] {
            assert_eq!(
                failure_for_status(status, "bad".to_owned(), Some(1000)),
                failure,
                "{status}"
            );
        }
    }
}
