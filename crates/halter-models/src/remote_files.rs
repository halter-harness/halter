//! Opens files on a site that sends requests for large ones on to other servers, also part way
//! into a file.

use std::fmt;

use halter_core::model::ModelFailure;
use reqwest::header::{
    ACCEPT_ENCODING, AUTHORIZATION, CONTENT_LENGTH, CONTENT_RANGE, HeaderValue, LOCATION, RANGE,
};
use reqwest::{Response, StatusCode, Url};

use crate::client::{bearer, client_for, is_on_this_machine, transport_failure};
use crate::limited_body::{BodyError, limited_body};
use crate::setup_error::SetupError;

/// The most redirects that are followed to one file. The site sends a request for a large file on
/// to the server that holds it, which is one.
const MOST_REDIRECTS: usize = 5;

/// The files of one site.
///
/// The key goes to the site alone. A redirect to another server is followed without it.
#[derive(Clone)]
pub(crate) struct RemoteFiles {
    client: reqwest::Client,
    root: Url,
    key: Option<HeaderValue>,
}

impl fmt::Debug for RemoteFiles {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RemoteFiles")
            .field("root", &self.root.as_str())
            .field("has_key", &self.key.is_some())
            .finish_non_exhaustive()
    }
}

/// Why a file could not be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileRefusal {
    /// No answer came, or the server is busy. It can work later.
    NotNow,
    /// The files are for accounts that accepted the model's terms.
    NotAllowed,
    /// The answer leads to an address that isn't encrypted, or on and on.
    UnsafeRedirect,
    /// The server's certificate isn't trusted, for this reason.
    Certificate(String),
    /// The answer holds a file of another size, such as a page that a proxy put in its place.
    OtherSize,
    /// The server answered with another status.
    Status(u16),
}

/// The bytes of a file as they come in.
#[derive(Debug)]
pub(crate) struct FileBytes {
    /// Where in the file the first of them belongs.
    pub(crate) from: u64,
    pub(crate) response: Response,
}

impl RemoteFiles {
    /// The files of the site at `root`, for the account of `key` when there is one.
    pub(crate) fn new(root: &str, key: Option<&str>) -> Result<RemoteFiles, SetupError> {
        let root = Url::parse(root).map_err(|_| SetupError::InvalidBaseUrl)?;
        Ok(RemoteFiles {
            client: client_for(&root)?,
            root,
            key: key.map(|key| bearer(key.trim())).transpose()?,
        })
    }

    /// The address of the file at `path` on the site. Each step of it is encoded, so none can lead
    /// elsewhere.
    pub(crate) fn address<'a>(&self, path: impl IntoIterator<Item = &'a str>) -> Url {
        let mut url = self.root.clone();
        url.path_segments_mut()
            .expect("an http address has a path")
            .pop_if_empty()
            .extend(path);
        url
    }

    /// Opens the file at `url`, which has `bytes` bytes in all, from the byte `from` on.
    ///
    /// An answer that doesn't say that the whole file has that size is refused, and so is a part
    /// that isn't all of the rest. A server that can't begin part way gives the whole file, and
    /// `FileBytes` says so.
    /// Dropping the future gives the request up.
    pub(crate) async fn open(
        &self,
        url: Url,
        bytes: u64,
        from: u64,
    ) -> Result<FileBytes, FileRefusal> {
        let response = self.follow(url, from).await?;
        let (first, size) = match response.status() {
            StatusCode::PARTIAL_CONTENT => part_in(&response),
            _ => (0, size_in(&response)),
        };
        if size != Some(bytes) || (first != 0 && first != from) {
            return Err(FileRefusal::OtherSize);
        }
        Ok(FileBytes {
            from: first,
            response,
        })
    }

    /// All of the file at `url`, which is refused as [`FileRefusal::OtherSize`] past `most_bytes`.
    pub(crate) async fn read(&self, url: Url, most_bytes: usize) -> Result<Vec<u8>, FileRefusal> {
        let response = self.follow(url, 0).await?;
        let body = limited_body(response, most_bytes).await;
        body.map_err(|error| match error {
            BodyError::Broken => FileRefusal::NotNow,
            BodyError::TooLarge => FileRefusal::OtherSize,
        })
    }

    /// The answer that has the bytes of `url` from `from` on, or all of them.
    async fn follow(&self, mut url: Url, from: u64) -> Result<Response, FileRefusal> {
        for _ in 0..=MOST_REDIRECTS {
            let response = self.ask(url, from).await?;
            let status = response.status();
            if matches!(status, StatusCode::OK | StatusCode::PARTIAL_CONTENT) {
                return Ok(response);
            }
            if !status.is_redirection() {
                return Err(refusal(status));
            }
            url = self.next(&response).ok_or(FileRefusal::UnsafeRedirect)?;
        }
        Err(FileRefusal::UnsafeRedirect)
    }

    async fn ask(&self, url: Url, from: u64) -> Result<Response, FileRefusal> {
        let is_the_site = url.origin() == self.root.origin();
        // A packed answer would have other bytes than the file.
        let mut request = self.client.get(url).header(ACCEPT_ENCODING, "identity");
        if let Some(key) = self.key.as_ref().filter(|_| is_the_site) {
            request = request.header(AUTHORIZATION, key);
        }
        if from > 0 {
            request = request.header(RANGE, format!("bytes={from}-"));
        }
        let sent = request.send().await;
        sent.map_err(|error| no_answer(transport_failure(&error)))
    }

    /// Where `response` leads, or none when that is no encrypted address.
    fn next(&self, response: &Response) -> Option<Url> {
        let to = response.headers().get(LOCATION)?.to_str().ok()?;
        let to = response.url().join(to).ok()?;
        may_follow(&self.root, &to).then_some(to)
    }
}

/// Whether a file of the site at `root` may come from `to`. Only a stand-in on this machine is itself
/// reached without encryption, and it leads to others there.
fn may_follow(root: &Url, to: &Url) -> bool {
    let is_stand_in = root.scheme() == "http" && to.scheme() == "http" && is_on_this_machine(to);
    to.scheme() == "https" || is_stand_in
}

/// What a request that got no answer means.
fn no_answer(failure: ModelFailure) -> FileRefusal {
    if let ModelFailure::CertificateRejected { message } = failure {
        FileRefusal::Certificate(message)
    } else {
        FileRefusal::NotNow
    }
}

/// How large the file is that `response` holds whole.
fn size_in(response: &Response) -> Option<u64> {
    let size = response.headers().get(CONTENT_LENGTH)?.to_str().ok()?;
    size.parse().ok()
}

/// Where in the file the part that `response` holds begins, and how large the whole file is, by
/// its `Content-Range`. A part that doesn't go on to the end of the file has no size.
fn part_in(response: &Response) -> (u64, Option<u64>) {
    let read = || {
        let range = response.headers().get(CONTENT_RANGE)?.to_str().ok()?;
        let (range, size) = range.strip_prefix("bytes ")?.split_once('/')?;
        let (first, _) = range.split_once('-')?;
        let (first, size) = (first.parse::<u64>().ok()?, size.parse::<u64>().ok()?);
        let goes_to_the_end = first.checked_add(size_in(response)?)? == size;
        goes_to_the_end.then_some((first, size))
    };
    read().map_or((0, None), |(first, size)| (first, Some(size)))
}

fn refusal(status: StatusCode) -> FileRefusal {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => FileRefusal::NotAllowed,
        StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS => FileRefusal::NotNow,
        other if other.is_server_error() => FileRefusal::NotNow,
        other => FileRefusal::Status(other.as_u16()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_never_comes_over_a_connection_without_encryption() {
        let site = Url::parse("https://huggingface.co").unwrap();
        let stand_in = Url::parse("http://127.0.0.1:8000").unwrap();
        for (root, to, may) in [
            (&site, "https://files.example/a", true),
            (&site, "http://huggingface.co/a", false),
            (&site, "http://127.0.0.1/a", false),
            (&stand_in, "http://127.0.0.1:9000/a", true),
            (&stand_in, "http://files.example/a", false),
            (&stand_in, "ftp://127.0.0.1/a", false),
        ] {
            assert_eq!(may_follow(root, &Url::parse(to).unwrap()), may, "{to}");
        }
    }

    #[test]
    fn a_certificate_that_is_not_trusted_is_no_reason_to_wait() {
        let message = "the certificate has expired".to_owned();
        let failure = ModelFailure::CertificateRejected {
            message: message.clone(),
        };
        assert_eq!(no_answer(failure), FileRefusal::Certificate(message));
        assert_eq!(no_answer(ModelFailure::ConnectionLost), FileRefusal::NotNow);
    }
}
