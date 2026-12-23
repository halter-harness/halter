//! Writes a model request as the body of a chat completions call.

use halter_core::model::{Block, Message, ModelRequest, Provider, ToolResult};
use halter_core::tool::ToolSpec;
use serde_json::{Value, json};

/// The JSON body for one streamed call to `model`.
pub(super) fn body(model: &str, request: &ModelRequest) -> Value {
    let mut body = json!({
        "model": model,
        "messages": messages(&request.system, &request.messages),
        "max_tokens": request.max_output_tokens,
        "stream": true,
        // Without this a streamed reply carries no token counts at all.
        "stream_options": {"include_usage": true},
    });
    if !request.tools.is_empty() {
        body["tools"] = request.tools.iter().map(tool).collect();
    }
    if let Some(effort) = request.effort {
        // Effort's own names are the ones this field takes. A server that knows fewer levels
        // maps the rest or refuses the request with a message that says so.
        body["reasoning_effort"] = json!(effort);
    }
    body
}

fn tool(spec: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": spec.name,
            "description": spec.description,
            "parameters": spec.input_schema,
        },
    })
}

/// The system prompt as the first message, then the conversation.
fn messages(system: &str, messages: &[Message]) -> Vec<Value> {
    let mut written = vec![json!({"role": "system", "content": system})];
    for message in messages {
        match message {
            Message::User { text } => add_user(&mut written, text),
            Message::Assistant {
                blocks,
                provider_content,
                ..
            } => written.push(match provider_content.provider {
                // Sent back as it was rebuilt from the stream, reasoning fields included,
                // because DeepSeek and others refuse a tool-using history without them.
                Provider::OpenaiCompatible => provider_content.message.clone(),
                Provider::Anthropic | Provider::OpenaiResponses => assistant_from_blocks(blocks),
            }),
            Message::ToolResults { results } => written.extend(results.iter().map(tool_result)),
        }
    }
    written
}

/// Adds a user message. Two in a row, such as when a prompt ended with no complete reply and
/// the next one followed, become one, because some servers refuse two user messages in a row.
fn add_user(written: &mut Vec<Value>, text: &str) {
    if let Some(last) = written.last_mut()
        && last["role"] == "user"
        && let Some(Value::String(earlier)) = last.get_mut("content")
    {
        earlier.push_str("\n\n");
        earlier.push_str(text);
        return;
    }
    written.push(json!({"role": "user", "content": text}));
}

/// One tool message. The format has no flag for a failed call, so the output text alone tells
/// the model that the call failed.
fn tool_result(result: &ToolResult) -> Value {
    json!({"role": "tool", "tool_call_id": result.call_id, "content": result.shown()})
}

/// An assistant message rebuilt from the plain blocks, for a reply that another provider wrote.
fn assistant_from_blocks(blocks: &[Block]) -> Value {
    let mut content = String::new();
    let mut tool_calls = Vec::new();
    for block in blocks {
        match block {
            Block::Text { text } => content.push_str(text),
            Block::ToolCall { id, name, input } => {
                tool_calls.push(tool_call(id, name, &input.to_string()));
            }
            // A server whose chat template parses arguments would refuse the text that was not
            // valid JSON. The call's result already tells the model what was wrong.
            Block::MalformedToolCall { id, name, .. } => tool_calls.push(tool_call(id, name, "{}")),
        }
    }
    let mut message = json!({"role": "assistant", "content": content});
    // Some servers refuse an empty list of tool calls, so a reply without any leaves it out.
    if !tool_calls.is_empty() {
        message["tool_calls"] = Value::Array(tool_calls);
    }
    message
}

fn tool_call(id: &str, name: &str, arguments: &str) -> Value {
    json!({
        "id": id,
        "type": "function",
        "function": {"name": name, "arguments": arguments},
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turn_requests::{turn_requests, with_clears_of};
    use halter_core::model::{Effort, ProviderContent};

    /// The bytes a value is sent as. Two values can be equal and still be sent as different
    /// bytes, and the cache reads bytes.
    fn sent(value: &Value) -> String {
        value.to_string()
    }

    /// Whether `after`'s messages start with every byte of `before`'s. The last message of
    /// `before` may have grown, since two user messages in a row are sent as one text.
    fn starts_with(after: &[Value], before: &[Value]) -> bool {
        let Some((last, earlier)) = before.split_last() else {
            return true;
        };
        let Some(grown_last) = after.get(earlier.len()) else {
            return false;
        };
        let same_start = earlier
            .iter()
            .zip(after)
            .all(|(one, other)| sent(one) == sent(other));
        let last_kept = sent(last) == sent(grown_last)
            || last["role"] == "user"
                && grown_last["role"] == "user"
                && grown_last["content"]
                    .as_str()
                    .zip(last["content"].as_str())
                    .is_some_and(|(grown, kept)| grown.starts_with(kept));
        same_start && last_kept
    }

    // The cache is read up to the first byte that differs, so a change to an earlier part makes
    // every later turn pay for the whole history again.
    #[test]
    fn each_turns_body_starts_with_everything_the_turn_before_sent() {
        let requests = turn_requests();
        assert_eq!(requests.len(), 9);
        let mut clears = 0;
        for pair in requests.windows(2) {
            // Across a clear the body changes once, at the first cleared result, so the earlier
            // body is compared with its results cleared the same way.
            let marked = with_clears_of(&pair[0], &pair[1]);
            clears += usize::from(marked != pair[0]);
            let (before, after) = (
                &body("example-flash", &marked),
                &body("example-flash", &pair[1]),
            );
            assert_eq!(before["tools"].to_string(), after["tools"].to_string());
            let earlier = before["messages"].as_array().expect("a body has messages");
            let later = after["messages"].as_array().expect("a body has messages");
            assert!(later.len() > earlier.len() || later != earlier);
            assert!(starts_with(later, earlier), "{before}\n{after}");
        }
        assert_eq!(clears, 2, "the made-up session clears twice");
    }

    fn ask(text: &str) -> Message {
        Message::User {
            text: text.to_owned(),
        }
    }

    fn request(messages: Vec<Message>) -> ModelRequest {
        ModelRequest {
            system: "Be brief.".to_owned(),
            tools: Vec::new(),
            messages,
            max_output_tokens: 1000,
            effort: None,
        }
    }

    #[test]
    fn the_body_streams_with_usage_and_leaves_out_what_is_not_set() {
        let body = body("example-model", &request(Vec::new()));
        assert_eq!(
            body,
            json!({
                "model": "example-model",
                "messages": [{"role": "system", "content": "Be brief."}],
                "max_tokens": 1000,
                "stream": true,
                "stream_options": {"include_usage": true},
            })
        );
    }

    #[test]
    fn each_effort_goes_out_under_its_own_name() {
        for (effort, name) in [
            (Effort::Low, "low"),
            (Effort::Medium, "medium"),
            (Effort::High, "high"),
            (Effort::XHigh, "xhigh"),
            (Effort::Max, "max"),
        ] {
            let mut asked = request(Vec::new());
            asked.effort = Some(effort);
            assert_eq!(body("m", &asked)["reasoning_effort"], name);
        }
    }

    #[test]
    fn tool_results_become_one_tool_message_each_in_order() {
        let asked = request(vec![Message::ToolResults {
            results: vec![
                ToolResult {
                    call_id: "call_a".to_owned(),
                    output: "ok".to_owned(),
                    is_error: false,
                    cleared: false,
                    cleared_line: None,
                    pictures: Vec::new(),
                },
                ToolResult {
                    call_id: "call_b".to_owned(),
                    output: "exit status 1".to_owned(),
                    is_error: true,
                    cleared: false,
                    cleared_line: None,
                    pictures: Vec::new(),
                },
            ],
        }]);
        assert_eq!(
            body("m", &asked)["messages"],
            json!([
                {"role": "system", "content": "Be brief."},
                {"role": "tool", "tool_call_id": "call_a", "content": "ok"},
                {"role": "tool", "tool_call_id": "call_b", "content": "exit status 1"},
            ])
        );
    }

    #[test]
    fn a_cleared_result_is_sent_as_the_cleared_line() {
        let asked = request(vec![Message::ToolResults {
            results: vec![ToolResult {
                call_id: "call_a".to_owned(),
                output: "a long old output".to_owned(),
                is_error: false,
                cleared: true,
                cleared_line: None,
                pictures: Vec::new(),
            }],
        }]);
        assert_eq!(
            body("m", &asked)["messages"][1],
            json!({"role": "tool", "tool_call_id": "call_a", "content": halter_core::model::CLEARED_LINE})
        );
    }

    #[test]
    fn a_reply_from_another_provider_is_rebuilt_from_its_blocks() {
        let asked = request(vec![Message::Assistant {
            blocks: vec![
                Block::Text {
                    text: "Looking.".to_owned(),
                },
                Block::ToolCall {
                    id: "toolu_1".to_owned(),
                    name: "shell".to_owned(),
                    input: json!({"command": "ls"}),
                },
                Block::MalformedToolCall {
                    id: "toolu_2".to_owned(),
                    name: "shell".to_owned(),
                    arguments: "{\"command\": ".to_owned(),
                    error: "EOF while parsing".to_owned(),
                },
            ],
            provider_content: ProviderContent {
                provider: Provider::Anthropic,
                message: json!({"role": "assistant", "content": [{"type": "thinking"}]}),
            },
            earlier_changed: false,
        }]);
        assert_eq!(
            body("m", &asked)["messages"][1],
            json!({
                "role": "assistant",
                "content": "Looking.",
                "tool_calls": [
                    {"id": "toolu_1", "type": "function",
                     "function": {"name": "shell", "arguments": "{\"command\":\"ls\"}"}},
                    {"id": "toolu_2", "type": "function",
                     "function": {"name": "shell", "arguments": "{}"}},
                ],
            })
        );
    }

    #[test]
    fn user_messages_in_a_row_become_one() {
        let asked = request(vec![ask("Fix the test."), ask("Use the dates module.")]);
        assert_eq!(
            body("m", &asked)["messages"],
            json!([
                {"role": "system", "content": "Be brief."},
                {"role": "user", "content": "Fix the test.\n\nUse the dates module."},
            ])
        );
    }

    #[test]
    fn a_user_message_after_tool_results_stays_apart() {
        let asked = request(vec![
            Message::ToolResults {
                results: vec![ToolResult {
                    call_id: "call_a".to_owned(),
                    output: "ok".to_owned(),
                    is_error: false,
                    cleared: false,
                    cleared_line: None,
                    pictures: Vec::new(),
                }],
            },
            ask("Now commit."),
        ]);
        assert_eq!(
            body("m", &asked)["messages"][2],
            json!({"role": "user", "content": "Now commit."})
        );
    }

    #[test]
    fn a_rebuilt_reply_with_only_text_has_no_tool_call_list() {
        let asked = request(vec![Message::Assistant {
            blocks: vec![Block::Text {
                text: "Done.".to_owned(),
            }],
            provider_content: ProviderContent {
                provider: Provider::Anthropic,
                message: Value::Null,
            },
            earlier_changed: false,
        }]);
        assert_eq!(
            body("m", &asked)["messages"][1],
            json!({"role": "assistant", "content": "Done."})
        );
    }
}
