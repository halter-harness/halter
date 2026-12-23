//! The address a stored API key belongs to: a scheme, a name and a port.

use std::fmt;

use thiserror::Error;
use url::{Origin, Url};

/// Why a text gives no address that a key can belong to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("it is not an address that starts with https:// or http:// and names a server")]
pub struct NoKeyAddress;

/// The server a stored key belongs to, as its scheme, name and port.
///
/// Two endpoints on one server share an address. Another scheme, another port or a name that
/// differs in any part is another address, and gets none of its keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyAddress(String);

impl KeyAddress {
    /// The address of the server that `url` reaches, read the way the HTTP client reads it.
    pub fn of(url: &str) -> Result<KeyAddress, NoKeyAddress> {
        let url = Url::parse(url).map_err(|_| NoKeyAddress)?;
        match url.origin() {
            // The port is always written, so the default one has a single form.
            Origin::Tuple(scheme, host, port) if matches!(scheme.as_str(), "https" | "http") => {
                Ok(KeyAddress(format!("{scheme}://{host}:{port}")))
            }
            Origin::Tuple(..) | Origin::Opaque(_) => Err(NoKeyAddress),
        }
    }

    /// The address as a key store writes it, such as `https://api.example.com:443`.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for KeyAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}
