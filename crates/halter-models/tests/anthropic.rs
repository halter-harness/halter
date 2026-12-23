//! Calls the Anthropic adapter against a local server that replays stored, made-up streams.

#[path = "support/scripted_server.rs"]
mod scripted_server;

use halter_core::model::{
    Block, DeltaSink, Effort, Message, ModelClient, ModelFailure, ModelReply, ModelRequest,
    Provider, StopReason, ToolResult, Usage,
};
use halter_core::tool::ToolSpec;
use halter_models::{AnthropicModel, SetupError};
use scripted_server::{Reply, ScriptedServer};
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

const TEXT: &str = include_str!("fixtures/anthropic/text.sse");
const TOOL_USE: &str = include_str!("fixtures/anthropic/tool_use.sse");
const OVERLOADED_MID_STREAM: &str = include_str!("fixtures/anthropic/overloaded_mid_stream.sse");
const CUT_OFF: &str = include_str!("fixtures/anthropic/cut_off.sse");
const REFUSAL: &str = include_str!("fixtures/anthropic/refusal.sse");
const CUT_OFF_MID_TEXT: &str = include_str!("fixtures/anthropic/cut_off_mid_text.sse");
const TEXT_AFTER_ONE_CLEAR: &str = include_str!("fixtures/anthropic/text_after_one_clear.sse");

const KEY: &str = "sk-made-up-key-for-tests";

fn request(messages: Vec<Message>) -> ModelRequest {
    ModelRequest {
        system: "You are a test.".to_owned(),
        tools: vec![ToolSpec {
            name: "shell".to_owned(),
            description: "Run a command.".to_owned(),
            input_schema: json!({"type": "object", "properties": {"command": {"type": "string"}}}),
        }],
        messages,
        max_output_tokens: 64_000,
        effort: Some(Effort::High),
    }
}

fn ask(text: &str) -> Message {
    Message::User {
        text: text.to_owned(),
        pictures: Vec::new(),
    }
}

fn model_at(server: &ScriptedServer) -> AnthropicModel {
    AnthropicModel::new("claude-example-1", Some(server.base_url()), KEY)
        .expect("a local http URL and a plain key are valid settings")
}

async fn call(server: &ScriptedServer, asked: &ModelRequest) -> Result<ModelReply, ModelFailure> {
    let (deltas, _receiver) = DeltaSink::channel();
    model_at(server).call(asked, &deltas).await
}

fn received(receiver: &mut UnboundedReceiver<String>) -> Vec<String> {
    let mut texts = Vec::new();
    while let Ok(text) = receiver.try_recv() {
        texts.push(text);
    }
    texts
}

#[tokio::test]
async fn the_request_carries_the_key_the_version_and_the_body() {
    let server = ScriptedServer::start(vec![Reply::stream(TEXT)]).await;

    call(&server, &request(vec![ask("Do the tests pass?")]))
        .await
        .unwrap();

    let sent = &server.requests()[0];
    assert_eq!(sent.path, "/v1/messages");
    assert_eq!(sent.header("x-api-key"), Some(KEY));
    assert_eq!(sent.header("anthropic-version"), Some("2026-10-21"));
    assert_eq!(sent.header("content-type"), Some("application/json"));
    assert_eq!(sent.header("anthropic-beta"), None);
    assert_eq!(sent.body.get("context_management"), None);
    assert_eq!(sent.body["model"], "claude-example-1");
    assert_eq!(sent.body["stream"], true);
    assert_eq!(sent.body["output_config"], json!({"effort": "high"}));
    assert_eq!(sent.body["tools"][0]["name"], "shell");
}

#[tokio::test]
async fn a_text_reply_is_whole_with_its_usage_and_its_text_streamed_in_order() {
    let server = ScriptedServer::start(vec![Reply::stream(TEXT)]).await;
    let (deltas, mut receiver) = DeltaSink::channel();

    let reply = model_at(&server)
        .call(&request(vec![ask("Do the tests pass?")]), &deltas)
        .await
        .unwrap();

    assert_eq!(
        reply.blocks,
        [Block::Text {
            text: "The tests pass. Caf\u{e9} is open.".to_owned()
        }]
    );
    assert_eq!(reply.stop, StopReason::EndTurn);
    assert_eq!(reply.model, "claude-example-1");
    assert_eq!(
        reply.usage,
        Some(Usage {
            input_tokens: 120,
            cache_read_tokens: 900,
            cache_write_tokens: 40,
            output_tokens: 25,
        })
    );
    assert_eq!(
        received(&mut receiver),
        ["The tests ", "pass. Caf\u{e9} is open."]
    );
}

#[tokio::test]
async fn a_tool_call_is_parsed_and_the_thinking_kept_whole_for_the_next_turn() {
    let server = ScriptedServer::start(vec![Reply::stream(TOOL_USE)]).await;

    let reply = call(&server, &request(vec![ask("Run the tests.")]))
        .await
        .unwrap();

    assert_eq!(reply.stop, StopReason::ToolUse);
    assert_eq!(
        reply.blocks,
        [
            Block::Text {
                text: "Running the tests.".to_owned()
            },
            Block::ToolCall {
                id: "toolu_01Example".to_owned(),
                name: "shell".to_owned(),
                input: json!({"command": "python -m pytest tests", "timeout_seconds": 60}),
            },
        ]
    );
    assert_eq!(reply.provider_content.provider, Provider::Anthropic);
    assert_eq!(
        reply.provider_content.message,
        json!({"role": "assistant", "content": [
            {"type": "thinking", "thinking": "The test file comes first.", "signature": "ZXhhbXBsZS1zaWduYXR1cmUtdHdv"},
            {"type": "text", "text": "Running the tests."},
            {"type": "tool_use", "id": "toolu_01Example", "name": "shell",
             "input": {"command": "python -m pytest tests", "timeout_seconds": 60}},
        ]})
    );
}

// The next request must carry the earlier reply exactly as it came, thinking and signature
// included, followed by the tool results.
#[tokio::test]
async fn the_reply_goes_back_unchanged_with_the_tool_results() {
    let server = ScriptedServer::start(vec![Reply::stream(TOOL_USE), Reply::stream(TEXT)]).await;
    let first = call(&server, &request(vec![ask("Run the tests.")]))
        .await
        .unwrap();
    let stored = first.provider_content.message.clone();

    let follow_up = request(vec![
        ask("Run the tests."),
        Message::Assistant {
            blocks: first.blocks,
            provider_content: Some(first.provider_content),
            earlier_changed: false,
        },
        Message::ToolResults {
            results: vec![ToolResult {
                call_id: "toolu_01Example".to_owned(),
                output: "exit code 0".to_owned(),
                is_error: false,
                cleared: false,
                cleared_line: None,
                pictures: Vec::new(),
            }],
        },
    ]);
    call(&server, &follow_up).await.unwrap();

    let messages = &server.requests()[1].body["messages"];
    assert_eq!(messages[1], stored);
    assert_eq!(
        messages[2],
        json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "toolu_01Example", "content": "exit code 0", "is_error": false},
        ]})
    );
}

#[tokio::test]
async fn an_error_event_after_a_200_is_the_failure_it_names() {
    let server = ScriptedServer::start(vec![Reply::stream(OVERLOADED_MID_STREAM)]).await;
    let failure = call(&server, &request(vec![ask("hi")])).await.unwrap_err();
    assert_eq!(failure, ModelFailure::Overloaded);
}

#[tokio::test]
async fn a_stream_that_stops_before_message_stop_is_a_lost_connection_with_its_tokens_reported() {
    let server = ScriptedServer::start(vec![Reply::stream(CUT_OFF)]).await;
    let (deltas, _receiver) = DeltaSink::channel();

    let failure = model_at(&server)
        .call(&request(vec![ask("hi")]), &deltas)
        .await
        .unwrap_err();

    assert_eq!(failure, ModelFailure::ConnectionLost);
    assert_eq!(
        deltas.usage_seen(),
        Some(Usage {
            input_tokens: 10,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            output_tokens: 3,
        })
    );
}

#[tokio::test]
async fn a_stream_cut_off_mid_text_reports_the_tokens_from_its_start() {
    let server = ScriptedServer::start(vec![Reply::stream(CUT_OFF_MID_TEXT)]).await;
    let (deltas, _receiver) = DeltaSink::channel();

    let failure = model_at(&server)
        .call(&request(vec![ask("hi")]), &deltas)
        .await
        .unwrap_err();

    assert_eq!(failure, ModelFailure::ConnectionLost);
    assert_eq!(
        deltas.usage_seen(),
        Some(Usage {
            input_tokens: 10,
            cache_read_tokens: 900,
            cache_write_tokens: 0,
            output_tokens: 1,
        })
    );
}

#[tokio::test]
async fn a_refusal_before_any_output_is_a_refused_reply_with_no_blocks() {
    let server = ScriptedServer::start(vec![Reply::stream(REFUSAL)]).await;
    let reply = call(&server, &request(vec![ask("hi")])).await.unwrap();
    assert_eq!(reply.stop, StopReason::Refused);
    assert_eq!(reply.blocks, []);
}

#[tokio::test]
async fn error_statuses_map_to_named_failures() {
    let cases = [
        (
            Reply::status(
                429,
                r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#,
            )
            .with_header("retry-after", "12"),
            ModelFailure::RateLimited {
                retry_after_ms: Some(12_000),
            },
        ),
        (
            Reply::status(
                529,
                r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
            ),
            ModelFailure::Overloaded,
        ),
        (
            Reply::status(
                401,
                r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
            ),
            ModelFailure::AuthFailed,
        ),
        (
            Reply::status(
                400,
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 1000001 tokens > 1000000 maximum"}}"#,
            ),
            ModelFailure::ContextTooLong,
        ),
        (
            Reply::status(502, "<html>Bad gateway</html>"),
            ModelFailure::ServerError,
        ),
    ];
    for (reply, failure) in cases {
        let server = ScriptedServer::start(vec![reply]).await;
        assert_eq!(call(&server, &request(vec![ask("hi")])).await, Err(failure));
    }
}

// A redirect would carry the key header to wherever it points, so it is never followed.
#[tokio::test]
async fn a_redirect_is_not_followed() {
    let elsewhere = ScriptedServer::start(vec![Reply::stream(TEXT)]).await;
    let target = format!("{}/v1/messages", elsewhere.base_url());
    let server = ScriptedServer::start(vec![
        Reply::status(307, "").with_header("location", &target),
    ])
    .await;

    let failure = call(&server, &request(vec![ask("hi")])).await.unwrap_err();

    assert_eq!(
        failure,
        ModelFailure::UnexpectedStatus {
            status: 307,
            message: String::new()
        }
    );
    assert_eq!(elsewhere.requests().len(), 0);
}

#[tokio::test]
async fn a_server_that_is_not_there_is_a_lost_connection() {
    // A socket that is bound but not listening holds its port, so nothing else can take it,
    // and every connection to it is refused.
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let base_url = format!("http://{}", socket.local_addr().unwrap());
    let model = AnthropicModel::new("claude-example-1", Some(&base_url), KEY).unwrap();
    let (deltas, _receiver) = DeltaSink::channel();

    let failure = model
        .call(&request(vec![ask("hi")]), &deltas)
        .await
        .unwrap_err();

    assert_eq!(failure, ModelFailure::ConnectionLost);
}

// The clock pauses once the server holds the request and goes quiet, so tokio moves it on to the
// stall limit as soon as nothing else can run, and the test takes no real time.
#[tokio::test]
async fn a_server_that_sends_no_headers_is_stalled() {
    let server = ScriptedServer::start(vec![Reply::silence()]).await;
    let asked = request(vec![ask("hi")]);

    let (called, paused_at) = server
        .call_pausing_time_once_quiet(call(&server, &asked))
        .await;

    assert_eq!(called.unwrap_err(), ModelFailure::Stalled);
    // The limit started just before the clock paused, and timers fire on a whole millisecond,
    // so close to 300 seconds of the paused clock pass, give or take a millisecond.
    let waited = paused_at.elapsed().as_secs_f64();
    assert!((waited - 300.0).abs() < 0.5, "{waited}");
}

#[test]
fn the_key_never_shows_in_debug_output() {
    let model = AnthropicModel::new("claude-example-1", None, KEY).unwrap();
    let shown = format!("{model:?}");
    assert!(!shown.contains(KEY), "{shown}");
}

#[test]
fn a_base_url_with_a_password_is_refused() {
    let refused = AnthropicModel::new(
        "claude-example-1",
        Some("https://user:secret@api.example.com"),
        KEY,
    );
    assert_eq!(refused.unwrap_err(), SetupError::CredentialsInBaseUrl);
}

#[test]
fn a_key_that_cannot_go_in_a_header_is_refused() {
    let refused = AnthropicModel::new("claude-example-1", None, "line\nbreak");
    assert_eq!(refused.unwrap_err(), SetupError::InvalidApiKey);
}

/// A request after a clear: two commands ran, and the record cleared the first one's output.
fn after_one_clear() -> ModelRequest {
    let call = |id: &str| Block::ToolCall {
        id: id.to_owned(),
        name: "shell".to_owned(),
        input: json!({"command": "make test"}),
    };
    let result = |id: &str, cleared: bool| ToolResult {
        call_id: id.to_owned(),
        output: format!("output of {id}"),
        is_error: false,
        cleared,
        cleared_line: None,
        pictures: Vec::new(),
    };
    let reply = |id: &str| Message::Assistant {
        blocks: vec![call(id)],
        provider_content: Some(halter_core::model::ProviderContent {
            provider: Provider::Anthropic,
            message: json!({"role": "assistant", "content": [
                {"type": "tool_use", "id": id, "name": "shell", "input": {"command": "make test"}},
            ]}),
        }),
        earlier_changed: false,
    };
    request(vec![
        ask("Run the tests twice."),
        reply("toolu_01First"),
        Message::ToolResults {
            results: vec![result("toolu_01First", true)],
        },
        reply("toolu_01Second"),
        Message::ToolResults {
            results: vec![result("toolu_01Second", false)],
        },
    ])
}

#[tokio::test]
async fn a_request_after_a_clear_asks_the_server_to_clear_with_the_beta_header() {
    let server = ScriptedServer::start(vec![Reply::stream(TEXT_AFTER_ONE_CLEAR)]).await;

    let reply = call(&server, &after_one_clear()).await.unwrap();

    assert_eq!(reply.stop, StopReason::EndTurn);
    let sent = &server.requests()[0];
    assert_eq!(
        sent.header("anthropic-beta"),
        Some("context-management-2025-06-27")
    );
    assert_eq!(
        sent.body["context_management"]["edits"][0]["keep"],
        json!({"type": "tool_uses", "value": 1})
    );
    // The history goes as it was, so the thinking sent back still matches it.
    assert_eq!(
        sent.body["messages"][2]["content"][0]["content"],
        "output of toolu_01First"
    );
}

// Carrying on would mean the model saw a context the record does not describe.
#[tokio::test]
async fn a_reply_that_cleared_a_different_number_of_results_is_a_bad_reply() {
    let server = ScriptedServer::start(vec![Reply::stream(TEXT)]).await;

    let failure = call(&server, &after_one_clear()).await.unwrap_err();

    assert_eq!(
        failure,
        ModelFailure::BadReply {
            message: "the server cleared 0 old tool results where the record has 1 cleared"
                .to_owned()
        }
    );
}

#[tokio::test]
async fn a_server_that_quotes_the_key_never_gets_it_into_the_failure() {
    let quoted = format!("x-api-key: {KEY} is not valid here");
    let hidden = "x-api-key: [API key] is not valid here".to_owned();
    let cases = [
        (
            Reply::status(
                400,
                json!({"type": "error", "error": {"type": "invalid_request_error", "message": quoted}})
                    .to_string(),
            ),
            ModelFailure::BadRequest {
                message: hidden.clone(),
            },
        ),
        (
            Reply::status(404, quoted.clone()),
            ModelFailure::ModelNotFound {
                message: hidden.clone(),
            },
        ),
        // A body that is not JSON is cut to its start, so the key is taken out before the cut.
        (
            Reply::status(404, format!("{}{KEY}", "x".repeat(195))),
            ModelFailure::ModelNotFound {
                message: format!("{}[API ", "x".repeat(195)),
            },
        ),
        (
            Reply::stream(&format!(
                "event: error\ndata: {}\n\n",
                json!({"type": "error", "error": {"type": "invalid_request_error", "message": quoted}})
            )),
            ModelFailure::BadRequest { message: hidden },
        ),
    ];
    for (reply, failure) in cases {
        let server = ScriptedServer::start(vec![reply]).await;
        assert_eq!(call(&server, &request(vec![ask("hi")])).await, Err(failure));
    }
}
