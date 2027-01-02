//! A request on a connection whose encryption the proxy opened: read whole, checked, and written
//! anew for the server, so that the two can't read it in two ways.

use std::fmt;
use std::io;
use std::pin::pin;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::Notify;

use crate::held_key::HeldKey;
use crate::proxy::body_reader::{BodyLength, BodyReader};
use crate::proxy::cleaned_answer::AnswerHead;
use crate::proxy::key_cleaner::KeyCleaner;
use crate::proxy::message_text::{MessageText, write_now};
use crate::proxy::push_request::is_of_a_push;
use crate::proxy::request_head::{HOP_HEADERS, RequestHead, read_head};
use crate::proxy::{Reply, logged_host, reply};
use crate::request_target::{Target, read_host, split_port};

/// More headers that are about one connection, or that the proxy writes itself. They are left out
/// of what the server gets.
const OWN_HEADERS: [&str; 9] = [
    "content-length",
    "transfer-encoding",
    "expect",
    "te",
    "trailer",
    // An answer must come whole and as it is, or a key in it could go unseen.
    "accept-encoding",
    "accept-charset",
    "range",
    "if-range",
];

/// Why a request is not passed on. The text is for the command's output.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RequestRefusal {
    /// Its first lines can't be read.
    #[error("{0}")]
    Unreadable(String),
    /// A line of it ends in a line feed alone, which some servers take for the end of a line and
    /// others don't.
    #[error("a line of the request ends without a carriage return")]
    BareLineFeed,
    /// It is not HTTP/1.1.
    #[error("the request is not HTTP/1.1")]
    OtherVersion,
    /// Its answer would repeat the request, or it asks for a tunnel inside this one.
    #[error("the method {0} is not passed on")]
    Method(String),
    /// Its first line holds a whole address or something else that is no path.
    #[error("the request's first line must hold a path and no host")]
    NotAPath,
    /// It has no `Host` header, more than one, or one that names another server.
    #[error("the request's Host header must name the server that the program connected to")]
    OtherHost,
    /// Its length is given twice or in a form that servers read in more than one way.
    #[error("the request must give its length once, as one number or as chunks")]
    UnclearLength,
    /// It asks to go on in another protocol.
    #[error(
        "the request asks to go on in another protocol, such as WebSocket, which Halter can't \
         pass on where it fills in a key"
    )]
    Upgrade,
    /// It is one of `git push` with a key, in a session where Halter pushes itself.
    #[error(
        "a command can't push with a key that the user granted. Halter itself pushes to GitHub, \
         after it has read the commits: call the tool `push`, or ask the user to push"
    )]
    Push,
}

/// One request that may be passed on.
pub struct OpenedRequest {
    method: String,
    path: String,
    /// The `Host` header's value, written from the server's name.
    host: String,
    /// The other headers, without those the proxy writes itself.
    headers: Vec<(String, Vec<u8>)>,
    length: Option<BodyLength>,
    /// Whether the client sends the body only once it is told to go on.
    waits_for_go_ahead: bool,
    /// What the client sent after the first lines.
    rest: Vec<u8>,
}

// The path and the headers can hold secrets.
impl fmt::Debug for OpenedRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenedRequest")
            .field("method", &self.method)
            .field("host", &self.host)
            .field("length", &self.length)
            .finish_non_exhaustive()
    }
}

impl OpenedRequest {
    /// Reads the first lines of a request from `client`, which is connected to `server`.
    ///
    /// Waits as long as the client sends nothing, so the caller bounds the time.
    ///
    /// # Errors
    ///
    /// Fails when the request may not be passed on. `client` still waits for an answer then.
    pub async fn read(
        client: &mut (impl AsyncRead + Unpin),
        server: &Target,
    ) -> Result<OpenedRequest, RequestRefusal> {
        let head = read_head(client)
            .await
            .map_err(|error| RequestRefusal::Unreadable(error.to_string()))?;
        if head.has_bare_line_feed {
            return Err(RequestRefusal::BareLineFeed);
        }
        if head.minor_version != 1 {
            return Err(RequestRefusal::OtherVersion);
        }
        if ["TRACE", "CONNECT"]
            .iter()
            .any(|refused| head.method.eq_ignore_ascii_case(refused))
        {
            return Err(RequestRefusal::Method(head.method));
        }
        if !head.target.starts_with('/') {
            return Err(RequestRefusal::NotAPath);
        }
        if !names_only(&head, server) {
            return Err(RequestRefusal::OtherHost);
        }
        if head.values("upgrade").next().is_some() {
            return Err(RequestRefusal::Upgrade);
        }
        let length = body_length(&head)?;
        Ok(OpenedRequest {
            host: logged_host(server),
            length,
            waits_for_go_ahead: length.is_some() && head.values("expect").next().is_some(),
            method: head.method,
            path: head.target,
            headers: head
                .headers
                .into_iter()
                .filter(|(name, _)| {
                    let name = name.to_ascii_lowercase();
                    !HOP_HEADERS.contains(&name.as_str()) && !OWN_HEADERS.contains(&name.as_str())
                })
                .collect(),
            rest: head.rest,
        })
    }

    /// The request's method and its path with the query, as the client wrote them.
    pub(crate) fn method_and_target(&self) -> (&str, &str) {
        (&self.method, &self.path)
    }

    /// Whether this is a request of `git push` that one of `keys` would be filled in to.
    pub(crate) fn pushes_with(&self, keys: &[HeldKey]) -> bool {
        is_of_a_push(&self.path) && keys.iter().any(|key| key.would_fill_in(&self.headers))
    }

    /// Sends the request to `server` and the server's answer to `client`, and then ends what it
    /// writes to `client`. Each of `keys` is filled in where its stand-in stands in its login
    /// header, as [`HeldKey::fill_in`] does. If the server sends one of them back, the client gets
    /// the stand-in in its place. An answer that can't be checked for the keys, such as a compressed
    /// one, is not passed on, and the client gets the reason.
    ///
    /// `answered` is told the answer's status code as soon as it is known, also when the answer is not
    /// passed on.
    ///
    /// The server is asked to close after its answer, so a connection carries one request. The
    /// client may get the answer before it has sent the whole body, and the server still gets the
    /// rest. What the client sends after a body that the server stopped taking may be left unread,
    /// and closing a connection with unread bytes can cost the client the end of the answer.
    ///
    /// # Errors
    ///
    /// Fails when `client` closes before it has the answer, and when the answer can't be read or
    /// written to its end. The client's connection has then had no proper end, so once it is dropped
    /// the client can tell that the answer is not whole.
    pub async fn pass_on(
        mut self,
        client: &mut (impl AsyncRead + AsyncWrite + Unpin),
        server: impl AsyncRead + AsyncWrite + Unpin,
        keys: &[HeldKey],
        answered: impl FnOnce(u16),
    ) -> io::Result<()> {
        for key in keys {
            key.fill_in(&mut self.headers);
        }
        let cleaner = KeyCleaner::new(keys);
        let method = self.method.clone();
        let (mut from_client, mut to_client) = tokio::io::split(client);
        let (mut from_server, to_server) = tokio::io::split(server);
        if self.waits_for_go_ahead {
            write_now(&mut to_client, b"HTTP/1.1 100 Continue\r\n\r\n").await?;
        }
        let body_sent = Notify::new();
        let mut until_client_leaves = pin!(async {
            self.send(&mut from_client, to_server).await?;
            body_sent.notify_one();
            // The client has nothing more to say, so what comes is dropped.
            tokio::io::copy(&mut from_client, &mut tokio::io::sink()).await?;
            Err(io::ErrorKind::ConnectionAborted.into())
        });
        let answering = async {
            match AnswerHead::read(&mut from_server, &method, answered).await {
                Ok(head) => {
                    head.pass_on(&mut from_server, &mut to_client, &cleaner)
                        .await?;
                    to_client.shutdown().await
                }
                Err(refusal) => {
                    reply(&mut to_client, Reply::AnswerRefused(refusal)).await;
                    Ok(())
                }
            }
        };
        tokio::select! {
            left = &mut until_client_leaves => left,
            answered = answering => {
                answered?;
                // A server that keeps its end open may still be reading the body it has answered.
                let mut nowhere = tokio::io::sink();
                tokio::select! {
                    left = until_client_leaves => left,
                    () = body_sent.notified() => Ok(()),
                    _ = tokio::io::copy(&mut from_server, &mut nowhere) => Ok(()),
                }
            }
        }
    }

    /// Sends the request to `server`, its body read from `client`. A server that takes no more has
    /// answered already or never will, and its answer tells, so that is no failure here.
    async fn send(
        self,
        client: &mut (impl AsyncRead + Unpin),
        mut server: impl AsyncWrite + Unpin,
    ) -> io::Result<()> {
        if write_now(&mut server, &self.first_lines()).await.is_err() {
            return Ok(());
        }
        let Some(length) = self.length else {
            return Ok(());
        };
        let mut body = BodyReader::new(BufReader::new(self.rest.chain(client)), length);
        while let Some(bytes) = body.next().await? {
            if write_now(&mut server, &length.piece(bytes)).await.is_err() {
                return Ok(());
            }
        }
        // The answer tells if this doesn't arrive, as above.
        let _ = write_now(&mut server, length.end()).await;
        Ok(())
    }

    fn first_lines(&self) -> Vec<u8> {
        let mut text = MessageText::starting(&format!("{} {} HTTP/1.1", self.method, self.path));
        text.header("Host", self.host.as_bytes());
        text.headers(&self.headers);
        text.header("Accept-Encoding", b"identity");
        if let Some(length) = self.length {
            text.length(length);
        }
        text.closing()
    }
}

/// Whether `head` has one `Host` header and it names `server`.
fn names_only(head: &RequestHead, server: &Target) -> bool {
    let mut hosts = head.values("host");
    let (Some(host), None) = (hosts.next(), hosts.next()) else {
        return false;
    };
    std::str::from_utf8(host)
        .ok()
        .and_then(split_port)
        .is_some_and(|(host, port)| {
            read_host(host).as_ref() == Some(&server.host)
                && port.unwrap_or(server.usual_port) == server.port
        })
}

/// How `head` says where its body ends, or none when it has no body.
fn body_length(head: &RequestHead) -> Result<Option<BodyLength>, RequestRefusal> {
    let lengths: Vec<_> = head.values("content-length").collect();
    let encodings: Vec<_> = head.values("transfer-encoding").collect();
    match (lengths.as_slice(), encodings.as_slice()) {
        ([], []) => Ok(None),
        ([length], []) => {
            // Parsing alone would take a sign.
            let digits = length.iter().all(u8::is_ascii_digit);
            std::str::from_utf8(length)
                .ok()
                .filter(|_| digits)
                .and_then(|length| length.parse().ok())
                .map(|length| Some(BodyLength::Bytes(length)))
                .ok_or(RequestRefusal::UnclearLength)
        }
        ([], [encoding]) if encoding.eq_ignore_ascii_case(b"chunked") => {
            Ok(Some(BodyLength::Chunked))
        }
        _ => Err(RequestRefusal::UnclearLength),
    }
}
