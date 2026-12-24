//! When a failed model call is tried again, and how long the loop waits first.

use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::model::ModelFailure;

/// The attempts one model call gets, before Halter waits for the model longer if it may.
pub const MAX_ATTEMPTS: u32 = 5;

/// The longest that Halter waits by itself between two attempts.
const LONGEST_BACKOFF: Duration = Duration::from_mins(5);

/// How long to wait before the next attempt, or none when the failure is not worth another.
///
/// `spread_permille` moves a backoff wait to between 80% and 120% of itself. A wait the provider
/// asked for is kept as it is, so the loop never comes back sooner than it was told to.
///
/// Past the first five attempts, a failure that passes by itself is worth another for as long as
/// some of `patience` is left. The last wait is cut to end with it. One the provider asks for that is
/// longer is not started, and one that is shorter than the backoff is as long as the backoff.
pub(crate) fn retry_wait(
    failure: &ModelFailure,
    attempt: u32,
    spread_permille: u64,
    patience: Duration,
) -> Option<Duration> {
    let longest = if attempt < MAX_ATTEMPTS {
        Duration::MAX
    } else if patience.is_zero() {
        return None;
    } else {
        patience
    };
    // 1, 2, 4 and 8 seconds after attempts 1 to 4, and so on. The tenth is past the longest.
    let base_ms: u64 = 1_000 << (attempt.clamp(1, 10) - 1);
    let spread = Duration::from_millis(base_ms * spread_permille / 1_000);
    let backoff = spread.min(LONGEST_BACKOFF).min(longest);
    match failure {
        ModelFailure::RateLimited {
            retry_after_ms: Some(asked),
        } => {
            let asked = Duration::from_millis(*asked);
            // An asked wait of nothing would have the loop ask again and again for all of `patience`.
            let least = if attempt < MAX_ATTEMPTS {
                Duration::ZERO
            } else {
                backoff
            };
            (asked <= longest).then_some(asked.max(least))
        }
        ModelFailure::RateLimited {
            retry_after_ms: None,
        }
        | ModelFailure::Overloaded
        | ModelFailure::ServerError
        | ModelFailure::ConnectionLost
        | ModelFailure::Stalled => Some(backoff),
        // A first reply that cannot be read may be a one-off on the wire. Past that, it is
        // more likely the adapter, and trying again only spends time.
        ModelFailure::BadReply { .. } if attempt == 1 => Some(backoff),
        ModelFailure::BadReply { .. }
        | ModelFailure::QuotaExhausted
        | ModelFailure::AuthFailed
        | ModelFailure::ModelNotFound { .. }
        | ModelFailure::ContextTooLong
        | ModelFailure::CertificateRejected { .. }
        | ModelFailure::BadRequest { .. }
        | ModelFailure::LocalModelStopped { .. }
        | ModelFailure::UnexpectedStatus { .. } => None,
    }
}

/// A factor between 800 and 1,200 thousandths for one wait.
///
/// It comes from a hash of the session id and the attempt's place in it. Session ids are random,
/// so parallel sessions that fail together do not all retry at the same moment, and a session's
/// waits are the same every time it is replayed.
pub(crate) fn spread_permille(session_id: &str, prompt: u32, turn: u32, attempt: u32) -> u64 {
    let digest = Sha256::digest(format!("{session_id}\n{prompt}\n{turn}\n{attempt}"));
    let first = [digest[0], digest[1], digest[2], digest[3]];
    800 + u64::from(u32::from_le_bytes(first) % 401)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVEN: u64 = 1_000;

    fn waits(failure: &ModelFailure) -> Vec<Option<u64>> {
        (1..=MAX_ATTEMPTS)
            .map(|attempt| {
                retry_wait(failure, attempt, EVEN, Duration::ZERO)
                    .map(|wait| u64::try_from(wait.as_millis()).unwrap())
            })
            .collect()
    }

    #[test]
    fn a_passing_failure_waits_1_2_4_and_8_seconds_then_gives_up() {
        for failure in [
            ModelFailure::Overloaded,
            ModelFailure::ServerError,
            ModelFailure::ConnectionLost,
            ModelFailure::Stalled,
            ModelFailure::RateLimited {
                retry_after_ms: None,
            },
        ] {
            assert_eq!(
                waits(&failure),
                [Some(1_000), Some(2_000), Some(4_000), Some(8_000), None]
            );
        }
    }

    #[test]
    fn a_rate_limit_waits_as_asked_whatever_the_spread() {
        let failure = ModelFailure::RateLimited {
            retry_after_ms: Some(2_500),
        };
        assert_eq!(
            retry_wait(&failure, 3, 800, Duration::ZERO),
            Some(Duration::from_millis(2_500))
        );
        assert_eq!(
            retry_wait(&failure, MAX_ATTEMPTS, 800, Duration::ZERO),
            None
        );
    }

    #[test]
    fn with_patience_the_waits_go_on_and_grow_to_5_minutes() {
        let hour = Duration::from_secs(3_600);
        let waits: Vec<u64> = (5..=12)
            .map(|attempt| {
                retry_wait(&ModelFailure::ConnectionLost, attempt, EVEN, hour)
                    .unwrap()
                    .as_secs()
            })
            .collect();
        assert_eq!(waits, [16, 32, 64, 128, 256, 300, 300, 300]);
        let longest = retry_wait(&ModelFailure::Stalled, u32::MAX, 1_200, hour);
        assert_eq!(longest, Some(Duration::from_secs(300)));
    }

    #[test]
    fn the_last_wait_ends_with_the_patience() {
        let left = Duration::from_secs(20);
        let wait = |patience| retry_wait(&ModelFailure::ServerError, 9, EVEN, patience);
        assert_eq!(wait(left), Some(left));
        assert_eq!(wait(Duration::ZERO), None);
        // The first attempts don't use it up.
        assert_eq!(
            retry_wait(&ModelFailure::ServerError, 4, EVEN, Duration::from_secs(1)),
            Some(Duration::from_secs(8))
        );
    }

    #[test]
    fn a_wait_the_provider_asks_for_is_used_only_where_it_fits() {
        let asks = ModelFailure::RateLimited {
            retry_after_ms: Some(900_000),
        };
        let asked = Duration::from_mins(15);
        let wait = |attempt, patience| retry_wait(&asks, attempt, EVEN, patience);
        assert_eq!(wait(5, asked), Some(asked));
        assert_eq!(wait(5, Duration::from_secs(899)), None);
        assert_eq!(wait(4, Duration::ZERO), Some(asked));

        let at_once = ModelFailure::RateLimited {
            retry_after_ms: Some(0),
        };
        let hour = Duration::from_hours(1);
        let wait = |attempt| retry_wait(&at_once, attempt, EVEN, hour);
        assert_eq!(wait(4), Some(Duration::ZERO));
        assert_eq!(wait(5), Some(Duration::from_secs(16)));
        assert_eq!(wait(12), Some(LONGEST_BACKOFF));
    }

    #[test]
    fn patience_is_only_for_a_failure_that_passes() {
        let hour = Duration::from_secs(3_600);
        for failure in [
            ModelFailure::AuthFailed,
            ModelFailure::QuotaExhausted,
            ModelFailure::ContextTooLong,
            ModelFailure::BadRequest {
                message: "made-up refusal".to_owned(),
            },
            ModelFailure::BadReply {
                message: "no finish_reason".to_owned(),
            },
        ] {
            assert_eq!(retry_wait(&failure, 5, EVEN, hour), None, "{failure}");
        }
    }

    #[test]
    fn a_garbled_reply_gets_one_more_try() {
        let failure = ModelFailure::BadReply {
            message: "no finish_reason".to_owned(),
        };
        assert_eq!(waits(&failure), [Some(1_000), None, None, None, None]);
    }

    #[test]
    fn an_unexpected_status_or_a_bad_request_is_not_tried_again() {
        for failure in [
            ModelFailure::UnexpectedStatus {
                status: 409,
                message: "made-up conflict".to_owned(),
            },
            ModelFailure::BadRequest {
                message: "made-up refusal".to_owned(),
            },
        ] {
            assert_eq!(waits(&failure), [None, None, None, None, None]);
        }
    }

    #[test]
    fn the_spread_moves_a_wait_by_up_to_a_fifth() {
        assert_eq!(
            retry_wait(&ModelFailure::Overloaded, 2, 800, Duration::ZERO),
            Some(Duration::from_millis(1_600))
        );
        assert_eq!(
            retry_wait(&ModelFailure::Overloaded, 2, 1_200, Duration::ZERO),
            Some(Duration::from_millis(2_400))
        );
    }

    #[test]
    fn spreads_stay_within_a_fifth_and_differ_between_sessions() {
        let spreads: Vec<u64> = (0..1_000)
            .map(|session| spread_permille(&format!("session-{session}"), 1, 1, 1))
            .collect();
        assert!(spreads.iter().all(|spread| (800..=1_200).contains(spread)));
        assert!(spreads.iter().any(|spread| *spread < 900));
        assert!(spreads.iter().any(|spread| *spread > 1_100));
        assert_ne!(
            spread_permille("session-1", 1, 1, 1),
            spread_permille("session-1", 1, 1, 2)
        );
    }
}
