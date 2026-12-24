//! The bridge inside a Linux sandbox from a loopback port to the proxy's Unix socket outside.
//!
//! The sandbox has a network of its own with nothing in it but a loopback address, so a
//! command reaches the proxy through this bridge. The proxy decides what each connection may
//! reach; the bridge passes bytes and nothing else.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use crate::pass_on::{WayOut, pass_on};

/// How long the bridge waits before taking connections again after it could not take one.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// Listens on `port` of the sandbox's loopback address and passes each connection on to the
/// Unix socket at `socket`, on threads that end with this process. Each counts in `way_out`.
///
/// The port is taken before this returns, so a command started after it can connect at once
/// and no command can take the port first.
///
/// # Errors
///
/// Fails when the port cannot be taken.
pub(crate) fn start_bridge(port: u16, socket: PathBuf, way_out: WayOut) -> io::Result<()> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))?;
    thread::Builder::new()
        .name("proxy-bridge".to_owned())
        .spawn(move || accept_clients(&listener, &socket, &way_out))?;
    Ok(())
}

fn accept_clients(listener: &TcpListener, socket: &Path, way_out: &WayOut) {
    for client in listener.incoming() {
        // A failure is a client that left before it was taken, or, worse, no open file to
        // spare, which frees up as connections end. Trying again at once would spin in the
        // second case, and this process has no clock passed in to wait on.
        let Ok(client) = client else {
            thread::sleep(ACCEPT_PAUSE);
            continue;
        };
        let on_its_way = way_out.one_more();
        let socket = socket.to_path_buf();
        // With no thread to spare, dropping the client closes it, which it sees as a refusal.
        let _ = thread::Builder::new()
            .name("proxy-bridge-client".to_owned())
            .spawn(move || {
                // A proxy that can't be reached closes the client at once.
                if let Ok(proxy) = UnixStream::connect(&socket) {
                    pass_on(client, proxy, on_its_way);
                }
            });
    }
}
