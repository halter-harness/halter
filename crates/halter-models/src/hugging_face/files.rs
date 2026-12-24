//! The files of a repository on Hugging Face.

use std::time::Duration;

use halter_core::server_url::ServerUrl;
use reqwest::Url;

use super::{HubError, ModelPage, RepositoryFile, SITE};
use crate::model_file::{MOST_HEADER_BYTES, ModelFile, ModelFileError, read_model_file};
use crate::remote_files::{FileBytes, FileRefusal, RemoteFiles};
use crate::setup_error::SetupError;

/// How much of a file is read before its header is looked at. Most headers are a few megabytes, for
/// the list of words that a model knows.
const FIRST_READ: usize = 1024 * 1024;

/// The most that is read of a file that holds settings.
const MOST_SMALL_BYTES: usize = 8 * 1024 * 1024;

/// Why the header of a file on Hugging Face could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HeaderError {
    /// The site didn't give the file.
    #[error(transparent)]
    Site(#[from] HubError),
    /// The file is one that Halter doesn't run.
    #[error(transparent)]
    File(#[from] ModelFileError),
}

/// The files of the models on Hugging Face.
///
/// The key goes to the site alone. A redirect to another server is followed without it.
#[derive(Debug, Clone)]
pub struct HubFiles(RemoteFiles);

impl HubFiles {
    /// The files of the site itself, for the account of `key` when there is one.
    pub fn new(key: Option<&str>) -> Result<HubFiles, SetupError> {
        RemoteFiles::new(SITE, key).map(HubFiles)
    }

    /// The files of a server at `address` that answers as the site does.
    pub fn at(address: &ServerUrl, key: Option<&str>) -> Result<HubFiles, SetupError> {
        RemoteFiles::new(address.as_str(), key).map(HubFiles)
    }

    /// Opens `file` in the version `commit` of the model `id`, from the byte `from` on, as
    /// `RemoteFiles::open` says.
    pub(crate) async fn open(
        &self,
        id: &str,
        commit: &str,
        file: &RepositoryFile,
        from: u64,
    ) -> Result<FileBytes, FileRefusal> {
        let url = self.address(id, commit, &file.path);
        self.0.open(url, file.bytes, from).await
    }

    /// Reads the header of `file` in the version of `page`, and as little else of it as it can,
    /// for `wait` at most.
    ///
    /// The size of the file is the one the page lists, so extra bytes at its end are found here.
    /// Dropping the future stops it.
    pub async fn header(
        &self,
        page: &ModelPage,
        file: &RepositoryFile,
        wait: Duration,
    ) -> Result<ModelFile, HeaderError> {
        let reading = async {
            let opening = self.open(&page.id, &page.commit, file, 0);
            let mut response = opening.await.map_err(HubError::from)?.response;
            let mut start = Vec::new();
            let mut enough = FIRST_READ;
            loop {
                let piece = response.chunk().await.map_err(|_| HubError::Unreachable)?;
                let is_all = piece.is_none();
                start.extend_from_slice(&piece.unwrap_or_default());
                if start.len() < enough && !is_all {
                    continue;
                }
                match read_model_file(&start, file.bytes) {
                    Err(ModelFileError::NeedsMore)
                        if !is_all && start.len() < MOST_HEADER_BYTES =>
                    {
                        enough = start.len() * 2;
                    }
                    read => return Ok(read?),
                }
            }
        };
        let read = tokio::time::timeout(wait, reading).await;
        read.unwrap_or(Err(HeaderError::Site(HubError::TimedOut)))
    }

    /// The text of the file at `path` in the version of `page`, or none when it has no such file.
    pub(crate) async fn small_file(
        &self,
        page: &ModelPage,
        path: &str,
    ) -> Result<Option<String>, HubError> {
        let url = self.address(&page.id, &page.commit, path);
        match self.0.read(url, MOST_SMALL_BYTES).await {
            Ok(bytes) => {
                let text = String::from_utf8(bytes).map_err(|_| HubError::Unreadable)?;
                Ok(Some(text))
            }
            Err(FileRefusal::Status(404)) => Ok(None),
            Err(refusal) => Err(refusal.into()),
        }
    }

    fn address(&self, id: &str, commit: &str, path: &str) -> Url {
        let repository = id.split('/').chain(["resolve", commit]);
        self.0.address(repository.chain(path.split('/')))
    }
}

impl From<FileRefusal> for HubError {
    fn from(refusal: FileRefusal) -> HubError {
        match refusal {
            FileRefusal::NotNow | FileRefusal::Certificate(_) => HubError::Unreachable,
            FileRefusal::NotAllowed => HubError::NotAllowed,
            FileRefusal::UnsafeRedirect | FileRefusal::OtherSize => HubError::Unreadable,
            FileRefusal::Status(status) => HubError::Status(status),
        }
    }
}
