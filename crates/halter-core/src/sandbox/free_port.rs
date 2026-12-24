//! Ports for tests to serve on, which no other test takes at the same time.

use std::net::{Ipv4Addr, TcpStream, UdpSocket};
use std::sync::{Mutex, PoisonError};

/// The first port given out. They all lie under the ones that systems hand out at random.
const FIRST: u16 = 10_000;

/// How many there are.
const COUNT: u16 = 10_000;

/// A port of `localhost` that nobody listens on. No other call gets it while this program runs, in
/// this program or in another one that runs tests on this computer.
pub(crate) fn port() -> u16 {
    // What marks a port as given out is a datagram socket, `COUNT` ports above it. To listen on the
    // port itself for a moment would not do: a process that starts just then holds a copy of the
    // listener until its program runs, and the port is still taken for whoever wants it next.
    static GIVEN_OUT: Mutex<Vec<UdpSocket>> = Mutex::new(Vec::new());
    let mut given_out = GIVEN_OUT.lock().unwrap_or_else(PoisonError::into_inner);
    // Programs that run side by side begin their search far from each other.
    let start = u16::try_from(std::process::id() * 100 % u32::from(COUNT)).expect("it is less");
    let mut ports = (0..COUNT).map(|step| FIRST + (start + step) % COUNT);
    ports
        .find(|port| {
            let Ok(mark) = UdpSocket::bind((Ipv4Addr::LOCALHOST, port + COUNT)) else {
                return false;
            };
            given_out.push(mark);
            TcpStream::connect((Ipv4Addr::LOCALHOST, *port)).is_err()
        })
        .expect("a port is free")
}
