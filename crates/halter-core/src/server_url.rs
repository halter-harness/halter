//! The address of a model server that the user added.

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::{Host, Url};

use crate::loopback_target::is_loopback_host;
use crate::public_address::is_on_a_private_network;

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

    /// The port on this machine that it leads to, or none when it leads to another machine.
    pub fn loopback_port(&self) -> Option<u16> {
        let url = Url::parse(&self.0).ok()?;
        url.host_str().filter(|host| is_loopback_host(host))?;
        url.port_or_known_default()
    }

    /// Whether both name one server, where `localhost` stands for `127.0.0.1`.
    ///
    /// Another program can answer on this machine's IPv6 address, so this is for telling the
    /// models of a list apart and never for what the user agreed to.
    pub fn is_same_server(&self, other: &ServerUrl) -> bool {
        let by_number = |url: &ServerUrl| {
            let mut parsed = Url::parse(&url.0).ok()?;
            if parsed.host_str() == Some("localhost") {
                parsed.set_host(Some("127.0.0.1")).ok()?;
            }
            Some(parsed)
        };
        by_number(self).is_some_and(|one| by_number(other) == Some(one))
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

/// Whether `url` leads to this machine or to one on the same private network, as far as its host says.
/// It looks no name up, so a public name that leads to such a machine is not known.
pub fn is_close_by(url: &str) -> bool {
    let url = Url::parse(url.trim());
    let host = url.as_ref().ok().and_then(Url::host);
    host.is_some_and(|host| match host {
        Host::Ipv4(address) => is_on_a_private_network(address.into()),
        Host::Ipv6(address) => is_on_a_private_network(address.into()),
        // Only a local network knows a name without a dot, `localhost` among them.
        Host::Domain(name) => name
            .rsplit_once('.')
            .is_none_or(|(_, last)| last == "local"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_close_by_is_told_by_its_address_or_by_a_name_of_the_local_network() {
        for (url, is_close) in [
            ("http://localhost:11434/v1", true),
            ("http://127.0.0.1:11434/v1", true),
            ("http://[::1]/v1", true),
            ("http://192.168.1.20:11434/v1", true),
            ("http://10.0.0.5/v1", true),
            ("http://[fd12:3456::1]/v1", true),
            ("http://models.local:8000/v1", true),
            ("http://models:8000/v1", true),
            ("https://models.example.com/v1", false),
            ("https://203.0.113.7/v1", false),
            ("not an address", false),
        ] {
            assert_eq!(is_close_by(url), is_close, "{url}");
        }
    }

    fn url(text: &str) -> ServerUrl {
        ServerUrl::parse(text).unwrap()
    }

    #[test]
    fn a_port_of_this_machine_is_told_from_one_elsewhere() {
        assert_eq!(
            url("http://localhost:11434/v1").loopback_port(),
            Some(11434)
        );
        assert_eq!(url("http://[::1]/v1").loopback_port(), Some(80));
        assert_eq!(url("https://models.example:8000/v1").loopback_port(), None);
    }

    #[test]
    fn localhost_is_the_same_server_as_its_number_and_only_at_its_port_and_path() {
        let here = url("http://127.0.0.1:8000/v1");
        assert!(here.is_same_server(&url("http://localhost:8000/v1/")));
        assert!(!here.is_same_server(&url("http://localhost:8001/v1")));
        assert!(!here.is_same_server(&url("http://[::1]:8000/v1")));
        assert!(!here.is_same_server(&url("http://127.0.0.2:8000/v1")));
        assert!(!here.is_same_server(&url("http://localhost:8000/other")));
        let elsewhere = url("https://one.example/v1");
        assert!(elsewhere.is_same_server(&url("https://one.example/v1/")));
        assert!(!elsewhere.is_same_server(&url("https://two.example/v1")));
    }
}
