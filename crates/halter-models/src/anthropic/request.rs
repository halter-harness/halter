//! Writes a model request as the body of a Messages API call.

use halter_core::model::{Block, Message, ModelRequest, Provider, ProviderContent, ToolResult};
use halter_core::picture::Picture;
use halter_core::tool::ToolSpec;
use serde_json::{Map, Value, json};

use crate::picture_data::{base64, media_type};

/// The beta the server-side clearing of old tool results needs.
pub(super) const CLEARING_BETA: &str = "context-management-2025-06-27";

/// The request size, in tokens, past which the server clears. Every request that asks for a
/// clear is meant to get it, and this is low enough that every request is past it.
const CLEARING_TRIGGER_TOKENS: u64 = 1;

/// The JSON body for one streamed call to `model`.
///
/// Old results the record has cleared are sent unchanged, and the body asks the server to clear
/// them, because the API refuses a history whose earlier turns changed once thinking comes
/// back. The server clears the oldest results first and keeps the rest, so it is asked to keep
/// every result after the last cleared one.
pub(super) fn body(model: &str, request: &ModelRequest) -> Value {
    let mut body = json!({
        "model": model,
        "max_tokens": request.max_output_tokens,
        "stream": true,
        "system": request.system,
        "messages": messages(&request.messages),
        // The model decides how much to think. Left out, some models would not think at all.
        "thinking": {"type": "adaptive"},
        // One mark at the top level lets the API place the cache breakpoint at the end of the
        // request, so each turn reads the history before it from the cache.
        "cache_control": {"type": "ephemeral"},
    });
    if !request.tools.is_empty() {
        body["tools"] = request.tools.iter().map(tool).collect();
    }
    if let Some(effort) = request.effort {
        body["output_config"] = json!({"effort": effort.name()});
    }
    let (cleared, kept) = cleared_and_kept(request);
    if cleared > 0 {
        body["context_management"] = json!({"edits": [{
            "type": "clear_tool_uses_20250919",
            "trigger": {"type": "input_tokens", "value": CLEARING_TRIGGER_TOKENS},
            "keep": {"type": "tool_uses", "value": kept},
        }]});
    }
    body
}

/// How many tool results in the request the record has cleared, and how many it keeps.
pub(super) fn cleared_and_kept(request: &ModelRequest) -> (u64, u64) {
    let results = request.messages.iter().flat_map(|message| match message {
        Message::ToolResults { results } => results.as_slice(),
        Message::User { .. } | Message::Assistant { .. } => &[],
    });
    let (cleared, kept): (Vec<&ToolResult>, Vec<&ToolResult>) =
        results.partition(|result| result.cleared);
    (cleared.len() as u64, kept.len() as u64)
}

fn tool(spec: &ToolSpec) -> Value {
    json!({
        "name": spec.name,
        "description": spec.description,
        "input_schema": spec.input_schema,
    })
}

/// The messages in the API's shape. Two user messages in a row, such as tool results followed
/// by the next prompt, become one, because the API wants the roles to take turns.
fn messages(messages: &[Message]) -> Vec<Value> {
    let mut written: Vec<Value> = Vec::new();
    for message in messages {
        let next = match message {
            Message::User { text, pictures } => user(
                std::iter::once(json!({"type": "text", "text": text}))
                    .chain(pictures.iter().map(picture))
                    .collect(),
            ),
            Message::Assistant {
                blocks,
                provider_content,
                earlier_changed,
            } => match own(provider_content.as_ref()) {
                // Sent back exactly as it arrived, thinking blocks and their signatures included,
                // because the API refuses a history whose reasoning was changed. It refuses thinking
                // that came after something that has changed too, so that is left out whole.
                Some(message) if *earlier_changed => without_thinking(message.clone()),
                Some(message) => message.clone(),
                None => assistant_from_blocks(blocks),
            },
            Message::ToolResults { results } => user(results.iter().map(tool_result).collect()),
        };
        match written.last_mut() {
            Some(last) if is_user(last) && is_user(&next) => append_content(last, next),
            _ => written.push(next),
        }
    }
    written
}

/// The model's own copy of a reply, when it came in this format.
fn own(content: Option<&ProviderContent>) -> Option<&Value> {
    content
        .filter(|content| content.provider == Provider::Anthropic)
        .map(|content| &content.message)
}

/// An assistant message with none of its thinking, which leaves its text and its tool calls.
fn without_thinking(mut message: Value) -> Value {
    if let Some(content) = message["content"].as_array_mut() {
        content.retain(|block| block["type"] != "thinking" && block["type"] != "redacted_thinking");
    }
    message
}

fn user(content: Vec<Value>) -> Value {
    json!({"role": "user", "content": Value::Array(content)})
}

fn is_user(message: &Value) -> bool {
    message["role"] == "user"
}

fn append_content(message: &mut Value, mut next: Value) {
    if let (Some(content), Value::Array(more)) =
        (message["content"].as_array_mut(), next["content"].take())
    {
        content.extend(more);
    }
}

/// One tool result, its pictures inside it. A cleared one keeps them, as it keeps its text.
fn tool_result(result: &ToolResult) -> Value {
    let content = if result.pictures.is_empty() {
        json!(result.output)
    } else {
        std::iter::once(json!({"type": "text", "text": result.output}))
            .chain(result.pictures.iter().map(picture))
            .collect()
    };
    json!({
        "type": "tool_result",
        "tool_use_id": result.call_id,
        "content": content,
        "is_error": result.is_error,
    })
}

fn picture(picture: &Picture) -> Value {
    json!({"type": "image", "source": {
        "type": "base64",
        "media_type": media_type(picture),
        "data": base64(picture),
    }})
}

/// An assistant message rebuilt from the plain blocks, for a reply that another model wrote.
fn assistant_from_blocks(blocks: &[Block]) -> Value {
    let content: Vec<Value> = blocks
        .iter()
        .map(|block| match block {
            Block::Text { text } => json!({"type": "text", "text": text}),
            Block::ToolCall { id, name, input } => {
                json!({"type": "tool_use", "id": id, "name": name, "input": input})
            }
            // The API takes only an object as a tool's input. The call's result already tells
            // the model its arguments were not valid JSON.
            Block::MalformedToolCall { id, name, .. } => {
                json!({"type": "tool_use", "id": id, "name": name, "input": Map::new()})
            }
        })
        .collect();
    json!({"role": "assistant", "content": content})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture_data::made_up_picture;
    use crate::turn_requests::{compacted_request, turn_requests, with_clears_of};
    use halter_core::file_reader::request::PictureFormat;
    use halter_core::model::Effort;

    /// Each content block of a body's messages with its role, as the bytes the API reads. Two
    /// user messages in a row are sent as one, so the blocks, not the messages, are what must
    /// stay the same from turn to turn.
    fn blocks_in_order(body: &Value) -> Vec<String> {
        body["messages"]
            .as_array()
            .expect("a body has messages")
            .iter()
            .flat_map(|message| {
                let role = message["role"].to_string();
                message["content"]
                    .as_array()
                    .expect("every message's content is a list of blocks")
                    .iter()
                    .map(move |block| format!("{role} {block}"))
            })
            .collect()
    }

    // The cache is read up to the first byte that differs, so a change to an earlier part makes
    // every later turn pay for the whole history again. The API also refuses a history that
    // changed once thinking comes back, so a clear leaves the history as it was and asks the
    // server to clear.
    #[test]
    fn each_turns_body_starts_with_everything_the_turn_before_sent() {
        let requests = turn_requests();
        assert_eq!(requests.len(), 9);
        let mut clears = 0;
        for pair in requests.windows(2) {
            clears += usize::from(with_clears_of(&pair[0], &pair[1]) != pair[0]);
            let (before, after) = (
                &body("claude-example-1", &pair[0]),
                &body("claude-example-1", &pair[1]),
            );
            assert_eq!(before["system"].to_string(), after["system"].to_string());
            assert_eq!(before["tools"].to_string(), after["tools"].to_string());
            let (earlier, later) = (blocks_in_order(before), blocks_in_order(after));
            assert!(later.len() > earlier.len());
            assert_eq!(earlier[..], later[..earlier.len()]);
            let (cleared, kept) = cleared_and_kept(&pair[1]);
            if cleared == 0 {
                assert_eq!(after.get("context_management"), None);
            } else {
                assert_eq!(
                    after["context_management"]["edits"][0]["keep"]["value"],
                    kept
                );
            }
        }
        assert_eq!(clears, 2, "the made-up session clears twice");
    }

    #[test]
    fn a_picture_goes_inside_its_result_and_stays_there_once_cleared() {
        for cleared in [false, true] {
            let result = ToolResult {
                call_id: "a".to_owned(),
                output: "shot.png: picture, 640x480.".to_owned(),
                is_error: false,
                cleared,
                cleared_line: None,
                pictures: vec![made_up_picture(PictureFormat::Jpeg, &[1, 2])],
            };
            let asked = request(vec![Message::ToolResults {
                results: vec![result],
            }]);

            assert_eq!(
                body("claude-example-1", &asked)["messages"][0]["content"],
                json!([{
                    "type": "tool_result",
                    "tool_use_id": "a",
                    "content": [
                        {"type": "text", "text": "shot.png: picture, 640x480."},
                        {"type": "image", "source": {
                            "type": "base64", "media_type": "image/jpeg", "data": "AQI=",
                        }},
                    ],
                    "is_error": false,
                }])
            );
        }
    }

    #[test]
    fn a_users_picture_follows_its_text() {
        let asked = request(vec![Message::User {
            text: "What is wrong?".to_owned(),
            pictures: vec![made_up_picture(PictureFormat::Png, &[1, 2])],
        }]);
        assert_eq!(
            body("claude-example-1", &asked)["messages"][0],
            json!({"role": "user", "content": [
                {"type": "text", "text": "What is wrong?",},
                {"type": "image", "source": {
                    "type": "base64", "media_type": "image/png", "data": "AQI=",
                }},
            ]})
        );
    }

    #[test]
    fn the_server_is_asked_to_keep_every_result_after_the_last_cleared_one() {
        let result = |id: &str, cleared: bool| ToolResult {
            call_id: id.to_owned(),
            output: format!("output of {id}"),
            is_error: false,
            cleared,
            cleared_line: None,
            pictures: Vec::new(),
        };
        let asked = request(vec![
            user_text("go"),
            Message::ToolResults {
                results: vec![result("a", true), result("b", true)],
            },
            Message::ToolResults {
                results: vec![result("c", false)],
            },
        ]);

        let written = body("claude-example-1", &asked);

        assert_eq!(
            written["context_management"],
            json!({"edits": [{
                "type": "clear_tool_uses_20250919",
                "trigger": {"type": "input_tokens", "value": 1},
                "keep": {"type": "tool_uses", "value": 1},
            }]})
        );
        assert_eq!(
            written["messages"][0]["content"][1]["content"],
            "output of a"
        );
    }

    fn request(messages: Vec<Message>) -> ModelRequest {
        ModelRequest {
            system: "Be brief.".to_owned(),
            tools: Vec::new(),
            messages,
            max_output_tokens: 64_000,
            effort: None,
        }
    }

    fn user_text(text: &str) -> Message {
        Message::User {
            text: text.to_owned(),
            pictures: Vec::new(),
        }
    }

    #[test]
    fn a_plain_request_streams_with_adaptive_thinking_and_the_cache_mark() {
        let written = body("claude-example-1", &request(vec![user_text("hi")]));
        assert_eq!(
            written,
            json!({
                "model": "claude-example-1",
                "max_tokens": 64_000,
                "stream": true,
                "system": "Be brief.",
                "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}],
                "thinking": {"type": "adaptive"},
                "cache_control": {"type": "ephemeral"},
            })
        );
    }

    #[test]
    fn effort_goes_in_the_output_config_under_the_api_names() {
        for (effort, name) in [
            (Effort::Low, "low"),
            (Effort::Medium, "medium"),
            (Effort::High, "high"),
            (Effort::XHigh, "xhigh"),
            (Effort::Max, "max"),
        ] {
            let mut asked = request(vec![user_text("hi")]);
            asked.effort = Some(effort);
            assert_eq!(body("m", &asked)["output_config"], json!({"effort": name}));
        }
    }

    #[test]
    fn tools_are_sent_with_their_schemas() {
        let mut asked = request(vec![user_text("hi")]);
        asked.tools = vec![ToolSpec {
            name: "shell".to_owned(),
            description: "Run a command.".to_owned(),
            input_schema: json!({"type": "object"}),
        }];
        assert_eq!(
            body("m", &asked)["tools"],
            json!([{"name": "shell", "description": "Run a command.", "input_schema": {"type": "object"}}])
        );
    }

    #[test]
    fn an_anthropic_reply_goes_back_exactly_as_stored() {
        let stored = json!({"role": "assistant", "content": [
            {"type": "thinking", "thinking": "", "signature": "c2lnbmF0dXJl"},
            {"type": "text", "text": "Looking."},
        ]});
        let reply = Message::Assistant {
            blocks: vec![Block::Text {
                text: "something else".to_owned(),
            }],
            provider_content: Some(ProviderContent {
                provider: Provider::Anthropic,
                message: stored.clone(),
            }),
            earlier_changed: false,
        };
        let written = body("m", &request(vec![user_text("hi"), reply]));
        assert_eq!(written["messages"][1], stored);
    }

    #[test]
    fn a_reply_after_something_that_has_changed_goes_back_without_its_thinking() {
        let call = json!({"type": "tool_use", "id": "call_1", "name": "shell",
            "input": {"command": "ls"}});
        let stored = json!({"role": "assistant", "content": [
            {"type": "thinking", "thinking": "", "signature": "c2lnbmF0dXJl"},
            {"type": "text", "text": "Looking."},
            {"type": "redacted_thinking", "data": "aGlkZGVu"},
            call,
        ]});
        let reply = Message::Assistant {
            blocks: Vec::new(),
            provider_content: Some(ProviderContent {
                provider: Provider::Anthropic,
                message: stored,
            }),
            earlier_changed: true,
        };
        let written = body("m", &request(vec![user_text("hi"), reply]));
        assert_eq!(
            written["messages"][1],
            json!({"role": "assistant", "content": [{"type": "text", "text": "Looking."}, call]})
        );
    }

    #[test]
    fn another_providers_reply_is_rebuilt_from_its_blocks() {
        let reply = Message::Assistant {
            blocks: vec![
                Block::Text {
                    text: "Looking.".to_owned(),
                },
                Block::ToolCall {
                    id: "call_1".to_owned(),
                    name: "shell".to_owned(),
                    input: json!({"command": "ls"}),
                },
                Block::MalformedToolCall {
                    id: "call_2".to_owned(),
                    name: "shell".to_owned(),
                    arguments: "{\"command\":".to_owned(),
                    error: "EOF while parsing".to_owned(),
                },
            ],
            provider_content: Some(ProviderContent {
                provider: Provider::OpenaiCompatible,
                message: json!({"role": "assistant", "reasoning_content": "hidden"}),
            }),
            earlier_changed: false,
        };
        let written = body("m", &request(vec![user_text("hi"), reply]));
        assert_eq!(
            written["messages"][1],
            json!({"role": "assistant", "content": [
                {"type": "text", "text": "Looking."},
                {"type": "tool_use", "id": "call_1", "name": "shell", "input": {"command": "ls"}},
                {"type": "tool_use", "id": "call_2", "name": "shell", "input": {}},
            ]})
        );
    }

    #[test]
    fn tool_results_and_a_following_prompt_share_one_user_message() {
        let results = Message::ToolResults {
            results: vec![
                ToolResult {
                    call_id: "call_1".to_owned(),
                    output: "exit code 0".to_owned(),
                    is_error: false,
                    cleared: false,
                    cleared_line: None,
                    pictures: Vec::new(),
                },
                ToolResult {
                    call_id: "call_2".to_owned(),
                    output: "not run".to_owned(),
                    is_error: true,
                    cleared: false,
                    cleared_line: None,
                    pictures: Vec::new(),
                },
            ],
        };
        let written = body("m", &request(vec![results, user_text("next")]));
        assert_eq!(
            written["messages"],
            json!([{"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "call_1", "content": "exit code 0", "is_error": false},
                {"type": "tool_result", "tool_use_id": "call_2", "content": "not run", "is_error": true},
                {"type": "text", "text": "next"},
            ]}])
        );
    }

    #[test]
    fn a_compaction_leaves_calls_and_results_and_no_thinking_from_before_it() {
        let call = |id: &str| json!({"type": "tool_use", "id": id, "name": "shell", "input": {}});
        let thinking = json!({"type": "thinking", "thinking": "", "signature": "c2lnbmF0dXJl"});
        let reply = |id: &str| ProviderContent {
            provider: Provider::Anthropic,
            message: json!({"role": "assistant", "content": [thinking, call(id)]}),
        };
        let written = body("m", &compacted_request(&reply("call_2"), &reply("call_3")));
        let messages = written["messages"].as_array().expect("a body has messages");
        let texts = ["Fix it.", "Digest 1.", "The words."];
        assert_eq!(
            messages[0],
            json!({"role": "user", "content": texts.map(|text| json!({"type": "text", "text": text}))})
        );
        assert_eq!(
            messages[1],
            json!({"role": "assistant", "content": [call("call_2")]})
        );
        assert_eq!(messages[2]["content"][0]["tool_use_id"], "call_2");
        assert_eq!(
            messages[3],
            json!({"role": "assistant", "content": [thinking, call("call_3")]})
        );
        assert_eq!(messages[4]["content"][0]["tool_use_id"], "call_3");
        assert_eq!(messages.len(), 5);
    }
}
