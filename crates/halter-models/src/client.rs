//! The HTTP client every adapter uses, and how a failure to reach the server reads as Halter's.

use std::error::Error;
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

use halter_core::model::ModelFailure;
use reqwest::Url;
use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::redirect::Policy;

use crate::setup_error::SetupError;

/// How long a call waits for the next bytes, headers included, before it counts as stalled.
pub(crate) const STALL_LIMIT: Duration = Duration::from_secs(300);

/// How long a connection may take to open.
const CONNECT_LIMIT: Duration = Duration::from_secs(30);

/// Builds the client. Certificates are checked against the operating system's own store, which is
/// where a company proxy's certificate lives.
pub(crate) fn http_client() -> Result<reqwest::Client, SetupError> {
    built(builder())
}

/// The client for calls to `url`. A server on this machine is reached without the user's proxy,
/// which would take the conversation to another machine and could not find the server from there.
pub(crate) fn client_for(url: &Url) -> Result<reqwest::Client, SetupError> {
    if is_on_this_machine(url) {
        built(builder().no_proxy())
    } else {
        http_client()
    }
}

/// The client for plain HTTP to servers on this machine. It needs no certificates, which a small
/// system may lack, and no proxy sees its requests.
pub(crate) fn plain_local_client() -> Result<reqwest::Client, SetupError> {
    built(builder().no_proxy().tls_certs_only([]))
}

/// The client for the program at the other end of the Unix socket `path`, whatever the address of a
/// request says.
pub(crate) fn socket_client(path: &Path) -> Result<reqwest::Client, SetupError> {
    built(builder().no_proxy().tls_certs_only([]).unix_socket(path))
}

pub(crate) fn is_on_this_machine(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback() || address.is_unspecified())
}

fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_LIMIT)
        // A redirect would carry the API key header to wherever it points. reqwest drops
        // `Authorization` on a redirect to another host, but not a provider's own key header.
        .redirect(Policy::none())
        .user_agent(concat!("halter/", env!("CARGO_PKG_VERSION")))
}

fn built(builder: reqwest::ClientBuilder) -> Result<reqwest::Client, SetupError> {
    builder
        .build()
        .map_err(|error| SetupError::HttpClient(describe(&error)))
}

/// The URL of `path` under the base URL, such as `v1/messages` under `https://api.anthropic.com`.
pub(crate) fn endpoint(base_url: &str, path: &str) -> Result<Url, SetupError> {
    let base = Url::parse(base_url).map_err(|_| SetupError::InvalidBaseUrl)?;
    if !base.username().is_empty() || base.password().is_some() {
        return Err(SetupError::CredentialsInBaseUrl);
    }
    // A query or fragment would end up in front of the path, so the call would go elsewhere.
    if !matches!(base.scheme(), "http" | "https")
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(SetupError::InvalidBaseUrl);
    }
    let joined = format!("{}/{path}", base.as_str().trim_end_matches('/'));
    Url::parse(&joined).map_err(|_| SetupError::InvalidBaseUrl)
}

/// The `Authorization` header that carries `api_key`, marked sensitive so it never shows in
/// `Debug` output.
pub(crate) fn bearer(api_key: &str) -> Result<HeaderValue, SetupError> {
    let mut value = HeaderValue::from_str(&format!("Bearer {api_key}"))
        .map_err(|_| SetupError::InvalidApiKey)?;
    value.set_sensitive(true);
    Ok(value)
}

/// Sends a request, waiting no longer than the stall limit for the response's headers.
pub(crate) async fn send(
    request: reqwest::RequestBuilder,
) -> Result<reqwest::Response, ModelFailure> {
    let Ok(sent) = tokio::time::timeout(STALL_LIMIT, request.send()).await else {
        return Err(ModelFailure::Stalled);
    };
    sent.map_err(|error| transport_failure(&error))
}

/// The failure for a request that got no answer from the server.
pub(crate) fn transport_failure(error: &reqwest::Error) -> ModelFailure {
    match certificate_problem(error) {
        Some(message) => ModelFailure::CertificateRejected { message },
        None => ModelFailure::ConnectionLost,
    }
}

/// What TLS said about the server's certificate, when that is why `error` happened.
fn certificate_problem(error: &(dyn Error + 'static)) -> Option<String> {
    let mut cause = Some(error);
    while let Some(current) = cause {
        if let Some(tls) = current.downcast_ref::<rustls::Error>() {
            let about_certificate = matches!(
                tls,
                rustls::Error::InvalidCertificate(_) | rustls::Error::NoCertificatesPresented
            );
            return about_certificate.then(|| tls.to_string());
        }
        cause = next_cause(current);
    }
    None
}

/// The error under `error`. An I/O error's `source` skips the error it wraps, and the TLS error
/// arrives wrapped in two of them, so an I/O error's wrapped error is taken instead.
fn next_cause<'a>(error: &'a (dyn Error + 'static)) -> Option<&'a (dyn Error + 'static)> {
    match error.downcast_ref::<std::io::Error>() {
        Some(io) => io.get_ref().map(|inner| inner as &(dyn Error + 'static)),
        None => error.source(),
    }
}

/// How long the server asked to wait, from a `retry-after` header that gives whole seconds.
///
/// The header may also give a date. That form is read as no wait given, so the loop falls back
/// to its own schedule.
pub(crate) fn retry_after_ms(headers: &HeaderMap) -> Option<u64> {
    let seconds: u64 = headers
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    seconds.checked_mul(1000)
}

/// The error and each error under it, joined into one line.
fn describe(error: &(dyn Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(current) = cause {
        text.push_str(": ");
        text.push_str(&current.to_string());
        cause = current.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_goes_under_the_base_url_with_or_without_a_slash() {
        for base in ["https://api.example.com", "https://api.example.com/"] {
            let url = endpoint(base, "v1/messages").unwrap();
            assert_eq!(url.as_str(), "https://api.example.com/v1/messages");
        }
        let url = endpoint("http://localhost:8080/v1", "chat/completions").unwrap();
        assert_eq!(url.as_str(), "http://localhost:8080/v1/chat/completions");
    }

    #[test]
    fn a_base_url_with_a_user_or_password_is_refused() {
        for base in [
            "https://user:secret@api.example.com",
            "https://user@api.example.com",
            "https://:secret@api.example.com",
        ] {
            assert_eq!(
                endpoint(base, "v1/messages"),
                Err(SetupError::CredentialsInBaseUrl),
                "{base}"
            );
        }
    }

    #[test]
    fn a_base_url_that_is_not_plain_http_is_refused() {
        for base in [
            "ftp://api.example.com",
            "api.example.com",
            "",
            "https://gateway.example.com/anthropic?tenant=a",
            "https://gateway.example.com/anthropic#top",
        ] {
            assert_eq!(
                endpoint(base, "v1/messages"),
                Err(SetupError::InvalidBaseUrl),
                "{base}"
            );
        }
    }

    #[test]
    fn only_a_loopback_address_is_this_machine() {
        let is_here = |url: &str| is_on_this_machine(&Url::parse(url).unwrap());
        for here in [
            "http://localhost:11434/v1",
            "http://127.0.0.1:8000",
            "http://127.1",
            "https://[::1]:8443/v1",
            "http://0.0.0.0:8000",
        ] {
            assert!(is_here(here), "{here}");
        }
        for elsewhere in [
            "https://api.example.com",
            "http://localhost.example.com",
            "http://192.168.1.20:8000",
            "http://[2001:db8::1]",
        ] {
            assert!(!is_here(elsewhere), "{elsewhere}");
        }
    }

    fn wrapped_twice(tls: rustls::Error) -> std::io::Error {
        let inner = std::io::Error::new(std::io::ErrorKind::InvalidData, tls);
        std::io::Error::other(inner)
    }

    #[test]
    fn a_certificate_error_wrapped_in_io_errors_is_found() {
        let error = wrapped_twice(rustls::Error::InvalidCertificate(
            rustls::CertificateError::UnknownIssuer,
        ));
        assert_eq!(
            certificate_problem(&error),
            Some("invalid peer certificate: UnknownIssuer".to_owned())
        );
        let error = wrapped_twice(rustls::Error::NoCertificatesPresented);
        assert!(certificate_problem(&error).is_some());
    }

    #[test]
    fn another_tls_error_is_not_a_certificate_problem() {
        let error = wrapped_twice(rustls::Error::DecryptError);
        assert_eq!(certificate_problem(&error), None);
    }

    #[test]
    fn a_setup_failure_names_every_cause_in_one_line() {
        let error = std::io::Error::other(SetupError::InvalidApiKey);
        assert_eq!(
            describe(&error),
            "the API key holds characters that an HTTP header cannot carry"
        );
        let outer = std::io::Error::new(std::io::ErrorKind::NotFound, Chained(error));
        assert_eq!(
            describe(&outer),
            "no root certificates: the API key holds characters that an HTTP header cannot carry"
        );
    }

    #[derive(Debug)]
    struct Chained(std::io::Error);

    impl std::fmt::Display for Chained {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("no root certificates")
        }
    }

    impl Error for Chained {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn retry_after_in_seconds_is_read_and_a_date_is_not() {
        let mut headers = HeaderMap::new();
        assert_eq!(retry_after_ms(&headers), None);
        headers.insert(RETRY_AFTER, HeaderValue::from_static("7"));
        assert_eq!(retry_after_ms(&headers), Some(7000));
        headers.insert(
            RETRY_AFTER,
            HeaderValue::from_static("Wed, 21 Oct 2026 07:28:00 GMT"),
        );
        assert_eq!(retry_after_ms(&headers), None);
    }
}
