//! The public hosts that a session's commands may reach, which the user can change while it runs.

use std::sync::{Arc, PoisonError, RwLock};

use crate::host_rule::HostRule;

/// The `public_hosts` of a running session. Every clone changes the same session.
///
/// A change holds from the next connection on, also in the middle of a command. A connection
/// that is open already goes on. Nothing is written to the policy file or the session's record.
/// Once the session has ended, a change does nothing.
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

    /// The hosts as they were written.
    pub fn as_written(&self) -> Vec<String> {
        self.rule
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .public_hosts()
    }
}
