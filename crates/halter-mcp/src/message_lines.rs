//! The connection to a server: one JSON message per line, each way.

use std::sync::Arc;
use std::{io, mem};

use rmcp::RoleClient;
use rmcp::model::{ClientJsonRpcMessage, ServerJsonRpcMessage};
use rmcp::transport::Transport;
use rmcp::transport::async_rw::AsyncRwTransport;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader, Empty};

use crate::fault::Fault;
use crate::watched::{MESSAGE_LIMIT, Watched, read_message};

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
        }
    }

    async fn next_message(&mut self) -> Result<ServerJsonRpcMessage, Fault> {
        loop {
            fill_line(&mut self.reader, &mut self.line, MESSAGE_LIMIT).await?;
            // Taken, not cleared, so one long line does not hold its memory to the end.
            let line = mem::take(&mut self.line);
            if let Some(message) = read_message(&line)? {
                return self.watched.came_in(message);
            }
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
        let answering = self.watched.goes_out(&message);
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
            return Err(Fault::MessageTooLong);
        }
        line.extend_from_slice(&ready[..taken]);
        reader.consume(taken);
        if end.is_some() {
            return Ok(());
        }
    }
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
            [Ok("1234567\n".to_owned()), Err(Fault::MessageTooLong)]
        );
    }

    #[tokio::test]
    async fn a_line_without_an_end_is_never_read_as_whole() {
        assert_eq!(
            lines("one\ntwo", 8).await,
            [Ok("one\n".to_owned()), Err(Fault::Closed)]
        );
    }
}
