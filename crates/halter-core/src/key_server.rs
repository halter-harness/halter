//! A server that a key belongs to.

use std::fmt;

use crate::request_target::{CONNECT_PORT, Target, TargetHost, read_host, split_port};

/// One server that may receive a key: an exact name and a port. It is written as
/// [`KeyServer::read`] reads it, with no port when that is 443.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeyServer {
    name: String,
    port: u16,
}

impl KeyServer {
    /// Reads a server written as a name, such as `api.github.com`, with a port behind a colon when
    /// it is not 443.
    ///
    /// None for anything else, such as every name under a domain or an address. A certificate
    /// proves who a server is by its name.
    pub fn read(text: &str) -> Option<KeyServer> {
        let (host, port) = split_port(text)?;
        match read_host(host)? {
            TargetHost::Name(name) if !name.contains('*') => Some(KeyServer {
                name,
                port: port.unwrap_or(CONNECT_PORT),
            }),
            TargetHost::Name(_) | TargetHost::Address(_) => None,
        }
    }

    /// Whether a connection to `target` leads to this server.
    pub(crate) fn is(&self, target: &Target) -> bool {
        self.port == target.port
            && match &target.host {
                TargetHost::Name(name) => *name == self.name,
                TargetHost::Address(_) => false,
            }
    }
}

impl fmt::Display for KeyServer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.port == CONNECT_PORT {
            formatter.write_str(&self.name)
        } else {
            write!(formatter, "{}:{}", self.name, self.port)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request_target::connect_target;

    fn leads_to(server: &str, target: &str) -> bool {
        let server = KeyServer::read(server).expect("the server is valid");
        server.is(&connect_target(target).expect("the target is valid"))
    }

    #[test]
    fn a_server_is_one_name_and_one_port() {
        assert!(leads_to("api.github.com", "API.GitHub.com:443"));
        assert!(leads_to("api.github.com:8443", "api.github.com:8443"));
        for target in [
            "github.com:443",
            "x.api.github.com:443",
            "api.github.com:8443",
            "192.0.2.7:443",
        ] {
            assert!(!leads_to("api.github.com", target), "{target}");
        }
        assert!(!leads_to("api.github.com:8443", "api.github.com:443"));
    }

    #[test]
    fn a_server_is_written_in_the_one_form_it_is_compared_in() {
        for (text, written) in [
            ("API.GitHub.com", "api.github.com"),
            ("api.github.com.:443", "api.github.com"),
            ("api.github.com:8443", "api.github.com:8443"),
        ] {
            let server = KeyServer::read(text).expect("the server is valid");
            assert_eq!(server.to_string(), written);
            assert_eq!(KeyServer::read(written), Some(server));
        }
    }

    #[test]
    fn only_an_exact_name_can_be_a_keys_server() {
        for text in [
            "*.github.com",
            "*",
            "192.0.2.7",
            "[2001:db8::1]:443",
            "https://api.github.com",
            "api.github.com:0",
            "",
        ] {
            assert_eq!(KeyServer::read(text), None, "{text}");
        }
    }
}
