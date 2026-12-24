//! The clock: the one place the loop and the tools read the time or wait, so a test controls both.

use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use tokio::sync::watch;

/// Tells the time and waits.
///
/// A caller can rely on this:
/// - `now` is the time to stamp on a record line. A system clock can be set back, so two
///   readings can go backwards, and a caller that measures a span from them handles that.
/// - `sleep` resolves once at least `duration` has passed on this clock. Dropping the future
///   stops the wait, and nothing is left running.
/// - `awake` never goes back, and neither it nor `sleep` counts time in which the machine slept. A
///   limit on time goes by these two.
pub trait Clock: Send + Sync {
    /// The current time.
    fn now(&self) -> Timestamp;

    /// Waits until `duration` has passed.
    fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send;

    /// How long the machine has been awake since some moment that stays the same for the process.
    fn awake(&self) -> Duration;
}

/// The operating system's clock, for real sessions.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }

    fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(duration)
    }

    fn awake(&self) -> Duration {
        // The system's timer behind `Instant` stands still while the machine sleeps, on macOS and
        // on Linux.
        static FIRST_LOOK: LazyLock<Instant> = LazyLock::new(Instant::now);
        FIRST_LOOK.elapsed()
    }
}

/// A clock that moves only when a test moves it.
///
/// Clones share one time, so a test can hand a clone to the code under test and move it from its
/// own copy. It is public, not behind a feature, for the same reason as the scripted model: any
/// crate's tests can use it with a plain `cargo test`.
#[derive(Debug, Clone)]
pub struct ManualClock {
    state: Arc<watch::Sender<State>>,
}

#[derive(Debug)]
struct State {
    now: Timestamp,
    awake: Duration,
    // When each sleep that is waiting on the clock ends, by `awake`, in no order.
    sleeps: Vec<Duration>,
}

impl ManualClock {
    /// Makes a clock that reads `start` until it is moved.
    pub fn new(start: Timestamp) -> Self {
        let state = State {
            now: start,
            awake: Duration::ZERO,
            sleeps: Vec::new(),
        };
        Self {
            state: Arc::new(watch::Sender::new(state)),
        }
    }

    /// Moves the clock forward, ending every sleep whose time has come.
    pub fn advance(&self, duration: Duration) {
        self.state.send_modify(|state| {
            state.now = later(state.now, duration);
            state.awake = state.awake.saturating_add(duration);
        });
    }

    /// Moves the clock forward as a machine does that slept for `duration`. No sleep ends by it.
    pub fn advance_asleep(&self, duration: Duration) {
        self.state
            .send_modify(|state| state.now = later(state.now, duration));
    }

    /// Waits until a sleep that ends `duration` from now is waiting on this clock, then moves
    /// the clock forward by `duration`.
    ///
    /// A test uses this to run out one wait in the code under test without guessing when that
    /// code starts it. A wait of another length is left alone, so a test of the wrong length
    /// never ends.
    pub async fn advance_through_sleep(&self, duration: Duration) {
        self.sleep_begins(duration).await;
        self.advance(duration);
    }

    /// Waits until a sleep that ends `duration` from now is waiting on this clock.
    pub async fn sleep_begins(&self, duration: Duration) {
        let mut state = self.state.subscribe();
        // `self` holds the sender, so the wait cannot fail.
        let _ = state
            .wait_for(|state| {
                let end = state.awake.saturating_add(duration);
                state.sleeps.contains(&end)
            })
            .await;
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        self.state.borrow().now
    }

    fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send {
        let clock = self.clone();
        // Like a real timer, the sleep is measured from the call, not from the first poll.
        let end = self.awake().saturating_add(duration);
        async move {
            clock.state.send_modify(|state| state.sleeps.push(end));
            let _waiting = Waiting {
                clock: clock.clone(),
                end,
            };
            let mut state = clock.state.subscribe();
            // `clock` holds the sender for as long as this wait, so the wait cannot fail.
            let _ = state.wait_for(|state| state.awake >= end).await;
        }
    }

    fn awake(&self) -> Duration {
        self.state.borrow().awake
    }
}

/// Takes a sleep off the clock's list when the sleep ends or is dropped.
struct Waiting {
    clock: ManualClock,
    end: Duration,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.clock.state.send_modify(|state| {
            if let Some(index) = state.sleeps.iter().position(|end| *end == self.end) {
                state.sleeps.swap_remove(index);
            }
        });
    }
}

/// Adds a duration to a time, stopping at the latest time `Timestamp` can hold.
fn later(time: Timestamp, duration: Duration) -> Timestamp {
    time.checked_add(duration).unwrap_or(Timestamp::MAX)
}
