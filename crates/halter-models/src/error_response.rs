//! What an HTTP response with an error status says, read the same way for every provider.

use halter_core::model::ModelFailure;
use reqwest::Response;
use serde_json::Value;

use crate::client::{STALL_LIMIT, retry_after_ms};

/// The most bytes of an error body that are read. A real error body is a few hundred bytes.
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;

/// A response whose status is not a success, with as much of its body as could be read.
pub(crate) struct ErrorResponse {
    pub(crate) status: u16,
    /// How long the server asked to wait, when it said.
    pub(crate) retry_after_ms: Option<u64>,
    /// The body as JSON, or `Null` when it stalled, broke off or is not JSON, so the status
    /// alone decides and a 529 still reads as overloaded.
    pub(crate) body: Value,
}

impl ErrorResponse {
    /// Reads the status, the retry-after header and the body.
    pub(crate) async fn read(response: Response) -> Self {
        let status = response.status().as_u16();
        let retry_after_ms = retry_after_ms(response.headers());
        let body = read_body(response).await;
        Self {
            status,
            retry_after_ms,
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
        }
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
/// A 400 is a bad request here. Each adapter first checks its provider's wording for a prompt
/// that is too long, which arrives as a 400 too.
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
        404 => ModelFailure::ModelNotFound,
        // A request over a server's size limit holds far more than any context window, so a
        // retry cannot pass either way, and shortening the history is the fix for both.
        413 => ModelFailure::ContextTooLong,
        400 => ModelFailure::BadRequest { message },
        500..=599 => ModelFailure::ServerError,
        other => ModelFailure::BadRequest {
            message: format!("HTTP status {other}: {message}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            (404, ModelFailure::ModelNotFound),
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
                409,
                ModelFailure::BadRequest {
                    message: "HTTP status 409: bad".to_owned(),
                },
            ),
            (
                422,
                ModelFailure::BadRequest {
                    message: "HTTP status 422: bad".to_owned(),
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
