//! Ports for tests to serve on, which no other test takes at the same time.

use std::net::{Ipv4Addr, UdpSocket};
use std::sync::{LazyLock, Mutex, PoisonError};

/// The first port given out. They all lie under the ones that systems hand out at random.
const FIRST: u16 = 10_000;

/// How many there are.
const COUNT: u16 = 10_000;

/// A port of `localhost` that nobody used when it was first asked for one. No other call gets it
/// while this program runs, in this program or in another one that runs tests on this computer.
///
/// It connects to no port, since a program that has nothing to do with the tests may listen there.
pub(crate) fn port() -> u16 {
    // What marks a port as given out is a datagram socket, `COUNT` ports above it. To listen on the
    // port itself for a moment would not do: a process that starts just then holds a copy of the
    // listener until its program runs, and the port is still taken for whoever wants it next.
    static GIVEN_OUT: Mutex<Vec<UdpSocket>> = Mutex::new(Vec::new());
    static IN_USE: LazyLock<Vec<u16>> = LazyLock::new(ports_in_use);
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
            !IN_USE.contains(port)
        })
        .expect("a port is free")
}

/// This computer's end of each TCP connection, and each port that somebody listens on.
#[cfg(target_os = "linux")]
fn ports_in_use() -> Vec<u16> {
    let tables = ["/proc/net/tcp", "/proc/net/tcp6"].map(std::fs::read_to_string);
    // A computer without IPv6 has no second table.
    let tables: Vec<String> = tables.into_iter().flatten().collect();
    assert!(!tables.is_empty(), "the system lists its ports");
    let sockets = tables.iter().flat_map(|table| table.lines().skip(1));
    sockets
        .map(|socket| {
            let own_end = socket.split_whitespace().nth(1);
            let port = own_end.and_then(|end| end.rsplit(':').next());
            u16::from_str_radix(port.expect("each has an end"), 16).expect("it is a port")
        })
        .collect()
}

/// This computer's end of each TCP connection, and each port that somebody listens on.
#[cfg(target_os = "macos")]
fn ports_in_use() -> Vec<u16> {
    let listed = std::process::Command::new("/usr/sbin/netstat")
        .args(["-anW", "-p", "tcp"])
        .output()
        .expect("the system lists its ports");
    assert!(listed.status.success(), "{listed:?}");
    let listed = String::from_utf8_lossy(&listed.stdout);
    let sockets = listed.lines().filter(|line| line.starts_with("tcp"));
    sockets
        .filter_map(|socket| {
            let port = socket.split_whitespace().nth(3)?.rsplit('.').next()?;
            // A socket that has no port yet shows a star.
            port.parse().ok()
        })
        .collect()
}
