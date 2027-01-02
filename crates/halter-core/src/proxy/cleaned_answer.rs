//! A server's answer to a request that a key may have been filled in: read, cleaned of the key, and
//! written anew for the client.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, BufReader};

use crate::proxy::body_reader::{BodyLength, BodyReader};
use crate::proxy::key_cleaner::{CleanedStream, KeyCleaner};
use crate::proxy::message_text::{MessageText, write_now};
use crate::proxy::request_head::HOP_HEADERS;

/// The most bytes an answer's first lines may take. Some sites send long lists of what a page may
/// load, so this is more than a request may take.
const MOST_HEAD_BYTES: usize = 64 * 1024;

/// The most header lines an answer may have.
const MOST_HEADERS: usize = 256;

/// More headers that are not passed on: about one connection, written by the proxy itself, or an
/// offer of parts of a file, which the proxy never asks for.
const OWN_HEADERS: [&str; 5] = [
    "content-length",
    "transfer-encoding",
    "trailer",
    "upgrade",
    "accept-ranges",
];

/// The charsets that write a key's characters as ASCII does. Each stands for all whose names start
/// with it.
const READABLE_CHARSETS: [&str; 13] = [
    "utf-8",
    "utf8",
    "us-ascii",
    "ascii",
    "binary",
    "iso-8859-",
    "latin1",
    "windows-",
    "gb",
    "big5",
    "shift_jis",
    "euc-",
    "koi8-",
];

/// Why an answer is not passed on. The text is for the command's output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum AnswerRefusal {
    /// The connection ended or failed before the first lines did.
    #[error("the server ended the connection before it answered")]
    Ended,
    /// The first lines are no HTTP answer, or are longer than the proxy keeps.
    #[error("the server's answer is not HTTP that Halter can read")]
    Unreadable,
    /// The body's length is given in more than one way.
    #[error("the server's answer gives its length in more than one way")]
    UnclearLength,
    /// The body is compressed, so a key in it would not be seen.
    #[error(
        "the server compressed its answer although it was asked not to, so Halter can't check it \
         for your key"
    )]
    Compressed,
    /// The body is not in one of the [`READABLE_CHARSETS`], so a key in it would not be seen.
    #[error("the server wrote its answer in a charset in which Halter can't check it for your key")]
    OtherCharset,
    /// The body is a part of a file, which may start in the middle of a key.
    #[error(
        "the server sent only a part of a file, so Halter can't check it for your key: ask for \
         the whole file"
    )]
    Partial,
    /// The server goes on in another protocol.
    #[error("the server went on in another protocol, which Halter can't check for your key")]
    OtherProtocol,
}

/// The first lines of an answer that may be passed on. A key may still be in them.
pub(crate) struct AnswerHead {
    status: u16,
    reason: String,
    headers: Vec<(String, Vec<u8>)>,
    /// What the answer says its length is, also where no body follows, as after a `HEAD`.
    named_length: Option<u64>,
    /// None when no body follows.
    body: Option<BodyLength>,
    /// What the server sent after the first lines.
    rest: Vec<u8>,
}

impl AnswerHead {
    /// Reads the first lines of the answer to a request made with `method`. An answer that only
    /// says that another one follows is left out.
    ///
    /// Waits as long as the server says nothing. `answered` is told the answer's status code, also
    /// when the answer can't be passed on.
    pub(crate) async fn read(
        server: &mut (impl AsyncRead + Unpin),
        method: &str,
        answered: impl FnOnce(u16),
    ) -> Result<AnswerHead, AnswerRefusal> {
        let mut read = Vec::new();
        loop {
            if let Some((head, length)) = parse(&read)? {
                read.drain(..length);
                match head.status {
                    101 => {
                        answered(101);
                        return Err(AnswerRefusal::OtherProtocol);
                    }
                    100..=199 => continue,
                    status => {
                        answered(status);
                        return head.checked(method, read);
                    }
                }
            }
            if read.len() > MOST_HEAD_BYTES {
                return Err(AnswerRefusal::Unreadable);
            }
            let mut piece = [0_u8; 4096];
            match server.read(&mut piece).await {
                Ok(0) | Err(_) => return Err(AnswerRefusal::Ended),
                Ok(count) => read.extend_from_slice(&piece[..count]),
            }
        }
    }

    /// Writes the answer to `client`, its body read from `server`, with the stand-ins that `cleaner`
    /// knows in place of their keys.
    ///
    /// The last word of what has come is held back until it has ended, since it could be the start of
    /// a key. So a server that stops in the middle of a line and waits is not heard to the end.
    ///
    /// # Errors
    ///
    /// Fails when the body ends too early or can't be read, and when `client` takes no more.
    pub(crate) async fn pass_on(
        self,
        server: impl AsyncRead + Unpin,
        client: &mut (impl AsyncWrite + Unpin),
        cleaner: &KeyCleaner,
    ) -> io::Result<()> {
        write_now(client, &cleaner.whole(&self.first_lines())).await?;
        let Some(length) = self.body else {
            return Ok(());
        };
        let mut body = BodyReader::new(BufReader::new(self.rest.chain(server)), length);
        let mut stream = CleanedStream::new(cleaner);
        // A failure leaves the last word out, since it may be the most of a key that was cut short.
        while let Some(bytes) = body.next().await? {
            write_now(client, &length.piece(stream.push(&bytes))).await?;
        }
        write_now(client, &length.piece(stream.end())).await?;
        write_now(client, length.end()).await
    }

    fn first_lines(&self) -> Vec<u8> {
        let mut text = MessageText::starting(&format!("HTTP/1.1 {} {}", self.status, self.reason));
        text.headers(&self.headers);
        match (self.body, self.named_length) {
            (Some(body), _) => text.length(body),
            (None, Some(length)) => text.length(BodyLength::Bytes(length)),
            (None, None) => {}
        }
        text.closing()
    }
}

/// First lines as they were read, before it is known whether they may be passed on.
struct ParsedHead {
    status: u16,
    reason: String,
    headers: Vec<(String, Vec<u8>)>,
}

/// The first lines in `read` with their length, or none when they have not ended yet.
fn parse(read: &[u8]) -> Result<Option<(ParsedHead, usize)>, AnswerRefusal> {
    let mut headers = [httparse::EMPTY_HEADER; MOST_HEADERS];
    let mut answer = httparse::Response::new(&mut headers);
    let length = match answer.parse(read) {
        Ok(httparse::Status::Complete(length)) => length,
        Ok(httparse::Status::Partial) => return Ok(None),
        Err(_) => return Err(AnswerRefusal::Unreadable),
    };
    let head = ParsedHead {
        status: answer.code.ok_or(AnswerRefusal::Unreadable)?,
        reason: answer.reason.unwrap_or_default().to_owned(),
        headers: answer
            .headers
            .iter()
            .map(|header| (header.name.to_owned(), header.value.to_owned()))
            .collect(),
    };
    Ok(Some((head, length)))
}

impl ParsedHead {
    fn checked(self, method: &str, rest: Vec<u8>) -> Result<AnswerHead, AnswerRefusal> {
        let has_body = method != "HEAD" && self.status != 204 && self.status != 304;
        if self.status == 206 {
            return Err(AnswerRefusal::Partial);
        }
        if has_body && !self.is_plain() {
            return Err(AnswerRefusal::Compressed);
        }
        if has_body && !self.is_readable() {
            return Err(AnswerRefusal::OtherCharset);
        }
        let named_length = self.named_length()?;
        let encodings: Vec<_> = self.values("transfer-encoding").collect();
        let body = match (encodings.as_slice(), named_length) {
            ([], Some(length)) => BodyLength::Bytes(length),
            ([], None) => BodyLength::UntilClose,
            ([encoding], None) if encoding.eq_ignore_ascii_case(b"chunked") => BodyLength::Chunked,
            _ => return Err(AnswerRefusal::UnclearLength),
        };
        Ok(AnswerHead {
            status: self.status,
            reason: self.reason,
            headers: self
                .headers
                .into_iter()
                .filter(|(name, _)| {
                    let name = name.to_ascii_lowercase();
                    !HOP_HEADERS.contains(&name.as_str()) && !OWN_HEADERS.contains(&name.as_str())
                })
                .collect(),
            named_length,
            body: has_body.then_some(body),
            rest,
        })
    }

    fn values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a [u8]> {
        self.headers
            .iter()
            .filter(move |(found, _)| found.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_slice())
    }

    /// Whether the body comes as it is, and not compressed.
    fn is_plain(&self) -> bool {
        self.values("content-encoding")
            .all(|encoding| encoding.is_empty() || encoding.eq_ignore_ascii_case(b"identity"))
    }

    /// Whether the body is in a charset in which a key can be seen, or names none.
    fn is_readable(&self) -> bool {
        self.values("content-type").all(|value| {
            let value = String::from_utf8_lossy(value).to_ascii_lowercase();
            value
                .split(';')
                .filter_map(|part| part.split_once('='))
                .filter(|(name, _)| name.trim() == "charset")
                .all(|(_, charset)| {
                    let charset = charset.trim().trim_matches('"');
                    READABLE_CHARSETS
                        .iter()
                        .any(|readable| charset.starts_with(readable))
                })
        })
    }

    /// The length in the answer's `Content-Length`. Some servers repeat the header, which says
    /// nothing else as long as each one names the same length.
    fn named_length(&self) -> Result<Option<u64>, AnswerRefusal> {
        let mut lengths = self.values("content-length");
        let Some(first) = lengths.next() else {
            return Ok(None);
        };
        // Parsing alone would take a sign.
        if !first.iter().all(u8::is_ascii_digit) || !lengths.all(|length| length == first) {
            return Err(AnswerRefusal::UnclearLength);
        }
        std::str::from_utf8(first)
            .ok()
            .and_then(|length| length.parse().ok())
            .map(Some)
            .ok_or(AnswerRefusal::UnclearLength)
    }
}
