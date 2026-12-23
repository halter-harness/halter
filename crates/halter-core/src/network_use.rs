//! The hosts a call's commands reached and were refused, as a result line keeps them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The hosts the proxy let through and turned away while a call's command ran.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworkUse {
    /// The hosts reached, each named once.
    pub reached: Vec<String>,
    /// The hosts refused, each named once with the first reason it was refused for.
    pub refused: Vec<RefusedHost>,
    /// How many requests went to hosts that a full list had no room for. A host asked for
    /// twice counts twice.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left_out: u64,
}

impl NetworkUse {
    /// Adds the hosts of `later`, still naming each once.
    pub fn add(&mut self, later: NetworkUse) {
        for host in later.reached {
            if !self.reached.contains(&host) {
                self.reached.push(host);
            }
        }
        for refused in later.refused {
            if !self.refused.iter().any(|known| known.host == refused.host) {
                self.refused.push(refused);
            }
        }
        self.left_out = self.left_out.saturating_add(later.left_out);
    }
}

// serde's `skip_serializing_if` passes the field by reference.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes the field by reference"
)]
fn is_zero(count: &u64) -> bool {
    *count == 0
}

/// A host the proxy turned away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RefusedHost {
    /// The host as the command asked for it.
    pub host: String,
    /// Why it was refused.
    pub reason: HostRefusal,
}

/// Why the proxy refused a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HostRefusal {
    /// The host is not a plain name on an allowed port, such as a bare address or a user name
    /// before the host.
    BadForm,
    /// One of the refused hosts of the rules names it.
    Rule,
    /// No allowed host names it.
    NotAllowed,
    /// The name resolves to an address of this machine, a private network or a metadata
    /// service.
    PrivateAddress,
    /// The name could not be looked up.
    LookupFailed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_added_later_are_named_once_with_their_first_reason() {
        let refused = |host: &str, reason| RefusedHost {
            host: host.to_owned(),
            reason,
        };
        let mut all = NetworkUse {
            reached: vec!["a.example".to_owned()],
            refused: vec![refused("b.example", HostRefusal::Rule)],
            left_out: 1,
        };
        all.add(NetworkUse {
            reached: vec!["c.example".to_owned(), "a.example".to_owned()],
            refused: vec![
                refused("b.example", HostRefusal::LookupFailed),
                refused("d.example", HostRefusal::NotAllowed),
            ],
            left_out: 2,
        });
        let expected = NetworkUse {
            reached: vec!["a.example".to_owned(), "c.example".to_owned()],
            refused: vec![
                refused("b.example", HostRefusal::Rule),
                refused("d.example", HostRefusal::NotAllowed),
            ],
            left_out: 3,
        };
        assert_eq!(all, expected);
    }

    #[test]
    fn hosts_left_out_are_written_only_when_there_are_some() {
        let none_left_out = serde_json::to_string(&NetworkUse::default()).unwrap();
        assert_eq!(none_left_out, r#"{"reached":[],"refused":[]}"#);
        let some = NetworkUse {
            left_out: 3,
            ..NetworkUse::default()
        };
        let written = serde_json::to_string(&some).unwrap();
        assert_eq!(written, r#"{"reached":[],"refused":[],"left_out":3}"#);
        assert_eq!(serde_json::from_str::<NetworkUse>(&written).unwrap(), some);
    }
}
