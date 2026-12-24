//! The bridge inside a Linux sandbox from a loopback port to the proxy's Unix socket outside.
//!
//! The sandbox has a network of its own with nothing in it but a loopback address, so a
//! command reaches the proxy through this bridge. The proxy decides what each connection may
//! reach; the bridge passes bytes and nothing else.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread;

use crate::pass_on::{WayOut, pass_on};
use crate::served_ports::{lead, wait_for_a_client};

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
    listener.set_nonblocking(true)?;
    thread::Builder::new()
        .name("proxy-bridge".to_owned())
        .spawn(move || accept_clients(&listener, &socket, &way_out))?;
    Ok(())
}

fn accept_clients(listener: &TcpListener, socket: &Path, way_out: &WayOut) {
    loop {
        wait_for_a_client([listener.as_fd()].into_iter());
        let socket = socket.to_path_buf();
        // A proxy that can't be reached closes the client at once.
        let to_proxy = |client, on_its_way| {
            pass_on(client, UnixStream::connect(socket)?, on_its_way);
            Ok(())
        };
        lead(|| listener.accept(), to_proxy, way_out);
    }
}
