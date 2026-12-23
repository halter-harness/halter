//! Tests of the client against a small server of each version of the protocol.

#[path = "client/first_look.rs"]
mod first_look;
#[path = "client/hosted.rs"]
mod hosted;
#[path = "client/https_front.rs"]
mod https_front;
#[path = "client/life.rs"]
mod life;
#[path = "client/server.rs"]
mod server;
#[path = "client/web_search.rs"]
mod web_search;

use std::time::Duration;

use halter_core::pins::Opening;
use halter_mcp::{Answer, AnswerPart, CallEnd, Client, Fault, ServerError, ServerTool};
use serde_json::{Map, Value, json};
use server::{Seen, Speaks, discovered, start};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::time::{Instant, timeout};

const EVERY_VERSION: [Speaks; 3] = [Speaks::New, Speaks::Old, Speaks::OldAndSilent];

async fn open(speaks: Speaks) -> (Client, Seen) {
    open_with(speaks, vec![json!([])]).await
}

async fn open_with(speaks: Speaks, pages: Vec<Value>) -> (Client, Seen) {
    let server = start(speaks, pages);
    let client = Client::open(server.output, server.input, None).await;
    (client.expect("the server opens"), server.seen)
}

fn arguments(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(arguments) => arguments,
        other => panic!("{other} is not an object"),
    }
}

async fn call(client: &Client, tool: &str, value: Value) -> CallEnd {
    client.call(tool, arguments(value)).await
}

fn text(text: &str, is_error: bool) -> CallEnd {
    CallEnd::Answered(Answer {
        parts: vec![AnswerPart::Text(text.to_owned())],
        is_error,
    })
}

#[tokio::test(start_paused = true)]
async fn a_server_of_each_version_answers_a_call() {
    for speaks in EVERY_VERSION {
        let (client, seen) = open(speaks).await;
        let end = call(&client, "echo", json!({ "number": 7 })).await;
        assert_eq!(end, text(r#"{"number":7}"#, false), "{speaks:?}");
        let sent = seen.last("tools/call");
        assert_eq!(sent["params"]["name"], "echo");
        assert_eq!(sent["params"]["arguments"], json!({ "number": 7 }));
    }
}

#[tokio::test(start_paused = true)]
async fn the_new_opening_is_tried_first_and_the_old_one_after_it() {
    let new = ["server/discover"].as_slice();
    let old = ["server/discover", "initialize", "notifications/initialized"].as_slice();
    let versions = [
        (Speaks::New, new, Opening::Discover, 0),
        (Speaks::Old, old, Opening::Initialize, 0),
        (Speaks::OldAndSilent, old, Opening::Initialize, 10),
        (Speaks::NewOpenedAsOld, old, Opening::Initialize, 0),
    ];
    for (speaks, methods, opening, seconds) in versions {
        let begun = Instant::now();
        let (client, seen) = open(speaks).await;
        assert!(client.answers().await);
        assert_eq!(seen.methods()[..methods.len()], *methods, "{speaks:?}");
        assert_eq!(client.opening(), opening, "{speaks:?}");
        assert_eq!(begun.elapsed().as_secs(), seconds, "{speaks:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_known_opening_is_used_at_once() {
    let known = [
        (
            Speaks::New,
            Opening::Discover,
            "server/discover",
            json!(null),
        ),
        (
            Speaks::OldAndSilent,
            Opening::Initialize,
            "initialize",
            json!("2025-11-25"),
        ),
    ];
    for (speaks, opening, first, version) in known {
        let begun = Instant::now();
        let server = start(speaks, vec![json!([])]);
        let client = Client::open(server.output, server.input, Some(opening))
            .await
            .unwrap();
        assert_eq!(client.opening(), opening);
        assert_eq!(server.seen.methods()[0], first);
        let params = &server.seen.last(first)["params"];
        assert_eq!(params["protocolVersion"], version);
        assert_eq!(begun.elapsed(), Duration::ZERO);
    }
}

#[tokio::test]
async fn halter_gives_its_name_and_offers_a_server_nothing() {
    let halter = json!({ "name": "halter", "version": env!("CARGO_PKG_VERSION") });
    let (_client, seen) = open(Speaks::Old).await;
    let hello = seen.last("initialize");
    assert_eq!(hello["params"]["clientInfo"], halter);
    assert_eq!(hello["params"]["capabilities"], json!({}));
    assert_eq!(hello["params"]["protocolVersion"], "2025-11-25");

    let (client, seen) = open(Speaks::New).await;
    call(&client, "echo", json!({})).await;
    let about = &seen.last("tools/call")["params"]["_meta"];
    assert_eq!(about["io.modelcontextprotocol/clientInfo"], halter);
    assert_eq!(
        about["io.modelcontextprotocol/clientCapabilities"],
        json!({})
    );
    assert_eq!(
        about["io.modelcontextprotocol/protocolVersion"],
        "2026-07-28"
    );
}

#[tokio::test]
async fn tools_come_from_every_page_in_the_servers_order() {
    let schema = json!({ "type": "object", "properties": { "id": { "type": "integer" } } });
    let pages = vec![
        json!([{
            "name": "get_issue",
            "description": "Get one issue",
            "inputSchema": schema,
            "annotations": { "readOnlyHint": true },
        }]),
        json!([{
            "name": "close_issue",
            "inputSchema": { "type": "object" },
            "annotations": { "readOnlyHint": false },
        }]),
    ];
    for speaks in [Speaks::New, Speaks::Old] {
        let (client, _) = open_with(speaks, pages.clone()).await;
        let expected = [
            ServerTool {
                name: "get_issue".to_owned(),
                description: Some("Get one issue".to_owned()),
                input_schema: arguments(schema.clone()),
                claims_read_only: true,
            },
            ServerTool {
                name: "close_issue".to_owned(),
                description: None,
                input_schema: arguments(json!({ "type": "object" })),
                claims_read_only: false,
            },
        ];
        assert_eq!(client.tools().await.unwrap(), expected, "{speaks:?}");
    }
}

#[tokio::test]
async fn the_server_is_asked_for_its_tools_each_time() {
    let tool = json!({ "name": "get_issue", "inputSchema": { "type": "object" } });
    let (client, seen) = open_with(Speaks::New, vec![json!([tool])]).await;
    assert_eq!(client.tools().await.unwrap().len(), 1);
    assert_eq!(client.tools().await.unwrap().len(), 1);
    let asked = seen.methods();
    assert_eq!(asked.iter().filter(|name| *name == "tools/list").count(), 2);
    call(&client, "die", json!({})).await;
    assert_eq!(client.tools().await, Err(ServerError::Fault(Fault::Closed)));
}

#[tokio::test]
async fn a_list_of_tools_without_an_end_is_given_up() {
    let (client, seen) = open(Speaks::Old).await;
    assert_eq!(client.tools().await, Err(ServerError::TooManyPages(16)));
    let asked = seen.methods();
    assert_eq!(
        asked.iter().filter(|name| *name == "tools/list").count(),
        16
    );
}

#[tokio::test]
async fn an_answer_keeps_every_kind_of_content_in_order() {
    let (client, _) = open(Speaks::Old).await;
    let sent = json!({ "content": [
        { "type": "text", "text": "two files" },
        { "type": "image", "data": "aGk=", "mimeType": "image/png" },
        { "type": "audio", "data": "aGk=", "mimeType": "audio/wav" },
        { "type": "resource", "resource": { "uri": "made-up://a", "text": "inside" } },
        { "type": "resource", "resource": { "uri": "made-up://b", "blob": "aGk=" } },
        { "type": "resource_link", "uri": "made-up://c", "name": "notes" },
        { "type": "image", "data": "not base64", "mimeType": "image/png" },
    ] });
    let binary = |kind: &str| AnswerPart::Binary {
        mime_type: kind.to_owned(),
        bytes: b"hi".to_vec(),
    };
    let text = |text: &str| AnswerPart::Text(text.to_owned());
    let expected = Answer {
        parts: vec![
            text("two files"),
            binary("image/png"),
            binary("audio/wav"),
            text("inside"),
            binary("application/octet-stream"),
            text("notes: made-up://c"),
            text("[The server sent a file of the kind image/png that could not be decoded.]"),
        ],
        is_error: false,
    };
    assert_eq!(
        call(&client, "answer", sent).await,
        CallEnd::Answered(expected)
    );
}

#[tokio::test]
async fn content_of_an_unknown_kind_does_not_cost_the_rest_of_the_answer() {
    let sent = json!({ "content": [
        { "type": "text", "text": "done" },
        { "type": "video", "data": "aGk=" },
        { "type": "image", "data": "aGk=" },
    ] });
    let unknown = "[The server sent a kind of content that Halter does not know.]";
    let expected = Answer {
        parts: ["done", unknown, unknown]
            .map(|text| AnswerPart::Text(text.to_owned()))
            .to_vec(),
        is_error: false,
    };
    for speaks in [Speaks::New, Speaks::Old] {
        let (client, _) = open(speaks).await;
        assert_eq!(
            call(&client, "answer", sent.clone()).await,
            CallEnd::Answered(expected.clone())
        );
        assert!(client.answers().await);
    }
}

#[tokio::test]
async fn a_structured_result_is_added_when_no_text_repeats_it() {
    let (client, _) = open(Speaks::Old).await;
    let cases = [
        (vec![], json!({ "open": 3 }), true),
        (vec!["Found 3"], json!({ "open": 3 }), true),
        (vec!["{ \"open\": 3 }"], json!({ "open": 3 }), false),
        // Under a key of its own, as some libraries send what is no object.
        (vec!["Ada"], json!({ "result": "Ada" }), false),
        (vec!["3"], json!({ "result": 3 }), false),
        (
            vec!["Ada", "Bob"],
            json!({ "result": ["Ada", "Bob"] }),
            false,
        ),
        (vec!["Ada"], json!({ "result": ["Ada", "Bob"] }), true),
        (
            vec!["Bob", "Ada"],
            json!({ "result": ["Ada", "Bob"] }),
            true,
        ),
        (vec!["Ada"], json!({ "result": "Ada", "page": 1 }), true),
        (vec!["Ada"], json!({ "name": "Ada" }), true),
    ];
    for (texts, structured, added) in cases {
        let content: Vec<_> = texts
            .iter()
            .map(|text| json!({ "type": "text", "text": text }))
            .collect();
        let sent = json!({ "content": content, "structuredContent": structured });
        let mut expected: Vec<_> = texts.iter().map(|&text| text.to_owned()).collect();
        if added {
            expected.push(structured.to_string());
        }
        let answer = Answer {
            parts: expected.into_iter().map(AnswerPart::Text).collect(),
            is_error: false,
        };
        assert_eq!(
            call(&client, "answer", sent).await,
            CallEnd::Answered(answer),
            "{texts:?} {structured}"
        );
    }
}

#[tokio::test]
async fn a_servers_errors_are_answers() {
    for speaks in [Speaks::New, Speaks::Old] {
        let (client, _) = open(speaks).await;
        let failed = json!({ "content": [{ "type": "text", "text": "no" }], "isError": true });
        assert_eq!(call(&client, "answer", failed).await, text("no", true));
        assert_eq!(
            call(&client, "refuse", json!({})).await,
            text("No such issue", true)
        );
        assert!(client.answers().await);
    }
}

#[tokio::test]
async fn a_server_that_asks_for_input_gets_none() {
    let (client, _) = open(Speaks::New).await;
    assert_eq!(
        call(&client, "ask", json!({})).await,
        text(
            "The server stopped to ask for more input, which Halter does not offer.",
            true
        )
    );
    let (client, _) = open(Speaks::Old).await;
    assert_eq!(
        call(&client, "ask", json!({})).await,
        text("got -32602", true)
    );
}

#[tokio::test]
async fn a_server_that_breaks_off_leaves_the_call_unanswered_and_gets_no_other() {
    let ways = [
        ("die", json!({}), Fault::Closed),
        ("print", json!({ "line": "Ready!" }), Fault::NotTheProtocol),
        ("print_too_much", json!({}), Fault::MessageTooLong),
        ("answer", json!({ "odd": true }), Fault::NotTheProtocol),
    ];
    for speaks in [Speaks::New, Speaks::Old] {
        for (tool, value, fault) in ways.clone() {
            let (client, seen) = open(speaks).await;
            assert_eq!(
                call(&client, tool, value).await,
                CallEnd::Unanswered(fault),
                "{speaks:?} {tool}"
            );
            assert_eq!(
                call(&client, "echo", json!({})).await,
                CallEnd::NeverSent(fault),
                "{speaks:?} {tool}"
            );
            assert_eq!(seen.last("tools/call")["params"]["name"], tool);
            assert_eq!(client.tools().await, Err(ServerError::Fault(fault)));
        }
    }
}

#[tokio::test]
async fn a_server_may_ask_often_but_not_without_reading_the_answers() {
    let (client, _) = open(Speaks::Old).await;
    let empty = Answer {
        parts: Vec::new(),
        is_error: false,
    };
    assert_eq!(
        call(&client, "ask_often", json!({})).await,
        CallEnd::Answered(empty)
    );
    assert_eq!(
        call(&client, "only_ask", json!({})).await,
        CallEnd::Unanswered(Fault::TooManyRequests)
    );
}

#[tokio::test]
async fn a_line_of_16_mib_is_read() {
    let (client, _) = open(Speaks::Old).await;
    let empty = Answer {
        parts: Vec::new(),
        is_error: false,
    };
    assert_eq!(
        call(&client, "print_the_most", json!({})).await,
        CallEnd::Answered(empty)
    );
}

#[tokio::test]
async fn a_server_that_stops_reading_leaves_the_call_unanswered() {
    let (output, to_halter) = tokio::io::duplex(1024);
    let (input, from_halter) = tokio::io::duplex(1024);
    let from_halter = BufReader::new(from_halter);
    let server = tokio::spawn(answer_first(from_halter, to_halter, |asked| {
        discovery_answer(asked, &["2026-07-28"])
    }));
    let client = Client::open(output, input, None).await.unwrap();
    let (from_halter, _to_halter) = server.await.unwrap();
    drop(from_halter);
    assert_eq!(
        call(&client, "echo", json!({})).await,
        CallEnd::Unanswered(Fault::Closed)
    );
}

#[tokio::test]
async fn a_dropped_call_is_cancelled_and_the_server_can_still_be_asked() {
    for speaks in [Speaks::New, Speaks::Old] {
        let (client, seen) = open(speaks).await;
        tokio::select! {
            biased;
            end = call(&client, "never_answer", json!({})) => panic!("{end:?}"),
            () = until_seen(&seen, "tools/call") => {}
        }
        until_seen(&seen, "notifications/cancelled").await;
        assert_eq!(
            seen.last("notifications/cancelled")["params"]["requestId"],
            seen.last("tools/call")["id"]
        );
        assert!(client.answers().await);
    }
}

async fn until_seen(seen: &Seen, method: &str) {
    let start = std::time::Instant::now();
    while !seen.methods().iter().any(|name| name == method) {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "no {method} arrived"
        );
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_stuck_server_does_not_answer() {
    let (client, _) = open(Speaks::Old).await;
    let five_seconds = Duration::from_secs(5);
    assert!(
        timeout(five_seconds, call(&client, "hang", json!({})))
            .await
            .is_err()
    );
    assert!(timeout(five_seconds, client.answers()).await.is_err());
}

#[tokio::test]
async fn dropping_the_client_closes_the_servers_input() {
    let (output, to_halter) = tokio::io::duplex(1024);
    let (input, from_halter) = tokio::io::duplex(1024);
    let server = tokio::spawn(async move {
        let answer = |asked: &Value| discovery_answer(asked, &["2026-07-28"]);
        // Its output stays open, so only Halter can end this.
        let (mut from_halter, _to_halter) =
            answer_first(BufReader::new(from_halter), to_halter, answer).await;
        let mut rest = String::new();
        from_halter.read_line(&mut rest).await.unwrap();
        rest
    });
    let client = Client::open(output, input, None).await.unwrap();
    drop(client);
    assert_eq!(server.await.unwrap(), "");
}

/// Opens a connection to a server that answers the first line with `answer`, then goes away.
async fn open_error(answer: impl Fn(&Value) -> String + Send + 'static) -> ServerError {
    let (output, to_halter) = tokio::io::duplex(1024);
    let (input, from_halter) = tokio::io::duplex(1024);
    tokio::spawn(async move {
        answer_first(BufReader::new(from_halter), to_halter, answer).await;
    });
    let opened = Client::open(output, input, None).await;
    opened.expect_err("the server does not open")
}

/// Answers the first line that Halter sends, and gives back Halter's end.
async fn answer_first(
    mut from_halter: BufReader<DuplexStream>,
    mut to_halter: DuplexStream,
    answer: impl Fn(&Value) -> String,
) -> (BufReader<DuplexStream>, DuplexStream) {
    let mut asked = String::new();
    let read = from_halter.read_line(&mut asked).await;
    read.expect("a pipe in memory");
    let asked = serde_json::from_str(&asked).expect("Halter sends JSON");
    let written = to_halter.write_all(answer(&asked).as_bytes()).await;
    written.expect("a pipe in memory");
    (from_halter, to_halter)
}

fn discovery_answer(asked: &Value, versions: &[&str]) -> String {
    let result = discovered(versions);
    format!(
        "{}\n",
        json!({ "jsonrpc": "2.0", "id": asked["id"], "result": result })
    )
}

#[tokio::test]
async fn a_server_that_cannot_be_opened_says_why() {
    let nothing = open_error(|_| String::new()).await;
    assert_eq!(nothing, ServerError::Fault(Fault::Closed));
    let noise = open_error(|_| "Usage: server [stdio]\n".to_owned()).await;
    assert_eq!(noise, ServerError::Fault(Fault::NotTheProtocol));
    let server = start(Speaks::Neither, vec![json!([])]);
    let refused = Client::open(server.output, server.input, None).await;
    assert_eq!(
        refused.unwrap_err(),
        ServerError::Refused("Method not found".to_owned())
    );
    let (output, _to_halter) = tokio::io::duplex(1024);
    let (input, _) = tokio::io::duplex(1024);
    let deaf = Client::open(output, input, None).await;
    assert_eq!(deaf.unwrap_err(), ServerError::Fault(Fault::Closed));
    let newer = open_error(|asked| discovery_answer(asked, &["2027-03-01"])).await;
    assert_eq!(
        newer,
        ServerError::NoSharedVersion(vec!["2027-03-01".to_owned()])
    );
}
