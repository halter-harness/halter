//! The API key an adapter sends, kept out of `Debug` output and out of every failure's text.

use std::fmt;

use halter_core::model::ModelFailure;

/// What stands in a failure's text where the key was.
const HIDDEN: &str = "[API key]";

/// The key an adapter was set up with, held so a failure that quotes it can be cleaned.
///
/// A server can quote the request back in an error, and a failure's text goes into the session
/// record and onto the screen.
pub(crate) struct ApiKey(String);

impl ApiKey {
    /// Holds `key`.
    pub(crate) fn new(key: &str) -> Self {
        Self(key.to_owned())
    }

    /// `failure` with each copy of the key in its text replaced.
    pub(crate) fn hide_in(&self, failure: ModelFailure) -> ModelFailure {
        match failure {
            ModelFailure::ModelNotFound { message } => ModelFailure::ModelNotFound {
                message: self.hide(message),
            },
            ModelFailure::CertificateRejected { message } => ModelFailure::CertificateRejected {
                message: self.hide(message),
            },
            ModelFailure::BadRequest { message } => ModelFailure::BadRequest {
                message: self.hide(message),
            },
            ModelFailure::UnexpectedStatus { status, message } => ModelFailure::UnexpectedStatus {
                status,
                message: self.hide(message),
            },
            ModelFailure::BadReply { message } => ModelFailure::BadReply {
                message: self.hide(message),
            },
            ModelFailure::RateLimited { .. }
            | ModelFailure::Overloaded
            | ModelFailure::ServerError
            | ModelFailure::ConnectionLost
            | ModelFailure::Stalled
            | ModelFailure::QuotaExhausted
            | ModelFailure::AuthFailed
            | ModelFailure::ContextTooLong => failure,
        }
    }

    fn hide(&self, text: String) -> String {
        // An empty key would match between every two characters of the text.
        if self.0.is_empty() {
            return text;
        }
        text.replace(&self.0, HIDDEN)
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ApiKey(hidden)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-made-up-key-for-tests";

    fn quoting(text: &str) -> String {
        format!("Bad header: Bearer {text}, and again {text}")
    }

    #[test]
    fn every_failure_with_text_loses_each_copy_of_the_key() {
        let quoted = quoting(KEY);
        let hidden = quoting(HIDDEN);
        for (failure, expected) in [
            (
                ModelFailure::ModelNotFound {
                    message: quoted.clone(),
                },
                ModelFailure::ModelNotFound {
                    message: hidden.clone(),
                },
            ),
            (
                ModelFailure::CertificateRejected {
                    message: quoted.clone(),
                },
                ModelFailure::CertificateRejected {
                    message: hidden.clone(),
                },
            ),
            (
                ModelFailure::BadRequest {
                    message: quoted.clone(),
                },
                ModelFailure::BadRequest {
                    message: hidden.clone(),
                },
            ),
            (
                ModelFailure::UnexpectedStatus {
                    status: 409,
                    message: quoted.clone(),
                },
                ModelFailure::UnexpectedStatus {
                    status: 409,
                    message: hidden.clone(),
                },
            ),
            (
                ModelFailure::BadReply {
                    message: quoted.clone(),
                },
                ModelFailure::BadReply {
                    message: hidden.clone(),
                },
            ),
        ] {
            assert_eq!(ApiKey::new(KEY).hide_in(failure), expected);
        }
    }

    #[test]
    fn text_without_the_key_is_kept_as_it_was() {
        let failure = ModelFailure::BadRequest {
            message: "max_tokens must be at most 8192".to_owned(),
        };
        assert_eq!(ApiKey::new(KEY).hide_in(failure.clone()), failure);
    }

    #[test]
    fn an_empty_key_hides_nothing() {
        let failure = ModelFailure::BadReply {
            message: "no end event".to_owned(),
        };
        assert_eq!(ApiKey::new("").hide_in(failure.clone()), failure);
    }

    #[test]
    fn failures_without_text_are_kept() {
        let failure = ModelFailure::RateLimited {
            retry_after_ms: Some(1000),
        };
        assert_eq!(ApiKey::new(KEY).hide_in(failure.clone()), failure);
    }

    #[test]
    fn debug_output_says_a_key_is_held_without_showing_it() {
        let shown = format!("{:?}", ApiKey::new(KEY));
        assert_eq!(shown, "ApiKey(hidden)");
    }
}
