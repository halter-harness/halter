//! The proxy that sandboxed commands reach the network through. It lets a request out only to
//! a host the session's rules allow, at an address it checked itself, and never reads inside
//! a TLS tunnel.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;

use crate::clock::Clock;
use crate::host_rule::HostRule;
use crate::network_use::HostRefusal;
use crate::proxy::request_head::{RequestHead, RequestKind, read_head};
use crate::request_target::{Target, TargetHost, connect_target, plain_target};

mod request_head;
pub mod running_proxy;

/// How many connections a session's proxy holds open at once. One more is answered with a 503
/// and closed, so commands cannot use up Halter's open files.
pub const MOST_CONNECTIONS: usize = 256;

/// How long a client has to send a request's first lines.
pub const HEAD_TIME_LIMIT: Duration = Duration::from_secs(10);

/// How long the proxy waits for a name to be looked up.
pub const LOOKUP_TIME_LIMIT: Duration = Duration::from_secs(15);

/// How long the proxy waits for a host to take a connection.
pub const CONNECT_TIME_LIMIT: Duration = Duration::from_secs(30);

/// How long the proxy waits before it takes connections again after taking one failed, such
/// as when Halter has run out of open files.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// The proxy for one session: the session's host rule, the clock that times a request's first
/// lines, and the function that looks a name up.
pub struct Proxy<C, L> {
    rule: HostRule,
    clock: C,
    lookup: L,
    room: Arc<Semaphore>,
}

/// Looks `name` up with the system's resolver, as the proxy does in a real session.
///
/// # Errors
///
/// Fails when the name has no address or the resolver fails.
pub async fn system_lookup(name: String, port: u16) -> io::Result<Vec<IpAddr>> {
    let addresses = tokio::net::lookup_host((name.as_str(), port)).await?;
    Ok(addresses.map(|address| address.ip()).collect())
}

impl<C, L, F> Proxy<C, L>
where
    C: Clock + Clone + 'static,
    L: Fn(String, u16) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = io::Result<Vec<IpAddr>>> + Send + 'static,
{
    /// A proxy that lets requests through by `rule`, times their first lines by `clock`, looks
    /// names up with `lookup` and holds at most `most_connections` open at once.
    pub fn new(rule: HostRule, clock: C, lookup: L, most_connections: usize) -> Proxy<C, L> {
        Proxy {
            rule,
            clock,
            lookup,
            room: Arc::new(Semaphore::new(most_connections)),
        }
    }

    /// Answers the connections `listener` takes until `stop` ends, then drops every connection
    /// still open.
    ///
    /// Each connection carries one request. A `CONNECT` to an allowed host becomes a tunnel to
    /// the address the rule checked; a plain HTTP request to one is passed on to that address
    /// with a request to close after the answer. Anything else gets an error answer with one
    /// line that says why, and is closed.
    pub async fn serve(self, listener: TcpListener, stop: impl Future<Output = ()>) {
        let proxy = Arc::new(self);
        let mut connections = JoinSet::new();
        let mut stop = pin!(stop);
        loop {
            tokio::select! {
                () = &mut stop => return,
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
                accepted = listener.accept() => match accepted {
                    Ok((client, _)) => {
                        let Ok(room) = Arc::clone(&proxy.room).try_acquire_owned() else {
                            turn_away(&client);
                            continue;
                        };
                        connections.spawn(Arc::clone(&proxy).answer(client, room));
                    }
                    // Taking a connection fails when Halter is out of open files, and goes on
                    // failing until some close, so the proxy waits rather than spin.
                    Err(_) => proxy.clock.sleep(ACCEPT_PAUSE).await,
                },
            }
        }
    }

    /// Answers the one request on `client`. `_room` holds its place in the connection count
    /// until the connection ends.
    async fn answer(self: Arc<Self>, mut client: TcpStream, _room: OwnedSemaphorePermit) {
        let head = tokio::select! {
            head = read_head(&mut client) => head,
            () = self.clock.sleep(HEAD_TIME_LIMIT) => {
                reply(&mut client, Reply::TooSlow).await;
                return;
            }
        };
        let head = match head {
            Ok(head) => head,
            Err(error) => {
                reply(&mut client, Reply::Unreadable(error.to_string())).await;
                return;
            }
        };
        let target = match head.kind {
            RequestKind::Tunnel => connect_target(&head.target),
            RequestKind::Plain => plain_target(&head.target),
        };
        let Ok(target) = target else {
            reply(&mut client, Reply::Unreadable(UNREADABLE_TARGET.to_owned())).await;
            return;
        };
        let host = host_text(&target);
        let lookup = self.lookup.clone();
        let checked = tokio::select! {
            checked = self.rule.check(&target, lookup) => checked,
            () = self.clock.sleep(LOOKUP_TIME_LIMIT) => {
                reply(&mut client, Reply::LookupTooSlow(host)).await;
                return;
            }
        };
        let address = match checked {
            Ok(address) => address,
            Err(refusal) => {
                reply(&mut client, Reply::Refused { host, refusal }).await;
                return;
            }
        };
        let Some(mut server) = self.connect(address).await else {
            reply(&mut client, Reply::Unreachable(host)).await;
            return;
        };
        if pass_head(&head, &mut client, &mut server).await.is_err() {
            return;
        }
        // Either side closing or failing ends the connection, and nothing waits on how.
        let _ = copy_bidirectional(&mut client, &mut server).await;
    }

    /// A connection to `address`, or none when it cannot be made in time.
    async fn connect(&self, address: SocketAddr) -> Option<TcpStream> {
        tokio::select! {
            connected = TcpStream::connect(address) => connected.ok(),
            () = self.clock.sleep(CONNECT_TIME_LIMIT) => None,
        }
    }
}

/// Starts the conversation the client asked for: the tunnel's answer, or the request's first
/// lines passed on to the server. Then sends the server what the client sent after its first
/// lines.
async fn pass_head(
    head: &RequestHead,
    client: &mut TcpStream,
    server: &mut TcpStream,
) -> io::Result<()> {
    match head.kind {
        RequestKind::Tunnel => {
            client
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .await?;
        }
        RequestKind::Plain => {
            let Some(passed_on) = head.passed_on() else {
                // `plain_target` already read a host from this URL.
                reply(client, Reply::Unreadable(UNREADABLE_TARGET.to_owned())).await;
                return Err(io::ErrorKind::InvalidInput.into());
            };
            server.write_all(&passed_on).await?;
        }
    }
    server.write_all(&head.rest).await
}

const UNREADABLE_TARGET: &str =
    "Halter's proxy takes `CONNECT host:port` and requests for whole `http://` URLs only";

/// An answer the proxy gives in place of the host's.
enum Reply {
    Unreadable(String),
    TooSlow,
    Refused { host: String, refusal: HostRefusal },
    LookupTooSlow(String),
    Unreachable(String),
}

/// Sends `answer` and closes the connection. A client that has gone already is not told.
async fn reply(client: &mut TcpStream, answer: Reply) {
    let (status, text) = match answer {
        Reply::Unreadable(why) => ("400 Bad Request", why),
        Reply::TooSlow => (
            "408 Request Timeout",
            "the request's first lines did not arrive in time".to_owned(),
        ),
        Reply::Refused { host, refusal } => (
            "403 Forbidden",
            format!("Halter's proxy refused {host}: {}", refusal_text(refusal)),
        ),
        Reply::LookupTooSlow(host) => (
            "504 Gateway Timeout",
            format!("Halter's proxy could not look up {host} in time"),
        ),
        Reply::Unreachable(host) => (
            "502 Bad Gateway",
            format!("Halter's proxy could not connect to {host}"),
        ),
    };
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{text}\n",
        text.len() + 1
    );
    // The client may have closed already, and there is nobody else to tell.
    let _ = client.write_all(answer.as_bytes()).await;
    let _ = client.shutdown().await;
}

/// Answers a connection the proxy has no room for, without waiting on the client.
fn turn_away(client: &TcpStream) {
    // A fresh connection's send buffer takes these few bytes at once. If it does not, the
    // client sees the connection close, which says the same.
    let _ = client.try_write(
        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
}

/// Why a host was refused, in words for the command's output.
fn refusal_text(refusal: HostRefusal) -> &'static str {
    match refusal {
        HostRefusal::BadForm => {
            "it is not a host name on the usual port, and the policy names no other form"
        }
        HostRefusal::Rule => "the policy refuses it",
        HostRefusal::NotAllowed => "it is not on the policy's allowed hosts",
        HostRefusal::PrivateAddress => {
            "its name leads to this machine, a private network or a metadata address"
        }
        HostRefusal::LookupFailed => "its name could not be looked up",
    }
}

/// The host and port of `target`, as the proxy names it in an answer.
fn host_text(target: &Target) -> String {
    match &target.host {
        TargetHost::Name(name) => format!("{name}:{}", target.port),
        TargetHost::Address(address) => SocketAddr::new(*address, target.port).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_system_lookup_finds_this_machine_by_name() {
        let found = system_lookup("localhost".to_owned(), 80).await.unwrap();
        assert!(found.iter().any(IpAddr::is_loopback), "{found:?}");
    }
}
