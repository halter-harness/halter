//! Gives the HTTP library the clock that Halter goes by.

use std::fmt::{self, Debug, Formatter};
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use halter_core::clock::Clock;
use hyper::rt::{Sleep, Timer};

/// Times a connection by the clock `C`.
#[derive(Debug, Clone)]
pub(super) struct ConnectionTimer<C> {
    clock: C,
    /// One moment on both clocks. The library reckons with an [`Instant`], which can't be made up.
    same: (Instant, Duration),
}

impl<C: Clock> ConnectionTimer<C> {
    pub(super) fn new(clock: C) -> ConnectionTimer<C> {
        let same = (Instant::now(), clock.awake());
        ConnectionTimer { clock, same }
    }
}

impl<C: Clock + Clone + 'static> Timer for ConnectionTimer<C> {
    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Sleep>> {
        let clock = self.clock.clone();
        let wait = async move { clock.sleep(duration).await };
        Box::pin(Wait(Mutex::new(Box::pin(wait))))
    }

    fn sleep_until(&self, deadline: Instant) -> Pin<Box<dyn Sleep>> {
        self.sleep(deadline.saturating_duration_since(self.now()))
    }

    fn now(&self) -> Instant {
        let (instant, awake) = self.same;
        instant + self.clock.awake().saturating_sub(awake)
    }
}

/// A sleep on the clock. The lock is there only because the library wants to share it.
struct Wait(Mutex<Pin<Box<dyn Future<Output = ()> + Send>>>);

impl Debug for Wait {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("Wait")
    }
}

impl Future for Wait {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        let wait = self.0.get_mut().unwrap_or_else(PoisonError::into_inner);
        wait.as_mut().poll(context)
    }
}

impl Sleep for Wait {}

#[cfg(test)]
mod tests {
    use halter_core::clock::ManualClock;

    use super::*;

    #[test]
    fn the_library_sees_time_pass_as_the_clock_does() {
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
        let timer = ConnectionTimer::new(clock.clone());
        let start = timer.now();
        clock.advance(Duration::from_secs(7));
        assert_eq!(timer.now(), start + Duration::from_secs(7));
    }
}
