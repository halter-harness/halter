//! Reads an answer's body up to a limit.

use futures_util::StreamExt;
use reqwest::Response;

/// Why a body could not be read whole.
#[derive(Debug)]
pub(crate) enum BodyError {
    /// The connection broke part way.
    Broken,
    /// It is over the limit.
    TooLarge,
}

/// The whole body of `response`, which is refused once it passes `most_bytes`.
pub(crate) async fn limited_body(
    response: Response,
    most_bytes: usize,
) -> Result<Vec<u8>, BodyError> {
    let mut body = Vec::new();
    let mut pieces = response.bytes_stream();
    while let Some(piece) = pieces.next().await {
        let piece = piece.map_err(|_| BodyError::Broken)?;
        if body.len() + piece.len() > most_bytes {
            return Err(BodyError::TooLarge);
        }
        body.extend_from_slice(&piece);
    }
    Ok(body)
}
