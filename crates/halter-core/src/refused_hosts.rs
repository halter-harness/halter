//! The lines a result gains when the proxy refused hosts while the call ran, so the model can
//! say what it needs, and when the user then allowed them.

use crate::host_rule::check_host;
use crate::network_use::{HostRefusal, NetworkUse, RefusedHost};
use crate::proxy::refusal_text;
use crate::public_address::is_public;
use crate::request_target::{TargetHost, read_host, split_port};

/// The line added to a call's result when the proxy refused hosts. `{hosts}` is filled in with
/// each host and why it was refused.
pub(crate) const REFUSED_HOSTS_LINE: &str = "Halter's proxy refused {hosts}. A command reaches a \
    host only when the user's policy allows it.";

/// [`REFUSED_HOSTS_LINE`] for `refused`, each host with its reason, in the order they were
/// first refused.
pub(crate) fn refused_hosts_line(refused: &[RefusedHost]) -> String {
    let hosts: Vec<String> = refused
        .iter()
        .map(|refused| format!("{} ({})", refused.host, refusal_text(refused.reason)))
        .collect();
    REFUSED_HOSTS_LINE.replace("{hosts}", &hosts.join(", "))
}

/// The line added to a call's result when the user allowed hosts the proxy had refused it.
/// `{hosts}` is filled in with the hosts.
pub(crate) const ALLOWED_HOSTS_LINE: &str = "The user then allowed {hosts} for the rest of this \
    session, so a command can reach them now.";

/// [`ALLOWED_HOSTS_LINE`] for `allowed`.
pub(crate) fn allowed_hosts_line(allowed: &[String]) -> String {
    ALLOWED_HOSTS_LINE.replace("{hosts}", &allowed.join(", "))
}

/// The hosts of `network` that the user can allow for the rest of the session: each refused
/// for not being on the allowed hosts, and written as the policy could hold it. A host that
/// holds a masked value can't be written so. An address of this machine, a private network or
/// a metadata service is never offered: an allowed address skips the address check, so a
/// keypress would open it, and the policy file is the place to open one on purpose.
pub(crate) fn hosts_to_ask_about(network: Option<&NetworkUse>) -> Vec<String> {
    let Some(network) = network else {
        return Vec::new();
    };
    network
        .refused
        .iter()
        .filter(|refused| {
            allowing_would_help(refused.reason)
                && check_host(&refused.host)
                // A name that starts `*.` is no host a request reached, and allowing it would
                // allow every name under the domain.
                && !refused.host.starts_with("*.")
                && !names_an_address_kept_out(&refused.host)
        })
        .map(|refused| refused.host.clone())
        .collect()
}

/// Whether `host`, written as a policy's allowed host, is an address that is not public.
fn names_an_address_kept_out(host: &str) -> bool {
    let Some((host, _)) = split_port(host) else {
        return false;
    };
    match read_host(host) {
        // `is_public` also judges the IPv4 address an IPv6 form wraps.
        Some(TargetHost::Address(address)) => !is_public(address),
        Some(TargetHost::Name(_)) | None => false,
    }
}

/// Whether adding a host to the allowed hosts would let it through. A refuse rule or a
/// private address refuses it anyway, and a lookup that failed would fail again.
fn allowing_would_help(reason: HostRefusal) -> bool {
    match reason {
        HostRefusal::NotAllowed | HostRefusal::BadForm => true,
        HostRefusal::Rule | HostRefusal::PrivateAddress | HostRefusal::LookupFailed => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network_use::HostRefusal;

    #[test]
    fn each_refused_host_is_named_with_its_reason() {
        let refused = [
            RefusedHost {
                host: "evil.example".to_owned(),
                reason: HostRefusal::NotAllowed,
            },
            RefusedHost {
                host: "metadata.example:8080".to_owned(),
                reason: HostRefusal::PrivateAddress,
            },
        ];
        assert_eq!(
            refused_hosts_line(&refused),
            "Halter's proxy refused evil.example (it is not on the policy's allowed hosts), \
             metadata.example:8080 (its name leads to this machine, a private network or a \
             metadata address). A command reaches a host only when the user's policy allows it."
        );
    }

    #[test]
    fn only_a_host_the_allowed_hosts_could_let_through_is_asked_about() {
        let refused = |host: &str, reason| RefusedHost {
            host: host.to_owned(),
            reason,
        };
        let network = NetworkUse {
            refused: vec![
                refused("pypi.org", HostRefusal::NotAllowed),
                refused("files.example:8443", HostRefusal::BadForm),
                refused("8.8.8.8:8443", HostRefusal::BadForm),
                refused("*.amazonaws.com", HostRefusal::NotAllowed),
                refused("*.example:8443", HostRefusal::NotAllowed),
                refused("127.0.0.1:5432", HostRefusal::BadForm),
                refused("169.254.169.254", HostRefusal::BadForm),
                refused("[::1]:8080", HostRefusal::BadForm),
                refused("[::ffff:10.0.0.5]", HostRefusal::BadForm),
                refused("[64:ff9b::7f00:1]", HostRefusal::BadForm),
                refused("[2001:db8::1]", HostRefusal::BadForm),
                refused("[CI_TOKEN].example", HostRefusal::NotAllowed),
                refused("blocked.example", HostRefusal::Rule),
                refused("inside.example", HostRefusal::PrivateAddress),
                refused("slow.example", HostRefusal::LookupFailed),
            ],
            ..NetworkUse::default()
        };
        assert_eq!(
            hosts_to_ask_about(Some(&network)),
            [
                "pypi.org",
                "files.example:8443",
                "8.8.8.8:8443",
                "[2001:db8::1]"
            ]
        );
        assert_eq!(hosts_to_ask_about(None), Vec::<String>::new());
    }

    #[test]
    fn the_allowed_line_names_each_host() {
        assert_eq!(
            allowed_hosts_line(&["pypi.org".to_owned(), "files.example:8443".to_owned()]),
            "The user then allowed pypi.org, files.example:8443 for the rest of this session, \
             so a command can reach them now."
        );
    }
}
