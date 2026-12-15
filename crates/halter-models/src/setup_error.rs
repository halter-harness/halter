//! Why an adapter could not be set up.

/// A reason an adapter could not be built. Each one is a mistake in the settings or the machine,
/// so trying again without a change gives the same result.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum SetupError {
    /// The base URL does not parse, is not http or https, or has a query or fragment.
    ///
    /// The URL is left out of the message, because a mistyped one can still hold a password.
    #[error("the base URL is not a plain http or https URL with no query or fragment")]
    InvalidBaseUrl,
    /// The base URL holds a user name or a password.
    #[error(
        "the base URL holds a user name or password; give the key through the API key variable instead"
    )]
    CredentialsInBaseUrl,
    /// The API key holds characters that an HTTP header cannot carry.
    #[error("the API key holds characters that an HTTP header cannot carry")]
    InvalidApiKey,
    /// The HTTP client could not be built, such as when the machine has no root certificates.
    #[error("the HTTP client could not be built: {0}")]
    HttpClient(String),
}
