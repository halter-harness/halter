//! Calls the Responses adapter against a local server that replays stored, made-up streams.

#[path = "support/scripted_server.rs"]
mod scripted_server;

use halter_core::model::{
    Block, DeltaSink, Effort, Message, ModelClient, ModelFailure, ModelReply, ModelRequest,
    Provider, StopReason, ToolResult, Usage,
};
use halter_core::tool::ToolSpec;
use halter_models::{OpenaiResponsesModel, SetupError};
use scripted_server::{Reply, ScriptedServer};
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

const TEXT: &str = include_str!("fixtures/openai_responses/text.sse");
const TOOL_CALLS: &str = include_str!("fixtures/openai_responses/tool_calls.sse");
const OUTPUT_LIMIT: &str = include_str!("fixtures/openai_responses/output_limit.sse");
const CUT_OFF: &str = include_str!("fixtures/openai_responses/cut_off.sse");
const FAILED: &str = include_str!("fixtures/openai_responses/failed.sse");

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

fn model_at(server: &ScriptedServer) -> OpenaiResponsesModel {
    OpenaiResponsesModel::new("example-model", Some(server.base_url()), Some(KEY))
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
    let server = ScriptedServer::start(vec![Reply::stream(TEXT)]).await;

    call(&server, &request(vec![ask("Do the tests pass?")]))
        .await
        .unwrap();

    let sent = &server.requests()[0];
    assert_eq!(sent.path, "/responses");
    assert_eq!(
        sent.header("authorization"),
        Some("Bearer sk-made-up-key-for-tests")
    );
    assert_eq!(sent.header("content-type"), Some("application/json"));
    assert_eq!(
        sent.body,
        json!({
            "model": "example-model",
            "input": [
                {"role": "developer", "content": "You are a test."},
                {"role": "user", "content": "Do the tests pass?"},
            ],
            "max_output_tokens": 64_000,
            "store": false,
            "stream": true,
            "tools": [{
                "type": "function",
                "name": "shell",
                "description": "Run a command.",
                "parameters": {"type": "object", "properties": {"command": {"type": "string"}}},
                "strict": false,
            }],
            "reasoning": {"effort": "high"},
            "include": ["reasoning.encrypted_content"],
        })
    );
}

#[tokio::test]
async fn a_server_without_a_key_gets_no_authorization_header() {
    let server = ScriptedServer::start(vec![Reply::stream(TEXT)]).await;
    let model = OpenaiResponsesModel::new("example-model", Some(server.base_url()), None).unwrap();
    let (deltas, _receiver) = DeltaSink::channel();

    model
        .call(&request(vec![ask("hi")]), &deltas)
        .await
        .unwrap();

    assert_eq!(server.requests()[0].header("authorization"), None);
}

#[tokio::test]
async fn a_text_reply_is_whole_with_its_usage_its_items_and_its_text_streamed_in_order() {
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
    assert_eq!(reply.model, "example-model-2026-01-01");
    assert_eq!(reply.backend, None);
    let counts = Usage {
        input_tokens: 220,
        cache_read_tokens: 1024,
        cache_write_tokens: 256,
        output_tokens: 31,
    };
    assert_eq!(reply.usage, Some(counts));
    assert_eq!(deltas.usage_seen(), Some(counts));
    assert_eq!(
        received(&mut receiver),
        ["The tests ", "pass. Caf\u{e9} is open."]
    );
    assert_eq!(reply.provider_content.provider, Provider::OpenaiResponses);
    assert_eq!(
        reply.provider_content.message,
        json!([
            {"id": "rs_example_1", "type": "reasoning", "summary": [],
             "encrypted_content": "ZW5jcnlwdGVkLXJlYXNvbmluZy1leGFtcGxl"},
            {"id": "msg_example_1", "type": "message", "status": "completed",
             "role": "assistant", "phase": "final_answer",
             "content": [{"type": "output_text", "text": "The tests pass. Caf\u{e9} is open.",
                          "annotations": []}]},
        ])
    );
}

#[tokio::test]
async fn reasoning_a_message_and_two_calls_make_text_and_two_tool_calls() {
    let server = ScriptedServer::start(vec![Reply::stream(TOOL_CALLS)]).await;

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
                id: "call_example_a".to_owned(),
                name: "shell".to_owned(),
                input: json!({"command": "python -m pytest tests", "timeout_seconds": 60}),
            },
            Block::ToolCall {
                id: "call_example_b".to_owned(),
                name: "shell".to_owned(),
                input: json!({"command": "git status"}),
            },
        ]
    );
    // A host that reports no cache writes has them counted as 0.
    assert_eq!(
        reply.usage,
        Some(Usage {
            input_tokens: 160,
            cache_read_tokens: 640,
            cache_write_tokens: 0,
            output_tokens: 40,
        })
    );
    let items = reply.provider_content.message.as_array().unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(
        items[0]["content"],
        json!([{"type": "reasoning_text", "text": "The test file comes first."}])
    );
}

#[tokio::test]
async fn a_reply_cut_off_before_any_output_ends_at_the_output_limit() {
    let server = ScriptedServer::start(vec![Reply::stream(OUTPUT_LIMIT)]).await;

    let reply = call(&server, &request(vec![ask("hi")])).await.unwrap();

    assert_eq!(reply.stop, StopReason::OutputLimit);
    assert_eq!(reply.blocks, []);
    assert_eq!(reply.usage.map(|usage| usage.output_tokens), Some(16));
}

#[tokio::test]
async fn a_stream_that_stops_before_the_response_closes_is_a_lost_connection() {
    let server = ScriptedServer::start(vec![Reply::stream(CUT_OFF)]).await;
    let failure = call(&server, &request(vec![ask("hi")])).await.unwrap_err();
    assert_eq!(failure, ModelFailure::ConnectionLost);
}

// Some hosts send no end marker after the closing event, so nothing after it is waited for or
// read.
#[tokio::test]
async fn the_call_ends_at_the_closing_event() {
    let trailing = format!("{TEXT}data: [DONE]\n\ndata: {{not json\n\n");
    let server = ScriptedServer::start(vec![Reply::stream(&trailing)]).await;

    let reply = call(&server, &request(vec![ask("hi")])).await.unwrap();

    assert_eq!(reply.stop, StopReason::EndTurn);
}

#[tokio::test]
async fn a_failed_response_is_a_failure_that_names_its_code() {
    let server = ScriptedServer::start(vec![Reply::stream(FAILED)]).await;
    let failure = call(&server, &request(vec![ask("hi")])).await.unwrap_err();
    assert_eq!(
        failure,
        ModelFailure::BadRequest {
            message: "invalid_prompt: The prompt was flagged.".to_owned()
        }
    );
}

#[tokio::test]
async fn an_error_event_in_the_stream_is_the_failure_its_code_names() {
    let stream = CUT_OFF.to_owned()
        + "event: error\ndata: {\"type\":\"error\",\"code\":\"server_error\",\
           \"message\":\"Something went wrong.\",\"sequence_number\":2}\n\n";
    let server = ScriptedServer::start(vec![Reply::stream(&stream)]).await;
    let failure = call(&server, &request(vec![ask("hi")])).await.unwrap_err();
    assert_eq!(failure, ModelFailure::ServerError);
}

#[tokio::test]
async fn error_statuses_map_to_named_failures() {
    let body = |message: &str| {
        json!({"error": {"message": message, "type": "invalid_request_error", "code": null}})
            .to_string()
    };
    let coded = |code: &str, message: &str| {
        json!({"error": {"message": message, "type": "invalid_request_error", "code": code}})
            .to_string()
    };
    for (reply, failure) in [
        (
            Reply::status(429, coded("insufficient_quota", "No credit left.")),
            ModelFailure::QuotaExhausted,
        ),
        (
            Reply::status(400, coded("context_length_exceeded", "Too long.")),
            ModelFailure::ContextTooLong,
        ),
        (
            Reply::status(400, coded("unknown_parameter", "Unknown parameter: 'x'.")),
            ModelFailure::BadRequest {
                message: "unknown_parameter: Unknown parameter: 'x'.".to_owned(),
            },
        ),
        (
            Reply::status(404, coded("model_not_found", "No such model.")),
            ModelFailure::ModelNotFound {
                message: "No such model.".to_owned(),
            },
        ),
        (
            Reply::status(401, body("bad key")),
            ModelFailure::AuthFailed,
        ),
        (
            Reply::status(404, body("The model does not exist.")),
            ModelFailure::ModelNotFound {
                message: "The model does not exist.".to_owned(),
            },
        ),
        (
            Reply::status(429, body("slow down")).with_header("retry-after", "2"),
            ModelFailure::RateLimited {
                retry_after_ms: Some(2000),
            },
        ),
        (
            Reply::status(400, body("Unknown parameter.")),
            ModelFailure::BadRequest {
                message: "Unknown parameter.".to_owned(),
            },
        ),
        (Reply::status(500, body("oops")), ModelFailure::ServerError),
        (Reply::status(503, "busy"), ModelFailure::Overloaded),
    ] {
        let server = ScriptedServer::start(vec![reply]).await;
        assert_eq!(
            call(&server, &request(vec![ask("hi")])).await.unwrap_err(),
            failure
        );
    }
}

#[tokio::test]
async fn the_reply_goes_back_as_its_own_items_with_the_tool_results_after() {
    let server = ScriptedServer::start(vec![Reply::stream(TOOL_CALLS), Reply::stream(TEXT)]).await;
    let first = call(&server, &request(vec![ask("Run the tests.")]))
        .await
        .unwrap();
    let stored = first.provider_content.message.as_array().unwrap().clone();

    let follow_up = request(vec![
        ask("Run the tests."),
        Message::Assistant {
            blocks: first.blocks,
            provider_content: Some(first.provider_content),
            earlier_changed: false,
        },
        Message::ToolResults {
            results: vec![
                ToolResult {
                    call_id: "call_example_a".to_owned(),
                    output: "exit code 0".to_owned(),
                    is_error: false,
                    cleared: false,
                    cleared_line: None,
                    pictures: Vec::new(),
                },
                ToolResult {
                    call_id: "call_example_b".to_owned(),
                    output: "nothing to commit".to_owned(),
                    is_error: false,
                    cleared: false,
                    cleared_line: None,
                    pictures: Vec::new(),
                },
            ],
        },
    ]);
    call(&server, &follow_up).await.unwrap();

    let input = &server.requests()[1].body["input"];
    let items = input.as_array().unwrap();
    // The reply's four items, reasoning first, then the two results.
    assert_eq!(items.len(), 8);
    assert_eq!(items[2..6], stored[..]);
    assert_eq!(
        items[items.len() - 2..],
        [
            json!({"type": "function_call_output", "call_id": "call_example_a",
                   "output": "exit code 0"}),
            json!({"type": "function_call_output", "call_id": "call_example_b",
                   "output": "nothing to commit"}),
        ]
    );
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
    let waited = paused_at.elapsed().as_secs_f64();
    assert!((waited - 300.0).abs() < 0.5, "{waited}");
}

#[test]
fn the_key_never_shows_in_debug_output() {
    let model =
        OpenaiResponsesModel::new("example-model", Some("https://api.example.com"), Some(KEY))
            .unwrap();
    let shown = format!("{model:?}");
    assert!(!shown.contains(KEY), "{shown}");
}

#[test]
fn a_base_url_with_a_password_is_refused() {
    let refused = OpenaiResponsesModel::new(
        "example-model",
        Some("https://user:secret@api.example.com"),
        Some(KEY),
    );
    assert_eq!(refused.unwrap_err(), SetupError::CredentialsInBaseUrl);
}

#[test]
fn a_key_that_cannot_go_in_a_header_is_refused() {
    let refused = OpenaiResponsesModel::new("example-model", None, Some("a\nb"));
    assert_eq!(refused.unwrap_err(), SetupError::InvalidApiKey);
}

#[tokio::test]
async fn a_server_that_quotes_the_key_never_gets_it_into_the_failure() {
    let quoted = format!("Invalid header: Bearer {KEY}");
    let hidden = "invalid_value: Invalid header: Bearer [API key]".to_owned();
    let cases = [
        (
            Reply::status(
                400,
                json!({"error": {"message": quoted, "type": "invalid_request_error", "code": "invalid_value"}})
                    .to_string(),
            ),
            ModelFailure::BadRequest {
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
                json!({"type": "error", "code": "invalid_value", "message": quoted})
            )),
            ModelFailure::BadRequest { message: hidden },
        ),
    ];
    for (reply, failure) in cases {
        let server = ScriptedServer::start(vec![reply]).await;
        assert_eq!(call(&server, &request(vec![ask("hi")])).await, Err(failure));
    }
}
