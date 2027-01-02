//! What a client gets of a server's answer after a key was filled in: everything but the key.

use std::io;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use halter_core::held_key::{HeldKey, LoginHeader};
use halter_core::proxy::opened_request::OpenedRequest;
use halter_core::request_target::connect_target;
use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

const KEY: &str = "npm_aB3dE5fG7hJ9kLmN0pQ2rS4tU6vW/x+y";

fn held_key() -> HeldKey {
    let sevens = |wanted: &mut [u8]| {
        wanted.fill(7);
        Ok(())
    };
    HeldKey::new("NPM_TOKEN", KEY, LoginHeader::AnyUsual, sevens)
        .expect("the key can have a stand-in")
}

fn stand_in() -> String {
    held_key().stand_in().to_owned()
}

/// What a client that asked with `method` gets when the server sends `answer` in pieces of `size`
/// bytes and then closes, with how passing it on ended.
async fn answer_in_pieces(method: &str, answer: &str, size: usize) -> (String, io::Result<()>) {
    let (got, ended, _) = exchanged(method, answer, size).await;
    (got, ended)
}

/// As [`answer_in_pieces`], with the status code that was told of the answer.
async fn exchanged(
    method: &str,
    answer: &str,
    size: usize,
) -> (String, io::Result<()>, Option<u16>) {
    let work = async {
        let (mut client, mut proxy_side) = duplex(1 << 20);
        let request = format!("{method} / HTTP/1.1\r\nHost: registry.example\r\n\r\n");
        client
            .write_all(request.as_bytes())
            .await
            .expect("the buffer takes the request");
        let target = connect_target("registry.example:443").expect("the server is valid");
        let request = OpenedRequest::read(&mut proxy_side, &target)
            .await
            .expect("the request may be passed on");
        // The buffer holds one piece, so the proxy gets no two at once.
        let (mut server, to_server) = duplex(size);
        let passing = tokio::spawn(async move {
            let mut told = None;
            let ended = request
                .pass_on(&mut proxy_side, to_server, &[held_key()], |status| {
                    told = Some(status);
                })
                .await;
            (ended, told)
        });
        for piece in answer.as_bytes().chunks(size) {
            // The proxy closes early when it refuses the answer.
            if server.write_all(piece).await.is_err() {
                break;
            }
        }
        drop(server);
        let mut got = String::new();
        client
            .read_to_string(&mut got)
            .await
            .expect("the answer is text");
        let (ended, told) = passing.await.expect("no panic");
        (got, ended, told)
    };
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .expect("the work ended within 3 seconds")
}

/// What a client that asked with `GET` gets of `answer`, which must be passed on whole.
async fn passed_on(answer: &str) -> String {
    let (got, ended) = answer_in_pieces("GET", answer, 4096).await;
    ended.expect("the answer is passed on whole");
    got
}

/// Why `answer` is not passed on, in the proxy's words.
async fn refusal_of(answer: &str) -> String {
    let got = passed_on(answer).await;
    assert!(got.starts_with("HTTP/1.1 502 Bad Gateway\r\n"), "{got}");
    assert!(!got.contains(KEY), "{got}");
    let (_, why) = got.split_once("\r\n\r\n").expect("the answer has a body");
    why.to_owned()
}

/// Every way in which a server that repeats what it was sent may write `key`.
fn repeated(key: &str) -> String {
    let login = STANDARD.encode(format!("x-access-token:{key}"));
    format!(
        "{key} \"{}\" ?token={} Basic {login} ?login={}",
        key.replace('/', "\\/"),
        key.replace('/', "%2F").replace('+', "%2B"),
        login.replace('=', "%3D"),
    )
}

#[tokio::test]
async fn a_key_in_the_first_lines_and_the_body_becomes_its_stand_in() {
    let answer = |key: &str| {
        let body = repeated(key);
        format!(
            "HTTP/1.1 200 Hello {key}\r\nX-Echo: {body}\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    };
    assert_eq!(passed_on(&answer(KEY)).await, answer(&stand_in()));
}

#[tokio::test]
async fn a_key_cut_by_the_pieces_of_an_answer_is_found() {
    for cut in 1..KEY.len() {
        let (start, end) = KEY.split_at(cut);
        let answer = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
             {:x}\r\n<{start}\r\n{:x};made=up\r\n{end}>\r\n0\r\nX-Key: {KEY}\r\n\r\n",
            start.len() + 1,
            end.len() + 1
        );
        for size in [1, 7, 4096] {
            let (got, ended) = answer_in_pieces("GET", &answer, size).await;
            ended.unwrap();
            let (head, body) = got.split_once("\r\n\r\n").unwrap();
            assert_eq!(
                head,
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close"
            );
            assert_eq!(joined(body), format!("<{}>", stand_in()), "{cut} {size}");
        }
    }
}

/// The body that `chunks` make, which must end with an empty chunk and nothing after it.
fn joined(mut chunks: &str) -> String {
    let mut body = String::new();
    loop {
        let (size, rest) = chunks.split_once("\r\n").expect("a chunk has a size");
        let size = usize::from_str_radix(size, 16).expect("the size is a number");
        if size == 0 {
            assert_eq!(rest, "\r\n");
            return body;
        }
        body.push_str(&rest[..size]);
        chunks = rest[size..].strip_prefix("\r\n").expect("a chunk ends");
    }
}

#[tokio::test]
async fn a_body_that_ends_with_the_connection_is_cleaned() {
    let got = passed_on(&format!("HTTP/1.0 200 OK\r\n\r\n<{KEY}> npm_aB3")).await;
    assert_eq!(
        got,
        format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n<{}> npm_aB3",
            stand_in()
        )
    );
}

#[tokio::test]
async fn an_answer_in_a_charset_that_holds_ascii_is_passed_on() {
    for kind in [
        "application/json",
        "text/html; charset=UTF-8",
        "text/plain; format=flowed; charset=\"iso-8859-1\"",
        "text/html;charset=windows-1252",
        "application/gzip; charset=binary",
    ] {
        let first = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n");
        let got = passed_on(&format!("{first}Content-Length: 2\r\n\r\nok")).await;
        assert!(got.starts_with(&first), "{got}");
        assert!(got.ends_with("\r\n\r\nok"), "{got}");
    }
}

#[tokio::test]
async fn an_answer_that_only_announces_another_is_left_out() {
    let got = passed_on(&format!(
        "HTTP/1.1 103 Early Hints\r\nLink: <{KEY}>\r\n\r\n\
         HTTP/1.1 100 Continue\r\n\r\n\
         HTTP/1.1 201 Made\r\nContent-Length: 2\r\n\r\nok"
    ))
    .await;
    assert_eq!(
        got,
        "HTTP/1.1 201 Made\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
    );
}

#[tokio::test]
async fn an_answer_without_a_body_keeps_the_length_it_names() {
    for (method, status) in [("HEAD", "200 OK"), ("GET", "304 Not Modified")] {
        let answer = format!(
            "HTTP/1.1 {status}\r\nContent-Encoding: gzip\r\nContent-Length: 500\r\n\r\nmore"
        );
        let (got, ended) = answer_in_pieces(method, &answer, 4096).await;
        ended.unwrap();
        assert_eq!(
            got,
            format!(
                "HTTP/1.1 {status}\r\nContent-Encoding: gzip\r\nContent-Length: 500\r\n\
                 Connection: close\r\n\r\n"
            )
        );
    }
    let none = passed_on("HTTP/1.1 204 No Content\r\n\r\n").await;
    assert_eq!(none, "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
}

#[tokio::test]
async fn headers_about_the_servers_connection_or_parts_of_a_file_are_left_out() {
    let got = passed_on(
        "HTTP/1.1 200 OK\r\nKeep-Alive: timeout=5\r\nconnection: keep-alive\r\n\
         Upgrade: h2c\r\nTrailer: X-Made\r\nAccept-Ranges: bytes\r\nContent-Encoding: Identity\r\n\
         Content-Length: 2\r\ncontent-length: 2\r\nX-Made: up\r\n\r\nok",
    )
    .await;
    assert_eq!(
        got,
        "HTTP/1.1 200 OK\r\nContent-Encoding: Identity\r\nX-Made: up\r\n\
         Content-Length: 2\r\nConnection: close\r\n\r\nok"
    );
}

#[tokio::test]
async fn an_answer_that_cannot_be_checked_for_the_key_is_refused_with_the_reason() {
    for (answer, reason) in [
        ("200 OK\r\nContent-Encoding: gzip\r\n", "compressed"),
        (
            "200 OK\r\nContent-Encoding: identity\r\nContent-Encoding: br\r\n",
            "compressed",
        ),
        (
            "200 OK\r\nContent-Type: application/json; charset=\"UTF-16\"\r\n",
            "charset",
        ),
        (
            "200 OK\r\nContent-Type: text/html; a=b; Charset = ibm037\r\n",
            "charset",
        ),
        (
            "206 Partial Content\r\nContent-Length: 2\r\n",
            "part of a file",
        ),
        (
            "101 Switching Protocols\r\nUpgrade: websocket\r\n",
            "another protocol",
        ),
        (
            "200 OK\r\nTransfer-Encoding: gzip, chunked\r\n",
            "its length",
        ),
        (
            "200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n",
            "its length",
        ),
        (
            "200 OK\r\nContent-Length: 2\r\nContent-Length: 3\r\n",
            "its length",
        ),
        ("200 OK\r\nContent-Length: +2\r\n", "its length"),
        ("200 OK\r\nContent-Length: \r\n", "its length"),
    ] {
        let why = refusal_of(&format!("HTTP/1.1 {answer}\r\nok")).await;
        assert!(why.contains(reason), "{answer}: {why}");
    }
    assert!(
        refusal_of("made-up nonsense\r\n\r\n")
            .await
            .contains("not HTTP")
    );
    for cut_off in ["", "HTTP/1.1 200 OK\r\nX-Made: up"] {
        let why = refusal_of(cut_off).await;
        assert!(why.contains("ended the connection"), "{why}");
    }
}

#[tokio::test]
async fn first_lines_that_never_end_are_refused_past_the_limits() {
    let line = |length| format!("HTTP/1.1 200 OK\r\nX-Long: {}", "a".repeat(length));
    // No piece of 1000 bytes ends exactly at the limit.
    for size in [1000, 4096] {
        let (got, _) = answer_in_pieces("GET", &line(80 * 1024), size).await;
        assert!(got.contains("not HTTP"), "{got}");
    }
    let long = passed_on(&format!("{}\r\n\r\nok", line(60 * 1024))).await;
    assert!(long.ends_with("\r\n\r\nok"));

    let lines = |count| format!("HTTP/1.1 200 OK\r\n{}\r\nok", "X: y\r\n".repeat(count));
    assert!(refusal_of(&lines(257)).await.contains("not HTTP"));
    assert!(passed_on(&lines(256)).await.ends_with("\r\n\r\nok"));
}

#[tokio::test]
async fn an_answer_that_breaks_off_does_not_end_as_a_whole_one() {
    for answer in [
        "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nnpm_a",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nnpm_a\r\n",
    ] {
        let (got, ended) = answer_in_pieces("GET", answer, 4096).await;
        assert_eq!(ended.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert!(!got.ends_with("0\r\n\r\n"), "{got}");
        // It could be the start of a key.
        assert!(!got.contains("npm_a"), "{got}");
    }
}

#[tokio::test]
async fn the_status_of_an_answer_is_told_also_when_it_is_not_passed_on() {
    for (answer, status) in [
        (
            "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            Some(404),
        ),
        (
            "HTTP/1.1 201 Created\r\nContent-Encoding: gzip\r\nContent-Length: 1\r\n\r\nx",
            Some(201),
        ),
        (
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: made-up\r\n\r\n",
            Some(101),
        ),
        ("no answer at all\r\n\r\n", None),
        ("", None),
    ] {
        let (_, _, told) = exchanged("POST", answer, 4096).await;
        assert_eq!(told, status, "{answer}");
    }
}
