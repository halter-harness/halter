//! Opens the files of a repository on Hugging Face, also part way into one.

use std::fmt;

use halter_core::server_url::ServerUrl;
use reqwest::header::{
    ACCEPT_ENCODING, AUTHORIZATION, CONTENT_RANGE, HeaderValue, LOCATION, RANGE,
};
use reqwest::{Response, StatusCode, Url};

use super::SITE;
use crate::client::{bearer, client_for};
use crate::setup_error::SetupError;

/// The most redirects that are followed to one file. The site sends a request for a large file on
/// to the server that holds it, which is one.
const MOST_REDIRECTS: usize = 5;

/// The files of the models on Hugging Face.
///
/// The key goes to the site alone. A redirect to another server is followed without it.
#[derive(Clone)]
pub struct HubFiles {
    client: reqwest::Client,
    root: Url,
    key: Option<HeaderValue>,
}

impl fmt::Debug for HubFiles {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HubFiles")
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

impl HubFiles {
    /// The files of the site itself, for the account of `key` when there is one.
    pub fn new(key: Option<&str>) -> Result<HubFiles, SetupError> {
        HubFiles::with_root(SITE, key)
    }

    /// The files of a server at `address` that answers as the site does.
    pub fn at(address: &ServerUrl, key: Option<&str>) -> Result<HubFiles, SetupError> {
        HubFiles::with_root(address.as_str(), key)
    }

    fn with_root(root: &str, key: Option<&str>) -> Result<HubFiles, SetupError> {
        let root = Url::parse(root).map_err(|_| SetupError::InvalidBaseUrl)?;
        Ok(HubFiles {
            client: client_for(&root)?,
            root,
            key: key.map(|key| bearer(key.trim())).transpose()?,
        })
    }

    /// Opens the file at `path` in the version `commit` of the model `id`, from the byte `from` on.
    ///
    /// A server that can't begin part way gives the whole file, and `FileBytes` says so.
    /// Dropping the future gives the request up.
    pub(crate) async fn open(
        &self,
        id: &str,
        commit: &str,
        path: &str,
        from: u64,
    ) -> Result<FileBytes, FileRefusal> {
        let mut url = self.address(id, commit, path);
        for _ in 0..=MOST_REDIRECTS {
            let response = self.ask(url, from).await?;
            let status = response.status();
            if status == StatusCode::OK {
                return Ok(FileBytes { from: 0, response });
            }
            if status == StatusCode::PARTIAL_CONTENT {
                return match first_byte(&response) {
                    Some(first) if first == from => Ok(FileBytes { from, response }),
                    Some(_) | None => Err(FileRefusal::Status(status.as_u16())),
                };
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
        request.send().await.map_err(|_| FileRefusal::NotNow)
    }

    /// The address of the file. Each step of it is encoded, so none can lead elsewhere.
    fn address(&self, id: &str, commit: &str, path: &str) -> Url {
        let mut url = self.root.clone();
        url.path_segments_mut()
            .expect("an http address has a path")
            .pop_if_empty()
            .extend(id.split('/'))
            .extend(["resolve", commit])
            .extend(path.split('/'));
        url
    }

    /// Where `response` leads, or none when that is no encrypted address.
    fn next(&self, response: &Response) -> Option<Url> {
        let to = response.headers().get(LOCATION)?.to_str().ok()?;
        let to = response.url().join(to).ok()?;
        // Only a stand-in on this machine is itself reached without encryption.
        let is_allowed = to.scheme() == "https" || to.scheme() == self.root.scheme();
        is_allowed.then_some(to)
    }
}

/// Where in the file the part that `response` holds begins, by its `Content-Range`.
fn first_byte(response: &Response) -> Option<u64> {
    let range = response.headers().get(CONTENT_RANGE)?.to_str().ok()?;
    let (first, _) = range.strip_prefix("bytes ")?.split_once('-')?;
    first.parse().ok()
}

fn refusal(status: StatusCode) -> FileRefusal {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => FileRefusal::NotAllowed,
        StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS => FileRefusal::NotNow,
        other if other.is_server_error() => FileRefusal::NotNow,
        other => FileRefusal::Status(other.as_u16()),
    }
}
