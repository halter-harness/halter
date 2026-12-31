//! Reads the first lines of a request sent to the proxy, and writes the ones it passes on.

use tokio::io::{AsyncRead, AsyncReadExt};
use url::{Position, Url};

/// The most bytes a request's first lines may take. Browsers and package managers send far
/// fewer, and the proxy keeps them in memory until they end.
const MOST_HEAD_BYTES: usize = 16 * 1024;

/// The most header lines a request may have.
const MOST_HEADERS: usize = 64;

/// Headers that speak to the proxy or to this one connection, which are never passed on.
pub(crate) const HOP_HEADERS: [&str; 5] = [
    "connection",
    "keep-alive",
    "proxy-authorization",
    "proxy-connection",
    "host",
];

/// What a request asks the proxy for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestKind {
    /// `CONNECT host:port`: a tunnel, as HTTPS clients ask for.
    Tunnel,
    /// Any other method with a whole `http://` URL.
    Plain,
}

/// A request's first lines, and the bytes the client sent after them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestHead {
    pub(crate) kind: RequestKind,
    pub(crate) method: String,
    /// The `1` or `0` of `HTTP/1.1` or `HTTP/1.0`, passed on as the client sent it, so the
    /// server answers in a form the client reads.
    pub(crate) minor_version: u8,
    /// The request's target as sent: `host:port` for a tunnel, a URL otherwise.
    pub(crate) target: String,
    pub(crate) headers: Vec<(String, Vec<u8>)>,
    /// Whether one of the first lines ends in a line feed with no carriage return before it.
    pub(crate) has_bare_line_feed: bool,
    /// What followed the first lines, such as the start of a body or of a TLS handshake.
    pub(crate) rest: Vec<u8>,
}

/// Why a request's first lines cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum HeadError {
    /// The client closed the connection, or it failed, before the first lines ended.
    #[error("the connection ended before the request's first lines did")]
    Ended,
    /// The first lines are longer than the proxy keeps.
    #[error("the request's first lines are longer than 16 KiB or 64 headers")]
    TooLong,
    /// The first lines are not an HTTP request.
    #[error("the request's first lines are not HTTP")]
    NotHttp,
}

/// Reads from `client` until a request's first lines have ended.
///
/// Waits as long as the client sends nothing, so the caller bounds the time.
pub(crate) async fn read_head(
    client: &mut (impl AsyncRead + Unpin),
) -> Result<RequestHead, HeadError> {
    let mut read = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        let count = client
            .read(&mut chunk)
            .await
            .map_err(|_| HeadError::Ended)?;
        if count == 0 {
            return Err(HeadError::Ended);
        }
        read.extend_from_slice(&chunk[..count]);
        if let Some(head) = parse(&read)? {
            return Ok(head);
        }
        if read.len() > MOST_HEAD_BYTES {
            return Err(HeadError::TooLong);
        }
    }
}

/// The request in `read`, or none when its first lines have not ended yet.
fn parse(read: &[u8]) -> Result<Option<RequestHead>, HeadError> {
    let mut headers = [httparse::EMPTY_HEADER; MOST_HEADERS];
    let mut request = httparse::Request::new(&mut headers);
    let length = match request.parse(read) {
        Ok(httparse::Status::Complete(length)) => length,
        Ok(httparse::Status::Partial) => return Ok(None),
        Err(httparse::Error::TooManyHeaders) => return Err(HeadError::TooLong),
        Err(_) => return Err(HeadError::NotHttp),
    };
    // A complete request always has a method and a target.
    let (Some(method), Some(target), Some(minor_version)) =
        (request.method, request.path, request.version)
    else {
        return Err(HeadError::NotHttp);
    };
    let kind = if method == "CONNECT" {
        RequestKind::Tunnel
    } else {
        RequestKind::Plain
    };
    Ok(Some(RequestHead {
        kind,
        method: method.to_owned(),
        minor_version,
        target: target.to_owned(),
        headers: request
            .headers
            .iter()
            .map(|header| (header.name.to_owned(), header.value.to_owned()))
            .collect(),
        has_bare_line_feed: has_bare_line_feed(&read[..length]),
        rest: read[length..].to_vec(),
    }))
}

fn has_bare_line_feed(lines: &[u8]) -> bool {
    lines
        .split(|&byte| byte == b'\n')
        // What follows the last line feed is no line.
        .rev()
        .skip(1)
        .any(|line| !line.ends_with(b"\r"))
}

impl RequestHead {
    /// The values of the headers called `name`, whatever the case of their letters.
    pub(crate) fn values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a [u8]> {
        self.headers
            .iter()
            .filter(move |(found, _)| found.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_slice())
    }

    /// What the client sent to show the proxy that it may use it.
    pub(crate) fn password_header(&self) -> Option<&[u8]> {
        self.values("proxy-authorization").next()
    }

    /// The first lines to send the host for a plain request: the path in place of the whole
    /// URL, a `Host` header from the URL, no headers meant for the proxy, and a request to
    /// close the connection after the answer. A second request on the same connection would
    /// reach the host without a check, so each request gets a connection of its own.
    ///
    /// None when the target is not a URL with a host.
    pub(crate) fn passed_on(&self) -> Option<Vec<u8>> {
        let url = Url::parse(&self.target).ok()?;
        let host = &url[Position::BeforeHost..Position::AfterPort];
        if host.is_empty() {
            return None;
        }
        let path = match &url[Position::BeforePath..Position::AfterQuery] {
            "" => "/",
            path => path,
        };
        let mut head = format!(
            "{} {path} HTTP/1.{}\r\nHost: {host}\r\n",
            self.method, self.minor_version
        )
        .into_bytes();
        for (name, value) in &self.headers {
            if HOP_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
                continue;
            }
            head.extend_from_slice(name.as_bytes());
            head.extend_from_slice(b": ");
            head.extend_from_slice(value);
            head.extend_from_slice(b"\r\n");
        }
        head.extend_from_slice(b"Connection: close\r\n\r\n");
        Some(head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn head_of(bytes: &[u8]) -> Result<RequestHead, HeadError> {
        let mut client = bytes;
        read_head(&mut client).await
    }

    #[tokio::test]
    async fn a_tunnel_request_keeps_what_follows_its_first_lines() {
        let head = head_of(b"CONNECT pypi.org:443 HTTP/1.1\r\nHost: pypi.org:443\r\n\r\nhello")
            .await
            .unwrap();
        assert_eq!(head.kind, RequestKind::Tunnel);
        assert_eq!(head.target, "pypi.org:443");
        assert_eq!(head.rest, b"hello");
    }

    #[tokio::test]
    async fn a_plain_request_is_passed_on_with_its_path_and_without_proxy_headers() {
        let head = head_of(
            b"GET http://example.com:8080/simple/?q=1 HTTP/1.1\r\n\
              Host: other.example\r\n\
              Proxy-Authorization: Basic made-up\r\n\
              Proxy-Connection: keep-alive\r\n\
              Connection: keep-alive\r\n\
              Accept: */*\r\n\r\n",
        )
        .await
        .unwrap();
        assert_eq!(head.kind, RequestKind::Plain);
        assert_eq!(
            String::from_utf8(head.passed_on().unwrap()).unwrap(),
            "GET /simple/?q=1 HTTP/1.1\r\nHost: example.com:8080\r\nAccept: */*\r\n\
             Connection: close\r\n\r\n"
        );
    }

    #[tokio::test]
    async fn an_http_1_0_request_is_passed_on_as_http_1_0() {
        let head = head_of(b"GET http://example.com/ HTTP/1.0\r\n\r\n")
            .await
            .unwrap();
        let passed = String::from_utf8(head.passed_on().unwrap()).unwrap();
        assert!(passed.starts_with("GET / HTTP/1.0\r\n"), "{passed}");
    }

    #[tokio::test]
    async fn a_url_with_no_path_asks_for_the_root() {
        let head = head_of(b"GET http://example.com HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        let passed = String::from_utf8(head.passed_on().unwrap()).unwrap();
        assert!(
            passed.starts_with("GET / HTTP/1.1\r\nHost: example.com\r\n"),
            "{passed}"
        );
    }

    #[tokio::test]
    async fn a_path_alone_cannot_be_passed_on() {
        let head = head_of(b"GET /simple/ HTTP/1.1\r\nHost: example.com\r\n\r\n")
            .await
            .unwrap();
        assert_eq!(head.passed_on(), None);
    }

    #[tokio::test]
    async fn first_lines_that_never_end_are_refused_past_the_limit() {
        let mut bytes = b"GET http://example.com/ HTTP/1.1\r\n".to_vec();
        while bytes.len() <= MOST_HEAD_BYTES {
            bytes.extend_from_slice(b"Cookie: made-up\r\n");
        }
        // Not ended by a blank line, and more is never coming.
        assert_eq!(head_of(&bytes).await, Err(HeadError::TooLong));
    }

    #[tokio::test]
    async fn a_head_of_twelve_kib_is_read() {
        // Browsers send heads of up to about 8 KiB, with large cookies.
        let mut bytes = b"GET http://example.com/ HTTP/1.1\r\nCookie: ".to_vec();
        bytes.resize(12 * 1024, b'a');
        bytes.extend_from_slice(b"\r\n\r\n");
        assert!(head_of(&bytes).await.is_ok());
    }

    #[tokio::test]
    async fn first_lines_that_arrive_in_uneven_pieces_are_refused_past_the_limit() {
        // One header line that never ends, so the line count stays within its limit.
        let rest = vec![b'a'; 2 * MOST_HEAD_BYTES];
        // The first piece is shorter than a read, so the reads never land on the limit exactly.
        let first = b"GET http://example.com/ HTTP/1.1\r\nCookie: ";
        let mut client = (&first[..]).chain(&rest[..]);
        assert_eq!(read_head(&mut client).await, Err(HeadError::TooLong));
    }

    #[tokio::test]
    async fn too_many_headers_are_refused() {
        let mut bytes = b"GET http://example.com/ HTTP/1.1\r\n".to_vec();
        for _ in 0..=MOST_HEADERS {
            bytes.extend_from_slice(b"A: b\r\n");
        }
        bytes.extend_from_slice(b"\r\n");
        assert_eq!(head_of(&bytes).await, Err(HeadError::TooLong));
    }

    #[tokio::test]
    async fn bytes_that_are_not_http_are_refused() {
        assert_eq!(
            head_of(b"\x16\x03\x01 not a request\r\n\r\n").await,
            Err(HeadError::NotHttp)
        );
    }

    #[tokio::test]
    async fn a_connection_that_ends_early_is_reported() {
        assert_eq!(
            head_of(b"GET http://example.com/ HTTP/1.1\r\n").await,
            Err(HeadError::Ended)
        );
    }
}
