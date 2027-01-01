//! Writes the first lines and the body of an HTTP message, the same way for a request and an answer.

use std::io;

use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::proxy::body_reader::BodyLength;

/// The first lines of a message as they grow.
pub(crate) struct MessageText(Vec<u8>);

impl MessageText {
    pub(crate) fn starting(first_line: &str) -> MessageText {
        MessageText(format!("{first_line}\r\n").into_bytes())
    }

    pub(crate) fn header(&mut self, name: &str, value: &[u8]) {
        self.0.extend_from_slice(name.as_bytes());
        self.0.extend_from_slice(b": ");
        self.0.extend_from_slice(value);
        self.0.extend_from_slice(b"\r\n");
    }

    pub(crate) fn headers(&mut self, headers: &[(String, Vec<u8>)]) {
        for (name, value) in headers {
            self.header(name, value);
        }
    }

    /// Says where the body ends. A body that ends with the connection needs no word.
    pub(crate) fn length(&mut self, length: BodyLength) {
        match length {
            BodyLength::Bytes(count) => {
                self.header("Content-Length", count.to_string().as_bytes());
            }
            BodyLength::Chunked => self.header("Transfer-Encoding", b"chunked"),
            BodyLength::UntilClose => {}
        }
    }

    /// Ends the first lines and says that the connection ends after this message.
    pub(crate) fn closing(mut self) -> Vec<u8> {
        self.0.extend_from_slice(b"Connection: close\r\n\r\n");
        self.0
    }
}

impl BodyLength {
    /// `bytes` as they are sent in a body with this length. No bytes give nothing, since an empty
    /// chunk would end the body.
    pub(crate) fn piece(self, bytes: Vec<u8>) -> Vec<u8> {
        match self {
            BodyLength::Chunked if !bytes.is_empty() => {
                let mut chunk = format!("{:x}\r\n", bytes.len()).into_bytes();
                chunk.extend_from_slice(&bytes);
                chunk.extend_from_slice(b"\r\n");
                chunk
            }
            BodyLength::Chunked | BodyLength::Bytes(_) | BodyLength::UntilClose => bytes,
        }
    }

    /// What is sent after the last piece.
    pub(crate) fn end(self) -> &'static [u8] {
        match self {
            BodyLength::Chunked => b"0\r\n\r\n",
            BodyLength::Bytes(_) | BodyLength::UntilClose => b"",
        }
    }
}

/// Writes `bytes` and sees that none waits in a buffer.
pub(crate) async fn write_now(to: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> io::Result<()> {
    to.write_all(bytes).await?;
    to.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_without_bytes_does_not_end_a_body_in_chunks() {
        assert_eq!(BodyLength::Chunked.piece(Vec::new()), b"");
        assert_eq!(
            BodyLength::Chunked.piece(b"hello".to_vec()),
            b"5\r\nhello\r\n"
        );
    }
}
