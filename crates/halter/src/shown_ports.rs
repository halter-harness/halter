//! The part of a sandbox that opens the ports of the session's background jobs in it.
//!
//! Halter shows a folder with one Unix socket for each port that a job's server answers on. While a
//! socket is there, this listens on the same port of the sandbox's loopback addresses and leads
//! each connection to the socket.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Instant;

use halter_core::sandbox::bubblewrap::PORTS_INSIDE;

use crate::pass_on::{WayOut, pass_on};
use crate::sandbox_pause::Line;
use crate::served_ports::{LOOK_PAUSE, lead, wait_for_a_client};

/// The ports of jobs that are open in this sandbox.
pub(crate) struct ShownPorts {
    /// Those that the job in this sandbox serves itself.
    own: BTreeSet<u16>,
    open: BTreeMap<u16, Vec<TcpListener>>,
}

impl ShownPorts {
    /// Opens each port that answers now, but none of the job's `own`.
    pub(crate) fn new(own: BTreeSet<u16>) -> ShownPorts {
        let mut shown = ShownPorts {
            own,
            open: BTreeMap::new(),
        };
        shown.show_only(answering());
        shown
    }

    /// Leads each connection to its job, and opens and closes ports as jobs begin and stop to
    /// answer. While `line` says that this sandbox is paused, none is opened or closed.
    pub(crate) fn serve(mut self, way_out: &WayOut, line: Option<&Line>) {
        // This runs in its own process, outside the clock Halter passes around.
        let mut next_look = Instant::now() + LOOK_PAUSE;
        loop {
            wait_for_a_client(self.open.values().flatten().map(AsFd::as_fd));
            for (port, listeners) in &self.open {
                let socket = Path::new(PORTS_INSIDE).join(port.to_string());
                for listener in listeners {
                    let socket = socket.clone();
                    lead(
                        || listener.accept(),
                        move |client, on_its_way| {
                            pass_on(client, UnixStream::connect(socket)?, on_its_way);
                            Ok(())
                        },
                        way_out,
                    );
                }
            }
            if Instant::now() >= next_look {
                next_look = Instant::now() + LOOK_PAUSE;
                self.look(line, answering);
            }
        }
    }

    /// Opens and closes ports as `answering` finds them, but not in a pause.
    fn look(&mut self, line: Option<&Line>, answering: impl FnOnce() -> BTreeSet<u16>) {
        // In a pause Halter shows no port to a sandbox that starts then. The programs in this one
        // need theirs as soon as they go on.
        let found = match line {
            Some(line) => line.while_all_runs(answering),
            None => Some(answering()),
        };
        if let Some(answering) = found {
            self.show_only(answering);
        }
    }

    fn show_only(&mut self, mut answering: BTreeSet<u16>) {
        answering.retain(|port| !self.own.contains(port));
        self.open.retain(|port, _| answering.contains(port));
        for port in answering {
            if !self.open.contains_key(&port)
                // A server of the command itself can have the port, which this leaves alone.
                && let Ok(listeners) = listen_on(port)
            {
                self.open.insert(port, listeners);
            }
        }
    }
}

/// The ports whose sockets are in the folder. There are none when it can't be read, as when Halter
/// could not make it.
fn answering() -> BTreeSet<u16> {
    let Ok(sockets) = fs::read_dir(PORTS_INSIDE) else {
        return BTreeSet::new();
    };
    sockets
        .filter_map(|socket| socket.ok()?.file_name().to_str()?.parse().ok())
        .collect()
}

/// Listens on `port` where `localhost` leads.
fn listen_on(port: u16) -> io::Result<Vec<TcpListener>> {
    let mut listeners = vec![TcpListener::bind(SocketAddr::from((
        Ipv4Addr::LOCALHOST,
        port,
    )))?];
    // A sandbox without IPv6 has no such address.
    listeners.extend(TcpListener::bind(SocketAddr::from((
        Ipv6Addr::LOCALHOST,
        port,
    ))));
    for listener in &listeners {
        listener.set_nonblocking(true)?;
    }
    Ok(listeners)
}

#[cfg(test)]
mod tests {
    use std::net::TcpStream;

    use super::*;
    use crate::sandbox_pause::Phase;
    use crate::sandbox_pause::tests::{HELD, line};

    #[test]
    fn a_port_stays_open_in_a_paused_sandbox_and_closes_after_the_pause() {
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let reaches = || TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok();
        let mut shown = ShownPorts {
            own: BTreeSet::new(),
            open: BTreeMap::new(),
        };
        shown.look(None, || BTreeSet::from([port]));
        assert!(reaches());

        let (paused, _halter, _answers) = line(HELD);
        shown.look(Some(&paused), BTreeSet::new);
        assert!(reaches());
        let (goes_on, _halter, _answers) = line(Phase::Off);
        shown.look(Some(&goes_on), BTreeSet::new);
        assert!(!reaches());
    }

    #[test]
    fn a_job_is_not_led_to_its_own_ports() {
        let mut shown = ShownPorts {
            own: BTreeSet::from([5173]),
            open: BTreeMap::new(),
        };
        shown.look(None, || BTreeSet::from([5173]));
        assert!(shown.open.is_empty());
    }
}
