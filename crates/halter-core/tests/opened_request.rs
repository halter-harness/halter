//! A request on a connection that the proxy opened: which ones it refuses, and what the server gets
//! of the others.

use std::io;
use std::time::Duration;

use halter_core::held_key::{HeldKey, LoginHeader};
use halter_core::proxy::opened_request::{OpenedRequest, RequestRefusal};
use halter_core::request_target::{Target, connect_target};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
use tokio::task::JoinHandle;

const KEY: &str = "npm_aB3dE5fG7hJ9kLmN0pQ2rS4tU6vW";

fn server(authority: &str) -> Target {
    connect_target(authority).expect("the test server is valid")
}

fn held_key() -> HeldKey {
    let counting = |wanted: &mut [u8]| {
        wanted.fill(7);
        Ok(())
    };
    HeldKey::new("NPM_TOKEN", KEY, LoginHeader::AnyUsual, counting)
        .expect("the key can have a stand-in")
}

async fn within_3_seconds<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .expect("the work ended within 3 seconds")
}

async fn read_for(authority: &str, sent: &str) -> Result<OpenedRequest, RequestRefusal> {
    let mut client = sent.as_bytes();
    OpenedRequest::read(&mut client, &server(authority)).await
}

async fn refusal(sent: &str) -> RequestRefusal {
    let read = read_for("registry.example:443", sent).await;
    read.expect_err("the request is refused")
}

/// A request that was read and is being passed on, seen from its two ends.
struct PassedOn {
    client: DuplexStream,
    server: DuplexStream,
    passing: JoinHandle<io::Result<()>>,
}

impl PassedOn {
    /// Reads the request that `sent` starts with, with the made-up key filled in, and passes it on through
    /// buffers of `room` bytes.
    async fn start(sent: &str, room: usize) -> PassedOn {
        let (mut client, mut proxy_side) = duplex(sent.len().max(room));
        client
            .write_all(sent.as_bytes())
            .await
            .expect("the buffer takes the request");
        let request = OpenedRequest::read(&mut proxy_side, &server("registry.example:443"))
            .await
            .expect("the request may be passed on");
        let (server, to_server) = duplex(room);
        PassedOn {
            client,
            server,
            passing: tokio::spawn(async move {
                request
                    .pass_on(&mut proxy_side, to_server, &[held_key()], |_| {})
                    .await
            }),
        }
    }

    /// Reads what the server gets until `end` has come.
    async fn server_reads_until(&mut self, end: &str) -> String {
        let mut read = Vec::new();
        while !read.ends_with(end.as_bytes()) {
            read.push(self.server.read_u8().await.expect("the server gets more"));
        }
        String::from_utf8(read).expect("the request is text")
    }
}

/// What the server gets of `sent`, a whole request whose last bytes there are `end`.
async fn server_gets(sent: &str, end: &str) -> String {
    let mut passed = PassedOn::start(sent, 4096).await;
    let got = passed.server_reads_until(end).await;
    passed
        .server
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
        .await
        .expect("the proxy takes the answer");
    drop(passed.server);
    let mut answer = String::new();
    passed
        .client
        .read_to_string(&mut answer)
        .await
        .expect("the answer is text");
    assert_eq!(
        answer,
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
    );
    passed
        .passing
        .await
        .expect("no panic")
        .expect("the request was passed on whole");
    got
}

#[tokio::test]
async fn a_request_is_written_anew_with_the_key_in_its_login_header_only() {
    within_3_seconds(async {
        let stand_in = held_key().stand_in().to_owned();
        let sent = format!(
            "PUT /{stand_in}?q={stand_in} HTTP/1.1\r\n\
             host:   REGISTRY.example:443\r\n\
             authorization: Bearer {stand_in}\r\n\
             X-Made-Up:  {stand_in}\r\n\
             Proxy-Connection: keep-alive\r\n\
             Connection: keep-alive\r\n\
             TE: trailers\r\n\
             Accept-Encoding: gzip, br\r\n\
             Range: bytes=20-\r\n\
             Accept-Charset: utf-16\r\n\
             If-Range: made-up\r\n\
             content-length: {}\r\n\r\n{stand_in}",
            stand_in.len()
        );
        assert_eq!(
            server_gets(&sent, &format!("\r\n\r\n{stand_in}")).await,
            format!(
                "PUT /{stand_in}?q={stand_in} HTTP/1.1\r\n\
                 Host: registry.example\r\n\
                 authorization: Bearer {KEY}\r\n\
                 X-Made-Up: {stand_in}\r\n\
                 Accept-Encoding: identity\r\n\
                 Content-Length: {}\r\n\
                 Connection: close\r\n\r\n{stand_in}",
                stand_in.len()
            )
        );
    })
    .await;
}

#[tokio::test]
async fn a_body_in_chunks_is_sent_in_chunks_without_what_follows_it() {
    within_3_seconds(async {
        let got = server_gets(
            "POST /upload HTTP/1.1\r\nHost: registry.example\r\n\
             Transfer-Encoding: Chunked\r\n\r\n\
             5;made=up\r\nhello\r\n0\r\nX-Made: up\r\n\r\n\
             GET /second HTTP/1.1\r\nHost: registry.example\r\n\r\n",
            "0\r\n\r\n",
        )
        .await;
        assert_eq!(
            got,
            "POST /upload HTTP/1.1\r\nHost: registry.example\r\n\
             Accept-Encoding: identity\r\nTransfer-Encoding: chunked\r\n\
             Connection: close\r\n\r\n\
             5\r\nhello\r\n0\r\n\r\n"
        );
    })
    .await;
}

#[tokio::test]
async fn what_follows_a_request_does_not_reach_the_server() {
    within_3_seconds(async {
        let got = server_gets(
            "GET /first HTTP/1.1\r\nHost: registry.example\r\n\r\n\
             GET /second HTTP/1.1\r\nHost: registry.example\r\n\r\n",
            "\r\n\r\n",
        )
        .await;
        assert_eq!(
            got,
            "GET /first HTTP/1.1\r\nHost: registry.example\r\nAccept-Encoding: identity\r\n\
             Connection: close\r\n\r\n"
        );
    })
    .await;
}

#[tokio::test]
async fn a_server_on_another_port_is_named_with_it() {
    let sent = "GET / HTTP/1.1\r\nHost: registry.example:8443\r\n\r\n";
    assert!(read_for("registry.example:8443", sent).await.is_ok());
    for (authority, host) in [
        ("registry.example:8443", "registry.example"),
        ("registry.example:443", "registry.example:8443"),
    ] {
        let sent = format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n");
        let read = read_for(authority, &sent).await;
        assert_eq!(read.unwrap_err(), RequestRefusal::OtherHost, "{host}");
    }
}

#[tokio::test]
async fn a_request_for_another_host_is_refused() {
    for hosts in [
        "",
        "Host: evil.example\r\n",
        "Host: registry.example\r\nHost: evil.example\r\n",
        "Host: registry.example\r\nHost: registry.example\r\n",
        "Host: x@registry.example\r\n",
        "Host: \r\n",
    ] {
        let refused = refusal(&format!("GET / HTTP/1.1\r\n{hosts}\r\n")).await;
        assert_eq!(refused, RequestRefusal::OtherHost, "{hosts}");
    }
}

#[tokio::test]
async fn a_first_line_with_more_than_a_path_is_refused() {
    for target in ["https://registry.example/", "http://evil.example/", "*"] {
        let sent = format!("GET {target} HTTP/1.1\r\nHost: registry.example\r\n\r\n");
        assert_eq!(refusal(&sent).await, RequestRefusal::NotAPath, "{target}");
    }
}

#[tokio::test]
async fn a_method_that_repeats_the_request_or_opens_a_tunnel_is_refused() {
    for method in ["TRACE", "trace", "CONNECT"] {
        let sent = format!("{method} / HTTP/1.1\r\nHost: registry.example\r\n\r\n");
        assert_eq!(
            refusal(&sent).await,
            RequestRefusal::Method(method.to_owned())
        );
    }
}

#[tokio::test]
async fn a_length_that_can_be_read_in_two_ways_is_refused() {
    for lengths in [
        "Content-Length: 5\r\nContent-Length: 5\r\n",
        "Content-Length: 5\r\nContent-Length: 6\r\n",
        "Content-Length: 5\r\nTransfer-Encoding: chunked\r\n",
        "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n",
        "Transfer-Encoding: gzip, chunked\r\n",
        "Transfer-Encoding: identity\r\n",
        "Content-Length: 5, 5\r\n",
        "Content-Length: +5\r\n",
        "Content-Length: \r\n",
        "Content-Length: 99999999999999999999\r\n",
    ] {
        let sent = format!("POST / HTTP/1.1\r\nHost: registry.example\r\n{lengths}\r\nhello");
        assert_eq!(
            refusal(&sent).await,
            RequestRefusal::UnclearLength,
            "{lengths}"
        );
    }
}

#[tokio::test]
async fn a_request_to_go_on_in_another_protocol_is_refused() {
    let refused = refusal(
        "GET /exec HTTP/1.1\r\nHost: registry.example\r\n\
         Connection: Upgrade\r\nupgrade: websocket\r\n\r\n",
    )
    .await;
    assert_eq!(refused, RequestRefusal::Upgrade);
}

#[tokio::test]
async fn first_lines_that_are_not_plain_http_1_1_are_refused() {
    for sent in [
        "GET / HTTP/1.1\nHost: registry.example\r\n\r\n",
        "GET / HTTP/1.1\r\nHost: registry.example\n\r\n",
        "GET / HTTP/1.1\r\nHost: registry.example\r\n\n",
    ] {
        assert_eq!(refusal(sent).await, RequestRefusal::BareLineFeed, "{sent}");
    }
    let old = "GET / HTTP/1.0\r\nHost: registry.example\r\n\r\n";
    assert_eq!(refusal(old).await, RequestRefusal::OtherVersion);
    let folded = "GET / HTTP/1.1\r\nHost: registry.example\r\nX-Made: a\r\n up\r\n\r\n";
    assert!(matches!(
        refusal(folded).await,
        RequestRefusal::Unreadable(_)
    ));
}

#[tokio::test]
async fn a_client_that_waits_for_a_go_ahead_gets_it_and_the_server_never_sees_it() {
    within_3_seconds(async {
        let mut passed = PassedOn::start(
            "PUT /big HTTP/1.1\r\nHost: registry.example\r\n\
             Content-Length: 5\r\nExpect: 100-continue\r\n\r\n",
            4096,
        )
        .await;
        let go_ahead = b"HTTP/1.1 100 Continue\r\n\r\n";
        let mut answer = vec![0; go_ahead.len()];
        passed.client.read_exact(&mut answer).await.unwrap();
        assert_eq!(answer, go_ahead);
        passed.client.write_all(b"hello").await.unwrap();
        let got = passed.server_reads_until("\r\n\r\nhello").await;
        assert!(!got.to_ascii_lowercase().contains("expect"), "{got}");
    })
    .await;
}

#[tokio::test]
async fn a_server_gets_the_rest_of_a_body_that_it_has_answered() {
    within_3_seconds(async {
        let mut passed = PassedOn::start(
            "PUT /big HTTP/1.1\r\nHost: registry.example\r\nContent-Length: 10\r\n\r\nhello",
            4096,
        )
        .await;
        passed.server_reads_until("hello").await;
        passed
            .server
            .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
        let mut answer = String::new();
        passed.client.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 202 "), "{answer}");
        passed.client.write_all(b"world").await.unwrap();
        passed.server_reads_until("world").await;
        passed.passing.await.unwrap().unwrap();
    })
    .await;
}

#[tokio::test]
async fn an_answer_arrives_before_the_body_has_been_sent_whole() {
    within_3_seconds(async {
        let mut passed = PassedOn::start(
            "PUT /big HTTP/1.1\r\nHost: registry.example\r\nContent-Length: 100000\r\n\r\nhello",
            16,
        )
        .await;
        passed.server_reads_until("hello").await;
        passed
            .server
            .write_all(b"HTTP/1.1 413 Too large\r\n\r\n")
            .await
            .unwrap();
        drop(passed.server);
        let mut answer = String::new();
        passed.client.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 413 Too large\r\n"), "{answer}");
        passed.passing.await.unwrap().unwrap();
    })
    .await;
}

#[tokio::test]
async fn an_answer_arrives_from_a_server_that_reads_no_more_of_the_body() {
    within_3_seconds(async {
        let mut passed = PassedOn::start(
            "PUT /big HTTP/1.1\r\nHost: registry.example\r\nContent-Length: 100000\r\n\r\n",
            64,
        )
        .await;
        passed.server_reads_until("\r\n\r\n").await;
        let (reading, mut writing) = tokio::io::split(passed.server);
        let (mut from_proxy, mut to_proxy) = tokio::io::split(passed.client);
        // More than the buffers hold, so sending is under way when the answer comes.
        let sending = tokio::spawn(async move { to_proxy.write_all(&[b'x'; 1000]).await });
        writing
            .write_all(b"HTTP/1.1 413 Too large\r\n\r\n")
            .await
            .unwrap();
        writing.shutdown().await.unwrap();
        let mut answer = String::new();
        from_proxy.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 413 Too large\r\n"), "{answer}");
        drop((reading, writing));
        sending.abort();
    })
    .await;
}

#[tokio::test]
async fn a_body_that_the_client_breaks_off_ends_the_request() {
    within_3_seconds(async {
        let mut passed = PassedOn::start(
            "PUT /big HTTP/1.1\r\nHost: registry.example\r\nContent-Length: 10\r\n\r\nhello",
            4096,
        )
        .await;
        drop(passed.client);
        let failed = passed.passing.await.unwrap().unwrap_err();
        assert_eq!(failed.kind(), io::ErrorKind::UnexpectedEof);
        let mut got = String::new();
        passed.server.read_to_string(&mut got).await.unwrap();
        assert!(got.ends_with("hello"), "{got}");
    })
    .await;
}

#[tokio::test]
async fn a_client_that_leaves_before_the_answer_ends_the_request() {
    within_3_seconds(async {
        let mut passed = PassedOn::start(
            "GET /events HTTP/1.1\r\nHost: registry.example\r\n\r\nmore",
            4096,
        )
        .await;
        passed.server_reads_until("\r\n\r\n").await;
        drop(passed.client);
        let failed = passed.passing.await.unwrap().unwrap_err();
        assert_eq!(failed.kind(), io::ErrorKind::ConnectionAborted);
        // The server's connection has ended too, with nothing more in it.
        let mut more = String::new();
        passed.server.read_to_string(&mut more).await.unwrap();
        assert_eq!(more, "");
    })
    .await;
}

#[tokio::test]
async fn debug_output_shows_no_path_and_no_header() {
    let sent = "GET /made-up-path HTTP/1.1\r\nHost: registry.example\r\nX-Made: up\r\n\r\n";
    let request = read_for("registry.example:443", sent).await.unwrap();
    let shown = format!("{request:?}");
    assert!(shown.contains("registry.example"), "{shown}");
    assert!(!shown.contains("made-up-path"), "{shown}");
    assert!(!shown.contains("X-Made"), "{shown}");
}
