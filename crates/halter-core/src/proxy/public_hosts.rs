//! The public hosts that a session's commands may reach, which the user can change while it runs.

use std::sync::{Arc, PoisonError, RwLock};

use crate::host_rule::{BadHost, HostRule};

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

    /// Lets commands reach `host`, while it leads to public addresses only. A refused host of
    /// the policy still wins over it.
    ///
    /// # Errors
    ///
    /// Fails when the policy file could not hold `host` in `public_hosts`.
    pub fn allow(&self, host: &str) -> Result<(), BadHost> {
        self.rule
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .allow_public(host)
    }

    /// Stops letting commands reach `host`, unless the policy's `allowed_hosts` names it too or
    /// the user allowed it for the session.
    pub fn take_away(&self, host: &str) {
        self.rule
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take_away_public(host);
    }

    /// The hosts as they were written.
    pub fn as_written(&self) -> Vec<String> {
        self.rule
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .public_hosts()
    }
}
