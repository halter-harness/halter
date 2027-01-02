//! Writes a model request as the body of a chat completions call.

use halter_core::model::{
    Block, Message, ModelRequest, PICTURES_OF_CALL_LINE, Provider, ProviderContent, ToolResult,
};
use halter_core::picture::Picture;
use halter_core::tool::ToolSpec;
use serde_json::{Value, json};

use crate::picture_data::data_address;

/// Where a request holds the pictures of a tool result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PicturePlace {
    /// Inside the result. A model takes what it reads there for what a tool gave back.
    ToolResult,
    /// In a user message after the results, for a server that takes no picture in one.
    UserMessage,
}

/// How a host reads a conversation, where hosts of this one format differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HostHabits {
    /// Where it takes the pictures of a tool result.
    pub(super) pictures_in: PicturePlace,
    /// Whether it refuses an earlier reply without the field that holds the model's reasoning.
    pub(super) needs_reasoning: bool,
    /// Whether it sends the token counts of a streamed reply unasked, and refuses to be asked.
    pub(super) counts_unasked: bool,
    /// Whether it can say how much of the conversation it has read, as llama.cpp does. Another
    /// server may refuse to be asked.
    pub(super) reports_reading: bool,
}

/// The JSON body for one streamed call to `model`.
pub(super) fn body(model: &str, request: &ModelRequest, host: HostHabits) -> Value {
    let mut body = json!({
        "model": model,
        "messages": messages(&request.system, &request.messages, host),
        "max_tokens": request.max_output_tokens,
        "stream": true,
    });
    if !host.counts_unasked {
        // Without this a streamed reply carries no token counts at all.
        body["stream_options"] = json!({"include_usage": true});
    }
    if !request.tools.is_empty() {
        body["tools"] = request.tools.iter().map(tool).collect();
    }
    if let Some(effort) = request.effort {
        // Effort's own names are the ones this field takes. A server that knows fewer levels
        // maps the rest or refuses the request with a message that says so.
        body["reasoning_effort"] = json!(effort);
    }
    if host.reports_reading {
        body["return_progress"] = json!(true);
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
fn messages(system: &str, messages: &[Message], host: HostHabits) -> Vec<Value> {
    let mut written = vec![json!({"role": "system", "content": system})];
    for message in messages {
        match message {
            Message::User { text, pictures } => add_user(&mut written, text, pictures),
            Message::Assistant {
                blocks,
                provider_content,
                ..
            } => written.push(assistant(blocks, provider_content.as_ref(), host)),
            Message::ToolResults { results } => match host.pictures_in {
                PicturePlace::ToolResult => {
                    written.extend(results.iter().map(|it| tool_message(it, pictures_of(it))));
                }
                PicturePlace::UserMessage => {
                    written.extend(results.iter().map(|it| tool_message(it, Vec::new())));
                    written.extend(message_with_pictures(results));
                }
            },
        }
    }
    written
}

/// Adds a user message. Two in a row, such as when a prompt ended with no complete reply and
/// the next one followed, become one, because some servers refuse two user messages in a row. Its
/// pictures come after its text.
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
            // The message before holds pictures, of a call or of the user.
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
    std::iter::once(text_part(text))
        .chain(pictures.iter().map(picture_part))
        .collect()
}

/// One tool message, with `pictures` after its text. The format has no flag for a failed call, so
/// the output text alone tells the model that the call failed.
fn tool_message(result: &ToolResult, pictures: Vec<Value>) -> Value {
    let content = if pictures.is_empty() {
        json!(result.shown())
    } else {
        let mut parts = vec![text_part(result.shown())];
        parts.extend(pictures);
        Value::Array(parts)
    };
    json!({"role": "tool", "tool_call_id": result.call_id, "content": content})
}

/// The user message with the pictures of `results`, each call's after a line that names the call,
/// or none when there are no pictures.
fn message_with_pictures(results: &[ToolResult]) -> Option<Value> {
    let parts: Vec<Value> = results
        .iter()
        .filter(|result| !result.shown_pictures().is_empty())
        .flat_map(|result| {
            let line = PICTURES_OF_CALL_LINE.replace("{call_id}", &result.call_id);
            std::iter::once(text_part(&line)).chain(pictures_of(result))
        })
        .collect();
    (!parts.is_empty()).then(|| json!({"role": "user", "content": parts}))
}

fn pictures_of(result: &ToolResult) -> Vec<Value> {
    result.shown_pictures().iter().map(picture_part).collect()
}

fn picture_part(picture: &Picture) -> Value {
    json!({"type": "image_url", "image_url": {"url": data_address(picture)}})
}

fn text_part(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

/// One reply of the model, from its own copy when it has one in this format.
fn assistant(blocks: &[Block], content: Option<&ProviderContent>, host: HostHabits) -> Value {
    // The copy was rebuilt from the stream, reasoning fields included, because DeepSeek and
    // others refuse a tool-using history without them.
    if let Some(content) = content
        && content.provider == Provider::OpenaiCompatible
    {
        return content.message.clone();
    }
    let mut message = assistant_from_blocks(blocks);
    if host.needs_reasoning {
        // There is none to send. These hosts take an empty text for a missing one, so a space it
        // is.
        message["reasoning_content"] = json!(" ");
    }
    message
}

/// An assistant message rebuilt from the plain blocks, for a reply that another model wrote.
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
    use crate::picture_data::made_up_picture;
    use crate::turn_requests::{compacted_request, turn_requests, with_clears_of};
    use halter_core::file_reader::request::PictureFormat;
    use halter_core::model::Effort;

    const IN_RESULTS: HostHabits = HostHabits {
        pictures_in: PicturePlace::ToolResult,
        needs_reasoning: false,
        counts_unasked: false,
        reports_reading: false,
    };

    const IN_USER_MESSAGES: HostHabits = HostHabits {
        pictures_in: PicturePlace::UserMessage,
        needs_reasoning: false,
        counts_unasked: false,
        reports_reading: false,
    };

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

    /// A result of the call `id` with one picture whose only byte is `byte`.
    fn result_with_picture(id: &str, byte: u8) -> ToolResult {
        ToolResult {
            call_id: id.to_owned(),
            output: "shot.png: picture, 640x480.".to_owned(),
            is_error: false,
            cleared: false,
            cleared_line: None,
            pictures: vec![made_up_picture(PictureFormat::Png, &[byte])],
        }
    }

    /// The messages after the system prompt.
    fn written(asked: &[Message], host: HostHabits) -> Vec<Value> {
        messages("You are a test.", asked, host).split_off(1)
    }

    #[test]
    fn a_picture_goes_inside_its_tool_message() {
        let mut result = result_with_picture("call_a", 1);
        let asked = |result: &ToolResult| {
            let results = vec![result.clone()];
            written(&[Message::ToolResults { results }], IN_RESULTS)
        };
        assert_eq!(
            asked(&result),
            [
                json!({"role": "tool", "tool_call_id": "call_a", "content": [
                    {"type": "text", "text": "shot.png: picture, 640x480."},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AQ=="}},
                ]})
            ]
        );
        result.cleared = true;
        assert_eq!(
            asked(&result),
            [json!({"role": "tool", "tool_call_id": "call_a",
                    "content": halter_core::model::CLEARED_LINE})]
        );
    }

    #[test]
    fn a_users_picture_follows_its_text_and_two_messages_in_a_row_stay_one() {
        let with = |text: &str, bytes: &[u8]| Message::User {
            text: text.to_owned(),
            pictures: bytes
                .iter()
                .map(|byte| made_up_picture(PictureFormat::Png, &[*byte]))
                .collect(),
        };
        let text = |text: &str| json!({"type": "text", "text": text});
        let image = |data: &str| {
            json!({"type": "image_url",
                   "image_url": {"url": format!("data:image/png;base64,{data}")}})
        };
        let user = |content: Value| [json!({"role": "user", "content": content})];
        let sent = |asked: &[Message]| written(asked, IN_USER_MESSAGES);

        let one = with("What is wrong?", &[1, 2]);
        let parts = json!([text("What is wrong?"), image("AQ=="), image("Ag==")]);
        assert_eq!(sent(std::slice::from_ref(&one)), user(parts.clone()));
        let parts = json!([parts[0], parts[1], parts[2], text("And here?")]);
        assert_eq!(sent(&[one, ask("And here?")]), user(parts));
        let parts = json!([text("Hello.\n\nWhat is wrong?"), image("AQ==")]);
        assert_eq!(
            sent(&[ask("Hello."), with("What is wrong?", &[1])]),
            user(parts)
        );
    }

    #[test]
    fn a_server_that_takes_none_there_gets_them_in_one_user_message_with_what_the_user_says_next() {
        let mut cleared = result_with_picture("call_c", 3);
        cleared.cleared = true;
        let results = vec![
            result_with_picture("call_a", 1),
            result_with_picture("call_b", 2),
            cleared.clone(),
        ];
        let next = Message::User {
            text: "and now?".to_owned(),
            pictures: Vec::new(),
        };
        let sent = written(&[Message::ToolResults { results }, next], IN_USER_MESSAGES);

        let contents: Vec<&Value> = sent[..3].iter().map(|it| &it["content"]).collect();
        let text = "shot.png: picture, 640x480.";
        assert_eq!(contents, [text, text, halter_core::model::CLEARED_LINE]);
        assert_eq!(
            sent[3..],
            [json!({"role": "user", "content": [
                {"type": "text", "text": "[From Halter, not typed by the user. From here to the next text \
                                          is what tool call call_a shows.]"},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,AQ=="}},
                {"type": "text", "text": "[From Halter, not typed by the user. From here to the next text \
                                          is what tool call call_b shows.]"},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,Ag=="}},
                {"type": "text", "text": "and now?"},
            ]})]
        );
        let only_cleared = [Message::ToolResults {
            results: vec![cleared],
        }];
        assert_eq!(written(&only_cleared, IN_USER_MESSAGES).len(), 1);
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
                &body("example-flash", &marked, IN_RESULTS),
                &body("example-flash", &pair[1], IN_RESULTS),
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
            pictures: Vec::new(),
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
        let body = body("example-model", &request(Vec::new()), IN_RESULTS);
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
            assert_eq!(body("m", &asked, IN_RESULTS)["reasoning_effort"], name);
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
            body("m", &asked, IN_RESULTS)["messages"],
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
            body("m", &asked, IN_RESULTS)["messages"][1],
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
            provider_content: Some(ProviderContent {
                provider: Provider::Anthropic,
                message: json!({"role": "assistant", "content": [{"type": "thinking"}]}),
            }),
            earlier_changed: false,
        }]);
        assert_eq!(
            body("m", &asked, IN_RESULTS)["messages"][1],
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
            body("m", &asked, IN_RESULTS)["messages"],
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
            body("m", &asked, IN_RESULTS)["messages"][2],
            json!({"role": "user", "content": "Now commit."})
        );
    }

    #[test]
    fn a_rebuilt_reply_with_only_text_has_no_tool_call_list() {
        let asked = request(vec![Message::Assistant {
            blocks: vec![Block::Text {
                text: "Done.".to_owned(),
            }],
            provider_content: Some(ProviderContent {
                provider: Provider::Anthropic,
                message: Value::Null,
            }),
            earlier_changed: false,
        }]);
        assert_eq!(
            body("m", &asked, IN_RESULTS)["messages"][1],
            json!({"role": "assistant", "content": "Done."})
        );
    }

    #[test]
    fn only_a_host_that_reports_its_reading_is_asked_to() {
        let host = HostHabits {
            reports_reading: true,
            ..IN_RESULTS
        };
        let asked = request(Vec::new());
        assert_eq!(body("m", &asked, host)["return_progress"], json!(true));
        assert_eq!(body("m", &asked, IN_RESULTS).get("return_progress"), None);
    }

    #[test]
    fn a_host_that_counts_unasked_is_not_asked_for_token_counts() {
        let host = HostHabits {
            counts_unasked: true,
            ..IN_RESULTS
        };
        let asked = request(Vec::new());
        assert_eq!(body("m", &asked, host).get("stream_options"), None);
    }

    #[test]
    fn another_models_reply_has_a_blank_reasoning_field_only_where_a_host_needs_one() {
        let from_blocks = |needs_reasoning, provider_content| {
            let host = HostHabits {
                needs_reasoning,
                ..IN_RESULTS
            };
            let blocks = vec![Block::Text {
                text: "Done.".to_owned(),
            }];
            let reply = Message::Assistant {
                blocks,
                provider_content,
                earlier_changed: false,
            };
            body("m", &request(vec![reply]), host)["messages"][1].clone()
        };
        let own = json!({"role": "assistant", "content": "Mine."});
        let copy = ProviderContent {
            provider: Provider::OpenaiCompatible,
            message: own.clone(),
        };
        assert_eq!(
            from_blocks(true, None),
            json!({"role": "assistant", "content": "Done.", "reasoning_content": " "})
        );
        assert_eq!(
            from_blocks(false, None),
            json!({"role": "assistant", "content": "Done."})
        );
        assert_eq!(from_blocks(true, Some(copy)), own);
    }

    #[test]
    fn a_compaction_leaves_each_newer_reply_as_it_came_with_its_reasoning() {
        let message = |id: &str| {
            json!({"role": "assistant", "content": null, "reasoning_content": "Look first.",
                "tool_calls": [{"id": id, "type": "function",
                    "function": {"name": "shell", "arguments": "{}"}}]})
        };
        let reply = |id: &str| ProviderContent {
            provider: Provider::OpenaiCompatible,
            message: message(id),
        };
        let request = compacted_request(&reply("call_2"), &reply("call_3"));
        let sent = written(&request.messages, IN_USER_MESSAGES);
        let result =
            |id: &str| json!({"role": "tool", "tool_call_id": id, "content": format!("of {id}")});
        assert_eq!(
            sent,
            [
                json!({"role": "user", "content": "Fix it.\n\nDigest 1.\n\nThe words."}),
                message("call_2"),
                result("call_2"),
                message("call_3"),
                result("call_3"),
            ]
        );
    }
}
