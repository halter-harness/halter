//! The lines a result gains when the proxy refused hosts while the call ran, so the model can
//! say what it needs, and when the user then allowed them.

use crate::host_rule::is_public_host;
use crate::network_use::{HostRefusal, RefusedHost};
use crate::proxy::refusal_text;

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

/// The line added to a call's result when the proxy refused hosts that the user said no to earlier in
/// the session. `{hosts}` is filled in with the hosts.
pub(crate) const HOSTS_REFUSED_BEFORE_LINE: &str = "The user already said no to {hosts} in this \
    session, so Halter did not ask again. Go on without it, or tell the user what you need it for: \
    they can still allow a host in Halter's settings.";

/// [`HOSTS_REFUSED_BEFORE_LINE`] for `refused`.
pub(crate) fn hosts_refused_before_line(refused: &[String]) -> String {
    HOSTS_REFUSED_BEFORE_LINE.replace("{hosts}", &refused.join(", "))
}

/// The hosts among `refused` that the user can allow for the rest of the session: each refused
/// for not being on the allowed hosts, and written as the policy could hold it. A host that
/// holds a masked value can't be written so. An address of this machine, a private network or
/// a metadata service is never offered: an allowed address skips the address check, so a
/// keypress would open it, and the policy file is the place to open one on purpose.
pub(crate) fn hosts_to_ask_about(refused: &[RefusedHost]) -> Vec<String> {
    refused
        .iter()
        .filter(|refused| {
            allowing_would_help(refused.reason)
                && is_public_host(&refused.host)
                && refused.host.chars().all(is_in_a_real_name)
        })
        .map(|refused| refused.host.clone())
        .collect()
}

/// Whether a host's name or address can hold `c`. A command can ask the proxy for a name with a
/// quote, a comma or a star in it. Such a name leads nowhere, and among the lines of a policy it
/// would read as more hosts, or as every name under a domain.
fn is_in_a_real_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_.:[]".contains(c)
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
        let refused = [
            refused("pypi.org", HostRefusal::NotAllowed),
            refused("files.example:8443", HostRefusal::BadForm),
            refused("8.8.8.8:8443", HostRefusal::BadForm),
            refused("*.amazonaws.com", HostRefusal::NotAllowed),
            refused("*.example:8443", HostRefusal::NotAllowed),
            refused("pypi.org\",\"*.com", HostRefusal::NotAllowed),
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
        ];
        assert_eq!(
            hosts_to_ask_about(&refused),
            [
                "pypi.org",
                "files.example:8443",
                "8.8.8.8:8443",
                "[2001:db8::1]"
            ]
        );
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
