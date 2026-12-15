//! Splits a streamed HTTP body into server-sent events.
//!
//! A streamed reply is lines of text over one long response. A blank line ends an event, an
//! `event:` line names it and each `data:` line adds a line to its data. The rules follow the
//! HTML standard's event stream format, so any provider's stream reads the same way.

use std::collections::VecDeque;
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use halter_core::model::ModelFailure;

/// The most bytes one event, or one line still waiting for its end, may hold. No real event comes
/// near it, and it stops a server that never ends a line from filling memory.
const MAX_EVENT_BYTES: usize = 16 * 1024 * 1024;

/// One event from the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SseEvent {
    /// The event's name, or "message" when the server gave none.
    pub(crate) name: String,
    /// The event's data lines, joined with newlines.
    pub(crate) data: String,
}

/// Reads events from a body that arrives in chunks of bytes.
pub(crate) struct EventStream<S> {
    chunks: S,
    parser: Parser,
    stall_limit: Duration,
}

impl<S, B> EventStream<S>
where
    S: Stream<Item = Result<B, ModelFailure>> + Unpin,
    B: AsRef<[u8]>,
{
    /// Reads from `chunks`, and gives up when no chunk arrives for `stall_limit`.
    pub(crate) fn new(chunks: S, stall_limit: Duration) -> Self {
        Self {
            chunks,
            parser: Parser::default(),
            stall_limit,
        }
    }

    /// The next whole event, or none when the body has ended.
    ///
    /// A last event with no blank line after it is not whole, so it is dropped. A caller that
    /// waits for a closing event sees its absence as a reply cut short.
    pub(crate) async fn next_event(&mut self) -> Result<Option<SseEvent>, ModelFailure> {
        loop {
            if let Some(event) = self.parser.ready.pop_front() {
                return Ok(Some(event));
            }
            let Ok(chunk) = tokio::time::timeout(self.stall_limit, self.chunks.next()).await else {
                return Err(ModelFailure::Stalled);
            };
            match chunk {
                None => return Ok(None),
                Some(chunk) => self.parser.push(chunk?.as_ref())?,
            }
        }
    }
}

/// Turns bytes into events. Bytes can split anywhere, even inside a character, so a line is only
/// read once its end has arrived.
#[derive(Default)]
struct Parser {
    pending: Vec<u8>,
    name: String,
    data: String,
    has_data: bool,
    ready: VecDeque<SseEvent>,
}

impl Parser {
    fn push(&mut self, bytes: &[u8]) -> Result<(), ModelFailure> {
        self.pending.extend_from_slice(bytes);
        while let Some((line_end, next_line)) = find_line_end(&self.pending) {
            let line = self.pending[..line_end].to_vec();
            self.pending.drain(..next_line);
            let line = String::from_utf8(line).map_err(|_| bad_reply("a line is not UTF-8"))?;
            self.read_line(&line);
        }
        if self.pending.len() + self.data.len() > MAX_EVENT_BYTES {
            return Err(bad_reply("an event is larger than 16 MiB"));
        }
        Ok(())
    }

    fn read_line(&mut self, line: &str) {
        if line.is_empty() {
            self.dispatch();
            return;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "event" => value.clone_into(&mut self.name),
            "data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            // A line that starts with ':' is a comment, and "id" and "retry" are for reconnecting,
            // which a model call never does. The standard says to skip any other field too.
            _ => {}
        }
    }

    fn dispatch(&mut self) {
        let name = std::mem::take(&mut self.name);
        let data = std::mem::take(&mut self.data);
        // The standard sends no event that has no data line, even when it was named.
        if std::mem::take(&mut self.has_data) {
            let name = if name.is_empty() {
                "message".to_owned()
            } else {
                name
            };
            self.ready.push_back(SseEvent { name, data });
        }
    }
}

/// Where the first line in `bytes` ends, and where the line after it starts.
///
/// A line ends at "\r\n", "\n" or "\r". A "\r" at the very end may be the first half of "\r\n",
/// so that line waits for the next chunk.
fn find_line_end(bytes: &[u8]) -> Option<(usize, usize)> {
    let end = bytes.iter().position(|&b| b == b'\n' || b == b'\r')?;
    match (bytes[end], bytes.get(end + 1)) {
        (b'\r', Some(b'\n')) => Some((end, end + 2)),
        (b'\r', None) => None,
        _ => Some((end, end + 1)),
    }
}

fn bad_reply(problem: &str) -> ModelFailure {
    ModelFailure::BadReply {
        message: format!("the event stream is malformed: {problem}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;

    fn event(name: &str, data: &str) -> SseEvent {
        SseEvent {
            name: name.to_owned(),
            data: data.to_owned(),
        }
    }

    fn parse_in_pieces(pieces: &[&[u8]]) -> Vec<SseEvent> {
        let mut parser = Parser::default();
        for piece in pieces {
            parser.push(piece).unwrap();
        }
        parser.ready.into()
    }

    #[test]
    fn a_named_event_carries_its_name_and_data() {
        let events = parse_in_pieces(&[b"event: ping\ndata: {\"a\":1}\n\n"]);
        assert_eq!(events, [event("ping", "{\"a\":1}")]);
    }

    #[test]
    fn an_unnamed_event_is_called_message() {
        assert_eq!(
            parse_in_pieces(&[b"data: hi\n\n"]),
            [event("message", "hi")]
        );
    }

    #[test]
    fn several_data_lines_are_joined_with_newlines() {
        let events = parse_in_pieces(&[b"data: one\ndata:two\ndata\n\n"]);
        assert_eq!(events, [event("message", "one\ntwo\n")]);
    }

    #[test]
    fn crlf_and_lone_cr_end_lines_too() {
        let events =
            parse_in_pieces(&[b"event: a\r\ndata: 1\r\n\r\nevent: b\rdata: 2\r\r: next\n"]);
        assert_eq!(events, [event("a", "1"), event("b", "2")]);
    }

    #[test]
    fn a_crlf_split_between_chunks_is_one_line_end() {
        let events = parse_in_pieces(&[b"data: 1\r", b"\ndata: 2\r", b"\n\r\n"]);
        assert_eq!(events, [event("message", "1\n2")]);
    }

    #[test]
    fn a_character_split_between_chunks_is_put_back_together() {
        let text = "data: caf\u{e9}\n\n".as_bytes();
        let split = text.len() - 3;
        let events = parse_in_pieces(&[&text[..split], &text[split..]]);
        assert_eq!(events, [event("message", "caf\u{e9}")]);
    }

    #[test]
    fn comments_and_unknown_fields_are_skipped() {
        let events = parse_in_pieces(&[b": keep-alive\nid: 7\nretry: 10\nfoo: bar\ndata: x\n\n"]);
        assert_eq!(events, [event("message", "x")]);
    }

    #[test]
    fn an_event_with_no_data_is_not_sent_and_its_name_does_not_carry_over() {
        let events = parse_in_pieces(&[b"event: empty\n\ndata: x\n\n"]);
        assert_eq!(events, [event("message", "x")]);
    }

    #[test]
    fn an_event_waits_for_its_blank_line() {
        assert_eq!(parse_in_pieces(&[b"data: x\n"]), []);
    }

    #[test]
    fn a_line_that_is_not_utf8_is_a_bad_reply() {
        let mut parser = Parser::default();
        let failure = parser.push(b"data: \xff\n").unwrap_err();
        assert_eq!(
            failure,
            ModelFailure::BadReply {
                message: "the event stream is malformed: a line is not UTF-8".to_owned()
            }
        );
    }

    #[test]
    fn a_line_with_no_end_past_the_size_cap_is_a_bad_reply() {
        let mut parser = Parser::default();
        let big = vec![b'a'; MAX_EVENT_BYTES];
        parser.push(&big).unwrap();
        let failure = parser.push(b"a").unwrap_err();
        assert!(
            matches!(failure, ModelFailure::BadReply { .. }),
            "{failure:?}"
        );
    }

    #[test]
    fn data_lines_past_the_size_cap_are_a_bad_reply() {
        let mut parser = Parser::default();
        let mut line = b"data: ".to_vec();
        line.extend(vec![b'a'; MAX_EVENT_BYTES + 1]);
        line.push(b'\n');
        let failure = parser.push(&line).unwrap_err();
        assert!(
            matches!(failure, ModelFailure::BadReply { .. }),
            "{failure:?}"
        );
    }

    type Chunk = Result<&'static [u8], ModelFailure>;

    #[tokio::test]
    async fn events_come_out_in_order_and_the_end_is_none() {
        let chunks: Vec<Chunk> = vec![Ok(b"data: 1\n\nda"), Ok(b"ta: 2\n\n")];
        let mut events = EventStream::new(stream::iter(chunks), Duration::from_secs(1));

        assert_eq!(events.next_event().await, Ok(Some(event("message", "1"))));
        assert_eq!(events.next_event().await, Ok(Some(event("message", "2"))));
        assert_eq!(events.next_event().await, Ok(None));
    }

    #[tokio::test]
    async fn a_failed_chunk_is_passed_on() {
        let chunks: Vec<Chunk> = vec![Ok(b"data: 1\n\n"), Err(ModelFailure::ConnectionLost)];
        let mut events = EventStream::new(stream::iter(chunks), Duration::from_secs(1));

        assert_eq!(events.next_event().await, Ok(Some(event("message", "1"))));
        assert_eq!(events.next_event().await, Err(ModelFailure::ConnectionLost));
    }

    // The clock is paused, so tokio moves it forward to the time limit as soon as nothing else
    // can run. The test takes no real time.
    #[tokio::test(start_paused = true)]
    async fn a_body_that_goes_quiet_is_stalled() {
        let chunks: Vec<Chunk> = vec![Ok(b"data: 1\n\n")];
        let quiet = stream::iter(chunks).chain(stream::pending());
        let mut events = EventStream::new(quiet, Duration::from_secs(300));

        assert_eq!(events.next_event().await, Ok(Some(event("message", "1"))));
        let started = tokio::time::Instant::now();
        assert_eq!(events.next_event().await, Err(ModelFailure::Stalled));
        assert_eq!(started.elapsed(), Duration::from_secs(300));
    }
}
