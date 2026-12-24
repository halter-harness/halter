//! The part of a job's sandbox that leads connections from outside to the job's server.
//!
//! Halter hands over the listeners for each port that the job named: a Unix socket, which other
//! sandboxes connect to, and the computer's own addresses. This tells Halter whether the job's
//! server listens on the port inside, without connecting to it, since some servers take one
//! connection and end.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;
use std::time::{Duration, Instant};

use halter_core::sandbox::job_ports::{PortChange, take_over};
use nix::poll::{PollFd, PollFlags, poll};

use crate::pass_on::{Connection, OnItsWay, WayOut, pass_on};

/// How long it takes at most until a change of a port shows.
pub(crate) const LOOK_PAUSE: Duration = Duration::from_millis(200);

/// The state of a listening socket in the kernel's lists of connections.
const LISTENING: &str = "0A";

/// The listeners for the ports that a job serves.
pub(crate) struct ServedPorts {
    /// Halter's end tells it of each change.
    halter: UnixStream,
    ports: Vec<Served>,
}

/// One port that the job serves.
struct Served {
    port: u16,
    socket: UnixListener,
    /// On the computer's own addresses.
    own: Vec<TcpListener>,
    /// What Halter was told last.
    answers: bool,
}

impl ServedPorts {
    /// Takes the listeners that wait in this process's standard input.
    pub(crate) fn take() -> io::Result<ServedPorts> {
        let halter = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
        let mut ports = Vec::new();
        while let Some((port, listeners)) = take_over(halter.as_fd())? {
            let mut listeners = listeners.into_iter();
            let socket: OwnedFd = listeners
                .next()
                .ok_or_else(|| io::Error::other(format!("port {port} came without a socket")))?;
            let served = Served {
                port,
                socket: socket.into(),
                own: listeners.map(TcpListener::from).collect(),
                answers: false,
            };
            served.socket.set_nonblocking(true)?;
            for listener in &served.own {
                listener.set_nonblocking(true)?;
            }
            ports.push(served);
        }
        Ok(ServedPorts { halter, ports })
    }

    /// The numbers of the ports.
    pub(crate) fn numbers(&self) -> BTreeSet<u16> {
        self.ports.iter().map(|served| served.port).collect()
    }

    /// Leads each connection to the job's server and tells Halter of every change, until Halter is
    /// gone.
    pub(crate) fn serve(mut self, way_out: &WayOut) {
        // This runs in its own process, outside the clock Halter passes around.
        let mut next_look = Instant::now();
        loop {
            if Instant::now() >= next_look {
                next_look = Instant::now() + LOOK_PAUSE;
                if self.tell_of_changes().is_err() {
                    return;
                }
            }
            wait_for_a_client(self.ports.iter().flat_map(Served::listeners));
            for served in &self.ports {
                served.take_clients(way_out);
            }
        }
    }

    fn tell_of_changes(&mut self) -> io::Result<()> {
        let listening = listening_ports();
        for served in &mut self.ports {
            let answers = listening.contains(&served.port);
            if answers != served.answers {
                let port = served.port;
                self.halter
                    .write_all(&PortChange { port, answers }.bytes())?;
                served.answers = answers;
            }
        }
        Ok(())
    }
}

impl Served {
    fn listeners(&self) -> impl Iterator<Item = BorrowedFd<'_>> {
        let own = self.own.iter().map(AsFd::as_fd);
        own.chain([self.socket.as_fd()])
    }

    /// Takes the clients that wait now, one from each listener.
    fn take_clients(&self, way_out: &WayOut) {
        let port = self.port;
        for listener in &self.own {
            lead(
                || listener.accept(),
                move |client, way| to_server(port, client, way),
                way_out,
            );
        }
        lead(
            || self.socket.accept(),
            move |client, way| to_server(port, client, way),
            way_out,
        );
    }
}

/// Passes `client` on to the job's server on `port`.
fn to_server(port: u16, client: impl Connection, on_its_way: OnItsWay) -> io::Result<()> {
    pass_on(reach(port)?, client, on_its_way);
    Ok(())
}

/// Connects to the job's server on `port`, on either address that `localhost` stands for.
fn reach(port: u16) -> io::Result<TcpStream> {
    TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .or_else(|_| TcpStream::connect((Ipv6Addr::LOCALHOST, port)))
}

/// Waits until one of `listeners` has a client, for as long as nothing has to be looked at.
pub(crate) fn wait_for_a_client<'a>(listeners: impl Iterator<Item = BorrowedFd<'a>>) {
    let mut watched: Vec<PollFd<'_>> = listeners
        .map(|listener| PollFd::new(listener, PollFlags::POLLIN))
        .collect();
    let pause = u8::try_from(LOOK_PAUSE.as_millis()).unwrap_or(u8::MAX);
    if poll(&mut watched, pause).is_err() {
        // It has too little memory or was given a signal. Trying again at once could spin.
        thread::sleep(LOOK_PAUSE);
    }
}

/// Takes a client with `accept`, if one waits, and has `pass` pass it on, on a thread that ends with
/// this process. One that can't get there is closed at once. It counts in `way_out`.
pub(crate) fn lead<C: Connection, A>(
    accept: impl FnOnce() -> io::Result<(C, A)>,
    pass: impl FnOnce(C, OnItsWay) -> io::Result<()> + Send + 'static,
    way_out: &WayOut,
) {
    let on_its_way = way_out.one_more();
    let client = match accept() {
        Ok((client, _)) => client,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return,
        Err(_) => {
            // The client left before it was taken or, worse, there is no open file to spare, which
            // frees up as connections end. Trying again at once would spin in the second case.
            thread::sleep(LOOK_PAUSE);
            return;
        }
    };
    // With no thread to spare, dropping the client closes it, which it sees as a refusal.
    let _ = thread::Builder::new()
        .name("port-client".to_owned())
        .spawn(move || pass(client, on_its_way));
}

/// Whether a client in this sandbox waits for somebody to take its connection.
pub(crate) fn a_client_waits() -> bool {
    connections().any(|list| list.lines().any(has_a_client))
}

/// Whether one line of the kernel's lists is of a listening socket that a client waits at.
fn has_a_client(line: &str) -> bool {
    let mut fields = line.split_whitespace().skip(3);
    let is_listening = fields.next() == Some(LISTENING);
    // For such a socket the second number is how many clients wait.
    let waiting = fields.next().and_then(|queues| queues.split_once(':'));
    is_listening && waiting.is_some_and(|(_, clients)| clients.contains(|digit| digit != '0'))
}

/// The kernel's lists of connections in this network.
fn connections() -> impl Iterator<Item = String> {
    // A system without IPv6 lacks the second list.
    ["/proc/net/tcp", "/proc/net/tcp6"]
        .into_iter()
        .filter_map(|list| fs::read_to_string(list).ok())
}

/// The ports on which something in this network listens where `localhost` leads.
fn listening_ports() -> BTreeSet<u16> {
    connections()
        .flat_map(|list| list.lines().filter_map(listening_port).collect::<Vec<_>>())
        .collect()
}

/// The port in one line of such a list, when it is of a socket that `localhost` leads to.
fn listening_port(line: &str) -> Option<u16> {
    let mut fields = line.split_whitespace();
    let address = fields.nth(1)?;
    let state = fields.nth(1)?;
    if state != LISTENING {
        return None;
    }
    let (address, port) = address.split_once(':')?;
    let address = read_address(address)?;
    let is_local = address.is_unspecified()
        || [
            IpAddr::from(Ipv4Addr::LOCALHOST),
            IpAddr::from(Ipv6Addr::LOCALHOST),
        ]
        .contains(&address);
    is_local.then(|| u16::from_str_radix(port, 16).ok())?
}

/// An address as the kernel's lists show it: each group of four bytes as one number in the
/// computer's own byte order.
fn read_address(text: &str) -> Option<IpAddr> {
    let mut bytes = Vec::new();
    for group in text.as_bytes().chunks(8) {
        let group = str::from_utf8(group).ok()?;
        bytes.extend(u32::from_str_radix(group, 16).ok()?.to_ne_bytes());
    }
    if let Ok(address) = <[u8; 4]>::try_from(bytes.as_slice()) {
        return Some(address.into());
    }
    let address = Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?);
    Some(IpAddr::V6(address).to_canonical())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_job_s_own_ports_are_those_that_halter_handed_over() {
        let (halter, _outside) = UnixStream::pair().unwrap();
        let served = |port| Served {
            port,
            socket: UnixListener::from(OwnedFd::from(TcpListener::bind("127.0.0.1:0").unwrap())),
            own: Vec::new(),
            answers: false,
        };
        let ports = ServedPorts {
            halter,
            ports: vec![served(5173), served(3000)],
        };
        assert_eq!(ports.numbers(), BTreeSet::from([3000, 5173]));
    }

    #[test]
    fn a_port_counts_when_something_listens_where_localhost_leads() {
        // As a little-endian computer shows them, which all that Halter runs on are.
        let everywhere_6 = "00000000000000000000000000000000";
        let localhost_6 = "00000000000000000000000001000000";
        let localhost_4_in_6 = "0000000000000000FFFF00000100007F";
        for (address, state, port) in [
            ("0100007F:1435", "0A", Some(5173)),
            ("00000000:0400", "0A", Some(1024)),
            (&format!("{everywhere_6}:1435"), "0A", Some(5173)),
            (&format!("{localhost_6}:FFFF"), "0A", Some(65535)),
            (&format!("{localhost_4_in_6}:1435"), "0A", Some(5173)),
            // Another address of the loopback network, a connection, and what is no address.
            ("0200007F:1435", "0A", None),
            ("0100007F:1435", "01", None),
            ("0100:1435", "0A", None),
            ("local_address", "0A", None),
        ] {
            let line =
                format!("   0: {address} 00000000:0000 {state} 00000000:00000000 00:00000000");
            assert_eq!(listening_port(&line), port, "{line}");
        }
        assert_eq!(listening_port(""), None);
    }

    #[test]
    fn a_client_waits_at_a_listening_socket_with_a_queue() {
        for (state, queues, waits) in [
            ("0A", "00000000:00000001", true),
            ("0A", "00000000:00000010", true),
            ("0A", "00000080:00000000", false),
            // A connection with bytes that nobody has read yet.
            ("01", "00000000:00000001", false),
            ("0A", "", false),
        ] {
            let line = format!("   0: 0100007F:1435 00000000:0000 {state} {queues}");
            assert_eq!(has_a_client(&line), waits, "{line}");
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        assert!(a_client_waits());
    }
}
