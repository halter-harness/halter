//! Opens the files of a repository on Hugging Face, also part way into one.

use std::fmt;

use halter_core::model::ModelFailure;
use halter_core::server_url::ServerUrl;
use reqwest::header::{
    ACCEPT_ENCODING, AUTHORIZATION, CONTENT_LENGTH, CONTENT_RANGE, HeaderValue, LOCATION, RANGE,
};
use reqwest::{Response, StatusCode, Url};

use super::{RepositoryFile, SITE};
use crate::client::{bearer, client_for, is_on_this_machine, transport_failure};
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

    /// Opens `file` in the version `commit` of the model `id`, from the byte `from` on.
    ///
    /// An answer that doesn't say that the whole file has the listed size is refused, and so is a part
    /// that isn't all of the rest. A server that can't begin part way gives the whole file, and
    /// `FileBytes` says so.
    /// Dropping the future gives the request up.
    pub(crate) async fn open(
        &self,
        id: &str,
        commit: &str,
        file: &RepositoryFile,
        from: u64,
    ) -> Result<FileBytes, FileRefusal> {
        let mut url = self.address(id, commit, &file.path);
        for _ in 0..=MOST_REDIRECTS {
            let response = self.ask(url, from).await?;
            let status = response.status();
            let part = match status {
                StatusCode::OK => Some((0, size_in(&response))),
                StatusCode::PARTIAL_CONTENT => Some(part_in(&response)),
                _ => None,
            };
            if let Some((first, size)) = part {
                return match size {
                    Some(size) if size == file.bytes && (first == 0 || first == from) => {
                        Ok(FileBytes {
                            from: first,
                            response,
                        })
                    }
                    Some(_) | None => Err(FileRefusal::OtherSize),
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
        let sent = request.send().await;
        sent.map_err(|error| no_answer(transport_failure(&error)))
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
        let site = Url::parse(SITE).unwrap();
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
