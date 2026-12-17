//! The bridge inside a Linux sandbox from a loopback port to the proxy's Unix socket outside.
//!
//! The sandbox has a network of its own with nothing in it but a loopback address, so a
//! command reaches the proxy through this bridge. The proxy decides what each connection may
//! reach; the bridge passes bytes and nothing else.

use std::io;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

/// How long the bridge waits before taking connections again after it could not take one.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// Listens on `port` of the sandbox's loopback address and passes each connection on to the
/// Unix socket at `socket`, on threads that end with this process.
///
/// The port is taken before this returns, so a command started after it can connect at once
/// and no command can take the port first.
///
/// # Errors
///
/// Fails when the port cannot be taken.
pub(crate) fn start_bridge(port: u16, socket: PathBuf) -> io::Result<()> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))?;
    thread::Builder::new()
        .name("proxy-bridge".to_owned())
        .spawn(move || accept_clients(&listener, &socket))?;
    Ok(())
}

fn accept_clients(listener: &TcpListener, socket: &Path) {
    for client in listener.incoming() {
        // A failure is a client that left before it was taken, or, worse, no open file to
        // spare, which frees up as connections end. Trying again at once would spin in the
        // second case, and this process has no clock passed in to wait on.
        let Ok(client) = client else {
            thread::sleep(ACCEPT_PAUSE);
            continue;
        };
        let socket = socket.to_path_buf();
        // With no thread to spare, dropping the client closes it, which it sees as a refusal.
        let _ = thread::Builder::new()
            .name("proxy-bridge-client".to_owned())
            .spawn(move || pass_on(client, &socket));
    }
}

/// Passes bytes both ways between `client` and a new connection to the proxy, until both
/// sides have finished. A proxy that cannot be reached closes the client at once.
fn pass_on(client: TcpStream, socket: &Path) {
    let Ok(proxy) = UnixStream::connect(socket) else {
        return;
    };
    let (Ok(client_reader), Ok(proxy_writer)) = (client.try_clone(), proxy.try_clone()) else {
        return;
    };
    let upstream = thread::Builder::new()
        .name("proxy-bridge-upstream".to_owned())
        .spawn(move || copy_then_end(client_reader, proxy_writer));
    let Ok(upstream) = upstream else {
        return;
    };
    copy_then_end(proxy, client);
    // The other half has nothing to report; joining only keeps both ends open until it is done.
    let _ = upstream.join();
}

/// Copies everything `from` sends to `to`, then tells `to` that no more is coming.
fn copy_then_end<R: io::Read, W: io::Write + EndWriting>(mut from: R, mut to: W) {
    // An error on either side ends this direction the same way the end of the bytes does.
    let _ = io::copy(&mut from, &mut to);
    to.end_writing();
}

/// A connection whose writing half can be closed while reading goes on.
trait EndWriting {
    fn end_writing(&self);
}

impl EndWriting for TcpStream {
    fn end_writing(&self) {
        // The other side may have closed already, and then there is nothing left to end.
        let _ = self.shutdown(Shutdown::Write);
    }
}

impl EndWriting for UnixStream {
    fn end_writing(&self) {
        // As above.
        let _ = self.shutdown(Shutdown::Write);
    }
}
