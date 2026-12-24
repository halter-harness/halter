//! The files of a repository on Hugging Face.

use halter_core::server_url::ServerUrl;

use super::{RepositoryFile, SITE};
use crate::remote_files::{FileBytes, FileRefusal, RemoteFiles};
use crate::setup_error::SetupError;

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
        let path = id.split('/').chain(["resolve", commit]);
        let url = self.0.address(path.chain(file.path.split('/')));
        self.0.open(url, file.bytes, from).await
    }
}
