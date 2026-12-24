//! When a failed model call is tried again, and how long the loop waits first.

use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::model::ModelFailure;

/// The most attempts one model call gets.
pub const MAX_ATTEMPTS: u32 = 5;

/// How long to wait before the next attempt, or none when the failure is not worth another.
///
/// `spread_permille` moves a backoff wait to between 80% and 120% of itself. A wait the provider
/// asked for is kept as it is, so the loop never comes back sooner than it was told to.
pub(crate) fn retry_wait(
    failure: &ModelFailure,
    attempt: u32,
    spread_permille: u64,
) -> Option<Duration> {
    if attempt >= MAX_ATTEMPTS {
        return None;
    }
    // 1, 2, 4 and 8 seconds after attempts 1 to 4.
    let base_ms: u64 = 1_000 << (attempt.clamp(1, 4) - 1);
    let backoff = || Some(Duration::from_millis(base_ms * spread_permille / 1_000));
    match failure {
        ModelFailure::RateLimited {
            retry_after_ms: Some(asked),
        } => Some(Duration::from_millis(*asked)),
        ModelFailure::RateLimited {
            retry_after_ms: None,
        }
        | ModelFailure::Overloaded
        | ModelFailure::ServerError
        | ModelFailure::ConnectionLost
        | ModelFailure::Stalled => backoff(),
        // A first reply that cannot be read may be a one-off on the wire. Past that, it is
        // more likely the adapter, and trying again only spends time.
        ModelFailure::BadReply { .. } if attempt == 1 => backoff(),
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
                retry_wait(failure, attempt, EVEN)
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
            retry_wait(&failure, 3, 800),
            Some(Duration::from_millis(2_500))
        );
        assert_eq!(retry_wait(&failure, MAX_ATTEMPTS, 800), None);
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
            retry_wait(&ModelFailure::Overloaded, 2, 800),
            Some(Duration::from_millis(1_600))
        );
        assert_eq!(
            retry_wait(&ModelFailure::Overloaded, 2, 1_200),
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
