//! The address of a model server that the user added.

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::loopback_target::is_loopback_host;

/// An address that a conversation may be sent to: HTTPS, or plain HTTP on this machine.
///
/// It holds no user name, password, query or fragment, so nothing secret can be in it. Two
/// spellings of one address are equal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ServerUrl(String);

/// Why an address can't be a model server's. No message quotes the address, since a password can
/// be in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ServerUrlError {
    /// It is not an HTTP address.
    #[error("it is not an address that starts with https:// or http://")]
    NotAnAddress,
    /// It goes to another machine without encryption.
    #[error("it must start with https://, unless the server runs on this machine")]
    NotEncrypted,
    /// It holds more than a server and a path.
    #[error("it can hold a server and a path, and no user name, password, ? or #")]
    HoldsMore,
}

impl ServerUrl {
    /// Reads `url` as the address of a model server.
    pub fn parse(url: &str) -> Result<ServerUrl, ServerUrlError> {
        let url = Url::parse(url.trim()).map_err(|_| ServerUrlError::NotAnAddress)?;
        let host = url.host_str().ok_or(ServerUrlError::NotAnAddress)?;
        match url.scheme() {
            "https" => {}
            "http" if is_loopback_host(host) => {}
            "http" => return Err(ServerUrlError::NotEncrypted),
            _ => return Err(ServerUrlError::NotAnAddress),
        }
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(ServerUrlError::HoldsMore);
        }
        Ok(ServerUrl(url.as_str().trim_end_matches('/').to_owned()))
    }

    /// The address, as a profile's `base_url` names it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ServerUrl {
    type Error = ServerUrlError;

    fn try_from(url: String) -> Result<ServerUrl, ServerUrlError> {
        ServerUrl::parse(&url)
    }
}

impl From<ServerUrl> for String {
    fn from(url: ServerUrl) -> String {
        url.0
    }
}
