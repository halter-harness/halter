//! The hosts a session's proxy let through and turned away, kept until a result line takes
//! them.

use std::sync::{Mutex, PoisonError};

use crate::network_use::{HostRefusal, NetworkUse, RefusedHost};

/// What the proxy let through and turned away since the last [`NetworkLog::take`]. The proxy's
/// thread adds to it and the session takes from it, so it sits behind a lock that is never
/// held across an await.
#[derive(Debug, Default)]
pub struct NetworkLog {
    seen: Mutex<Seen>,
}

#[derive(Debug, Default)]
struct Seen {
    reached: Vec<String>,
    refused: Vec<RefusedHost>,
}

impl NetworkLog {
    /// Notes that the proxy let a request to `host` through. A host is named once.
    pub(crate) fn reached(&self, host: String) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if !seen.reached.contains(&host) {
            seen.reached.push(host);
        }
    }

    /// Notes that the proxy turned a request to `host` away for `reason`. A host is named
    /// once, with the first reason.
    pub(crate) fn refused(&self, host: String, reason: HostRefusal) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if !seen.refused.iter().any(|refused| refused.host == host) {
            seen.refused.push(RefusedHost { host, reason });
        }
    }

    /// Everything noted since the last take, in the order it was first seen, or none when the
    /// proxy saw nothing. The log is empty afterwards.
    pub fn take(&self) -> Option<NetworkUse> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let Seen { reached, refused } = std::mem::take(&mut *seen);
        if reached.is_empty() && refused.is_empty() {
            return None;
        }
        Some(NetworkUse { reached, refused })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_host_is_named_once_with_its_first_reason_until_taken() {
        let log = NetworkLog::default();
        assert_eq!(log.take(), None);
        log.reached("pypi.org".to_owned());
        log.refused("evil.example".to_owned(), HostRefusal::NotAllowed);
        log.reached("pypi.org".to_owned());
        log.refused("evil.example".to_owned(), HostRefusal::Rule);
        log.reached("files.pythonhosted.org".to_owned());
        assert_eq!(
            log.take(),
            Some(NetworkUse {
                reached: vec!["pypi.org".to_owned(), "files.pythonhosted.org".to_owned()],
                refused: vec![RefusedHost {
                    host: "evil.example".to_owned(),
                    reason: HostRefusal::NotAllowed,
                }],
            })
        );
        assert_eq!(log.take(), None);
        log.refused("evil.example".to_owned(), HostRefusal::Rule);
        assert_eq!(log.take().unwrap().refused[0].reason, HostRefusal::Rule);
    }
}
