//! The proxy that sandboxed commands reach the network through. It lets a request out only to
//! a host the session's rules allow, at an address it checked itself. It reads inside a TLS tunnel
//! only where the running command's key belongs to the server at its end.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::pin;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, copy_bidirectional};
use tokio::net::TcpStream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;

use crate::clock::Clock;
use crate::host_rule::HostRule;
use crate::network_log::NetworkLog;
use crate::network_use::HostRefusal;
use crate::proxy::certificates::{CertificateAuthority, TrustedServers};
use crate::proxy::cleaned_answer::AnswerRefusal;
use crate::proxy::keys_in_use::KeysInUse;
use crate::proxy::listener::ProxyListener;
use crate::proxy::opened_request::RequestRefusal;
use crate::proxy::opened_tunnel::{Ends, TunnelOpener};
use crate::proxy::password::ProxyPassword;
use crate::proxy::request_head::{RequestHead, RequestKind, read_head};
use crate::request_target::{Target, TargetHost, connect_target, plain_target};

mod body_reader;
pub mod certificates;
mod cleaned_answer;
mod key_cleaner;
pub mod keys_in_use;
pub mod listener;
mod message_text;
pub mod opened_request;
mod opened_tunnel;
pub mod password;
pub mod public_hosts;
mod push_request;
mod request_head;
pub mod running_proxy;

/// How many connections a session's proxy holds open at once. One more is answered with a 503
/// and closed, so commands cannot use up Halter's open files.
pub const MOST_CONNECTIONS: usize = 256;

/// How long a client has to send a request's first lines.
pub const HEAD_TIME_LIMIT: Duration = Duration::from_secs(10);

/// How long the proxy waits for a name to be looked up.
pub const LOOKUP_TIME_LIMIT: Duration = Duration::from_secs(15);

/// How long the proxy waits for a host to take a connection, at all its addresses together.
pub const CONNECT_TIME_LIMIT: Duration = Duration::from_secs(30);

/// How long the proxy waits before it takes connections again after taking one failed, such
/// as when Halter has run out of open files.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// The proxy for one session: the session's host rule, the clock that times a request's first
/// lines, the function that looks a name up, and the log of the hosts it let through and
/// turned away.
pub struct Proxy<C, L> {
    rule: Arc<RwLock<HostRule>>,
    clock: C,
    lookup: L,
    room: Arc<Semaphore>,
    log: Arc<NetworkLog>,
    password: Option<ProxyPassword>,
    opener: Arc<OnceLock<TunnelOpener>>,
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
    /// names up with `lookup`, holds at most `most_connections` open at once and notes in `log`
    /// each host it lets through or turns away.
    pub fn new(
        rule: HostRule,
        clock: C,
        lookup: L,
        most_connections: usize,
        log: Arc<NetworkLog>,
    ) -> Proxy<C, L> {
        let rule = Arc::new(RwLock::new(rule));
        Proxy::sharing(rule, clock, lookup, most_connections, log)
    }

    /// As `new`, with a `rule` that other proxies have too. A host that is allowed for one of them
    /// from now on is allowed for all.
    pub(crate) fn sharing(
        rule: Arc<RwLock<HostRule>>,
        clock: C,
        lookup: L,
        most_connections: usize,
        log: Arc<NetworkLog>,
    ) -> Proxy<C, L> {
        Proxy {
            rule,
            clock,
            lookup,
            room: Arc::new(Semaphore::new(most_connections)),
            log,
            password: None,
            opener: Arc::default(),
        }
    }

    /// This proxy for the clients that know `password`. A request without it is answered with a
    /// 407 and no word on the host, and the log does not count it.
    #[must_use]
    pub fn asking_for(mut self, password: ProxyPassword) -> Proxy<C, L> {
        self.password = Some(password);
        self
    }

    /// This proxy, which also fills in keys. Where a tunnel leads to a server of one of the keys in
    /// `keys`, the proxy answers the client itself with a certificate of `authority`, puts the key
    /// in place of its stand-in in each request's login header, and sends the request on to the
    /// server if `trusted` takes the server's certificate. It takes the key out of the answer again.
    /// Every other tunnel stays closed to it. The command reaches the servers of its keys whatever
    /// the rule allows, but none that the rule refuses.
    ///
    /// Each connection to such a server carries one request, and all of them are closed when the
    /// command that the keys were given to ends.
    #[must_use]
    pub fn filling_in(
        mut self,
        keys: Arc<KeysInUse>,
        authority: Arc<CertificateAuthority>,
        trusted: TrustedServers,
    ) -> Proxy<C, L> {
        self.opener = Arc::new(OnceLock::from(TunnelOpener {
            keys,
            authority,
            trusted,
        }));
        self
    }

    /// The place where what fills in the keys can still be put once the proxy runs.
    pub(crate) fn opener(&self) -> Arc<OnceLock<TunnelOpener>> {
        Arc::clone(&self.opener)
    }

    /// The proxy's rule, which a host allowed during the session is added to. A request
    /// checks the rule as it is when the request's first lines have been read.
    pub fn rule(&self) -> Arc<RwLock<HostRule>> {
        Arc::clone(&self.rule)
    }

    /// Answers the connections `listener` takes until `stop` ends, then drops every connection
    /// still open.
    ///
    /// Each connection carries one request. A `CONNECT` to an allowed host becomes a tunnel to
    /// an address the rule checked, opened only as `filling_in` says; a plain HTTP request to one is passed on to such an address
    /// with a request to close after the answer. Anything else gets an error answer with one
    /// line that says why, and is closed.
    pub async fn serve<Li: ProxyListener>(self, listener: Li, stop: impl Future<Output = ()>) {
        let proxy = Arc::new(self);
        let mut connections = JoinSet::new();
        let mut stop = pin!(stop);
        loop {
            tokio::select! {
                () = &mut stop => return,
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
                accepted = listener.next_client() => match accepted {
                    Ok(client) => {
                        let Ok(room) = Arc::clone(&proxy.room).try_acquire_owned() else {
                            Li::send_now(&client, TURNED_AWAY);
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
    async fn answer(
        self: Arc<Self>,
        mut client: impl AsyncRead + AsyncWrite + Unpin,
        _room: OwnedSemaphorePermit,
    ) {
        let command = self.log.current_command();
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
        if let Some(password) = &self.password
            && !head
                .password_header()
                .is_some_and(|header| password.is_given_by(header))
        {
            reply(&mut client, Reply::NoPassword).await;
            return;
        }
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
        // Looked up once: when the command ends in between, the tunnel must not go on unopened.
        let filled_in = self
            .opener
            .get()
            .filter(|_| head.kind == RequestKind::Tunnel)
            .and_then(|opener| Some((opener, opener.keys.for_server(&target)?)));
        // A copy, so no lock is held while the name is looked up.
        let mut rule = self
            .rule
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some((_, keys)) = &filled_in {
            rule = rule.letting_in(&target, keys.named_by_user);
        }
        let checked = tokio::select! {
            checked = rule.check(&target, lookup) => checked,
            () = self.clock.sleep(LOOKUP_TIME_LIMIT) => {
                self.log.refused(command, logged_host(&target), HostRefusal::LookupFailed);
                reply(&mut client, Reply::LookupTooSlow(host)).await;
                return;
            }
        };
        let addresses = match checked {
            Ok(addresses) => addresses,
            Err(refusal) => {
                self.log.refused(command, logged_host(&target), refusal);
                reply(&mut client, Reply::Refused { host, refusal }).await;
                return;
            }
        };
        let Some(mut server) = self.connect(&addresses).await else {
            reply(&mut client, Reply::Unreachable(host)).await;
            return;
        };
        self.log.reached(command, logged_host(&target));
        if let Some((opener, keys)) = filled_in {
            let ends = Ends {
                client,
                sent_already: head.rest,
                server,
            };
            opener.carry(&self.clock, ends, &target, keys).await;
            return;
        }
        if pass_head(&head, &mut client, &mut server).await.is_err() {
            return;
        }
        // Either side closing or failing ends the connection, and nothing waits on how.
        let _ = copy_bidirectional(&mut client, &mut server).await;
    }

    /// A connection to one of `addresses`, or none when it cannot be made in time. They are tried
    /// in order: one that refuses leads to the next, and one that never answers uses up the time.
    ///
    /// A server may listen at only one address of its name: on a Mac `localhost` leads to `::1`
    /// first, and many servers listen on `127.0.0.1` alone.
    async fn connect(&self, addresses: &[SocketAddr]) -> Option<TcpStream> {
        tokio::select! {
            connected = TcpStream::connect(addresses) => connected.ok(),
            () = self.clock.sleep(CONNECT_TIME_LIMIT) => None,
        }
    }
}

/// Starts the conversation the client asked for: the tunnel's answer, or the request's first
/// lines passed on to the server. Then sends the server what the client sent after its first
/// lines.
async fn pass_head(
    head: &RequestHead,
    client: &mut (impl AsyncWrite + Unpin),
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
    NoPassword,
    Refused { host: String, refusal: HostRefusal },
    LookupTooSlow(String),
    Unreachable(String),
    RequestRefused(RequestRefusal),
    AnswerRefused(AnswerRefusal),
    NotSecure { host: String, why: String },
}

/// Sends `answer` and closes the connection. A client that has gone already is not told.
async fn reply(client: &mut (impl AsyncWrite + Unpin), answer: Reply) {
    let (status, text) = match answer {
        Reply::Unreadable(why) => ("400 Bad Request", why),
        Reply::TooSlow => (
            "408 Request Timeout",
            "the request's first lines did not arrive in time".to_owned(),
        ),
        // The line on what to send makes a client that first asks without a password try again.
        Reply::NoPassword => (
            "407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"halter\"",
            "Halter's proxy for a server takes requests from that server only".to_owned(),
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
        Reply::RequestRefused(refusal) => (
            "403 Forbidden",
            format!("Halter's proxy did not pass the request on: {refusal}"),
        ),
        Reply::AnswerRefused(refusal) => (
            "502 Bad Gateway",
            format!("Halter's proxy did not pass the answer on: {refusal}"),
        ),
        Reply::NotSecure { host, why } => (
            "502 Bad Gateway",
            format!("Halter's proxy could not make a secure connection to {host}: {why}"),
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

/// The answer to a connection the proxy has no room for, sent without waiting on the client.
const TURNED_AWAY: &[u8] =
    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// Why a host was refused, in words for the command's output.
pub(crate) fn refusal_text(refusal: HostRefusal) -> &'static str {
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

/// `target` as a policy's allowed host would name it: the host alone on its usual port, and
/// with the port on another. An IPv6 address is in brackets, as a policy must write it.
fn logged_host(target: &Target) -> String {
    let host = match &target.host {
        TargetHost::Name(name) => name.clone(),
        TargetHost::Address(IpAddr::V6(address)) => format!("[{address}]"),
        TargetHost::Address(address) => address.to_string(),
    };
    if target.port == target.usual_port {
        host
    } else {
        format!("{host}:{}", target.port)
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

    fn target(host: TargetHost, port: u16, usual_port: u16) -> Target {
        Target {
            host,
            port,
            usual_port,
        }
    }

    #[test]
    fn a_host_is_logged_as_a_policy_would_name_it() {
        let name = || TargetHost::Name("pypi.org".to_owned());
        assert_eq!(logged_host(&target(name(), 443, 443)), "pypi.org");
        assert_eq!(logged_host(&target(name(), 8443, 443)), "pypi.org:8443");
        let v6 = || TargetHost::Address("2001:db8::1".parse().unwrap());
        assert_eq!(logged_host(&target(v6(), 443, 443)), "[2001:db8::1]");
        assert_eq!(logged_host(&target(v6(), 8443, 443)), "[2001:db8::1]:8443");
        let v4 = TargetHost::Address("192.0.2.7".parse().unwrap());
        assert_eq!(logged_host(&target(v4, 80, 80)), "192.0.2.7");
        for logged in ["[2001:db8::1]", "[2001:db8::1]:8443", "pypi.org:8443"] {
            assert!(
                crate::host_rule::HostRule::new(&[logged.to_owned()], &[]).is_ok(),
                "{logged}"
            );
        }
    }

    #[tokio::test]
    async fn the_system_lookup_finds_this_machine_by_name() {
        let found = system_lookup("localhost".to_owned(), 80).await.unwrap();
        assert!(found.iter().any(IpAddr::is_loopback), "{found:?}");
    }
}
