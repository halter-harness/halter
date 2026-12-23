//! The proxy against clients and servers on the loopback address: what it lets through, what
//! it refuses and how it answers.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use halter_core::clock::ManualClock;
use halter_core::host_rule::HostRule;
use halter_core::network_log::NetworkLog;
use halter_core::network_use::{HostRefusal, NetworkUse, RefusedHost};
use halter_core::proxy::password::ProxyPassword;
use halter_core::proxy::{HEAD_TIME_LIMIT, LOOKUP_TIME_LIMIT, Proxy};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

/// A lookup that gives every name these addresses.
fn resolving_to<const N: usize>(
    addresses: [IpAddr; N],
) -> impl Fn(String, u16) -> std::future::Ready<io::Result<Vec<IpAddr>>> + Clone {
    move |_, _| std::future::ready(Ok(addresses.to_vec()))
}

/// A lookup that never finds a name.
fn finding_nothing(_: String, _: u16) -> std::future::Ready<io::Result<Vec<IpAddr>>> {
    std::future::ready(Err(io::ErrorKind::NotFound.into()))
}

/// A proxy serving on a free loopback port, and the means to stop it.
struct Running {
    address: SocketAddr,
    log: Arc<NetworkLog>,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl Running {
    async fn start<L, F>(allowed: &[String], clock: ManualClock, lookup: L, room: usize) -> Running
    where
        L: Fn(String, u16) -> F + Clone + Send + Sync + 'static,
        F: Future<Output = io::Result<Vec<IpAddr>>> + Send + 'static,
    {
        let rule = HostRule::new(allowed, &[]).expect("the test hosts are valid");
        let log = Arc::new(NetworkLog::default());
        let proxy = Proxy::new(rule, clock, lookup, room, Arc::clone(&log));
        Running::serving(proxy, log).await
    }

    /// Serves `proxy`, which notes its hosts in `log`.
    async fn serving<L, F>(proxy: Proxy<ManualClock, L>, log: Arc<NetworkLog>) -> Running
    where
        L: Fn(String, u16) -> F + Clone + Send + Sync + 'static,
        F: Future<Output = io::Result<Vec<IpAddr>>> + Send + 'static,
    {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("a loopback port is free");
        let address = listener
            .local_addr()
            .expect("a bound listener has an address");
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(proxy.serve(listener, async {
            let _ = stopped.await;
        }));
        Running {
            address,
            log,
            stop: Some(stop),
            task,
        }
    }

    async fn stop(mut self) {
        self.stop
            .take()
            .expect("a proxy is stopped once")
            .send(())
            .expect("the proxy is still running");
        (&mut self.task)
            .await
            .expect("the proxy task ends without a panic");
    }
}

/// Sends `request` through the proxy and reads all it answers, until it closes.
async fn exchange(proxy: SocketAddr, request: &[u8]) -> String {
    let mut client = TcpStream::connect(proxy)
        .await
        .expect("the proxy takes connections");
    client
        .write_all(request)
        .await
        .expect("the proxy takes what is sent");
    let mut answer = Vec::new();
    client
        .read_to_end(&mut answer)
        .await
        .expect("the proxy answers");
    String::from_utf8(answer).expect("the proxy answers in UTF-8")
}

async fn within_3_seconds<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .expect("the work ended within 3 seconds")
}

/// A server that sends back what it reads, on one connection.
async fn echo_server() -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("a loopback port is free");
    let address = listener
        .local_addr()
        .expect("a bound listener has an address");
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener
            .accept()
            .await
            .expect("the proxy connects to the server");
        let (mut reading, mut writing) = stream.split();
        let _ = tokio::io::copy(&mut reading, &mut writing).await;
    });
    (address, task)
}

#[tokio::test]
async fn a_tunnel_to_an_allowed_address_carries_bytes_both_ways() {
    within_3_seconds(async {
        let (server, echo) = echo_server().await;
        let proxy = Running::start(&[server.to_string()], clock(), finding_nothing, 8).await;
        let mut client = TcpStream::connect(proxy.address).await.unwrap();
        client
            .write_all(format!("CONNECT {server} HTTP/1.1\r\n\r\nping").as_bytes())
            .await
            .unwrap();
        let expected = "HTTP/1.1 200 Connection established\r\n\r\nping";
        let mut answer = vec![0_u8; expected.len()];
        client.read_exact(&mut answer).await.unwrap();
        assert_eq!(String::from_utf8(answer).unwrap(), expected);
        assert_eq!(
            proxy.log.take(),
            NetworkUse {
                reached: vec![server.to_string()],
                ..NetworkUse::default()
            }
        );
        drop(client);
        echo.await.unwrap();
        proxy.stop().await;
    })
    .await;
}

#[tokio::test]
async fn a_plain_request_reaches_the_server_with_its_path_and_one_answer_comes_back() {
    within_3_seconds(async {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let server = listener.local_addr().unwrap();
        let serving = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0_u8; 1];
                stream.read_exact(&mut byte).await.unwrap();
                request.push(byte[0]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .await
                .unwrap();
            String::from_utf8(request).unwrap()
        });
        let proxy = Running::start(&[server.to_string()], clock(), finding_nothing, 8).await;

        let answer = exchange(
            proxy.address,
            format!(
                "GET http://{server}/simple/?q=1 HTTP/1.1\r\nHost: elsewhere.example\r\n\
                 Proxy-Connection: keep-alive\r\n\r\n"
            )
            .as_bytes(),
        )
        .await;

        assert_eq!(answer, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        assert_eq!(
            serving.await.unwrap(),
            format!("GET /simple/?q=1 HTTP/1.1\r\nHost: {server}\r\nConnection: close\r\n\r\n")
        );
        proxy.stop().await;
    })
    .await;
}

#[tokio::test]
async fn a_host_not_on_the_list_gets_a_403_that_names_it() {
    within_3_seconds(async {
        let proxy = Running::start(&[], clock(), finding_nothing, 8).await;
        let answer = exchange(
            proxy.address,
            b"CONNECT metrics.example.net:443 HTTP/1.1\r\n\r\n",
        )
        .await;
        assert!(answer.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{answer}");
        assert!(
            answer.ends_with(
                "Halter's proxy refused metrics.example.net:443: it is not on the policy's \
                 allowed hosts\n"
            ),
            "{answer}"
        );
        // On its usual port a host is named as a policy would allow it: without the port.
        assert_eq!(
            proxy.log.take(),
            NetworkUse {
                refused: vec![RefusedHost {
                    host: "metrics.example.net".to_owned(),
                    reason: HostRefusal::NotAllowed,
                }],
                ..NetworkUse::default()
            }
        );
        proxy.stop().await;
    })
    .await;
}

#[tokio::test]
async fn a_name_under_an_allowed_domain_that_leads_to_this_machine_is_refused_and_not_reached() {
    within_3_seconds(async {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let proxy = Running::start(
            &[format!("*.example:{port}")],
            clock(),
            resolving_to([IpAddr::V4(Ipv4Addr::LOCALHOST)]),
            8,
        )
        .await;

        let answer = exchange(
            proxy.address,
            format!("CONNECT files.example:{port} HTTP/1.1\r\n\r\n").as_bytes(),
        )
        .await;

        assert!(answer.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{answer}");
        assert!(answer.contains("leads to this machine"), "{answer}");
        assert_eq!(
            proxy.log.take().refused,
            [RefusedHost {
                host: format!("files.example:{port}"),
                reason: HostRefusal::PrivateAddress,
            }]
        );
        // The proxy has answered and closed, so a connection it made would be waiting by now.
        let mut accepted = std::pin::pin!(listener.accept());
        assert!(
            poll_once(&mut accepted).await.is_none(),
            "the proxy connected to a refused address"
        );
        proxy.stop().await;
    })
    .await;
}

/// Polls `future` once, without waiting.
async fn poll_once<F: Future + Unpin>(future: &mut F) -> Option<F::Output> {
    std::future::poll_fn(|context| {
        std::task::Poll::Ready(match std::pin::Pin::new(&mut *future).poll(context) {
            std::task::Poll::Ready(output) => Some(output),
            std::task::Poll::Pending => None,
        })
    })
    .await
}

#[tokio::test]
async fn a_request_for_a_path_alone_gets_a_400() {
    within_3_seconds(async {
        let proxy = Running::start(&[], clock(), finding_nothing, 8).await;
        let answer = exchange(
            proxy.address,
            b"GET /simple/ HTTP/1.1\r\nHost: pypi.org\r\n\r\n",
        )
        .await;
        assert!(
            answer.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "{answer}"
        );
        assert!(answer.contains("whole `http://` URLs only"), "{answer}");
        proxy.stop().await;
    })
    .await;
}

#[tokio::test]
async fn bytes_that_are_not_http_get_a_400() {
    within_3_seconds(async {
        let proxy = Running::start(&[], clock(), finding_nothing, 8).await;
        let answer = exchange(proxy.address, b"\x16\x03\x01 hello\r\n\r\n").await;
        assert!(
            answer.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "{answer}"
        );
        proxy.stop().await;
    })
    .await;
}

#[tokio::test]
async fn an_allowed_address_with_nothing_listening_gets_a_502() {
    within_3_seconds(async {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let closed = listener.local_addr().unwrap();
        drop(listener);
        let proxy = Running::start(&[closed.to_string()], clock(), finding_nothing, 8).await;
        let answer = exchange(
            proxy.address,
            format!("CONNECT {closed} HTTP/1.1\r\n\r\n").as_bytes(),
        )
        .await;
        assert!(
            answer.starts_with("HTTP/1.1 502 Bad Gateway\r\n"),
            "{answer}"
        );
        assert!(
            answer.ends_with(&format!("could not connect to {closed}\n")),
            "{answer}"
        );
        // A host the proxy could not connect to was not reached.
        assert_eq!(proxy.log.take(), NetworkUse::default());
        proxy.stop().await;
    })
    .await;
}

/// As `localhost` on a Mac, which leads to `::1` before `127.0.0.1`.
#[tokio::test]
async fn a_name_is_reached_at_its_next_address_when_nothing_listens_at_the_first() {
    within_3_seconds(async {
        let (server, echo) = echo_server().await;
        let allowed = format!("localhost:{}", server.port());
        let lookup = resolving_to([Ipv6Addr::LOCALHOST.into(), server.ip()]);
        let proxy = Running::start(std::slice::from_ref(&allowed), clock(), lookup, 8).await;

        let request = format!("GET http://{allowed}/ HTTP/1.1\r\nHost: {allowed}\r\n\r\n");
        let mut client = TcpStream::connect(proxy.address).await.unwrap();
        client.write_all(request.as_bytes()).await.unwrap();
        client.shutdown().await.unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).await.unwrap();

        // The server sends back what it was sent.
        assert!(answer.starts_with("GET / HTTP/1.1\r\n"), "{answer}");
        echo.await.unwrap();
        proxy.stop().await;
    })
    .await;
}

#[tokio::test]
async fn a_client_that_sends_nothing_gets_a_408_when_the_time_is_up() {
    within_3_seconds(async {
        let clock = clock();
        let proxy = Running::start(&[], clock.clone(), finding_nothing, 8).await;
        let mut client = TcpStream::connect(proxy.address).await.unwrap();
        clock.advance_through_sleep(HEAD_TIME_LIMIT).await;
        let mut answer = String::new();
        client.read_to_string(&mut answer).await.unwrap();
        assert!(
            answer.starts_with("HTTP/1.1 408 Request Timeout\r\n"),
            "{answer}"
        );
        proxy.stop().await;
    })
    .await;
}

#[tokio::test]
async fn a_name_that_takes_too_long_to_look_up_gets_a_504() {
    within_3_seconds(async {
        let clock = clock();
        let never_answering = |_: String, _: u16| std::future::pending::<io::Result<Vec<IpAddr>>>();
        let proxy = Running::start(
            &["slow.example".to_owned()],
            clock.clone(),
            never_answering,
            8,
        )
        .await;
        let mut client = TcpStream::connect(proxy.address).await.unwrap();
        client
            .write_all(b"CONNECT slow.example:443 HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        clock.advance_through_sleep(LOOKUP_TIME_LIMIT).await;
        let mut answer = String::new();
        client.read_to_string(&mut answer).await.unwrap();
        assert!(
            answer.starts_with("HTTP/1.1 504 Gateway Timeout\r\n"),
            "{answer}"
        );
        assert!(
            answer.ends_with("could not look up slow.example:443 in time\n"),
            "{answer}"
        );
        assert_eq!(
            proxy.log.take().refused,
            [RefusedHost {
                host: "slow.example".to_owned(),
                reason: HostRefusal::LookupFailed,
            }]
        );
        proxy.stop().await;
    })
    .await;
}

#[tokio::test]
async fn a_request_still_answered_when_the_next_command_starts_is_left_out() {
    within_3_seconds(async {
        let clock = clock();
        let asked = Arc::new(tokio::sync::Notify::new());
        let lookup = {
            let asked = Arc::clone(&asked);
            move |_: String, _: u16| {
                asked.notify_one();
                std::future::pending::<io::Result<Vec<IpAddr>>>()
            }
        };
        let proxy = Running::start(&["slow.example".to_owned()], clock.clone(), lookup, 8).await;
        let mut client = TcpStream::connect(proxy.address).await.unwrap();
        client
            .write_all(b"CONNECT slow.example:443 HTTP/1.1\r\n\r\n")
            .await
            .unwrap();
        asked.notified().await;
        proxy.log.start_command();
        clock.advance_through_sleep(LOOKUP_TIME_LIMIT).await;
        let mut answer = String::new();
        client.read_to_string(&mut answer).await.unwrap();
        assert!(
            answer.starts_with("HTTP/1.1 504 Gateway Timeout\r\n"),
            "{answer}"
        );
        assert_eq!(proxy.log.take(), NetworkUse::default());
        proxy.stop().await;
    })
    .await;
}

#[tokio::test]
async fn a_connection_past_the_limit_gets_a_503_at_once() {
    within_3_seconds(async {
        let proxy = Running::start(&[], clock(), finding_nothing, 1).await;
        // Holds the one place: it sends nothing, and the clock never moves.
        let _holding = TcpStream::connect(proxy.address).await.unwrap();
        // The proxy takes connections in order, so this one finds the place taken.
        let answer = exchange(proxy.address, b"").await;
        assert!(
            answer.starts_with("HTTP/1.1 503 Service Unavailable\r\n"),
            "{answer}"
        );
        proxy.stop().await;
    })
    .await;
}

#[tokio::test]
async fn stopping_the_proxy_closes_an_open_tunnel() {
    within_3_seconds(async {
        let (server, echo) = echo_server().await;
        let proxy = Running::start(&[server.to_string()], clock(), finding_nothing, 8).await;
        let mut client = TcpStream::connect(proxy.address).await.unwrap();
        client
            .write_all(format!("CONNECT {server} HTTP/1.1\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut established = vec![0_u8; "HTTP/1.1 200 Connection established\r\n\r\n".len()];
        client.read_exact(&mut established).await.unwrap();

        proxy.stop().await;

        let mut rest = Vec::new();
        client.read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest, b"");
        echo.await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_connection_on_a_unix_socket_past_the_limit_gets_a_503_at_once() {
    within_3_seconds(async {
        let folder = std::env::temp_dir().join(format!("halter-proxy-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let socket = folder.join("proxy.sock");
        // Left by an earlier run that was killed, if anything.
        let _ = std::fs::remove_file(&socket);
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let rule = HostRule::new(&[], &[]).unwrap();
        let proxy = Proxy::new(rule, clock(), finding_nothing, 1, Arc::default());
        let task = tokio::spawn(proxy.serve(listener, std::future::pending()));
        // Holds the one place: it sends nothing, and the clock never moves.
        let _holding = tokio::net::UnixStream::connect(&socket).await.unwrap();
        let mut client = tokio::net::UnixStream::connect(&socket).await.unwrap();
        let mut answer = Vec::new();
        client.read_to_end(&mut answer).await.unwrap();
        let answer = String::from_utf8(answer).unwrap();
        assert!(
            answer.starts_with("HTTP/1.1 503 Service Unavailable\r\n"),
            "{answer}"
        );
        task.abort();
        std::fs::remove_dir_all(&folder).unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_proxy_with_a_password_lets_through_only_those_who_give_it() {
    within_3_seconds(async {
        let (server, echo) = echo_server().await;
        let rule = HostRule::new(&[server.to_string()], &[]).unwrap();
        let log = Arc::new(NetworkLog::default());
        let proxy = Proxy::new(rule, clock(), finding_nothing, 8, Arc::clone(&log))
            .asking_for(ProxyPassword::new([7; 16]));
        let proxy = Running::serving(proxy, log).await;
        let header = |password: &str| {
            let given = STANDARD.encode(format!("halter:{password}"));
            format!("proxy-authorization: Basic {given}\r\n")
        };

        // A host off the list too: who may not use the proxy learns nothing of its hosts.
        for (host, header) in [
            (server.to_string(), String::new()),
            (server.to_string(), header("made-up")),
            ("example.com:443".to_owned(), String::new()),
        ] {
            let request = format!("CONNECT {host} HTTP/1.1\r\n{header}\r\n");
            let answer = exchange(proxy.address, request.as_bytes()).await;
            assert!(answer.starts_with("HTTP/1.1 407 "), "{answer}");
            assert!(
                answer.contains("\r\nProxy-Authenticate: Basic "),
                "{answer}"
            );
            assert!(!answer.contains(&host), "{answer}");
        }
        assert_eq!(proxy.log.take(), NetworkUse::default());

        let mut client = TcpStream::connect(proxy.address).await.unwrap();
        let header = header(&"07".repeat(16));
        client
            .write_all(format!("CONNECT {server} HTTP/1.1\r\n{header}\r\n").as_bytes())
            .await
            .unwrap();
        let expected = "HTTP/1.1 200 ";
        let mut answer = vec![0_u8; expected.len()];
        client.read_exact(&mut answer).await.unwrap();
        assert_eq!(String::from_utf8(answer).unwrap(), expected);
        drop(client);
        echo.await.unwrap();
        proxy.stop().await;
    })
    .await;
}
