//! Passes the bytes of one connection on to another one, both ways.

use std::io;
use std::net::{Shutdown, TcpStream};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::served_ports::a_client_waits;

/// How long to wait between two looks at whether everything is out.
const BETWEEN_LOOKS: Duration = Duration::from_millis(1);

/// Counts the connections on which something from this sandbox may still be on its way out of it.
///
/// Such bytes pass through this process, so they are lost when it ends, although the program that
/// sent them was told that they are sent.
#[derive(Clone, Default)]
pub(crate) struct WayOut(Arc<AtomicUsize>);

/// One connection that counts, until this is dropped.
pub(crate) struct OnItsWay(Arc<AtomicUsize>);

impl WayOut {
    /// Counts one more. Call it before the connection is taken, so that it is never missed.
    pub(crate) fn one_more(&self) -> OnItsWay {
        self.0.fetch_add(1, Ordering::SeqCst);
        OnItsWay(Arc::clone(&self.0))
    }

    /// Whether nothing is on its way, on a connection that was taken or on one that still waits.
    pub(crate) fn is_clear(&self) -> bool {
        // In this order, one that is taken in between is counted.
        !a_client_waits() && self.0.load(Ordering::SeqCst) == 0
    }

    /// Waits until nothing is on its way, for at most `limit`. Programs in the sandbox that still
    /// have a connection open have to be gone before this.
    pub(crate) fn wait_until_clear(&self, limit: Duration) {
        // This runs in its own process, outside the clock Halter passes around.
        let end = Instant::now() + limit;
        while !self.is_clear() && Instant::now() < end {
            thread::sleep(BETWEEN_LOOKS);
        }
    }
}

impl Drop for OnItsWay {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Passes bytes both ways between a program `inside` the sandbox and what is `outside` until both
/// sides have finished. When this can't start, it closes both at once. The connection counts as
/// `on_its_way` until all that came from inside is out.
pub(crate) fn pass_on<I: Connection, O: Connection>(inside: I, outside: O, on_its_way: OnItsWay) {
    let (Ok(inside_writer), Ok(outside_reader)) = (inside.another(), outside.another()) else {
        return;
    };
    let inward = thread::Builder::new()
        .name("pass-on-inward".to_owned())
        .spawn(move || copy_then_end(outside_reader, inside_writer));
    let Ok(inward) = inward else {
        return;
    };
    copy_then_end(inside, outside);
    drop(on_its_way);
    // The other half has nothing to report; joining only keeps both ends open until it is done.
    let _ = inward.join();
}

/// Copies everything `from` sends to `to`, then tells `to` that no more is coming.
fn copy_then_end<R: Connection, W: Connection>(mut from: R, mut to: W) {
    // An error on either side ends this direction the same way the end of the bytes does.
    let _ = io::copy(&mut from, &mut to);
    to.end_writing();
}

/// A connection whose writing half can be closed while reading goes on.
pub(crate) trait Connection: io::Read + io::Write + Send + Sized + 'static {
    /// The same connection once more, for another thread.
    fn another(&self) -> io::Result<Self>;

    /// Tells the other side that no more is coming.
    fn end_writing(&self);
}

impl Connection for TcpStream {
    fn another(&self) -> io::Result<TcpStream> {
        self.try_clone()
    }

    fn end_writing(&self) {
        // The other side may have closed already, and then there is nothing left to end.
        let _ = self.shutdown(Shutdown::Write);
    }
}

impl Connection for UnixStream {
    fn another(&self) -> io::Result<UnixStream> {
        self.try_clone()
    }

    fn end_writing(&self) {
        // As above.
        let _ = self.shutdown(Shutdown::Write);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_on_its_way_is_waited_for() {
        let way_out = WayOut::default();
        let on_its_way = way_out.one_more();
        let ends = thread::spawn(move || drop(on_its_way));

        way_out.wait_until_clear(Duration::from_secs(1000));

        assert_eq!(way_out.0.load(Ordering::SeqCst), 0);
        ends.join().unwrap();
    }

    #[test]
    fn the_wait_ends_though_something_stays_on_its_way() {
        let way_out = WayOut::default();
        let _on_its_way = way_out.one_more();

        way_out.wait_until_clear(Duration::ZERO);

        assert!(!way_out.is_clear());
    }
}
