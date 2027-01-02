//! Tunnels to the servers of a command's keys, against a real encrypted server on the loopback
//! address: which ones the proxy opens, what the server gets, and how they end.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use halter_core::clock::ManualClock;
use halter_core::held_key::{HeldKey, LoginHeader};
use halter_core::host_rule::HostRule;
use halter_core::key_reach::NamedBy;
use halter_core::key_server::KeyServer;
use halter_core::network_log::NetworkLog;
use halter_core::network_use::KeyRequests;
use halter_core::proxy::certificates::{CertificateAuthority, TrustedServers};
use halter_core::proxy::keys_in_use::{KeyInUse, KeysEnded, KeysInUse, Pushes, TurnedDown};
use halter_core::proxy::{CONNECT_TIME_LIMIT, HEAD_TIME_LIMIT, Proxy};
use jiff::Timestamp;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio_rustls::client::TlsStream;
use tokio_rustls::{TlsAcceptor, TlsConnector};

const KEY: &str = "npm_aB3dE5fG7hJ9kLmN0pQ2rS4tU6vW";
const NAME: &str = "registry.example";
/// Another name that leads to the test's server.
const OTHER_NAME: &str = "other.example";

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

fn held_key() -> HeldKey {
    let sevens = |wanted: &mut [u8]| {
        wanted.fill(7);
        Ok(())
    };
    HeldKey::new("NPM_TOKEN", KEY, LoginHeader::AnyUsual, sevens)
        .expect("the key can have a stand-in")
}

async fn within_3_seconds<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .expect("the work ended within 3 seconds")
}

/// A server with a certificate of its own for `NAME`. It tells what each connection sent and
/// answers that it served.
struct Server {
    address: SocketAddr,
    certificate: String,
    requests: mpsc::UnboundedReceiver<String>,
}

impl Server {
    /// A server that closes after its answer.
    async fn start() -> Server {
        Server::answering(true).await
    }

    /// A server that reads each request and leaves the client waiting.
    async fn never_answering() -> Server {
        Server::answering(false).await
    }

    async fn answering(answers: bool) -> Server {
        let made = rcgen::generate_simple_self_signed(vec![NAME.to_owned()])
            .expect("a certificate can be made");
        let key = PrivateKeyDer::try_from(made.signing_key.serialize_der())
            .expect("the library reads its own key");
        let config =
            rustls::ServerConfig::builder_with_provider(aws_lc_rs::default_provider().into())
                .with_safe_default_protocol_versions()
                .expect("the versions are known")
                .with_no_client_auth()
                .with_single_cert(vec![made.cert.der().clone()], key)
                .expect("the key is the certificate's");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("a loopback port is free");
        let address = listener.local_addr().expect("the listener has an address");
        let (told, requests) = mpsc::unbounded_channel();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                // A client that turns the certificate down sends no request.
                let Ok(mut stream) = acceptor.accept(stream).await else {
                    continue;
                };
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    match stream.read_u8().await {
                        Ok(byte) => request.push(byte),
                        Err(_) => break,
                    }
                }
                let request = String::from_utf8(request).expect("the request is text");
                // Nobody may be listening any more.
                let _ = told.send(request);
                if answers {
                    let _ = stream.write_all(b"HTTP/1.1 200 Served\r\n\r\n").await;
                    let _ = stream.shutdown().await;
                } else {
                    // Ends when the proxy closes the connection.
                    let _ = stream.read_u8().await;
                    let _ = told.send("closed".to_owned());
                }
            }
        });
        Server {
            address,
            certificate: made.cert.pem(),
            requests,
        }
    }

    /// The server as a command and a policy name it.
    fn named(&self) -> String {
        self.called(NAME)
    }

    fn called(&self, name: &str) -> String {
        format!("{name}:{}", self.address.port())
    }
}

/// A proxy that fills in keys, with what a test needs to reach it. It stops when this is dropped.
struct Running {
    address: SocketAddr,
    clock: ManualClock,
    keys: Arc<KeysInUse>,
    authority: String,
    _stop: oneshot::Sender<()>,
}

impl Running {
    /// A proxy that lets clients through to `server` and trusts servers signed by `trusted`.
    async fn start(server: &Server, trusted: &str) -> Running {
        let trusted = TrustedServers::signed_by(trusted, clock());
        Running::trusting(server, trusted.expect("the certificate is valid")).await
    }

    async fn trusting(server: &Server, trusted: TrustedServers) -> Running {
        let rule = HostRule::new(&[server.named(), server.called(OTHER_NAME)], &[]);
        Running::under(rule.expect("the test host is valid"), trusted).await
    }

    /// A proxy that lets clients through by `rule`, where every name leads to this machine.
    async fn under(rule: HostRule, trusted: TrustedServers) -> Running {
        let clock = clock();
        let lookup =
            |_, _| std::future::ready(io::Result::Ok(vec![IpAddr::from(Ipv4Addr::LOCALHOST)]));
        let authority =
            CertificateAuthority::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
                .expect("an authority can be made");
        let certificate = authority.certificate().to_owned();
        let keys = Arc::new(KeysInUse::default());
        let log = Arc::new(NetworkLog::default());
        let proxy = Proxy::new(rule, clock.clone(), lookup, 8, log).filling_in(
            Arc::clone(&keys),
            Arc::new(authority),
            trusted,
        );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("a loopback port is free");
        let address = listener.local_addr().expect("the listener has an address");
        let (stop, stopped) = oneshot::channel();
        tokio::spawn(proxy.serve(listener, async {
            let _ = stopped.await;
        }));
        Running {
            address,
            clock,
            keys,
            authority: certificate,
            _stop: stop,
        }
    }

    /// Starts a command that holds the stand-in of a key for `servers`, and gives the stand-in.
    fn start_command(&self, servers: &[&str]) -> String {
        self.start_command_that(Pushes::Refused, servers)
    }

    fn start_command_that(&self, pushes: Pushes, servers: &[&str]) -> String {
        self.start_command_with(pushes, servers, NamedBy::Policy)
    }

    fn start_command_with(&self, pushes: Pushes, servers: &[&str], named_by: NamedBy) -> String {
        let key = held_key();
        let stand_in = key.stand_in().to_owned();
        let servers = servers
            .iter()
            .map(|server| KeyServer::read(server).expect("the test server is valid"))
            .collect();
        self.keys.start_command(
            vec![KeyInUse {
                key,
                servers,
                named_by,
            }],
            pushes,
        );
        stand_in
    }

    /// A tunnel through the proxy to `server`, with nothing sent in it yet.
    async fn tunnel(&self, server: &Server) -> TcpStream {
        self.tunnel_to(&server.named()).await
    }

    async fn tunnel_to(&self, server: &str) -> TcpStream {
        let mut client = TcpStream::connect(self.address)
            .await
            .expect("the proxy takes connections");
        let request = format!("CONNECT {server} HTTP/1.1\r\n\r\n");
        client
            .write_all(request.as_bytes())
            .await
            .expect("the proxy takes the request");
        let expected = b"HTTP/1.1 200 Connection established\r\n\r\n";
        let mut answer = vec![0; expected.len()];
        client
            .read_exact(&mut answer)
            .await
            .expect("the proxy answers");
        assert_eq!(answer, expected);
        client
    }
}

/// A program that opens an encrypted connection.
struct Client<'a> {
    /// The one certificate it trusts, as text.
    trusts: &'a str,
    /// What it offers to speak inside.
    offers: &'a [&'a str],
    versions: &'a [&'static rustls::SupportedProtocolVersion],
    /// What its clock says.
    now: &'a str,
}

impl<'a> Client<'a> {
    fn trusting(certificate: &'a str) -> Client<'a> {
        Client {
            trusts: certificate,
            offers: &[],
            versions: rustls::ALL_VERSIONS,
            now: "2027-01-10T09:00:00Z",
        }
    }

    fn config(&self) -> rustls::ClientConfig {
        let certificate = CertificateDer::from_pem_slice(self.trusts.as_bytes())
            .expect("the certificate is valid");
        let mut roots = rustls::RootCertStore::empty();
        roots.add(certificate).expect("the certificate is valid");
        let now: Timestamp = self.now.parse().expect("the time is valid");
        let mut config = rustls::ClientConfig::builder_with_details(
            aws_lc_rs::default_provider().into(),
            Arc::new(Always(now)),
        )
        .with_protocol_versions(self.versions)
        .expect("the versions are known")
        .with_root_certificates(roots)
        .with_no_client_auth();
        config.alpn_protocols = self
            .offers
            .iter()
            .map(|protocol| protocol.as_bytes().to_vec())
            .collect();
        config
    }

    /// Encrypts its end of `tunnel` for a server called `name`.
    async fn encrypt(self, tunnel: TcpStream, name: &str) -> io::Result<TlsStream<TcpStream>> {
        let name = ServerName::try_from(name.to_owned()).expect("the name is valid");
        TlsConnector::from(Arc::new(self.config()))
            .connect(name, tunnel)
            .await
    }
}

/// A clock that stands still.
#[derive(Debug)]
struct Always(Timestamp);

impl TimeProvider for Always {
    fn current_time(&self) -> Option<UnixTime> {
        let seconds = self
            .0
            .as_second()
            .try_into()
            .expect("the time is after 1970");
        Some(UnixTime::since_unix_epoch(Duration::from_secs(seconds)))
    }
}

fn login_with(stand_in: &str, server: &Server) -> String {
    format!(
        "GET /-/whoami HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {stand_in}\r\n\r\n",
        server.named()
    )
}

/// Sends `request` on `client` and reads all of the answer.
async fn exchange(client: &mut TlsStream<TcpStream>, request: &str) -> String {
    client
        .write_all(request.as_bytes())
        .await
        .expect("the request is taken");
    let mut answer = String::new();
    client
        .read_to_string(&mut answer)
        .await
        .expect("the answer is whole and text");
    answer
}

#[tokio::test]
async fn the_server_of_a_key_gets_the_key_and_the_command_never_does() {
    within_3_seconds(async {
        let mut server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        let stand_in = proxy.start_command(&[&server.named()]);
        let tunnel = proxy.tunnel(&server).await;
        let mut client = Client {
            offers: &["h2", "http/1.1"],
            ..Client::trusting(&proxy.authority)
        }
        .encrypt(tunnel, NAME)
        .await
        .unwrap();
        assert_eq!(
            client.get_ref().1.alpn_protocol(),
            Some(b"http/1.1".as_slice())
        );
        let answer = exchange(&mut client, &login_with(&stand_in, &server)).await;
        assert!(answer.starts_with("HTTP/1.1 200 Served\r\n"), "{answer}");
        let got = server.requests.recv().await.unwrap();
        assert!(
            got.contains(&format!("Authorization: Bearer {KEY}\r\n")),
            "{got}"
        );
    })
    .await;
}

#[tokio::test]
async fn a_tunnel_to_a_server_of_no_key_stays_closed_to_the_proxy() {
    within_3_seconds(async {
        let mut server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        let stand_in = proxy.start_command(&["registry.example", "other.example"]);
        // The client trusts nothing but the server's own certificate, so nobody stands between.
        let tunnel = proxy.tunnel(&server).await;
        let mut client = Client::trusting(&server.certificate)
            .encrypt(tunnel, NAME)
            .await
            .unwrap();
        let request = login_with(&stand_in, &server);
        let answer = exchange(&mut client, &request).await;
        assert_eq!(answer, "HTTP/1.1 200 Served\r\n\r\n");
        assert_eq!(server.requests.recv().await.unwrap(), request);
    })
    .await;
}

#[tokio::test]
async fn a_tunnel_after_the_command_has_ended_stays_closed_to_the_proxy() {
    within_3_seconds(async {
        let mut server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        let stand_in = proxy.start_command(&[&server.named()]);
        proxy.keys.end_command();
        let tunnel = proxy.tunnel(&server).await;
        let mut client = Client::trusting(&server.certificate)
            .encrypt(tunnel, NAME)
            .await
            .unwrap();
        let request = login_with(&stand_in, &server);
        exchange(&mut client, &request).await;
        assert_eq!(server.requests.recv().await.unwrap(), request);
    })
    .await;
}

#[tokio::test]
async fn a_server_whose_certificate_is_not_trusted_gets_no_request() {
    let stranger = Server::start().await;
    for trusted in [
        TrustedServers::signed_by(&stranger.certificate, clock()),
        TrustedServers::of_this_machine(clock()),
    ] {
        within_3_seconds(async {
            let mut server = Server::start().await;
            let proxy = Running::trusting(&server, trusted.unwrap()).await;
            let stand_in = proxy.start_command(&[&server.named()]);
            let tunnel = proxy.tunnel(&server).await;
            let mut client = Client::trusting(&proxy.authority)
                .encrypt(tunnel, NAME)
                .await
                .unwrap();
            let answer = exchange(&mut client, &login_with(&stand_in, &server)).await;
            assert!(answer.starts_with("HTTP/1.1 502 "), "{answer}");
            assert!(answer.contains(&server.named()), "{answer}");
            assert!(answer.contains("certificate"), "{answer}");
            assert!(server.requests.try_recv().is_err());
        })
        .await;
    }
}

#[tokio::test]
async fn a_server_that_never_finishes_the_greeting_is_let_go() {
    within_3_seconds(async {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let mut silent = Server::start().await;
        silent.address = listener.local_addr().unwrap();
        let proxy = Running::start(&silent, &silent.certificate).await;
        let stand_in = proxy.start_command(&[&silent.named()]);
        let tunnel = proxy.tunnel(&silent).await;
        let (mut greeted, _) = listener.accept().await.unwrap();
        let mut client = Client::trusting(&proxy.authority)
            .encrypt(tunnel, NAME)
            .await
            .unwrap();
        let request = login_with(&stand_in, &silent);
        let out_of_time = async {
            greeted.read_u8().await.unwrap();
            proxy.clock.advance_through_sleep(CONNECT_TIME_LIMIT).await;
        };
        let (answer, ()) = tokio::join!(exchange(&mut client, &request), out_of_time);
        assert!(answer.starts_with("HTTP/1.1 502 "), "{answer}");
        // It ends although the server never said a word.
        greeted.read_to_end(&mut Vec::new()).await.unwrap();
    })
    .await;
}

/// The number that a certificate's maker gave it.
fn number_of(certificate: &CertificateDer<'_>) -> Vec<u8> {
    // Two outer headers of 4 bytes, the version in 5, and then the number: 2, its length, itself.
    assert_eq!(certificate[8..14], [0xa0, 3, 2, 1, 2, 2]);
    certificate[15..15 + usize::from(certificate[14])].to_vec()
}

#[tokio::test]
async fn a_name_has_one_certificate_and_no_two_certificates_share_a_number() {
    within_3_seconds(async {
        let server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named(), &server.called(OTHER_NAME)]);
        let mut shown = Vec::new();
        for name in [NAME, NAME, OTHER_NAME] {
            let tunnel = proxy.tunnel_to(&server.called(name)).await;
            let client = Client::trusting(&proxy.authority)
                .encrypt(tunnel, name)
                .await
                .unwrap();
            shown.push(client.get_ref().1.peer_certificates().unwrap()[0].clone());
        }
        assert_eq!(shown[0], shown[1]);
        let authority = CertificateDer::from_pem_slice(proxy.authority.as_bytes()).unwrap();
        let numbers = [&shown[0], &shown[2], &authority].map(number_of);
        assert_ne!(numbers[0], numbers[1]);
        assert_ne!(numbers[0], numbers[2]);
        assert_ne!(numbers[1], numbers[2]);
    })
    .await;
}

#[tokio::test]
async fn a_client_that_asks_for_another_name_inside_the_tunnel_is_cut_off() {
    within_3_seconds(async {
        let mut server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named()]);
        let tunnel = proxy.tunnel(&server).await;
        let refused = Client::trusting(&proxy.authority)
            .encrypt(tunnel, "other.example")
            .await;
        // The connection ends before any certificate is shown.
        assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert!(server.requests.try_recv().is_err());
    })
    .await;
}

#[tokio::test]
async fn halters_certificate_is_good_from_the_day_before_for_a_year() {
    within_3_seconds(async {
        let server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named()]);
        for (now, good) in [
            ("2027-01-08T23:59:59Z", false),
            ("2027-01-09T00:00:00Z", true),
            ("2028-01-08T23:59:59Z", true),
            ("2028-01-09T00:00:01Z", false),
        ] {
            let tunnel = proxy.tunnel(&server).await;
            let client = Client {
                now,
                ..Client::trusting(&proxy.authority)
            };
            let encrypted = client.encrypt(tunnel, NAME).await;
            assert_eq!(encrypted.is_ok(), good, "{now}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_request_that_is_refused_gets_the_reason_and_never_reaches_the_server() {
    within_3_seconds(async {
        let mut server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named()]);
        let tunnel = proxy.tunnel(&server).await;
        let mut client = Client::trusting(&proxy.authority)
            .encrypt(tunnel, NAME)
            .await
            .unwrap();
        let request = format!("TRACE / HTTP/1.1\r\nHost: {}\r\n\r\n", server.named());
        let answer = exchange(&mut client, &request).await;
        assert!(answer.starts_with("HTTP/1.1 403 "), "{answer}");
        assert!(answer.contains("TRACE"), "{answer}");
        assert!(server.requests.try_recv().is_err());
    })
    .await;
}

/// What a program gets that asks for `target` with a login, in a command whose pushes are `pushes`,
/// and what the server got of it.
async fn asked_with_the_stand_in(pushes: Pushes, target: &str, has_login: bool) -> (String, bool) {
    let mut server = Server::start().await;
    let proxy = Running::start(&server, &server.certificate).await;
    let stand_in = proxy.start_command_that(pushes, &[&server.named()]);
    let tunnel = proxy.tunnel(&server).await;
    let mut client = Client::trusting(&proxy.authority)
        .encrypt(tunnel, NAME)
        .await
        .expect("the client trusts the certificate");
    // Git sends a token as the password of a basic login.
    let login = STANDARD.encode(format!("x-access-token:{stand_in}"));
    let login = if has_login {
        format!("Authorization: Basic {login}\r\n")
    } else {
        String::new()
    };
    let request = format!(
        "GET {target} HTTP/1.1\r\nHost: {}\r\n{login}\r\n",
        server.named()
    );
    let answer = exchange(&mut client, &request).await;
    (answer, server.requests.try_recv().is_ok())
}

#[tokio::test]
async fn a_command_fetches_with_its_key_and_does_not_push_with_it() {
    within_3_seconds(async {
        let fetch = "/you/app.git/info/refs?service=git-upload-pack";
        let push = "/you/app.git/info/refs?service=git-receive-pack";
        for (pushes, target, has_login, arrives) in [
            (Pushes::Refused, fetch, true, true),
            (Pushes::Refused, push, true, false),
            (
                Pushes::Refused,
                "/you/app.git/git-receive-pack",
                true,
                false,
            ),
            // Git first asks with no login, and the server then wants one.
            (Pushes::Refused, push, false, true),
            (Pushes::PassedOn, push, true, true),
        ] {
            let (answer, arrived) = asked_with_the_stand_in(pushes, target, has_login).await;
            assert_eq!(arrived, arrives, "{pushes:?} {target} {answer}");
            let refused = answer.starts_with("HTTP/1.1 403 ") && answer.contains("tool `push`");
            assert_eq!(refused, !arrives, "{pushes:?} {target} {answer}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_client_that_is_still_sending_a_body_gets_the_whole_answer() {
    within_3_seconds(async {
        let server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named()]);
        let tunnel = proxy.tunnel(&server).await;
        let mut client = Client::trusting(&proxy.authority)
            .encrypt(tunnel, NAME)
            .await
            .unwrap();
        // Far more than the connection holds, so the refusal comes while this is being sent.
        let body = "x".repeat(8 * 1024 * 1024);
        let request = format!(
            "TRACE / HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n\r\n{body}",
            server.named(),
            body.len()
        );
        let answer = exchange(&mut client, &request).await;
        assert!(answer.starts_with("HTTP/1.1 403 "), "{answer}");
        assert!(answer.ends_with('\n'), "{answer}");
    })
    .await;
}

#[tokio::test]
async fn a_client_that_never_leaves_after_its_answer_is_not_waited_for() {
    within_3_seconds(async {
        let server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        let stand_in = proxy.start_command(&[&server.named()]);
        let tunnel = proxy.tunnel(&server).await;
        let mut client = Client::trusting(&proxy.authority)
            .encrypt(tunnel, NAME)
            .await
            .unwrap();
        let answer = exchange(&mut client, &login_with(&stand_in, &server)).await;
        assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
        proxy.clock.advance_through_sleep(HEAD_TIME_LIMIT).await;
        let (mut tunnel, _) = client.into_inner();
        assert_eq!(tunnel.read(&mut [0]).await.unwrap(), 0);
    })
    .await;
}

#[tokio::test]
async fn a_request_under_way_is_cut_off_when_its_command_ends() {
    within_3_seconds(async {
        let mut server = Server::never_answering().await;
        let proxy = Running::start(&server, &server.certificate).await;
        let stand_in = proxy.start_command(&[&server.named()]);
        let tunnel = proxy.tunnel(&server).await;
        let mut client = Client::trusting(&proxy.authority)
            .encrypt(tunnel, NAME)
            .await
            .unwrap();
        let request = login_with(&stand_in, &server);
        client.write_all(request.as_bytes()).await.unwrap();
        assert!(server.requests.recv().await.unwrap().contains(KEY));
        // The next command's keys end the last one's too.
        proxy.start_command(&[&server.named()]);
        assert_eq!(server.requests.recv().await.unwrap(), "closed");
        assert!(client.read_u8().await.is_err());
    })
    .await;
}

#[tokio::test]
async fn a_connection_that_waits_for_its_request_is_cut_off_when_its_command_ends() {
    within_3_seconds(async {
        let mut server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        let stand_in = proxy.start_command(&[&server.named()]);
        let tunnel = proxy.tunnel(&server).await;
        let mut client = Client::trusting(&proxy.authority)
            .encrypt(tunnel, NAME)
            .await
            .unwrap();
        proxy.keys.end_command();
        assert!(client.read_u8().await.is_err());
        // Sending may fail too, now that nobody reads.
        let _ = client
            .write_all(login_with(&stand_in, &server).as_bytes())
            .await;
        assert!(server.requests.try_recv().is_err());
    })
    .await;
}

#[tokio::test]
async fn a_client_that_starts_and_then_sends_nothing_is_not_waited_for() {
    within_3_seconds(async {
        let server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named()]);
        let mut silent = proxy.tunnel(&server).await;
        proxy.clock.advance_through_sleep(HEAD_TIME_LIMIT).await;
        assert!(silent.read_u8().await.is_err());

        let tunnel = proxy.tunnel(&server).await;
        // In TLS 1.2 the proxy has the last word of the greeting, so it waits for the request by now.
        let version = [&rustls::version::TLS12];
        let mut client = Client {
            versions: &version,
            ..Client::trusting(&proxy.authority)
        }
        .encrypt(tunnel, NAME)
        .await
        .unwrap();
        proxy.clock.advance_through_sleep(HEAD_TIME_LIMIT).await;
        let mut answer = String::new();
        client.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 408 "), "{answer}");
    })
    .await;
}

/// How the proxy answers a request for a tunnel to `target`.
async fn answer_to_connect(proxy: &Running, target: &str) -> String {
    let mut client = TcpStream::connect(proxy.address)
        .await
        .expect("the proxy takes connections");
    let request = format!("CONNECT {target} HTTP/1.1\r\n\r\n");
    client
        .write_all(request.as_bytes())
        .await
        .expect("the proxy takes the request");
    let mut line = Vec::new();
    while !line.ends_with(b"\r\n") {
        line.push(client.read_u8().await.expect("the proxy answers a line"));
    }
    String::from_utf8(line).expect("the line is text")
}

#[tokio::test]
async fn a_server_of_a_key_is_open_to_its_command_alone_and_not_when_the_rule_refuses_it() {
    within_3_seconds(async {
        let server = Server::start().await;
        let (named, other) = (server.named(), server.called(OTHER_NAME));
        let trusted = || {
            TrustedServers::signed_by(&server.certificate, clock())
                .expect("the certificate is valid")
        };
        let nothing_allowed = HostRule::new(&[], &[]).expect("no host is valid");
        let proxy = Running::under(nothing_allowed, trusted()).await;
        assert!(answer_to_connect(&proxy, &named).await.contains("403"));
        proxy.start_command(&[&named]);
        assert!(answer_to_connect(&proxy, &named).await.contains("200"));
        assert!(answer_to_connect(&proxy, &other).await.contains("403"));
        proxy.keys.end_command();
        assert!(answer_to_connect(&proxy, &named).await.contains("403"));

        let refused = HostRule::new(&[], &[NAME.to_owned()]).expect("the test host is valid");
        let proxy = Running::under(refused, trusted()).await;
        proxy.start_command(&[&named]);
        assert!(answer_to_connect(&proxy, &named).await.contains("403"));
    })
    .await;
}

#[tokio::test]
async fn only_a_server_that_the_user_named_may_be_on_this_machine_or_in_a_private_network() {
    within_3_seconds(async {
        let server = Server::start().await;
        let trusted = TrustedServers::signed_by(&server.certificate, clock());
        let rule = HostRule::new(&[], &[]).expect("no host is valid");
        let proxy = Running::under(rule, trusted.expect("the certificate is valid")).await;
        for (named_by, expected) in [
            (NamedBy::Policy, "200"),
            (NamedBy::Halter, "403"),
            (NamedBy::Model, "403"),
        ] {
            proxy.start_command_with(Pushes::Refused, &[&server.named()], named_by);
            let answer = answer_to_connect(&proxy, &server.named()).await;
            assert!(answer.contains(expected), "{named_by:?}: {answer}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_program_that_turns_halters_certificate_down_is_noted_until_the_command_ends() {
    within_3_seconds(async {
        let server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named()]);
        // It trusts only the server's own certificate, as a program with a list of its own does.
        let tunnel = proxy.tunnel(&server).await;
        let opened = Client::trusting(&server.certificate)
            .encrypt(tunnel, NAME)
            .await;
        assert!(opened.is_err());
        // One that only looks whether the port answers turns nothing down.
        let looked = proxy.tunnel(&server).await;
        let_go(looked).await;

        let expected = TurnedDown {
            server: NAME.to_owned(),
            keys: vec!["NPM_TOKEN".to_owned()],
        };
        let ended = proxy.keys.end_command().expect("the command was running");
        assert_eq!(ended.seen(&proxy.clock).await.turned_down, [expected]);
        assert!(proxy.keys.end_command().is_none());
    })
    .await;
}

/// Ends the client's side of `tunnel` and waits until the proxy has ended the other.
async fn let_go(mut tunnel: TcpStream) {
    tunnel.shutdown().await.expect("the tunnel can be closed");
    // A reset says as well as an end that the proxy has let go.
    let _ = tunnel.read_to_end(&mut Vec::new()).await;
}

#[tokio::test]
async fn a_program_that_leaves_in_the_middle_of_its_first_words_turns_no_certificate_down() {
    within_3_seconds(async {
        let server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named()]);
        let mut tunnel = proxy.tunnel(&server).await;
        let mut first_words = Vec::new();
        let name = ServerName::try_from(NAME).expect("the name is valid");
        let mut client = rustls::ClientConnection::new(
            Arc::new(Client::trusting(&proxy.authority).config()),
            name,
        )
        .expect("the client can start");
        client
            .write_tls(&mut first_words)
            .expect("a list takes all bytes");
        tunnel
            .write_all(&first_words)
            .await
            .expect("the proxy takes them");
        let_go(tunnel).await;
        let ended = proxy.keys.end_command().expect("the command was running");
        assert_eq!(ended.seen(&proxy.clock).await, KeysEnded::default());
    })
    .await;
}

#[tokio::test]
async fn a_certificate_turned_down_as_the_command_ends_is_still_noted() {
    within_3_seconds(async {
        let server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named()]);
        let tunnel = proxy.tunnel(&server).await;
        let ended = proxy.keys.end_command().expect("the command was running");
        let client = Client::trusting(&server.certificate);
        let (opened, seen) = tokio::join!(client.encrypt(tunnel, NAME), ended.seen(&proxy.clock));
        assert!(opened.is_err());
        assert_eq!(seen.turned_down.len(), 1, "{seen:?}");
    })
    .await;
}

#[tokio::test]
async fn a_program_that_says_nothing_holds_the_end_of_its_command_up_for_half_a_second() {
    within_3_seconds(async {
        let server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named()]);
        let _silent = proxy.tunnel(&server).await;
        let ended = proxy.keys.end_command().expect("the command was running");
        let waiting = ended.seen(&proxy.clock);
        tokio::pin!(waiting);
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("the connection is still open"),
            () = tokio::task::yield_now() => {}
        }
        proxy.clock.advance(Duration::from_millis(500));
        assert_eq!(waiting.await, KeysEnded::default());
    })
    .await;
}

#[tokio::test]
async fn the_requests_of_a_command_are_counted_by_method_with_a_few_of_their_paths() {
    within_3_seconds(async {
        let server = Server::start().await;
        let proxy = Running::start(&server, &server.certificate).await;
        proxy.start_command(&[&server.named()]);
        let paths: Vec<String> = (0..22).map(|number| format!("/orders/{number}")).collect();
        let asked = paths.iter().map(|path| ("GET", path.as_str())).chain([
            ("GET", "/orders/0"),
            ("PURGE", "/a"),
            ("BREW", "/b"),
        ]);
        for (method, path) in asked {
            let tunnel = proxy.tunnel(&server).await;
            let mut client = Client::trusting(&proxy.authority)
                .encrypt(tunnel, NAME)
                .await
                .expect("the client trusts the certificate");
            let request = format!(
                "{method} {path}?since=made-up HTTP/1.1\r\nHost: {}\r\n\r\n",
                server.named()
            );
            let answer = exchange(&mut client, &request).await;
            assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
        }

        let noted = |method: &str, requests, paths: &[String]| KeyRequests {
            server: server.named(),
            method: method.to_owned(),
            requests,
            statuses: vec![200],
            paths: paths
                .iter()
                .map(|path| format!("{path}?since=made-up"))
                .collect(),
        };
        let rare = ["/a".to_owned(), "/b".to_owned()];
        let ended = proxy.keys.end_command().expect("the command was running");
        assert_eq!(
            ended.seen(&proxy.clock).await.requests,
            [noted("GET", 23, &paths[..20]), noted("other", 2, &rare)]
        );
    })
    .await;
}
