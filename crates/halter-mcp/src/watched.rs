//! What Halter keeps track of on a connection because the protocol's library does not tell.

use std::mem;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use rmcp::model::{
    ClientJsonRpcMessage, ClientRequest, JsonRpcMessage, ServerJsonRpcMessage, ServerResult,
};
use tokio::sync::watch;

use crate::answer::with_readable_content;
use crate::fault::Fault;

/// The most bytes one message of a server may take, with the line ending or the events it comes
/// in.
pub(crate) const MESSAGE_LIMIT: usize = 16 * 1024 * 1024;

/// The most requests a server may have open at once. The library writes an answer to each and
/// keeps it until the server reads it, so one that only asks would fill Halter's memory.
const OPEN_REQUEST_LIMIT: usize = 16;

/// What the client has to know about its connection, whichever way the messages travel.
#[derive(Debug, Default)]
pub(crate) struct Watched {
    /// The first thing that broke the connection.
    pub(crate) fault: OnceLock<Fault>,
    /// Whether the server was asked to open in the old way.
    pub(crate) initialized: AtomicBool,
    /// How many of the server's requests have no answer yet that the server has read.
    open_requests: AtomicUsize,
    /// Whether Halter gave up on every request that still waits for its answer.
    ended_requests: watch::Sender<bool>,
}

/// An answer to a server's request on its way. The request is open until this is dropped.
pub(crate) struct Answering(Arc<Watched>);

impl Drop for Answering {
    fn drop(&mut self) {
        self.0.open_requests.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Watched {
    /// Ends every request to a hosted server that still waits for its answer, and each later one.
    pub(crate) fn end_requests(&self) {
        self.ended_requests.send_replace(true);
    }

    /// Resolves once [`Watched::end_requests`] was called.
    pub(crate) async fn requests_end(self: Arc<Self>) {
        let mut ended = self.ended_requests.subscribe();
        // It fails only when the sender is gone, and this holds the sender.
        let _ = ended.wait_for(|ended| *ended).await;
    }

    /// Takes note of a message for the server, before it is sent. What this returns is dropped
    /// once the server has the message.
    pub(crate) fn goes_out(self: &Arc<Self>, message: &ClientJsonRpcMessage) -> Option<Answering> {
        match message {
            JsonRpcMessage::Request(sent) => {
                if let ClientRequest::InitializeRequest(_) = sent.request {
                    self.initialized.store(true, Ordering::Release);
                }
                None
            }
            JsonRpcMessage::Response(_) | JsonRpcMessage::Error(_) => {
                Some(Answering(Arc::clone(self)))
            }
            JsonRpcMessage::Notification(_) => None,
        }
    }

    /// Takes note of a message from the server and passes it on, unless the server asks too
    /// much.
    pub(crate) fn came_in(
        &self,
        message: ServerJsonRpcMessage,
    ) -> Result<ServerJsonRpcMessage, Fault> {
        if let JsonRpcMessage::Request(_) = message
            && self.open_requests.fetch_add(1, Ordering::AcqRel) >= OPEN_REQUEST_LIMIT
        {
            return Err(Fault::TooManyRequests);
        }
        Ok(message)
    }
}

/// The message in a server's `text`, or `None` when there is nothing in it.
pub(crate) fn read_message(text: &[u8]) -> Result<Option<ServerJsonRpcMessage>, Fault> {
    if text.trim_ascii().is_empty() {
        return Ok(None);
    }
    let message = serde_json::from_slice(text).map_err(|_| Fault::NotTheProtocol)?;
    Ok(Some(with_readable_result(message)))
}

/// `message` with a result the library could not read turned into one it can, where that is
/// possible.
pub(crate) fn with_readable_result(mut message: ServerJsonRpcMessage) -> ServerJsonRpcMessage {
    if let JsonRpcMessage::Response(response) = &mut message
        && let ServerResult::CustomResult(unread) = &mut response.result
    {
        response.result = with_readable_content(mem::take(&mut unread.0));
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_messages_of_the_protocol_are_read() {
        let messages = [
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":1,"message":"no"}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/of_its_own","params":{"odd":1}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/progress","params":{"odd":1}}"#,
        ];
        for line in messages {
            assert!(read_message(line.as_bytes()).unwrap().is_some(), "{line}");
        }
        assert!(read_message(b"\r\n").unwrap().is_none());
        let others = [
            "Server ready on stdio",
            r#"{"level":"info","msg":"ready"}"#,
            r#"{"method":"notifications/progress"}"#,
            r#"{"jsonrpc":"2.0","id":1}"#,
            r#"[{"jsonrpc":"2.0","id":1,"result":{}}]"#,
        ];
        for line in others {
            let read = read_message(line.as_bytes()).unwrap_err();
            assert_eq!(read, Fault::NotTheProtocol, "{line}");
        }
    }
}
