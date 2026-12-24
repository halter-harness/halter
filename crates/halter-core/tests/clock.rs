//! Checks the clocks that the loop and the tools tell the time and wait by.

use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use halter_core::clock::{Clock, ManualClock, SystemClock};
use jiff::Timestamp;

fn start() -> Timestamp {
    "2027-01-10T09:00:00Z".parse().expect("the time is valid")
}

/// Polls a future once, and says whether it finished.
fn finishes_now(future: impl Future) -> bool {
    let mut context = Context::from_waker(Waker::noop());
    pin!(future).poll(&mut context).is_ready()
}

#[test]
fn the_system_clock_reads_the_current_time() {
    let lower_bound: Timestamp = "2026-12-01T00:00:00Z".parse().unwrap();

    assert!(SystemClock.now() > lower_bound);
}

#[test]
fn a_manual_clock_moves_only_when_told() {
    let clock = ManualClock::new(start());

    let before = clock.now();
    clock.advance(Duration::from_secs(90));

    assert_eq!(before, start());
    assert_eq!(clock.now(), start() + Duration::from_secs(90));
}

#[test]
fn the_system_clock_counts_the_time_awake_and_never_goes_back() {
    let first = SystemClock.awake();
    let mut later = SystemClock.awake();
    while later == first {
        later = SystemClock.awake();
    }

    assert!(later > first);
}

#[test]
fn a_machine_that_slept_shows_a_later_time_and_no_more_time_awake() {
    let clock = ManualClock::new(start());
    let mut sleep = pin!(clock.sleep(Duration::from_secs(5)));
    let mut context = Context::from_waker(Waker::noop());
    assert!(sleep.as_mut().poll(&mut context).is_pending());

    clock.advance(Duration::from_secs(4));
    clock.advance_asleep(Duration::from_secs(3600));

    assert_eq!(clock.now(), start() + Duration::from_secs(3604));
    assert_eq!(clock.awake(), Duration::from_secs(4));
    assert!(sleep.as_mut().poll(&mut context).is_pending());
    clock.advance(Duration::from_secs(1));
    assert!(sleep.as_mut().poll(&mut context).is_ready());
}

#[test]
fn a_sleep_ends_once_its_time_has_passed() {
    let clock = ManualClock::new(start());
    let mut sleep = pin!(clock.sleep(Duration::from_secs(5)));
    let mut context = Context::from_waker(Waker::noop());

    let at_start = sleep.as_mut().poll(&mut context);
    clock.advance(Duration::from_secs(4));
    let just_before = sleep.as_mut().poll(&mut context);
    clock.advance(Duration::from_secs(1));
    let on_time = sleep.as_mut().poll(&mut context);

    assert_eq!(
        [at_start, just_before, on_time],
        [Poll::Pending, Poll::Pending, Poll::Ready(())]
    );
}

#[test]
fn advancing_through_a_sleep_waits_for_a_sleep_of_that_length() {
    let clock = ManualClock::new(start());
    let mut short = pin!(clock.sleep(Duration::from_secs(5)));
    let mut long = pin!(clock.sleep(Duration::from_secs(10)));
    let mut context = Context::from_waker(Waker::noop());
    assert!(short.as_mut().poll(&mut context).is_pending());
    assert!(long.as_mut().poll(&mut context).is_pending());

    let other_length = finishes_now(clock.advance_through_sleep(Duration::from_secs(7)));
    let same_length = finishes_now(clock.advance_through_sleep(Duration::from_secs(5)));

    assert!(!other_length);
    assert!(same_length);
    assert_eq!(clock.now(), start() + Duration::from_secs(5));
    assert!(short.as_mut().poll(&mut context).is_ready());
    assert!(long.as_mut().poll(&mut context).is_pending());
}

#[test]
fn a_dropped_sleep_is_no_longer_waited_on() {
    let clock = ManualClock::new(start());
    let mut context = Context::from_waker(Waker::noop());
    let mut long = pin!(clock.sleep(Duration::from_secs(10)));
    assert!(long.as_mut().poll(&mut context).is_pending());
    {
        let mut short = pin!(clock.sleep(Duration::from_secs(5)));
        assert!(short.as_mut().poll(&mut context).is_pending());
    }

    let dropped = finishes_now(clock.advance_through_sleep(Duration::from_secs(5)));
    let kept = finishes_now(clock.advance_through_sleep(Duration::from_secs(10)));

    assert!(!dropped);
    assert!(kept);
}
