//! The public hosts that a session's commands may reach, which the user can change while it runs.

use std::sync::{Arc, PoisonError, RwLock};

use crate::host_rule::HostRule;

/// The `public_hosts` of a running session and the hosts that the user allowed for it alone.
/// Every clone changes the same session.
///
/// A change holds from the next connection on, also in the middle of a command. A connection
/// that is open already goes on. Nothing is written to the policy file, and the session writes
/// the change to its record once `Command::Change` tells it of one. Once the session has
/// ended, a change does nothing.
#[derive(Debug, Clone)]
pub struct PublicHosts {
    rule: Arc<RwLock<HostRule>>,
}

impl PublicHosts {
    pub(crate) fn of(rule: Arc<RwLock<HostRule>>) -> PublicHosts {
        PublicHosts { rule }
    }

    /// Lets commands reach `host` where `written`, a policy's `public_hosts`, names it, and only
    /// while it leads to public addresses. Where `written` doesn't name it, commands no longer
    /// reach it, unless the session's `allowed_hosts` name it too or the user allowed it for the
    /// session. A refused host of the session wins over it. A text that is no public host
    /// changes nothing.
    pub fn update(&self, host: &str, written: &[String]) {
        self.rule
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .update_public(host, written);
    }

    /// The rule for every host that the session's commands ask for, as it is now.
    pub fn rule(&self) -> HostRule {
        self.rule
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Stops commands from reaching `host`, one of `allowed_in_session`, by the user's yes for the
    /// session. A list of the policy that names it too still lets them.
    pub fn take_back(&self, host: &str) {
        self.rule
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take_back(host);
    }

    /// The hosts that the user allowed for the session, in the order of their answers.
    pub fn allowed_in_session(&self) -> Vec<String> {
        self.rule
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .hosts_allowed_in_session()
    }

    /// The `public_hosts` as they were written.
    pub fn as_written(&self) -> Vec<String> {
        self.rule
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .public_hosts()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_allowed_in_the_session_are_those_not_taken_back_in_their_order() {
        let rule = HostRule::new(&[], &[]).unwrap();
        let hosts = PublicHosts::of(Arc::new(RwLock::new(rule)));
        for host in ["z.example", "back.example", "a.example"] {
            hosts.rule.write().unwrap().allow(host).unwrap();
        }

        hosts.take_back("back.example");

        assert_eq!(hosts.allowed_in_session(), ["z.example", "a.example"]);
    }
}
