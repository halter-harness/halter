//! Passes the bytes of one connection on to another one, both ways.

use std::io;
use std::net::{Shutdown, TcpStream};
use std::os::unix::net::UnixStream;
use std::thread;

/// Passes bytes both ways between `client` and `server` until both sides have finished. When this
/// can't start, it closes both at once.
pub(crate) fn pass_on<C: Connection, S: Connection>(client: C, server: S) {
    let (Ok(client_reader), Ok(server_writer)) = (client.another(), server.another()) else {
        return;
    };
    let upstream = thread::Builder::new()
        .name("pass-on-upstream".to_owned())
        .spawn(move || copy_then_end(client_reader, server_writer));
    let Ok(upstream) = upstream else {
        return;
    };
    copy_then_end(server, client);
    // The other half has nothing to report; joining only keeps both ends open until it is done.
    let _ = upstream.join();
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
