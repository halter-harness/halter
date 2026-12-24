//! Writes a model request as the body of a Responses call.

use halter_core::model::{Block, Message, ModelRequest, Provider, ProviderContent, ToolResult};
use halter_core::picture::Picture;
use halter_core::tool::ToolSpec;
use serde_json::{Value, json};

use crate::picture_data::data_address;

/// The JSON body for one streamed call to `model`.
pub(super) fn body(model: &str, request: &ModelRequest) -> Value {
    let mut body = json!({
        "model": model,
        "input": input(&request.system, &request.messages),
        "max_output_tokens": request.max_output_tokens,
        // The session record is the only copy of the conversation. A copy on the server would
        // be deleted after a while, and a resume must not depend on it.
        "store": false,
        "stream": true,
    });
    if !request.tools.is_empty() {
        body["tools"] = request.tools.iter().map(tool).collect();
    }
    if let Some(effort) = request.effort {
        // Effort's own names are the ones this field takes.
        body["reasoning"] = json!({"effort": effort});
        // With nothing stored, the model's reasoning travels in each request, and this asks
        // for it by name on hosts that leave it out by default. Only a profile that names an
        // effort asks, because OpenAI refuses it for a model that does not reason.
        body["include"] = json!(["reasoning.encrypted_content"]);
    }
    body
}

/// A function tool. Strict mode would require every field of the input, and some tools have
/// fields the model may leave out.
fn tool(spec: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "name": spec.name,
        "description": spec.description,
        "parameters": spec.input_schema,
        "strict": false,
    })
}

/// The system prompt as a leading developer message, then the conversation as items.
///
/// The system prompt goes in a message rather than the `instructions` field, because OpenAI
/// does not cache `instructions` on its newer models.
fn input(system: &str, messages: &[Message]) -> Vec<Value> {
    let mut written = vec![json!({"role": "developer", "content": system})];
    for message in messages {
        match message {
            Message::User { text, pictures } => add_user(&mut written, text, pictures),
            Message::Assistant {
                blocks,
                provider_content,
                ..
            } => match provider_content {
                // Every item goes back exactly as it arrived, in order: a reasoning item sent
                // without the item that followed it is refused, and a message's `phase` is
                // kept because dropping it can make the model do worse.
                Some(ProviderContent {
                    provider: Provider::OpenaiResponses,
                    message: Value::Array(items),
                }) => written.extend(items.iter().cloned()),
                _ => written.extend(items_from_blocks(blocks)),
            },
            Message::ToolResults { results } => written.extend(results.iter().map(tool_result)),
        }
    }
    written
}

/// Adds a user message. Two in a row, such as when a prompt ended with no complete reply and
/// the next one followed, become one, as in the other adapters. Its pictures come after its text.
fn add_user(written: &mut Vec<Value>, text: &str, pictures: &[Picture]) {
    if let Some(last) = written.last_mut()
        && last["role"] == "user"
    {
        let content = &mut last["content"];
        match content {
            Value::String(earlier) => {
                earlier.push_str("\n\n");
                earlier.push_str(text);
                if !pictures.is_empty() {
                    let earlier = std::mem::take(earlier);
                    *content = text_and_pictures(&earlier, pictures).into();
                }
                return;
            }
            Value::Array(parts) => {
                parts.extend(text_and_pictures(text, pictures));
                return;
            }
            _ => {}
        }
    }
    let content = if pictures.is_empty() {
        json!(text)
    } else {
        text_and_pictures(text, pictures).into()
    };
    written.push(json!({"role": "user", "content": content}));
}

fn text_and_pictures(text: &str, pictures: &[Picture]) -> Vec<Value> {
    std::iter::once(json!({"type": "input_text", "text": text}))
        .chain(
            pictures
                .iter()
                .map(|picture| json!({"type": "input_image", "image_url": data_address(picture)})),
        )
        .collect()
}

/// One tool result, its pictures inside it. The format has no flag for a failed call, so the
/// output text alone tells the model that the call failed.
fn tool_result(result: &ToolResult) -> Value {
    let pictures = result.shown_pictures();
    let output = if pictures.is_empty() {
        json!(result.shown())
    } else {
        text_and_pictures(result.shown(), pictures).into()
    };
    json!({"type": "function_call_output", "call_id": result.call_id, "output": output})
}

/// A reply that another model gave, rebuilt from the plain blocks: one assistant message with
/// its text, then one function call item per tool call, in order.
fn items_from_blocks(blocks: &[Block]) -> Vec<Value> {
    let text: String = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            Block::ToolCall { .. } | Block::MalformedToolCall { .. } => None,
        })
        .collect();
    let mut items = Vec::new();
    if !text.is_empty() {
        items.push(json!({"role": "assistant", "content": text}));
    }
    for block in blocks {
        match block {
            Block::Text { .. } => {}
            Block::ToolCall { id, name, input } => {
                items.push(function_call(id, name, &input.to_string()));
            }
            // A host that parses arguments would refuse the text that was not valid JSON. The
            // call's result already tells the model what was wrong.
            Block::MalformedToolCall { id, name, .. } => {
                items.push(function_call(id, name, "{}"));
            }
        }
    }
    items
}

fn function_call(call_id: &str, name: &str, arguments: &str) -> Value {
    json!({"type": "function_call", "call_id": call_id, "name": name, "arguments": arguments})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture_data::made_up_picture;
    use crate::turn_requests::{compacted_request, turn_requests, with_clears_of};
    use halter_core::file_reader::request::PictureFormat;
    use halter_core::model::Effort;

    fn request(messages: Vec<Message>) -> ModelRequest {
        ModelRequest {
            system: "Be brief.".to_owned(),
            tools: Vec::new(),
            messages,
            max_output_tokens: 1000,
            effort: None,
        }
    }

    fn ask(text: &str) -> Message {
        Message::User {
            text: text.to_owned(),
            pictures: Vec::new(),
        }
    }

    fn result(call_id: &str, output: &str, cleared: bool) -> ToolResult {
        ToolResult {
            call_id: call_id.to_owned(),
            output: output.to_owned(),
            is_error: false,
            cleared,
            cleared_line: None,
            pictures: Vec::new(),
        }
    }

    #[test]
    fn a_picture_goes_inside_its_result_until_that_is_cleared() {
        let mut result = ToolResult {
            call_id: "call_a".to_owned(),
            output: "shot.png: picture, 640x480.".to_owned(),
            is_error: false,
            cleared: false,
            cleared_line: None,
            pictures: vec![made_up_picture(PictureFormat::Png, &[1, 2])],
        };
        assert_eq!(
            tool_result(&result)["output"],
            json!([
                {"type": "input_text", "text": "shot.png: picture, 640x480."},
                {"type": "input_image", "image_url": "data:image/png;base64,AQI="},
            ])
        );
        result.cleared = true;
        assert_eq!(
            tool_result(&result)["output"],
            halter_core::model::CLEARED_LINE
        );
    }

    #[test]
    fn a_users_picture_follows_its_text_and_two_messages_in_a_row_stay_one() {
        let with = |text: &str, byte: u8| Message::User {
            text: text.to_owned(),
            pictures: vec![made_up_picture(PictureFormat::Png, &[byte])],
        };
        let text = |text: &str| json!({"type": "input_text", "text": text});
        let image = json!({"type": "input_image", "image_url": "data:image/png;base64,AQ=="});
        let sent = |asked: Vec<Message>| input("Be brief.", &asked).split_off(1);
        let user = |content: Value| [json!({"role": "user", "content": content})];

        let one = with("What is wrong?", 1);
        assert_eq!(
            sent(vec![one.clone()]),
            user(json!([text("What is wrong?"), image]))
        );
        assert_eq!(
            sent(vec![one.clone(), ask("And here?")]),
            user(json!([text("What is wrong?"), image, text("And here?")]))
        );
        assert_eq!(
            sent(vec![ask("Hello."), one]),
            user(json!([text("Hello.\n\nWhat is wrong?"), image]))
        );
    }

    #[test]
    fn the_body_keeps_nothing_on_the_server_and_leaves_out_what_is_not_set() {
        assert_eq!(
            body("example-model", &request(Vec::new())),
            json!({
                "model": "example-model",
                "input": [{"role": "developer", "content": "Be brief."}],
                "max_output_tokens": 1000,
                "store": false,
                "stream": true,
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
            let sent = body("m", &asked);
            assert_eq!(sent["reasoning"], json!({"effort": name}));
            assert_eq!(sent["include"], json!(["reasoning.encrypted_content"]));
        }
    }

    #[test]
    fn tools_go_out_as_function_tools_that_are_not_strict() {
        let mut asked = request(Vec::new());
        asked.tools = vec![ToolSpec {
            name: "shell".to_owned(),
            description: "Run a command.".to_owned(),
            input_schema: json!({"type": "object"}),
        }];
        assert_eq!(
            body("m", &asked)["tools"],
            json!([{
                "type": "function",
                "name": "shell",
                "description": "Run a command.",
                "parameters": {"type": "object"},
                "strict": false,
            }])
        );
    }

    #[test]
    fn tool_results_become_one_output_item_each_in_order_and_a_cleared_one_its_line() {
        let asked = request(vec![Message::ToolResults {
            results: vec![
                result("call_a", "ok", false),
                result("call_b", "a long old output", true),
            ],
        }]);
        assert_eq!(
            body("m", &asked)["input"],
            json!([
                {"role": "developer", "content": "Be brief."},
                {"type": "function_call_output", "call_id": "call_a", "output": "ok"},
                {"type": "function_call_output", "call_id": "call_b",
                 "output": halter_core::model::CLEARED_LINE},
            ])
        );
    }

    #[test]
    fn a_reply_is_rebuilt_from_its_blocks_with_text_first() {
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
                Block::Text {
                    text: " Then more.".to_owned(),
                },
                Block::MalformedToolCall {
                    id: "toolu_2".to_owned(),
                    name: "shell".to_owned(),
                    arguments: "{\"command\": ".to_owned(),
                    error: "EOF while parsing".to_owned(),
                },
            ],
            provider_content: Some(ProviderContent {
                provider: Provider::Anthropic,
                message: json!({"role": "assistant", "content": [{"type": "thinking"}]}),
            }),
            earlier_changed: false,
        }]);
        assert_eq!(
            body("m", &asked)["input"],
            json!([
                {"role": "developer", "content": "Be brief."},
                {"role": "assistant", "content": "Looking. Then more."},
                {"type": "function_call", "call_id": "toolu_1", "name": "shell",
                 "arguments": "{\"command\":\"ls\"}"},
                {"type": "function_call", "call_id": "toolu_2", "name": "shell",
                 "arguments": "{}"},
            ])
        );
    }

    #[test]
    fn a_reply_this_adapter_read_goes_back_as_its_own_items_in_order() {
        let items = json!([
            {"id": "rs_1", "type": "reasoning", "summary": [], "encrypted_content": "ZW5j"},
            {"id": "msg_1", "type": "message", "role": "assistant", "phase": "commentary",
             "status": "completed", "content": [{"type": "output_text", "text": "Looking."}]},
            {"id": "fc_1", "type": "function_call", "call_id": "call_1", "name": "shell",
             "arguments": "{\"command\":  \"ls\"}", "status": "completed"},
        ]);
        let asked = request(vec![Message::Assistant {
            blocks: vec![Block::Text {
                text: "Rebuilt text that must not be sent.".to_owned(),
            }],
            provider_content: Some(ProviderContent {
                provider: Provider::OpenaiResponses,
                message: items.clone(),
            }),
            earlier_changed: false,
        }]);
        let input = body("m", &asked)["input"].clone();
        assert_eq!(
            input.as_array().map(|sent| sent[1..].to_vec()),
            items.as_array().cloned()
        );
    }

    #[test]
    fn a_reply_with_only_tool_calls_has_no_message_item() {
        let asked = request(vec![Message::Assistant {
            blocks: vec![Block::ToolCall {
                id: "call_1".to_owned(),
                name: "shell".to_owned(),
                input: json!({}),
            }],
            provider_content: Some(ProviderContent {
                provider: Provider::OpenaiCompatible,
                message: Value::Null,
            }),
            earlier_changed: false,
        }]);
        let input = body("m", &asked)["input"].clone();
        assert_eq!(input.as_array().map(Vec::len), Some(2));
        assert_eq!(input[1]["type"], "function_call");
    }

    #[test]
    fn user_messages_in_a_row_become_one_and_one_after_results_stays_apart() {
        let asked = request(vec![
            ask("Fix the test."),
            ask("Use the dates module."),
            Message::ToolResults {
                results: vec![result("call_a", "ok", false)],
            },
            ask("Now commit."),
        ]);
        assert_eq!(
            body("m", &asked)["input"],
            json!([
                {"role": "developer", "content": "Be brief."},
                {"role": "user", "content": "Fix the test.\n\nUse the dates module."},
                {"type": "function_call_output", "call_id": "call_a", "output": "ok"},
                {"role": "user", "content": "Now commit."},
            ])
        );
    }

    /// The bytes a value is sent as. Two values can be equal and still be sent as different
    /// bytes, and the cache reads bytes.
    fn sent(value: &Value) -> String {
        value.to_string()
    }

    /// Whether `after`'s items start with every byte of `before`'s. The last item of `before`
    /// may have grown, since two user messages in a row are sent as one text.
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
        for pair in requests.windows(2) {
            let marked = with_clears_of(&pair[0], &pair[1]);
            let (before, after) = (
                &body("example-model", &marked),
                &body("example-model", &pair[1]),
            );
            assert_eq!(before["tools"].to_string(), after["tools"].to_string());
            let earlier = before["input"].as_array().expect("a body has input");
            let later = after["input"].as_array().expect("a body has input");
            assert!(starts_with(later, earlier), "{before}\n{after}");
        }
    }

    #[test]
    fn a_compaction_leaves_each_newer_reply_with_every_item_it_came_with() {
        let items = |id: &str| {
            json!([
                {"type": "reasoning", "id": format!("rs_{id}"), "encrypted_content": "aGlkZGVu"},
                {"type": "function_call", "id": format!("fc_{id}"), "call_id": id,
                 "name": "shell", "arguments": "{}"},
            ])
        };
        let reply = |id: &str| ProviderContent {
            provider: Provider::OpenaiResponses,
            message: items(id),
        };
        let written = body("m", &compacted_request(&reply("call_2"), &reply("call_3")));
        let result = |id: &str| json!({"type": "function_call_output", "call_id": id, "output": format!("of {id}")});
        let (before, after) = (items("call_2"), items("call_3"));
        let sent = written["input"].as_array().expect("a body has input");
        assert_eq!(
            json!(sent[1..]),
            json!([
                {"role": "user", "content": "Fix it.\n\nDigest 1.\n\nThe words."},
                before[0], before[1], result("call_2"),
                after[0], after[1], result("call_3"),
            ])
        );
    }
}
