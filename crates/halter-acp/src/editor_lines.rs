//! The lines to and from the editor, and a wait that keeps a slow editor from filling memory.

use std::future::Future;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use agent_client_protocol::Lines;
use futures_util::{Sink, Stream, StreamExt as _, sink, stream};
use halter_core::clock::Clock;
use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::sync::Semaphore;

/// How many updates may wait for the editor to read them before a session waits too.
const MOST_WAITING: usize = 64;

/// The room for updates the editor has not read yet.
///
/// The protocol library queues without a limit. So a session takes a place before it hands an
/// update over, and each line written to the editor gives one back.
#[derive(Debug, Clone)]
pub(crate) struct Room {
    places: Arc<Semaphore>,
    /// How many times a write to the editor began or ended, so an odd number means that one
    /// waits for the editor to read.
    writes: Arc<AtomicU64>,
}

impl Room {
    pub(crate) fn new() -> Room {
        Room {
            places: Arc::new(Semaphore::new(MOST_WAITING)),
            writes: Arc::default(),
        }
    }

    /// Waits until there is a place and takes it. Returns at once when the editor has gone,
    /// since nothing it is sent waits any more.
    pub(crate) async fn take(&self) {
        if let Ok(place) = self.places.acquire().await {
            place.forget();
        }
    }

    fn give_back(&self) {
        // An answer to a request takes no place, so its line has none to give back.
        if self.places.available_permits() < MOST_WAITING {
            self.places.add_permits(1);
        }
    }

    /// Ends every wait, now and later: the editor has gone.
    pub(crate) fn close(&self) {
        self.places.close();
    }

    /// Lets `time` pass on `clock`, and says whether the editor is still there: it had nothing
    /// to read, or it read some of it.
    pub(crate) async fn moves_within(&self, time: Duration, clock: &impl Clock) -> bool {
        let before = self.writes.load(Ordering::Relaxed);
        clock.sleep(time).await;
        before.is_multiple_of(2) || self.writes.load(Ordering::Relaxed) != before
    }
}

/// The lines read from `input` until `stop` resolves, and the lines written to `output`, one
/// JSON message in each.
pub(crate) fn editor_lines(
    input: impl AsyncRead + Unpin + Send + 'static,
    output: impl AsyncWrite + Unpin + Send + 'static,
    room: Room,
    stop: impl Future<Output = ()> + Send + 'static,
) -> Lines<
    impl Sink<String, Error = io::Error> + Send + 'static,
    impl Stream<Item = io::Result<String>> + Send + 'static,
> {
    let incoming = stream::try_unfold(BufReader::new(input), |mut input| async move {
        let mut line = Vec::new();
        if input.read_until(b'\n', &mut line).await? == 0 {
            return Ok(None);
        }
        // A line that is not UTF-8 still reaches the library, which answers what it can't read.
        let line = String::from_utf8_lossy(&line).trim_end().to_owned();
        Ok(Some((line, input)))
    });
    let outgoing = sink::unfold(
        (output, room),
        |(mut output, room), mut line: String| async move {
            line.push('\n');
            room.writes.fetch_add(1, Ordering::Relaxed);
            let written = match output.write_all(line.as_bytes()).await {
                Ok(()) => output.flush().await,
                Err(error) => Err(error),
            };
            room.writes.fetch_add(1, Ordering::Relaxed);
            match written {
                Ok(()) => room.give_back(),
                Err(_) => room.close(),
            }
            written.map(|()| (output, room))
        },
    );
    Lines::new(outgoing, incoming.take_until(stop))
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt as _;

    use super::*;

    #[tokio::test]
    async fn an_update_waits_once_the_editor_has_left_64_unread() {
        let room = Room::new();
        for _ in 0..MOST_WAITING {
            assert!(room.take().now_or_never().is_some());
        }
        let waits = room.clone();
        let mut next = Box::pin(async move { waits.take().await });
        assert!(next.as_mut().now_or_never().is_none());

        room.give_back();
        assert!(next.now_or_never().is_some());
        assert!(room.take().now_or_never().is_none());

        room.close();
        assert!(room.take().now_or_never().is_some());
    }

    #[test]
    fn an_answer_that_took_no_place_makes_no_more_room() {
        let room = Room::new();
        room.give_back();
        assert_eq!(room.places.available_permits(), MOST_WAITING);
    }
}
