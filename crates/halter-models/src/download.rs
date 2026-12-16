//! Downloads a small text file, such as models.dev's list of a provider's prices.

use std::time::Duration;

use futures_util::StreamExt;

use crate::client::http_client;

/// Why a download gave no text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DownloadError {
    /// The HTTP client could not be built.
    #[error("cannot set up the download: {0}")]
    Setup(String),
    /// The server could not be reached, or the connection broke part way.
    #[error("the server could not be reached")]
    Unreachable,
    /// The whole download took longer than it was allowed.
    #[error("the download took too long")]
    TimedOut,
    /// The server answered with a status other than 200.
    #[error("the server answered with status {0}")]
    Status(u16),
    /// The body grew past the most bytes allowed.
    #[error("the file is larger than expected")]
    TooLarge,
    /// The body is not UTF-8 text.
    #[error("the file is not text")]
    NotText,
}

/// Downloads `url` as text, waiting no longer than `wait` in all, and refusing a body over
/// `most_bytes`. Redirects are not followed. Dropping the future stops the download.
pub async fn download_text(
    url: &str,
    wait: Duration,
    most_bytes: usize,
) -> Result<String, DownloadError> {
    let client = http_client().map_err(|error| DownloadError::Setup(error.to_string()))?;
    let download = async {
        let response = client
            .get(url)
            .send()
            .await
            .map_err(|_| DownloadError::Unreachable)?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(DownloadError::Status(response.status().as_u16()));
        }
        let mut body = Vec::new();
        let mut pieces = response.bytes_stream();
        while let Some(piece) = pieces.next().await {
            let piece = piece.map_err(|_| DownloadError::Unreachable)?;
            if body.len() + piece.len() > most_bytes {
                return Err(DownloadError::TooLarge);
            }
            body.extend_from_slice(&piece);
        }
        String::from_utf8(body).map_err(|_| DownloadError::NotText)
    };
    tokio::time::timeout(wait, download)
        .await
        .unwrap_or(Err(DownloadError::TimedOut))
}
