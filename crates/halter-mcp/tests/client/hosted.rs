//! Tests of the client against a server it reaches at an address.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use halter_core::added_tool::{CallEnding, RunTool, ToolAnswer};
use halter_core::clock::ManualClock;
use halter_core::pins::Opening;
use halter_core::pins::PinnedTool;
use halter_mcp::{
    CallEnd, Client, Fault, HostedServer, ReuseServer, ServerError, ServerLife, StartServer,
    StartedServer, StartingServer,
};
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use crate::https_front::{Answers, Front, SESSION, json_response, read_request};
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
async fn a_call_to_a_forgotten_session_was_never_made() {
    let front = Front::new(Speaks::Old, Answers::Json).await;
    let client = open(&front).await;
    front.instead("tools/call", status("404 Not Found"));

    let end = call(&client, "echo", json!({})).await;

    assert_eq!(end, CallEnd::NeverSent(Fault::SessionForgotten));
    assert_eq!(front.seen.calls(), Vec::<String>::new());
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
    // The second is as long as an answer may be, to the byte.
    let mut longest = " ".repeat(16 * 1024 * 1024 - odd_number.len());
    longest.push_str(odd_number);
    for body in [odd_number, &longest] {
        front.instead("tools/call", json_response("200 OK", "", body));
        let answer = call(&client, "echo", json!({})).await;
        assert!(matches!(answer, CallEnd::Answered(_)), "{answer:?}");
    }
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

/// A response of events, which breaks off after `events`.
fn torn_events(events: &str) -> String {
    let length = events.len() + 1;
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {length}\r\n\r\n{events}"
    )
}

#[tokio::test]
async fn events_that_hold_no_message_are_passed_over_and_the_answer_is_the_end() {
    let front = Front::new(Speaks::New, Answers::Json).await;
    let client = open(&front).await;
    let events = "event: ping\ndata: still here\n\n: a comment\n\ndata: \n\n\
                  data: {\"jsonrpc\":\"2.0\",\"id\":null,\
                  \"error\":{\"code\":-32600,\"message\":\"No such tool\"}}\n\n";
    front.instead("tools/call", torn_events(events));

    let answer = call(&client, "echo", json!({})).await;

    assert_eq!(answer, text("No such tool", true));
    // What the library reads after the answer has broken off by now.
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert_eq!(call(&client, "echo", json!({})).await, text("{}", false));
}

#[tokio::test]
async fn a_server_that_says_nothing_to_the_first_question_is_opened_in_the_old_way() {
    let front = Front::new(Speaks::OldAndSilent, Answers::Json).await;
    let server = at(&front.url());
    let mut opening = std::pin::pin!(Client::open_hosted(&server, None));
    tokio::select! {
        _ = &mut opening => panic!("the server said nothing yet"),
        () = until_seen(&front.seen, "server/discover") => {}
    }
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(9)).await;
    tokio::time::resume();

    let client = opening.await.expect("the server opens");

    assert_eq!(client.opening(), Opening::Initialize);
    assert_eq!(call(&client, "echo", json!({})).await, text("{}", false));
}

#[tokio::test]
async fn an_opening_that_is_given_up_leaves_no_request_behind() {
    for known in [None, Some(Opening::Initialize)] {
        let front = Front::new(Speaks::Mute, Answers::Events).await;
        let server = at(&front.url());
        let first = known.map_or("server/discover", |_| "initialize");
        tokio::select! {
            _ = Client::open_hosted(&server, known) => panic!("the server says nothing"),
            () = until_seen(&front.seen, first) => {}
        }
        front.until_nobody_waits().await;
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
    let address = "its address must start with https:// and name a host, and no user or password";
    for url in [
        "https://kim:made-up@mcp.example.com/",
        "https://kim@mcp.example.com/",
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
    for host in ["192.0.2.7", "[::ffff:c000:207]"] {
        assert_eq!(
            refused(&format!("https://{host}/"), KEY, &["192.0.2.7"]),
            format!("refused_hosts in the policy file refuses {host}")
        );
    }
    for host in ["169.254.169.254", "[fe80::1]", "[::ffff:169.254.169.254]"] {
        let why = refused(&format!("https://{host}/"), KEY, &[]);
        assert!(
            why.ends_with("a link-local or cloud metadata address"),
            "{why}"
        );
    }
}

#[test]
fn debug_output_of_a_hosted_server_hides_the_key() {
    let shown = format!("{:?}", at("https://mcp.example.com/mcp?token=made-up"));
    assert!(shown.contains("https://mcp.example.com"), "{shown}");
    assert!(
        !shown.contains(KEY) && !shown.contains("made-up"),
        "{shown}"
    );
}

fn echo() -> Value {
    json!([{ "name": "echo", "description": "", "inputSchema": {} }])
}

/// A session's side of the hosted server behind `front`, which the user approved for `echo` and
/// `hang`.
struct Life {
    server: ServerLife<ManualClock>,
    clock: ManualClock,
}

impl Life {
    fn new(front: &Front) -> Life {
        Life::started_by(Box::new(at(&front.url())))
    }

    fn started_by(starter: Box<dyn StartServer>) -> Life {
        let approved = PinnedTool {
            description: String::new(),
            input_schema: json!({}),
        };
        let tools = ["echo", "hang"].map(|name| (name.to_owned(), approved.clone()));
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().expect("a time"));
        let server = ServerLife::new(
            "tracker".to_owned(),
            BTreeMap::from(tools),
            Some(Opening::Initialize),
            starter,
            clock.clone(),
        );
        Life { server, clock }
    }

    async fn run(&self, tool: &str) -> ToolAnswer {
        let never = Box::pin(std::future::pending());
        let name = format!("tracker__{tool}");
        let limit = Duration::from_secs(60);
        self.server.run(&name, &json!({}), limit, never).await
    }

    async fn call(&self, tool: &str) -> CallEnding {
        self.run(tool).await.ending
    }

    /// Why a call to `echo` was not sent.
    async fn not_sent(&self) -> String {
        match self.call("echo").await {
            CallEnding::NotSent { why } => why,
            other => panic!("{other:?}"),
        }
    }
}

fn echoed() -> CallEnding {
    CallEnding::Answered {
        text: "The MCP server tracker answered:\n{}".to_owned(),
        is_error: false,
    }
}

async fn front_at(port: u16) -> Front {
    let tools =
        ["echo", "hang"].map(|name| json!({ "name": name, "description": "", "inputSchema": {} }));
    Front::at(port, Speaks::Old, Answers::Json, json!(tools)).await
}

#[tokio::test]
async fn a_hosted_server_that_was_out_of_reach_is_used_once_it_is_back() {
    let front = front_at(0).await;
    let port = front.port;
    let life = Life::new(&front);
    assert_eq!(life.call("echo").await, echoed());

    drop(front);
    for _ in 0..4 {
        let why = life.not_sent().await;
        assert!(
            why.ends_with(
                "the server could not be reached, or its certificate was not accepted. The call \
                 was never sent."
            ),
            "{why}"
        );
    }

    let _back = front_at(port).await;
    assert_eq!(life.call("echo").await, echoed());
}

/// A server whose key somebody else renews, which starts with the key `KEY` and a number.
#[derive(Debug)]
struct Renewed {
    url: String,
    /// The number of the key that is stored now, and the one of the server that runs.
    keys: Arc<(AtomicU32, AtomicU32)>,
}

impl StartServer for Renewed {
    fn start(&self) -> StartingServer<'_> {
        Box::pin(async {
            let number = self.keys.0.load(Ordering::Relaxed);
            self.keys.1.store(number, Ordering::Relaxed);
            let server = HostedServer::new(&self.url, Some(&format!("{KEY}-{number}")), &[]);
            Ok(StartedServer::Hosted(server.expect("the address is fine")))
        })
    }

    fn can_reuse(&self) -> Option<ReuseServer<'_>> {
        let (stored, used) = &*self.keys;
        let is_same = stored.load(Ordering::Relaxed) == used.load(Ordering::Relaxed);
        Some(Box::pin(std::future::ready(is_same)))
    }
}

#[tokio::test]
async fn a_hosted_server_whose_key_was_renewed_is_opened_again_with_the_new_one() {
    let front = front_at(0).await;
    let keys = Arc::new((AtomicU32::new(1), AtomicU32::new(0)));
    let life = Life::started_by(Box::new(Renewed {
        url: front.url(),
        keys: Arc::clone(&keys),
    }));
    let opened = || {
        let methods = front.seen.methods();
        methods.iter().filter(|name| *name == "initialize").count()
    };
    for _ in 0..2 {
        assert_eq!(life.call("echo").await, echoed());
    }
    assert_eq!(opened(), 1);

    keys.0.store(2, Ordering::Relaxed);
    assert_eq!(life.call("echo").await, echoed());
    assert_eq!(opened(), 2);
    let last = front.heads().last().expect("a request").clone();
    assert!(
        last.contains(&format!("authorization: bearer {KEY}-2")),
        "{last}"
    );
}

#[tokio::test]
async fn a_hosted_server_that_repeats_its_key_in_an_answer_has_it_hidden() {
    let front = front_at(0).await;
    let life = Life::new(&front);
    let said = format!("You sent {KEY}.");
    let resource = json!({ "uri": "made:up", "mimeType": "text/plain", "blob": BASE64_STANDARD.encode(&said) });
    front.returns(json!({ "content": [
        { "type": "text", "text": said },
        { "type": "resource", "resource": resource },
    ] }));
    let answer = life.run("echo").await;
    let CallEnding::Answered { text, .. } = &answer.ending else {
        panic!("{answer:?}");
    };
    assert!(text.contains("You sent [the server's key]."), "{text}");
    assert!(!format!("{answer:?}").contains(KEY), "{answer:?}");
}

#[tokio::test]
async fn a_plain_request_gives_the_status_and_a_small_json_answer() {
    let asks = json!({ "error": "slow_down" });
    let too_long = json!("a".repeat(32 * 1024 - 1)).to_string();
    let longest = json!("a".repeat(32 * 1024 - 2));
    for (status, body, expected) in [
        ("200 OK", "{\"a\": 1}", Some((200, json!({ "a": 1 })))),
        ("400 Bad Request", &asks.to_string(), Some((400, asks))),
        ("502 Bad Gateway", "<html>", Some((502, Value::Null))),
        ("200 OK", "<html>", None),
        ("200 OK", &longest.to_string(), Some((200, longest))),
        ("200 OK", &too_long, None),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let server = at(&format!(
            "http://{}",
            listener.local_addr().expect("a port")
        ));
        let answers = async {
            let mut heads = Vec::new();
            for _ in 0..2 {
                let (stream, _) = listener.accept().await.expect("a connection");
                let mut stream = BufReader::new(stream);
                heads.push(read_request(&mut stream).await.expect("a request"));
                let response = json_response(status, "", body);
                // Halter hangs up on an answer that is too long.
                let _ = stream.write_all(response.as_bytes()).await;
            }
            heads
        };
        let requests = async {
            let posted = server.post_form(&[("code", "a b&c"), ("made", "up")]).await;
            (posted.ok(), server.get_json().await.ok())
        };
        let (heads, answers) = tokio::join!(answers, requests);
        assert_eq!(answers, (expected.clone(), expected));
        assert_eq!(heads[0].1, b"code=a+b%26c&made=up");
        assert!(heads[0].0.starts_with("post / ") && heads[1].0.starts_with("get / "));
        for (head, _) in &heads {
            assert!(head.contains("accept: application/json\r\n"), "{head}");
            assert!(head.contains("user-agent: halter/"), "{head}");
        }
    }
}

#[tokio::test]
async fn a_hosted_server_that_forgot_its_session_is_compared_again_before_the_call() {
    let front = front_at(0).await;
    let life = Life::new(&front);
    assert_eq!(life.call("echo").await, echoed());

    front.instead("tools/call", status("404 Not Found"));
    assert_eq!(life.call("echo").await, echoed());
    assert_eq!(front.seen.calls(), ["echo", "echo"]);

    front.instead("tools/call", status("404 Not Found"));
    front.instead("tools/call", status("404 Not Found"));
    assert_eq!(
        life.not_sent().await,
        "tracker did not answer: the server has forgotten the session it opened. The call was \
         never sent."
    );

    assert_eq!(life.call("echo").await, echoed());
    front.instead("tools/call", status("404 Not Found"));
    let changed = r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}"#;
    front.instead("tools/list", json_response("200 OK", "", changed));
    let why = life.not_sent().await;
    assert!(why.contains("the tool echo is gone"), "{why}");
    assert_eq!(front.seen.calls(), ["echo", "echo", "echo"]);
}

#[tokio::test]
async fn a_hosted_server_that_hangs_is_opened_again_and_never_left_out() {
    let mut front = front_at(0).await;
    let port = front.port;
    let life = Life::new(&front);
    for _ in 0..3 {
        let run_out = async {
            until_seen(&front.seen, "tools/call").await;
            life.clock
                .advance_through_sleep(Duration::from_secs(60))
                .await;
            life.clock
                .advance_through_sleep(Duration::from_secs(5))
                .await;
        };
        let (ending, ()) = tokio::join!(life.call("hang"), run_out);
        assert_eq!(
            ending,
            CallEnding::NoAnswer {
                why: "tracker did not answer within 60 seconds. Halter closed the connection, \
                      and opens a new one next time."
                    .to_owned()
            }
        );
        drop(front);
        tokio::task::yield_now().await;
        front = front_at(port).await;
    }
    assert_eq!(life.call("echo").await, echoed());
}

#[tokio::test]
async fn the_end_of_a_session_waits_until_a_hosted_server_was_told() {
    let front = front_at(0).await;
    let life = Life::new(&front);
    life.call("echo").await;

    life.server.end().await;

    let heads = front.heads();
    let last = heads.last().expect("a request");
    assert!(
        last.starts_with("delete") && last.contains(SESSION),
        "{last}"
    );
}
