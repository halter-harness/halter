//! The connection to a server: one JSON message per line, each way.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::{io, mem};

use rmcp::RoleClient;
use rmcp::model::{
    ClientJsonRpcMessage, ClientRequest, JsonRpcMessage, ServerJsonRpcMessage, ServerResult,
};
use rmcp::transport::Transport;
use rmcp::transport::async_rw::AsyncRwTransport;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader, Empty};

use crate::answer::with_readable_content;
use crate::fault::Fault;

/// The longest line a server may send, its line ending included.
const LINE_LIMIT: usize = 16 * 1024 * 1024;

/// The most requests a server may have open at once. The library writes an answer to each and
/// keeps it until the server reads it, so one that only asks would fill Halter's memory.
const OPEN_REQUEST_LIMIT: usize = 16;

/// What the client has to know about its connection, and the library does not tell.
#[derive(Debug, Default)]
pub(crate) struct Watched {
    /// The first thing that broke the connection.
    pub(crate) fault: OnceLock<Fault>,
    /// Whether the server was asked to open in the old way.
    pub(crate) initialized: AtomicBool,
}

/// Reads and writes a server's messages, and stops at the first line that breaks a rule.
///
/// The library has a reader of its own, which skips a line it cannot read and one that is too
/// long. A call would then wait for an answer that had already come and been thrown away.
pub(crate) struct MessageLines<R, W: AsyncWrite> {
    reader: BufReader<R>,
    /// The part of the next line read so far. It lives here because the library drops an
    /// unfinished `receive` whenever it has something to send.
    line: Vec<u8>,
    /// The library's own writer, which never leaves half a message behind.
    writer: AsyncRwTransport<RoleClient, Empty, W>,
    watched: Arc<Watched>,
    /// How many of the server's requests have no answer yet that the server has read.
    open_requests: Arc<AtomicUsize>,
}

/// An answer to a server's request on its way. The request is open until this is dropped.
struct Answering(Arc<AtomicUsize>);

impl Drop for Answering {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl<R, W> MessageLines<R, W>
where
    R: AsyncRead + Send + Unpin,
    W: AsyncWrite + Send + Unpin + 'static,
{
    pub(crate) fn new(reader: R, writer: W, watched: Arc<Watched>) -> Self {
        Self {
            reader: BufReader::new(reader),
            line: Vec::new(),
            writer: AsyncRwTransport::new_client(tokio::io::empty(), writer),
            watched,
            open_requests: Arc::default(),
        }
    }

    async fn next_message(&mut self) -> Result<ServerJsonRpcMessage, Fault> {
        loop {
            fill_line(&mut self.reader, &mut self.line, LINE_LIMIT).await?;
            // Taken, not cleared, so one long line does not hold its memory to the end.
            let line = mem::take(&mut self.line);
            let Some(message) = read_message(&line)? else {
                continue;
            };
            if let JsonRpcMessage::Request(_) = message
                && self.open_requests.fetch_add(1, Ordering::AcqRel) >= OPEN_REQUEST_LIMIT
            {
                return Err(Fault::TooManyRequests);
            }
            return Ok(message);
        }
    }
}

impl<R, W> Transport<RoleClient> for MessageLines<R, W>
where
    R: AsyncRead + Send + Unpin,
    W: AsyncWrite + Send + Unpin + 'static,
{
    type Error = io::Error;

    fn send(
        &mut self,
        message: ClientJsonRpcMessage,
    ) -> impl Future<Output = Result<(), io::Error>> + Send + 'static {
        if let JsonRpcMessage::Request(sent) = &message
            && let ClientRequest::InitializeRequest(_) = sent.request
        {
            self.watched.initialized.store(true, Ordering::Release);
        }
        let answers = matches!(
            message,
            JsonRpcMessage::Response(_) | JsonRpcMessage::Error(_)
        );
        let answering = answers.then(|| Answering(Arc::clone(&self.open_requests)));
        let sending = self.writer.send(message);
        async move {
            let _answering = answering;
            sending.await
        }
    }

    async fn receive(&mut self) -> Option<ServerJsonRpcMessage> {
        match self.next_message().await {
            Ok(message) => Some(message),
            Err(fault) => {
                self.watched.fault.get_or_init(|| fault);
                None
            }
        }
    }

    async fn close(&mut self) -> Result<(), io::Error> {
        self.writer.close().await
    }
}

/// Reads on until `line` holds a whole line. Dropped part way, it leaves in `line` what it took
/// from the reader, and the next call goes on from there.
async fn fill_line(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
    limit: usize,
) -> Result<(), Fault> {
    loop {
        let ready = reader.fill_buf().await.map_err(|_| Fault::Closed)?;
        if ready.is_empty() {
            return Err(Fault::Closed);
        }
        let end = ready.iter().position(|&byte| byte == b'\n');
        let taken = end.map_or(ready.len(), |at| at + 1);
        if line.len() + taken > limit {
            return Err(Fault::LineTooLong);
        }
        line.extend_from_slice(&ready[..taken]);
        reader.consume(taken);
        if end.is_some() {
            return Ok(());
        }
    }
}

/// The message in a line, or `None` for an empty line.
fn read_message(line: &[u8]) -> Result<Option<ServerJsonRpcMessage>, Fault> {
    if line.trim_ascii().is_empty() {
        return Ok(None);
    }
    let mut message = serde_json::from_slice(line).map_err(|_| Fault::NotTheProtocol)?;
    if let JsonRpcMessage::Response(response) = &mut message
        && let ServerResult::CustomResult(unread) = &mut response.result
    {
        response.result = with_readable_content(mem::take(&mut unread.0));
    }
    Ok(Some(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn lines(text: &str, limit: usize) -> Vec<Result<String, Fault>> {
        let mut reader = BufReader::with_capacity(4, text.as_bytes());
        let mut found = Vec::new();
        loop {
            let mut line = Vec::new();
            let end = fill_line(&mut reader, &mut line, limit).await;
            found.push(end.map(|()| String::from_utf8(line).unwrap()));
            if end.is_err() {
                return found;
            }
        }
    }

    #[tokio::test]
    async fn a_line_may_be_as_long_as_the_limit_and_no_longer() {
        assert_eq!(
            lines("1234567\n12345678\n", 8).await,
            [Ok("1234567\n".to_owned()), Err(Fault::LineTooLong)]
        );
    }

    #[tokio::test]
    async fn a_line_without_an_end_is_never_read_as_whole() {
        assert_eq!(
            lines("one\ntwo", 8).await,
            [Ok("one\n".to_owned()), Err(Fault::Closed)]
        );
    }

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
