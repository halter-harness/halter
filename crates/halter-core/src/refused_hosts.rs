//! The line a result gains when the proxy refused hosts while the call ran, so the model can
//! say what it needs.

use crate::network_use::RefusedHost;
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
}
