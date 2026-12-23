//! Calls the OpenAI-compatible adapter against a local server that replays stored, made-up
//! streams.

#[path = "support/scripted_server.rs"]
mod scripted_server;

use halter_core::file_reader::request::{PictureFormat, PixelSize};
use halter_core::model::{
    Block, DeltaSink, Effort, Message, ModelClient, ModelFailure, ModelReply, ModelRequest,
    Provider, StopReason, ToolResult, Usage,
};
use halter_core::picture::{Picture, SavedPicture};
use halter_core::tool::ToolSpec;
use halter_models::{OpenaiCompatibleModel, PicturePlace, SetupError};
use scripted_server::{Reply, ScriptedServer};
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

const REASONING_TEXT: &str = include_str!("fixtures/openai_compatible/reasoning_text.sse");
const REASONING_TOOL_CALL: &str =
    include_str!("fixtures/openai_compatible/reasoning_tool_call.sse");
const STOP_WITH_TOOL_CALL: &str =
    include_str!("fixtures/openai_compatible/stop_with_tool_call.sse");
const REPEATED_CALL_ID: &str = include_str!("fixtures/openai_compatible/repeated_call_id.sse");
const CUT_OFF: &str = include_str!("fixtures/openai_compatible/cut_off.sse");
const ERROR_MID_STREAM: &str = include_str!("fixtures/openai_compatible/error_mid_stream.sse");
const NO_USAGE: &str = include_str!("fixtures/openai_compatible/no_usage.sse");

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

fn model_at(server: &ScriptedServer) -> OpenaiCompatibleModel {
    OpenaiCompatibleModel::new("example-flash", server.base_url(), Some(KEY))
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
async fn the_request_carries_the_key_and_the_body() {
    let server = ScriptedServer::start(vec![Reply::stream(REASONING_TEXT)]).await;

    call(&server, &request(vec![ask("Do the tests pass?")]))
        .await
        .unwrap();

    let sent = &server.requests()[0];
    assert_eq!(sent.path, "/chat/completions");
    assert_eq!(
        sent.header("authorization"),
        Some("Bearer sk-made-up-key-for-tests")
    );
    assert_eq!(sent.header("content-type"), Some("application/json"));
    assert_eq!(
        sent.body,
        json!({
            "model": "example-flash",
            "messages": [
                {"role": "system", "content": "You are a test."},
                {"role": "user", "content": "Do the tests pass?"},
            ],
            "max_tokens": 64_000,
            "stream": true,
            "stream_options": {"include_usage": true},
            "tools": [{"type": "function", "function": {
                "name": "shell",
                "description": "Run a command.",
                "parameters": {"type": "object", "properties": {"command": {"type": "string"}}},
            }}],
            "reasoning_effort": "high",
        })
    );
}

#[tokio::test]
async fn a_picture_goes_where_its_server_takes_one() {
    let picture = Picture {
        saved: SavedPicture {
            file: "outputs/4-1.png".to_owned(),
            sha256: "b".repeat(64),
            bytes: 1,
            format: PictureFormat::Png,
            size: PixelSize {
                width: 640,
                height: 480,
            },
            source_sha256: "a".repeat(64),
        },
        bytes: vec![1].into(),
    };
    let result = Message::ToolResults {
        results: vec![ToolResult {
            call_id: "call_a".to_owned(),
            output: "shot.png".to_owned(),
            is_error: false,
            cleared: false,
            cleared_line: None,
            pictures: vec![picture],
        }],
    };
    let asked = request(vec![result]);
    let server = ScriptedServer::start(vec![
        Reply::stream(REASONING_TEXT),
        Reply::stream(REASONING_TEXT),
    ])
    .await;
    let (deltas, _receiver) = DeltaSink::channel();
    // Nobody knows whether this one takes a picture in a tool message.
    model_at(&server).call(&asked, &deltas).await.unwrap();
    let in_the_result = model_at(&server).with_pictures_in(PicturePlace::ToolResult);
    in_the_result.call(&asked, &deltas).await.unwrap();

    let sent = server.requests();
    let [first, second] = [0, 1].map(|call| &sent[call].body["messages"]);
    assert_eq!(first[1]["content"], "shot.png");
    assert_eq!(first[2]["content"][1]["type"], "image_url");
    assert_eq!(second[1]["content"][1]["type"], "image_url");
    assert_eq!(second.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_server_without_a_key_gets_no_authorization_header() {
    let server = ScriptedServer::start(vec![Reply::stream(REASONING_TEXT)]).await;
    let model = OpenaiCompatibleModel::new("example-flash", server.base_url(), None).unwrap();
    let (deltas, _receiver) = DeltaSink::channel();

    model
        .call(&request(vec![ask("hi")]), &deltas)
        .await
        .unwrap();

    assert_eq!(server.requests()[0].header("authorization"), None);
}

#[tokio::test]
async fn a_text_reply_is_whole_with_its_usage_and_its_text_streamed_in_order() {
    let server = ScriptedServer::start(vec![Reply::stream(REASONING_TEXT)]).await;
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
    assert_eq!(reply.model, "example-flash");
    assert_eq!(
        reply.usage,
        Some(Usage {
            input_tokens: 120,
            cache_read_tokens: 900,
            cache_write_tokens: 0,
            output_tokens: 31,
        })
    );
    assert_eq!(
        received(&mut receiver),
        ["The tests ", "pass. Caf\u{e9} is open."]
    );
    assert_eq!(
        reply.provider_content.message,
        json!({
            "role": "assistant",
            "content": "The tests pass. Caf\u{e9} is open.",
            "reasoning_content": "The user asks about the tests.",
        })
    );
}

#[tokio::test]
async fn a_tool_call_is_parsed_and_its_reasoning_and_arguments_kept_as_written() {
    let server = ScriptedServer::start(vec![Reply::stream(REASONING_TOOL_CALL)]).await;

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
                id: "call_0_example".to_owned(),
                name: "shell".to_owned(),
                input: json!({"command": "python -m pytest tests", "timeout_seconds": 60}),
            },
        ]
    );
    assert_eq!(reply.provider_content.provider, Provider::OpenaiCompatible);
    assert_eq!(
        reply.provider_content.message,
        json!({
            "role": "assistant",
            "content": "Running the tests.",
            "reasoning_content": "The test file comes first.",
            "tool_calls": [{"id": "call_0_example", "type": "function", "function": {
                "name": "shell",
                "arguments": "{\"timeout_seconds\": 60, \"command\": \"python -m pytest tests\"}",
            }}],
        })
    );
}

// The next request must carry the earlier reply as it was rebuilt, reasoning included, followed
// by one tool message per result.
#[tokio::test]
async fn the_reply_goes_back_unchanged_with_the_tool_results() {
    let server = ScriptedServer::start(vec![
        Reply::stream(REASONING_TOOL_CALL),
        Reply::stream(REASONING_TEXT),
    ])
    .await;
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
                call_id: "call_0_example".to_owned(),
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
    assert_eq!(messages[2], stored);
    assert_eq!(
        messages[3],
        json!({"role": "tool", "tool_call_id": "call_0_example", "content": "exit code 0"})
    );
    assert_eq!(messages.as_array().map(Vec::len), Some(4));
}

#[tokio::test]
async fn a_reply_that_stops_with_tool_calls_wants_them_run_and_keeps_their_extra_fields() {
    let server = ScriptedServer::start(vec![Reply::stream(STOP_WITH_TOOL_CALL)]).await;

    let reply = call(&server, &request(vec![ask("List the files.")]))
        .await
        .unwrap();

    assert_eq!(reply.stop, StopReason::ToolUse);
    assert_eq!(
        reply.blocks,
        [Block::ToolCall {
            id: "call-example-a".to_owned(),
            name: "shell".to_owned(),
            input: json!({"command": "ls"}),
        }]
    );
    assert_eq!(
        reply.provider_content.message["tool_calls"][0]["extra_content"],
        json!({"google": {"thought_signature": "ZXhhbXBsZS1zaWduYXR1cmU="}})
    );
    assert_eq!(
        reply.usage,
        Some(Usage {
            input_tokens: 300,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            output_tokens: 12,
        })
    );
}

#[tokio::test]
async fn a_reply_with_no_token_counts_has_unknown_usage() {
    let server = ScriptedServer::start(vec![Reply::stream(NO_USAGE)]).await;
    let (deltas, _receiver) = DeltaSink::channel();

    let reply = model_at(&server)
        .call(&request(vec![ask("hi")]), &deltas)
        .await
        .unwrap();

    assert_eq!(reply.usage, None);
    assert_eq!(deltas.usage_seen(), None);
}

#[tokio::test]
async fn a_reply_refused_after_its_token_counts_still_reports_them() {
    // The counts arrive, then the reply turns out to repeat a call id.
    let stream = REPEATED_CALL_ID.replace(
        "data: [DONE]",
        "data: {\"model\":\"example-local\",\"choices\":[],\"usage\":{\"prompt_tokens\":50,\"completion_tokens\":7}}\n\ndata: [DONE]",
    );
    let server = ScriptedServer::start(vec![Reply::stream(&stream)]).await;
    let (deltas, _receiver) = DeltaSink::channel();

    let failure = model_at(&server)
        .call(&request(vec![ask("hi")]), &deltas)
        .await
        .unwrap_err();

    assert!(matches!(failure, ModelFailure::BadReply { .. }));
    assert_eq!(
        deltas.usage_seen(),
        Some(Usage {
            input_tokens: 50,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            output_tokens: 7,
        })
    );
}

#[tokio::test]
async fn two_tool_calls_with_the_same_id_are_a_bad_reply() {
    let server = ScriptedServer::start(vec![Reply::stream(REPEATED_CALL_ID)]).await;
    let failure = call(&server, &request(vec![ask("hi")])).await.unwrap_err();
    assert_eq!(
        failure,
        ModelFailure::BadReply {
            message: "two tool calls share the id \"call_1\"".to_owned()
        }
    );
}

#[tokio::test]
async fn a_stream_that_stops_before_its_end_marker_is_a_lost_connection() {
    let server = ScriptedServer::start(vec![Reply::stream(CUT_OFF)]).await;
    let failure = call(&server, &request(vec![ask("hi")])).await.unwrap_err();
    assert_eq!(failure, ModelFailure::ConnectionLost);
}

#[tokio::test]
async fn an_error_inside_a_stream_is_the_failure_its_status_names() {
    let server = ScriptedServer::start(vec![Reply::stream(ERROR_MID_STREAM)]).await;
    let failure = call(&server, &request(vec![ask("hi")])).await.unwrap_err();
    assert_eq!(failure, ModelFailure::ServerError);
}

#[tokio::test]
async fn error_statuses_map_to_named_failures() {
    let cases = [
        (
            Reply::status(
                429,
                r#"{"error":{"message":"Rate limit reached","type":"rate_limit_error","code":"rate_limit_exceeded"}}"#,
            )
            .with_header("retry-after", "12"),
            ModelFailure::RateLimited {
                retry_after_ms: Some(12_000),
            },
        ),
        (
            Reply::status(
                402,
                r#"{"error":{"message":"Insufficient Balance","type":"unknown_error","param":null,"code":"invalid_request_error"}}"#,
            ),
            ModelFailure::QuotaExhausted,
        ),
        (
            Reply::status(
                429,
                r#"{"error":{"message":"You exceeded your current quota.","type":"insufficient_quota","code":"insufficient_quota"}}"#,
            ),
            ModelFailure::QuotaExhausted,
        ),
        (
            Reply::status(503, r#"{"error":{"message":"Server overloaded"}}"#),
            ModelFailure::Overloaded,
        ),
        (
            Reply::status(
                401,
                r#"{"error":{"message":"Authentication Fails","type":"authentication_error","code":"invalid_request_error"}}"#,
            ),
            ModelFailure::AuthFailed,
        ),
        (
            Reply::status(
                400,
                r#"{"error":{"message":"This model's maximum context length is 131072 tokens. However, you requested 150000 tokens.","type":"invalid_request_error","code":"invalid_request_error"}}"#,
            ),
            ModelFailure::ContextTooLong,
        ),
        (
            Reply::status(
                422,
                r#"{"error":{"message":"max_tokens must be at most 393216","type":"invalid_request_error","code":"invalid_request_error"}}"#,
            ),
            ModelFailure::BadRequest {
                message: "max_tokens must be at most 393216".to_owned(),
            },
        ),
        (
            Reply::status(502, "<html>Bad gateway</html>"),
            ModelFailure::ServerError,
        ),
        // A wrong base URL gets the web server's own page, which says so.
        (
            Reply::status(404, "404 page not found\n"),
            ModelFailure::ModelNotFound {
                message: "404 page not found".to_owned(),
            },
        ),
        (
            Reply::status(404, r#"{"detail":"Not Found"}"#),
            ModelFailure::ModelNotFound {
                message: "Not Found".to_owned(),
            },
        ),
        (
            Reply::status(
                404,
                r#"{"error":{"message":"The model `example-flash` does not exist","type":"invalid_request_error","code":"model_not_found"}}"#,
            ),
            ModelFailure::ModelNotFound {
                message: "The model `example-flash` does not exist".to_owned(),
            },
        ),
    ];
    for (reply, failure) in cases {
        let server = ScriptedServer::start(vec![reply]).await;
        assert_eq!(call(&server, &request(vec![ask("hi")])).await, Err(failure));
    }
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
    let model =
        OpenaiCompatibleModel::new("example-flash", "https://api.example.com", Some(KEY)).unwrap();
    let shown = format!("{model:?}");
    assert!(!shown.contains(KEY), "{shown}");
}

#[test]
fn a_base_url_with_a_password_is_refused() {
    let refused = OpenaiCompatibleModel::new(
        "example-flash",
        "https://user:secret@api.example.com",
        Some(KEY),
    );
    assert_eq!(refused.unwrap_err(), SetupError::CredentialsInBaseUrl);
}

#[test]
fn a_key_that_cannot_go_in_a_header_is_refused() {
    let refused =
        OpenaiCompatibleModel::new("example-flash", "https://api.example.com", Some("a\nb"));
    assert_eq!(refused.unwrap_err(), SetupError::InvalidApiKey);
}

#[tokio::test]
async fn a_server_that_quotes_the_key_never_gets_it_into_the_failure() {
    let quoted = format!("Invalid header: Bearer {KEY}");
    let hidden = "Invalid header: Bearer [API key]".to_owned();
    let cases = [
        (
            Reply::status(
                400,
                json!({"error": {"message": quoted, "code": "invalid_request_error"}}).to_string(),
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
                "data: {}\n\n",
                json!({"error": {"code": 400, "message": quoted}})
            )),
            ModelFailure::BadRequest { message: hidden },
        ),
    ];
    for (reply, failure) in cases {
        let server = ScriptedServer::start(vec![reply]).await;
        assert_eq!(call(&server, &request(vec![ask("hi")])).await, Err(failure));
    }
}
