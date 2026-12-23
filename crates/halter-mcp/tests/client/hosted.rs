//! Tests of the client against a server it reaches at an address.

use std::collections::BTreeMap;
use std::time::Duration;

use halter_core::added_tool::{CallEnding, RunTool};
use halter_core::clock::ManualClock;
use halter_core::pins::PinnedTool;
use halter_mcp::{CallEnd, Client, Fault, HostedServer, Opening, ServerError, ServerLife};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use crate::https_front::{Answers, Front, SESSION, json_response};
use crate::server::Speaks;
use crate::{call, text, until_seen};

const KEY: &str = "made-up-key-4711";

fn at(url: &str) -> HostedServer {
    HostedServer::new(url, Some(KEY), &[]).expect("the address and the key are fine")
}

async fn open(front: &Front) -> Client {
    let client = Client::open_hosted(&at(&front.url()), None).await;
    client.expect("the server opens")
}

fn status(line: &str) -> String {
    format!("HTTP/1.1 {line}\r\nconnection: close\r\ncontent-length: 0\r\n\r\n")
}

#[tokio::test]
async fn a_hosted_server_of_each_version_answers_with_its_key_in_every_request() {
    for speaks in [Speaks::New, Speaks::Old] {
        for answers in [Answers::Json, Answers::Events] {
            let front = Front::at(0, speaks, answers, echo()).await;
            let client = open(&front).await;

            let tools = client.tools().await.expect("a list of tools");
            assert_eq!(tools[0].name, "echo");
            let answer = call(&client, "echo", json!({ "id": 7 })).await;

            assert_eq!(
                answer,
                text(r#"{"id":7}"#, false),
                "{speaks:?}, {answers:?}"
            );
            assert_eq!(front.seen.calls(), ["echo"]);
            let heads = front.heads();
            let with_key = |head: &&String| head.contains(&format!("authorization: bearer {KEY}"));
            assert_eq!(heads.iter().filter(with_key).count(), heads.len());
        }
    }
}

#[tokio::test]
async fn a_server_of_the_new_version_is_told_the_version_and_the_tool_in_headers() {
    let front = Front::new(Speaks::New, Answers::Json).await;
    let client = open(&front).await;

    call(&client, "echo", json!({})).await;

    let heads = front.heads();
    let head = heads.last().expect("a request");
    for header in [
        "mcp-protocol-version: 2026-07-28",
        "mcp-method: tools/call",
        "mcp-name: echo",
    ] {
        assert!(head.contains(header), "{header} is not in {head}");
    }
    assert_eq!(client.opening(), Opening::Discover);
}

#[tokio::test]
async fn a_server_that_opened_a_session_gets_its_name_and_is_told_the_end() {
    let front = Front::new(Speaks::Old, Answers::Json).await;
    let client = open(&front).await;
    call(&client, "echo", json!({})).await;
    let named = format!("mcp-session-id: {SESSION}");
    let in_session = |head: &String| head.contains(&named);
    assert!(in_session(front.heads().last().expect("a request")));

    drop(client);

    while !front.heads().iter().any(|head| head.starts_with("delete")) {
        tokio::task::yield_now().await;
    }
    assert!(in_session(front.heads().last().expect("a request")));
}

#[tokio::test]
async fn a_forgotten_session_is_opened_again_and_the_call_is_made_once() {
    let front = Front::new(Speaks::Old, Answers::Json).await;
    let client = open(&front).await;
    front.instead("tools/call", status("404 Not Found"));

    let answer = call(&client, "echo", json!({})).await;

    assert_eq!(answer, text("{}", false));
    assert_eq!(front.seen.calls(), ["echo"]);
    let opened = front.seen.methods();
    let opened = opened.iter().filter(|method| *method == "initialize");
    assert_eq!(opened.count(), 2);
}

#[tokio::test]
async fn a_status_that_is_no_success_is_an_answer_and_the_server_stays_open() {
    let elsewhere = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = elsewhere.local_addr().expect("an address");
    let moved = format!(
        "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://{address}/\r\nconnection: close\r\n\r\n"
    );
    let front = Front::new(Speaks::New, Answers::Json).await;
    let client = open(&front).await;
    for (response, told) in [
        (
            status("401 Unauthorized"),
            "HTTP status 401 Unauthorized, so the server's key is missing or not accepted",
        ),
        (
            status("429 Too Many Requests"),
            "HTTP status 429 Too Many Requests, so the server takes no more requests for now",
        ),
        (
            json_response("503 Service Unavailable", "", "{}"),
            "HTTP status 503 Service Unavailable, so the server failed, and it may have done \
             part of what it was asked",
        ),
        (
            moved,
            "HTTP status 307 Temporary Redirect, so the server points to another address, \
             which Halter doesn't follow",
        ),
        (status("404 Not Found"), "HTTP status 404 Not Found"),
        (
            "HTTP/1.1 502 Bad Gateway\r\ncontent-type: application/json\r\ncontent-length: 9\r\n\r\n{"
                .to_owned(),
            "HTTP status 502 Bad Gateway, so the server failed, and it may have done part of \
             what it was asked",
        ),
        (
            json_response(
                "400 Bad Request",
                "",
                r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"No such tool"}}"#,
            ),
            "No such tool",
        ),
    ] {
        front.instead("tools/call", response);
        let answer = call(&client, "echo", json!({})).await;
        assert_eq!(answer, text(told, true));
    }
    let odd_number =
        r#"{"jsonrpc":"2.0","id":"x","result":{"resultType":"complete","content":[]}}"#;
    front.instead("tools/call", json_response("200 OK", "", odd_number));
    let answer = call(&client, "echo", json!({})).await;
    assert!(matches!(answer, CallEnd::Answered(_)), "{answer:?}");
    assert_eq!(call(&client, "echo", json!({})).await, text("{}", false));
    let followed = tokio::time::timeout(Duration::ZERO, elsewhere.accept()).await;
    assert!(followed.is_err(), "nothing was sent to the other address");
}

#[tokio::test]
async fn an_answer_that_never_comes_leaves_the_call_unanswered() {
    let too_long = json_response("200 OK", "", &" ".repeat(16 * 1024 * 1024 + 1));
    let page = "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 2\r\n\r\nhi";
    let notice = r#"{"jsonrpc":"2.0","method":"notifications/progress","params":{}}"#;
    let notice = json_response("200 OK", "", notice);
    let events = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n";
    let torn = format!("{events}content-length: 9\r\n\r\ndata: {{}}");
    let ended = format!("{events}content-length: 14\r\n\r\nid: 4\ndata: \n\n");
    let garbage = format!("{events}\r\ndata: ready\n\n");
    for (response, fault) in [
        (String::new(), Fault::Closed),
        (torn, Fault::Closed),
        (ended, Fault::Closed),
        (too_long, Fault::MessageTooLong),
        (page.to_owned(), Fault::NotTheProtocol),
        (notice, Fault::NotTheProtocol),
        (garbage, Fault::NotTheProtocol),
    ] {
        let front = Front::new(Speaks::New, Answers::Json).await;
        let client = open(&front).await;
        let start: String = response.chars().take(60).collect();
        front.instead("tools/call", response);

        let end = call(&client, "echo", json!({})).await;

        assert_eq!(end, CallEnd::Unanswered(fault), "{start:?}");
        let next = call(&client, "echo", json!({})).await;
        assert_eq!(next, CallEnd::NeverSent(fault), "{start:?}");
        let sent = front.heads();
        let calls = sent.iter().filter(|head| head.contains("mcp-name: echo"));
        assert_eq!(calls.count(), 1, "no call is sent twice");
    }
}

#[tokio::test]
async fn events_have_a_limit_and_so_do_the_requests_in_them() {
    for (tool, fault) in [
        ("print_too_much", Fault::MessageTooLong),
        ("only_ask", Fault::TooManyRequests),
        ("die", Fault::Closed),
    ] {
        let front = Front::new(Speaks::Old, Answers::Events).await;
        let client = open(&front).await;
        assert_eq!(
            call(&client, tool, json!({})).await,
            CallEnd::Unanswered(fault)
        );
    }
}

#[tokio::test]
async fn a_request_in_the_events_is_answered() {
    let front = Front::new(Speaks::Old, Answers::Events).await;
    let client = open(&front).await;
    assert_eq!(
        call(&client, "ask", json!({})).await,
        text("got -32602", true)
    );
    let often = call(&client, "ask_often", json!({})).await;
    assert!(matches!(often, CallEnd::Answered(_)), "{often:?}");
}

#[tokio::test]
async fn a_dropped_call_is_cancelled_at_a_hosted_server_too() {
    for answers in [Answers::Json, Answers::Events] {
        let front = Front::new(Speaks::Old, answers).await;
        let client = open(&front).await;
        tokio::select! {
            end = call(&client, "never_answer", json!({})) => panic!("{end:?}"),
            () = until_seen(&front.seen, "tools/call") => {}
        }
        until_seen(&front.seen, "notifications/cancelled").await;
        assert!(client.answers().await);
    }
}

#[tokio::test]
async fn a_server_that_refuses_the_key_or_cannot_be_reached_says_why_it_does_not_open() {
    for known in [None, Some(Opening::Discover), Some(Opening::Initialize)] {
        let front = Front::new(Speaks::Neither, Answers::Json).await;
        for method in ["server/discover", "initialize"] {
            front.instead(method, status("403 Forbidden"));
        }
        let error = Client::open_hosted(&at(&front.url()), known).await;
        assert_eq!(
            error.expect_err("the key is refused").to_string(),
            "the server refused: HTTP status 403 Forbidden, so the server's key is missing or \
             not accepted"
        );

        let url = front.url();
        drop(front);
        tokio::task::yield_now().await;
        let error = Client::open_hosted(&at(&url), known).await;
        assert_eq!(
            error.expect_err("nothing is there"),
            ServerError::Fault(Fault::Unreachable)
        );
    }
}

#[tokio::test]
async fn a_server_without_a_certificate_never_gets_the_key() {
    let front = Front::new(Speaks::New, Answers::Json).await;
    let server = at(&format!("https://localhost:{}/mcp", front.port));

    let error = Client::open_hosted(&server, None).await;

    assert_eq!(
        error.expect_err("it has no certificate"),
        ServerError::Fault(Fault::Unreachable)
    );
    assert!(front.heads().is_empty());
}

#[tokio::test]
async fn a_name_that_leads_to_a_refused_address_is_never_connected_to() {
    let front = Front::new(Speaks::New, Answers::Json).await;
    let url = format!("https://localhost:{}/mcp", front.port);
    let refused = ["127.0.0.1".to_owned(), "[::1]".to_owned()];
    let server = HostedServer::new(&url, None, &refused).expect("the name is not refused");

    let error = Client::open_hosted(&server, None).await;

    assert_eq!(
        error.expect_err("the address is refused"),
        ServerError::Fault(Fault::AddressRefused)
    );
}

#[test]
fn an_address_or_a_key_that_is_not_safe_to_use_is_refused() {
    let refused = |url: &str, key: &str, hosts: &[&str]| {
        let hosts: Vec<String> = hosts.iter().map(|&host| host.to_owned()).collect();
        let server = HostedServer::new(url, Some(key), &hosts);
        server.expect_err("it is refused").to_string()
    };
    let address = "its address must start with https:// and name a host";
    for url in [
        "http://mcp.example.com/",
        "http://localhost/",
        "ftp://127.0.0.1/",
        "mcp.example.com",
    ] {
        assert_eq!(refused(url, KEY, &[]), address, "{url}");
    }
    let url = "https://mcp.example.com/";
    assert_eq!(
        refused(url, "one\ntwo", &[]),
        "its key holds a character that can't be sent, such as a line break"
    );
    assert_eq!(
        refused(url, KEY, &["*.example.com"]),
        "refused_hosts in the policy file refuses mcp.example.com"
    );
    assert_eq!(
        refused("https://192.0.2.7/", KEY, &["192.0.2.7"]),
        "refused_hosts in the policy file refuses 192.0.2.7"
    );
}

#[test]
fn debug_output_of_a_hosted_server_hides_the_key() {
    let shown = format!("{:?}", at("https://mcp.example.com/"));
    assert!(shown.contains("mcp.example.com"), "{shown}");
    assert!(!shown.contains(KEY), "{shown}");
}

fn echo() -> Value {
    json!([{ "name": "echo", "description": "", "inputSchema": {} }])
}

#[tokio::test]
async fn a_hosted_server_that_was_out_of_reach_is_used_once_it_is_back() {
    let front = Front::at(0, Speaks::Old, Answers::Json, echo()).await;
    let port = front.port;
    let approved = PinnedTool {
        description: String::new(),
        input_schema: json!({}),
    };
    let life = ServerLife::new(
        "tracker".to_owned(),
        BTreeMap::from([("echo".to_owned(), approved)]),
        Opening::Initialize,
        Box::new(at(&front.url())),
        ManualClock::new("2027-01-10T09:00:00Z".parse().expect("a time")),
    );
    let call = async || {
        let never = Box::pin(std::future::pending());
        let input = json!({});
        let limit = Duration::from_secs(60);
        life.run("tracker__echo", &input, limit, never).await.ending
    };
    let answered = CallEnding::Answered {
        text: "The MCP server tracker answered:\n{}".to_owned(),
        is_error: false,
    };
    assert_eq!(call().await, answered);

    drop(front);
    for _ in 0..4 {
        let CallEnding::NotSent { why } = call().await else {
            panic!("the server is gone");
        };
        assert!(
            why.ends_with(
                "the server could not be reached, or its certificate was not accepted. The call \
                 was never sent."
            ),
            "{why}"
        );
    }

    let _back = Front::at(port, Speaks::Old, Answers::Json, echo()).await;
    assert_eq!(call().await, answered);
    life.end().await;
}
