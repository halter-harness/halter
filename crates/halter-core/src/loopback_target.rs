//! Whether a database or HTTP command aims at this machine, where a test database or server is
//! part of the work.

use std::net::IpAddr;

use crate::wrapper_command::Word;

/// Whether a host, as a command names it, is this machine: `localhost`, a loopback or
/// unspecified address, or a socket path. A port after the host is allowed.
pub(crate) fn is_loopback_host(host: &str) -> bool {
    if host.starts_with('/') {
        return true;
    }
    let host = without_port(host);
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>()
        .is_ok_and(|address| address.is_loopback() || address.is_unspecified())
}

fn without_port(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    match host.rsplit_once(':') {
        // One colon is a port; more is an IPv6 address.
        Some((name, port)) if !name.contains(':') && port.chars().all(|c| c.is_ascii_digit()) => {
            name
        }
        _ => host,
    }
}

/// The hosts a URL names, or `None` when the text is not a URL. A MongoDB URL may list several,
/// as in `mongodb://a:1,b:2/db`.
pub(crate) fn url_hosts(text: &str) -> Option<Vec<String>> {
    let (_, rest) = text.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let hosts = authority.rsplit('@').next().unwrap_or_default();
    Some(hosts.split(',').map(str::to_owned).collect())
}

/// Whether every host is this machine. A host bash builds at run time is not, and neither is an
/// empty list.
pub(crate) fn all_loopback(hosts: &[Word]) -> bool {
    !hosts.is_empty()
        && hosts
            .iter()
            .all(|host| host.as_deref().is_some_and(is_loopback_host))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_machine_is_named_in_each_usual_way() {
        for host in [
            "localhost",
            "LOCALHOST:5432",
            "127.0.0.1",
            "127.3.2.1:80",
            "::1",
            "[::1]:8080",
            "0.0.0.0",
            "/var/run/postgresql",
        ] {
            assert!(is_loopback_host(host), "{host}");
        }
        for host in [
            "db.example",
            "10.0.0.5",
            "localhost.example",
            "[2001:db8::1]:5432",
            "",
        ] {
            assert!(!is_loopback_host(host), "{host}");
        }
    }

    #[test]
    fn a_url_names_its_hosts() {
        assert_eq!(
            url_hosts("postgres://user:pw@db.example:5432/app?x=1"),
            Some(vec!["db.example:5432".to_owned()])
        );
        assert_eq!(
            url_hosts("mongodb://a:1,localhost:2/db"),
            Some(vec!["a:1".to_owned(), "localhost:2".to_owned()])
        );
        assert_eq!(url_hosts("db.example"), None);
    }

    #[test]
    fn only_a_full_list_of_loopback_hosts_is_this_machine() {
        assert!(all_loopback(&[Some("localhost".to_owned())]));
        assert!(!all_loopback(&[]));
        assert!(!all_loopback(&[None]));
        assert!(!all_loopback(&[
            Some("localhost".to_owned()),
            Some("db.example".to_owned())
        ]));
    }
}
