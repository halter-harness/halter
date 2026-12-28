//! OAuth device polling deadlines, independent of the provider and terminal.

use std::time::Duration;

/// The minimum wait before a token request and the time at which the device code expires.
#[derive(Clone, Copy, Debug)]
pub struct DevicePoll {
    interval: Duration,
    next: Duration,
    expires: Duration,
}

impl DevicePoll {
    /// Starts an attempt at `now`, with a wait even before the first token request.
    pub fn new(now: Duration, lifetime: Duration, interval: Duration) -> Self {
        Self {
            interval,
            next: now.saturating_add(interval),
            expires: now.saturating_add(lifetime),
        }
    }

    /// How long to wait until the next poll or expiration, or `None` if already expired.
    pub fn wait(self, now: Duration) -> Option<Duration> {
        (now < self.expires).then(|| self.next.min(self.expires).saturating_sub(now))
    }

    /// Whether a poll can be sent now without exceeding the provider's rate or deadline.
    pub fn ready(self, now: Duration) -> bool {
        now >= self.next && now < self.expires
    }

    /// Schedules another poll after a pending answer.
    pub fn pending(&mut self, now: Duration) {
        self.next = now.saturating_add(self.interval);
    }

    /// Increases subsequent waits by at least five seconds, or to the provider's longer wait.
    pub fn slow_down(&mut self, now: Duration, minimum: Duration) {
        self.interval = self
            .interval
            .saturating_add(Duration::from_secs(5))
            .max(minimum);
        self.pending(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_poll_waits_and_expiry_does_not_send_a_last_poll() {
        let s = Duration::from_secs;
        let mut poll = DevicePoll::new(s(10), s(13), s(5));
        assert!(!poll.ready(s(10)));
        assert_eq!(poll.wait(s(10)), Some(s(5)));
        assert!(poll.ready(s(15)));
        poll.pending(s(17));
        assert_eq!(poll.wait(s(17)), Some(s(5)));
        assert!(poll.ready(s(22)));
        poll.pending(s(22));
        assert_eq!(poll.wait(s(22)), Some(s(1)));
        assert!(!poll.ready(s(23)));
        assert_eq!(poll.wait(s(23)), None);
    }

    #[test]
    fn slow_down_keeps_the_increased_interval_and_never_shortens_it() {
        let s = Duration::from_secs;
        let mut poll = DevicePoll::new(s(0), s(900), s(5));
        poll.slow_down(s(5), s(8));
        assert_eq!(poll.wait(s(5)), Some(s(10)));
        poll.pending(s(15));
        assert_eq!(poll.wait(s(15)), Some(s(10)));
        poll.slow_down(s(25), s(20));
        assert_eq!(poll.wait(s(25)), Some(s(20)));
        poll.pending(s(45));
        assert_eq!(poll.wait(s(45)), Some(s(20)));
    }
}
