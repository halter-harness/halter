//! Checks when the caps on turns, time and cost end a prompt.

use std::time::Duration;

use halter_core::event::EndReason;
use halter_core::limits::{Limits, Used};

const LIMITS: Limits = Limits {
    max_turns: 10,
    max_seconds: 60,
    max_cost_usd: Some(1.5),
};

fn used(prompt_turns: u32, seconds: u64, session_cost_usd: Option<f64>) -> Used {
    Used {
        prompt_turns,
        prompt_time: Duration::from_secs(seconds),
        session_cost_usd,
    }
}

#[test]
fn nothing_ends_a_prompt_below_every_cap() {
    let below = Used {
        prompt_turns: 9,
        prompt_time: Duration::from_millis(59_999),
        session_cost_usd: Some(1.49),
    };

    assert_eq!(LIMITS.reached(&below), None);
}

#[test]
fn each_cap_ends_the_prompt_once_it_is_reached() {
    assert_eq!(LIMITS.reached(&used(10, 0, None)), Some(EndReason::TurnCap));
    assert_eq!(LIMITS.reached(&used(0, 60, None)), Some(EndReason::TimeCap));
    assert_eq!(
        LIMITS.reached(&used(0, 0, Some(1.5))),
        Some(EndReason::CostCap)
    );
}

#[test]
fn turns_are_checked_before_time_and_time_before_cost() {
    assert_eq!(
        LIMITS.reached(&used(10, 60, Some(2.0))),
        Some(EndReason::TurnCap)
    );
    assert_eq!(
        LIMITS.reached(&used(0, 60, Some(2.0))),
        Some(EndReason::TimeCap)
    );
}

#[test]
fn without_a_cost_cap_cost_never_ends_a_prompt() {
    let no_cap = Limits {
        max_cost_usd: None,
        ..LIMITS
    };

    assert_eq!(no_cap.reached(&used(0, 0, Some(1_000.0))), None);
    assert_eq!(no_cap.reached(&used(0, 0, None)), None);
}

#[test]
fn a_cost_cap_with_a_cost_that_could_not_be_counted_ends_the_prompt() {
    assert_eq!(
        LIMITS.reached(&used(0, 0, None)),
        Some(EndReason::CostUnknown)
    );
}

#[test]
fn the_time_left_shrinks_to_zero_and_stays_there() {
    assert_eq!(LIMITS.time_left(Duration::ZERO), Duration::from_secs(60));
    assert_eq!(
        LIMITS.time_left(Duration::from_millis(59_500)),
        Duration::from_millis(500)
    );
    assert_eq!(LIMITS.time_left(Duration::from_secs(90)), Duration::ZERO);
}
