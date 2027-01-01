//! Reads the body of an HTTP message and gives its bytes alone, whether they came at a length named
//! before or in chunks.

use std::io;

use tokio::io::{AsyncBufRead, AsyncBufReadExt};

/// The most bytes of one line between chunks. A line holds the next chunk's size.
const MOST_LINE_BYTES: usize = 4 * 1024;

/// The most lines that may follow the last chunk.
const MOST_TRAILERS: usize = 64;

/// How a message says where its body ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyLength {
    /// After this many bytes.
    Bytes(u64),
    /// After a chunk of no bytes.
    Chunked,
    /// Where the connection ends, as only an answer's can.
    UntilClose,
}

/// A body still being read from `source`.
pub(crate) struct BodyReader<R> {
    source: R,
    next: Next,
}

/// What comes next in the source.
enum Next {
    /// Bytes of a body with a length, this many.
    Bytes(u64),
    /// The line with a chunk's size.
    ChunkSize,
    /// Bytes of a chunk, this many.
    Chunk(u64),
    /// The empty line after a chunk's bytes.
    ChunkEnd,
    /// Bytes of a body that ends with the connection.
    UntilClose,
    /// Nothing of this body.
    Ended,
}

impl<R: AsyncBufRead + Unpin> BodyReader<R> {
    pub(crate) fn new(source: R, length: BodyLength) -> BodyReader<R> {
        let next = match length {
            BodyLength::Bytes(count) => Next::Bytes(count),
            BodyLength::Chunked => Next::ChunkSize,
            BodyLength::UntilClose => Next::UntilClose,
        };
        BodyReader { source, next }
    }

    /// The next bytes of the body, or none once it has ended. The lines that may follow the last
    /// chunk are read and left out.
    ///
    /// # Errors
    ///
    /// Fails when the source fails or ends before the body does, and when what stands between the
    /// chunks is not exactly what HTTP asks for. Two programs can read such a body as ending at two
    /// places.
    pub(crate) async fn next(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            match self.next {
                Next::Ended | Next::Bytes(0) => return Ok(None),
                Next::Bytes(left) => {
                    let (bytes, left) = self.up_to(left).await?;
                    self.next = Next::Bytes(left);
                    return Ok(Some(bytes));
                }
                Next::UntilClose => {
                    let bytes = self.source.fill_buf().await?.to_vec();
                    self.source.consume(bytes.len());
                    return Ok((!bytes.is_empty()).then_some(bytes));
                }
                Next::ChunkSize => {
                    self.next = match chunk_size(&self.line().await?)? {
                        0 => {
                            self.skip_trailers().await?;
                            Next::Ended
                        }
                        size => Next::Chunk(size),
                    };
                }
                Next::Chunk(left) => {
                    let (bytes, left) = self.up_to(left).await?;
                    self.next = match left {
                        0 => Next::ChunkEnd,
                        left => Next::Chunk(left),
                    };
                    return Ok(Some(bytes));
                }
                Next::ChunkEnd => {
                    if !self.line().await?.is_empty() {
                        return Err(not_chunks());
                    }
                    self.next = Next::ChunkSize;
                }
            }
        }
    }

    /// The bytes that are there already, at least one and at most `most`, with how many of `most`
    /// are left after them.
    async fn up_to(&mut self, most: u64) -> io::Result<(Vec<u8>, u64)> {
        let there = self.source.fill_buf().await?;
        if there.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let count = usize::try_from(most).map_or(there.len(), |most| most.min(there.len()));
        let bytes = there[..count].to_vec();
        self.source.consume(count);
        Ok((bytes, most - count as u64))
    }

    /// The next line, without the carriage return and the line feed it must end with.
    async fn line(&mut self) -> io::Result<Vec<u8>> {
        let mut line = Vec::new();
        loop {
            let there = self.source.fill_buf().await?;
            if there.is_empty() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let end = there.iter().position(|&byte| byte == b'\n');
            let count = end.map_or(there.len(), |end| end + 1);
            line.extend_from_slice(&there[..count]);
            self.source.consume(count);
            if line.len() > MOST_LINE_BYTES {
                return Err(not_chunks());
            }
            if end.is_some() {
                let line = line.strip_suffix(b"\r\n").ok_or_else(not_chunks)?;
                return Ok(line.to_vec());
            }
        }
    }

    async fn skip_trailers(&mut self) -> io::Result<()> {
        for _ in 0..=MOST_TRAILERS {
            if self.line().await?.is_empty() {
                return Ok(());
            }
        }
        Err(not_chunks())
    }
}

/// The size that `line` gives the next chunk. What may follow a semicolon says nothing about it.
fn chunk_size(line: &[u8]) -> io::Result<u64> {
    let size = line.split(|&byte| byte == b';').next().unwrap_or_default();
    // Some servers fill the line up with spaces.
    let size = size.trim_ascii_end();
    // Parsing alone would take a sign.
    if !size.iter().all(u8::is_ascii_hexdigit) {
        return Err(not_chunks());
    }
    std::str::from_utf8(size)
        .ok()
        .and_then(|size| u64::from_str_radix(size, 16).ok())
        .ok_or_else(not_chunks)
}

fn not_chunks() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "the chunks of a body are not in order",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    /// The body in `sent`, read `at_once` bytes at a time, with what is left after it.
    async fn read(
        sent: &[u8],
        length: BodyLength,
        at_once: usize,
    ) -> io::Result<(Vec<u8>, Vec<u8>)> {
        let mut reader = BodyReader::new(BufReader::with_capacity(at_once, sent), length);
        let mut body = Vec::new();
        while let Some(bytes) = reader.next().await? {
            assert_ne!(bytes, Vec::<u8>::new());
            body.extend(bytes);
        }
        let mut left = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut reader.source, &mut left).await?;
        Ok((body, left))
    }

    async fn refused(sent: &[u8]) -> io::ErrorKind {
        let sent = read(sent, BodyLength::Chunked, 8).await;
        sent.expect_err("the body is refused").kind()
    }

    #[tokio::test]
    async fn a_body_with_a_length_ends_there() {
        for at_once in [1, 3, 64] {
            let read = read(b"hello, more", BodyLength::Bytes(5), at_once).await;
            assert_eq!(read.unwrap(), (b"hello".to_vec(), b", more".to_vec()));
        }
        let none = read(b"more", BodyLength::Bytes(0), 8).await.unwrap();
        assert_eq!(none, (Vec::new(), b"more".to_vec()));
    }

    #[tokio::test]
    async fn chunks_are_joined_and_what_follows_the_last_one_is_left_out() {
        let sent = b"5\r\nhello\r\n00B;made=up\r\n, and\r\nmore\r\n1  \r\n!\r\n0\r\nX-Made: up\r\n\r\nnext";
        for at_once in [1, 3, 64] {
            let read = read(sent, BodyLength::Chunked, at_once).await.unwrap();
            assert_eq!(read, (b"hello, and\r\nmore!".to_vec(), b"next".to_vec()));
        }
    }

    #[tokio::test]
    async fn a_body_without_a_length_goes_on_until_the_connection_ends() {
        let read = read(b"5\r\nhello", BodyLength::UntilClose, 3).await;
        assert_eq!(read.unwrap(), (b"5\r\nhello".to_vec(), Vec::new()));
    }

    #[tokio::test]
    async fn a_body_that_ends_early_is_an_error() {
        let short = read(b"hell", BodyLength::Bytes(5), 8).await.unwrap_err();
        assert_eq!(short.kind(), io::ErrorKind::UnexpectedEof);
        for sent in [
            &b"5\r\nhell"[..],
            b"5\r\nhello",
            b"5\r\nhello\r\n",
            b"5\r\nhello\r\n0\r\n",
        ] {
            assert_eq!(refused(sent).await, io::ErrorKind::UnexpectedEof);
        }
    }

    #[tokio::test]
    async fn chunks_that_two_programs_can_read_in_two_ways_are_refused() {
        for sent in [
            &b"5\nhello\r\n0\r\n\r\n"[..],
            b"5\r\nhello\n0\r\n\r\n",
            b"5\r\nhello!\r\n0\r\n\r\n",
            b"+5\r\nhello\r\n0\r\n\r\n",
            b"0x5\r\nhello\r\n0\r\n\r\n",
            b" 5\r\nhello\r\n0\r\n\r\n",
            b"\r\nhello\r\n0\r\n\r\n",
            b"10000000000000005\r\nhello\r\n0\r\n\r\n",
        ] {
            let text = String::from_utf8_lossy(sent);
            assert_eq!(refused(sent).await, io::ErrorKind::InvalidData, "{text}");
        }
    }

    #[tokio::test]
    async fn lines_that_never_end_are_refused_past_the_limits() {
        // The line for a chunk of one byte, `length` bytes long, with the rest of the body.
        let first_line = |length| format!("1;{}\r\n!\r\n0\r\n\r\n", "a".repeat(length - 4));
        let longest = first_line(MOST_LINE_BYTES);
        let read_longest = read(longest.as_bytes(), BodyLength::Chunked, 8).await;
        assert_eq!(read_longest.unwrap().0, b"!");
        let too_long = first_line(MOST_LINE_BYTES + 1);
        assert_eq!(
            refused(too_long.as_bytes()).await,
            io::ErrorKind::InvalidData
        );
        // At 7 bytes at once no piece ends exactly at the limit.
        let endless = vec![b'a'; MOST_LINE_BYTES * 2];
        let read_endless = read(&endless, BodyLength::Chunked, 7).await;
        assert_eq!(read_endless.unwrap_err().kind(), io::ErrorKind::InvalidData);
        let trailers = |count| ["0\r\n", &"X: y\r\n".repeat(count), "\r\n"].concat();
        let many = trailers(MOST_TRAILERS + 1);
        assert_eq!(refused(many.as_bytes()).await, io::ErrorKind::InvalidData);
        let allowed = trailers(MOST_TRAILERS);
        assert!(
            read(allowed.as_bytes(), BodyLength::Chunked, 8)
                .await
                .is_ok()
        );
    }
}
