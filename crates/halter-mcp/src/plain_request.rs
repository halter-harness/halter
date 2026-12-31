//! One request to a server at an exact address, for bytes of any kind.

use std::fmt;
use std::time::Duration;

use reqwest::header::{ACCEPT, CONTENT_TYPE};

use crate::hosted_server::HostedServer;

/// A request to the one address of a [`HostedServer`].
#[derive(Clone)]
pub struct PlainRequest {
    /// The user's name and the password that go with it, or none to send what the server was set up
    /// with.
    pub login: Option<(&'static str, String)>,
    /// What the answer may be.
    pub accept: &'static str,
    /// The kind of the bytes to send and the bytes. None asks for the address without sending any.
    pub body: Option<(&'static str, Vec<u8>)>,
    /// How long the whole request may take.
    pub limit: Duration,
    /// The most bytes of an answer that are read.
    pub most_bytes: usize,
}

impl fmt::Debug for PlainRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = formatter.debug_struct("PlainRequest");
        shown.field("accept", &self.accept).finish_non_exhaustive()
    }
}

/// Why a [`PlainRequest`] has no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoReply {
    /// No connection was made, so the server saw nothing of it.
    NotConnected,
    /// The server may have acted on it: the answer did not come, broke off or was too long.
    Lost,
}

impl HostedServer {
    /// Sends `request` once and returns the status and the bytes of the answer. A redirect is not
    /// followed and is an answer like any other.
    pub async fn ask(&self, request: PlainRequest) -> Result<(u16, Vec<u8>), NoReply> {
        let PlainRequest {
            login,
            accept,
            body,
            limit,
            most_bytes,
        } = request;
        let mut asking = match body {
            Some((kind, bytes)) => {
                let post = self.http.post(self.url.clone());
                post.header(CONTENT_TYPE, kind).body(bytes)
            }
            None => self.http.get(self.url.clone()),
        };
        if let Some((name, password)) = login {
            asking = asking.basic_auth(name, Some(password));
        }
        let asking = asking.header(ACCEPT, accept).timeout(limit);
        let mut reply = asking.send().await.map_err(|error| {
            if error.is_connect() {
                NoReply::NotConnected
            } else {
                NoReply::Lost
            }
        })?;
        let mut bytes = Vec::new();
        while let Some(part) = reply.chunk().await.map_err(|_| NoReply::Lost)? {
            if bytes.len().saturating_add(part.len()) > most_bytes {
                return Err(NoReply::Lost);
            }
            bytes.extend_from_slice(&part);
        }
        Ok((reply.status().as_u16(), bytes))
    }
}
