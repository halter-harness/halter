//! The hosts a session's proxy let through and turned away while one command ran.

use std::sync::{Mutex, PoisonError};

use crate::network_use::{HostRefusal, NetworkUse, RefusedHost};

/// How many hosts each list keeps. One command can ask for any number, and each kept host is
/// written to the record and named to the model.
pub const HOSTS_KEPT: usize = 20;

/// What the proxy let through and turned away for the command running now. The proxy's
/// thread adds to it and the session takes from it, so it sits behind a lock that is never
/// held across an await.
///
/// Each command starts a new count, and a request is counted for the command that was running
/// when the proxy took its connection. A request the proxy is still answering when its
/// command ends is left out, rather than counted for the next command.
#[derive(Debug, Default)]
pub struct NetworkLog {
    seen: Mutex<Seen>,
}

#[derive(Debug, Default)]
struct Seen {
    command: u64,
    reached: Vec<String>,
    refused: Vec<RefusedHost>,
    left_out: u64,
}

impl NetworkLog {
    /// Starts the count for a new command, dropping what is left of the last one.
    pub fn start_command(&self) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        *seen = Seen {
            command: seen.command.wrapping_add(1),
            ..Seen::default()
        };
    }

    /// The command running now, which a connection taken now is counted for.
    pub(crate) fn current_command(&self) -> u64 {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .command
    }

    /// Notes that the proxy let a request of `command` to `host` through. A host is named
    /// once.
    pub(crate) fn reached(&self, command: u64, host: String) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.command != command || seen.reached.contains(&host) {
            return;
        }
        if seen.reached.len() < HOSTS_KEPT {
            seen.reached.push(host);
        } else {
            seen.left_out = seen.left_out.saturating_add(1);
        }
    }

    /// Notes that the proxy turned a request of `command` to `host` away for `reason`. A host
    /// is named once, with the first reason.
    pub(crate) fn refused(&self, command: u64, host: String, reason: HostRefusal) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.command != command || seen.refused.iter().any(|refused| refused.host == host) {
            return;
        }
        if seen.refused.len() < HOSTS_KEPT {
            seen.refused.push(RefusedHost { host, reason });
        } else {
            seen.left_out = seen.left_out.saturating_add(1);
        }
    }

    /// What the proxy has seen so far for the command running now, in the order each host was
    /// first seen. The log keeps it.
    pub(crate) fn so_far(&self) -> NetworkUse {
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        NetworkUse {
            reached: seen.reached.clone(),
            refused: seen.refused.clone(),
            left_out: seen.left_out,
            with_keys: Vec::new(),
        }
    }

    /// What the proxy saw for the command running now, in the order each host was first seen.
    /// The log is empty afterwards.
    pub fn take(&self) -> NetworkUse {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let command = seen.command;
        let Seen {
            reached,
            refused,
            left_out,
            ..
        } = std::mem::replace(
            &mut *seen,
            Seen {
                command,
                ..Seen::default()
            },
        );
        NetworkUse {
            reached,
            refused,
            left_out,
            with_keys: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(host: &str, reason: HostRefusal) -> RefusedHost {
        RefusedHost {
            host: host.to_owned(),
            reason,
        }
    }

    #[test]
    fn each_host_is_named_once_with_its_first_reason_until_taken() {
        let log = NetworkLog::default();
        log.start_command();
        let command = log.current_command();
        log.reached(command, "pypi.org".to_owned());
        log.refused(command, "evil.example".to_owned(), HostRefusal::NotAllowed);
        log.reached(command, "pypi.org".to_owned());
        log.refused(command, "evil.example".to_owned(), HostRefusal::Rule);
        log.reached(command, "files.pythonhosted.org".to_owned());
        assert_eq!(
            log.take(),
            NetworkUse {
                reached: vec!["pypi.org".to_owned(), "files.pythonhosted.org".to_owned()],
                refused: vec![refused("evil.example", HostRefusal::NotAllowed)],
                left_out: 0,
                with_keys: Vec::new(),
            }
        );
        assert_eq!(log.take(), NetworkUse::default());
        log.refused(command, "evil.example".to_owned(), HostRefusal::Rule);
        assert_eq!(
            log.take().refused,
            [refused("evil.example", HostRefusal::Rule)]
        );
    }

    #[test]
    fn a_request_of_an_earlier_command_is_left_out() {
        let log = NetworkLog::default();
        log.start_command();
        let earlier = log.current_command();
        log.refused(
            earlier,
            "slow.example".to_owned(),
            HostRefusal::LookupFailed,
        );
        log.start_command();
        log.refused(
            earlier,
            "late.example".to_owned(),
            HostRefusal::LookupFailed,
        );
        log.reached(earlier, "late.example".to_owned());
        assert_eq!(log.take(), NetworkUse::default());
    }

    #[test]
    fn past_the_kept_hosts_each_new_host_is_only_counted() {
        let log = NetworkLog::default();
        log.start_command();
        let command = log.current_command();
        for number in 0..HOSTS_KEPT + 3 {
            log.refused(
                command,
                format!("h{number}.example"),
                HostRefusal::NotAllowed,
            );
            log.reached(command, format!("r{number}.example"));
        }
        log.refused(command, "h0.example".to_owned(), HostRefusal::NotAllowed);
        let seen = log.take();
        assert_eq!(seen.refused.len(), HOSTS_KEPT);
        assert_eq!(seen.reached.len(), HOSTS_KEPT);
        assert_eq!(seen.left_out, 6);
    }
}
