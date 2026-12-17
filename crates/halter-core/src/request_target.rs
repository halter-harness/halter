//! The host and port a command asks the proxy for, read from a request's target.

use std::net::IpAddr;

use url::{Host, Url};

/// The port a `CONNECT` reaches when the rules name none, the HTTPS port.
pub const CONNECT_PORT: u16 = 443;

/// The port a plain HTTP request reaches when the rules name none.
pub const PLAIN_PORT: u16 = 80;

/// A host as Halter compares it: a domain name in lowercase ASCII, or an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetHost {
    /// A domain name, folded to lowercase, with international names in their `xn--` form and
    /// no dot at the end.
    Name(String),
    /// An address written as one, in any form a URL parser reads as an address.
    Address(IpAddr),
}

/// Where a request asks to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The host.
    pub host: TargetHost,
    /// The port.
    pub port: u16,
    /// The port this kind of request reaches when the rules name none: [`CONNECT_PORT`] or
    /// [`PLAIN_PORT`].
    pub usual_port: u16,
}

/// Why a request's target cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TargetError {
    /// It is not a host and a port, or not an `http://` URL with a host.
    #[error("the request's target is not a host Halter can read")]
    NotAHost,
    /// A user name or a password comes before the host.
    #[error("the request's target names a user before the host")]
    UserName,
}

/// Reads the target of a `CONNECT`, which is a host and a port, such as `pypi.org:443` or
/// `[2001:db8::1]:443`.
pub fn connect_target(authority: &str) -> Result<Target, TargetError> {
    if authority.contains('@') {
        return Err(TargetError::UserName);
    }
    let (host, port) = split_port(authority).ok_or(TargetError::NotAHost)?;
    Ok(Target {
        host: read_host(host).ok_or(TargetError::NotAHost)?,
        port: port.ok_or(TargetError::NotAHost)?,
        usual_port: CONNECT_PORT,
    })
}

/// Reads the target of a plain HTTP request sent to a proxy, which is a whole `http://` URL.
pub fn plain_target(url: &str) -> Result<Target, TargetError> {
    let url = Url::parse(url).map_err(|_| TargetError::NotAHost)?;
    if url.scheme() != "http" {
        return Err(TargetError::NotAHost);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(TargetError::UserName);
    }
    let host = match url.host() {
        Some(Host::Domain(name)) => read_host(name).ok_or(TargetError::NotAHost)?,
        Some(Host::Ipv4(address)) => TargetHost::Address(address.into()),
        Some(Host::Ipv6(address)) => TargetHost::Address(address.into()),
        None => return Err(TargetError::NotAHost),
    };
    Ok(Target {
        host,
        port: url.port_or_known_default().unwrap_or(PLAIN_PORT),
        usual_port: PLAIN_PORT,
    })
}

/// Splits `host:port` into the host and the port, if there is one. An IPv6 address keeps its
/// brackets. None when the port is not a number from 1 to 65535, or an IPv6 address has no
/// brackets.
pub(crate) fn split_port(text: &str) -> Option<(&str, Option<u16>)> {
    let (host, port) = match text.strip_prefix('[') {
        Some(rest) => {
            let end = rest.find(']')? + 2;
            let (host, after) = text.split_at(end);
            match after {
                "" => (host, None),
                _ => (host, Some(after.strip_prefix(':')?)),
            }
        }
        None => match text.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (text, None),
        },
    };
    let port = match port {
        Some(port) => Some(read_port(port)?),
        None => None,
    };
    Some((host, port))
}

/// Reads a host the way a URL parser does, so a name and an address each have one form.
pub(crate) fn read_host(text: &str) -> Option<TargetHost> {
    match Host::parse(text).ok()? {
        Host::Domain(name) => {
            let name = without_last_dot(&name);
            // An empty label would slip past an exact refused name that a resolver still
            // reaches, as `secrets..example.com` does.
            (!name.split('.').any(str::is_empty)).then_some(TargetHost::Name(name))
        }
        Host::Ipv4(address) => Some(TargetHost::Address(address.into())),
        Host::Ipv6(address) => Some(TargetHost::Address(address.into())),
    }
}

fn read_port(text: &str) -> Option<u16> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|&port| port != 0)
}

/// A name with one dot at its end names the same host as without it.
fn without_last_dot(name: &str) -> String {
    name.strip_suffix('.').unwrap_or(name).to_owned()
}
