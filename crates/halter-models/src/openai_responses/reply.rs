//! Builds one reply from the events of a streamed Responses call.
//!
//! The stream announces each output item as it finishes: a reasoning item, a message, a
//! function call. The finished items are kept in the order they arrived, both to read the
//! reply's blocks from and as the reply's own copy. The call ends at the event that closes the
//! response, since some hosts send no end marker after it.

use futures_util::Stream;
use halter_core::model::{
    Block, DeltaSink, ModelFailure, ModelReply, Provider, ProviderContent, StopReason, Usage,
};
use serde_json::{Map, Value};

use super::failure;
use crate::sse::EventStream;
use crate::tool_call_ids::check_tool_calls;

/// Reads events until the one that closes the response, and returns the whole reply.
///
/// A stream that ends before that event was cut off, so its reply is a lost connection,
/// however much of it arrived.
pub(super) async fn read<S, B>(
    events: &mut EventStream<S>,
    deltas: &DeltaSink,
) -> Result<ModelReply, ModelFailure>
where
    S: Stream<Item = Result<B, ModelFailure>> + Unpin,
    B: AsRef<[u8]>,
{
    let mut reply = ReplyBuilder::default();
    while let Some(event) = events.next_event().await? {
        if let Some(closed) = reply.apply(&event.data, deltas)? {
            return reply.finish(&closed);
        }
    }
    Err(ModelFailure::ConnectionLost)
}

#[derive(Default)]
struct ReplyBuilder {
    /// The model as the first event that names it gave it.
    model: Option<String>,
    /// The finished output items, in the order they arrived.
    items: Vec<Value>,
}

impl ReplyBuilder {
    /// Applies one event. Returns the response the event closed, once one does.
    fn apply(&mut self, data: &str, deltas: &DeltaSink) -> Result<Option<Value>, ModelFailure> {
        let event: Value = serde_json::from_str(data)
            .map_err(|_| bad_reply("an event of the stream is not JSON".to_owned()))?;
        if self.model.is_none() {
            self.model = event["response"]["model"].as_str().map(str::to_owned);
        }
        match event["type"].as_str().unwrap_or_default() {
            "response.output_text.delta" => {
                if let Some(text) = event["delta"].as_str() {
                    deltas.push(text);
                }
            }
            "response.output_item.done" => self.items.push(event["item"].clone()),
            "response.completed" | "response.incomplete" => {
                let response = event["response"].clone();
                if let Some(counts) = usage(&response["usage"]) {
                    deltas.report_usage(counts);
                }
                return Ok(Some(response));
            }
            "response.failed" => return Err(failure::from_error(&event["response"]["error"])),
            "error" => return Err(failure::from_error(&event)),
            _ => {}
        }
        Ok(None)
    }

    fn finish(self, closed: &Value) -> Result<ModelReply, ModelFailure> {
        let model = closed["model"]
            .as_str()
            .map(str::to_owned)
            .or(self.model)
            .ok_or_else(|| bad_reply("the stream never named the model".to_owned()))?;
        let mut blocks = Vec::new();
        let mut refused = false;
        for item in &self.items {
            match item["type"].as_str() {
                Some("message") => refused |= add_message(&mut blocks, item),
                Some("function_call") => blocks.push(function_call(item)),
                // Reasoning items, and any other kind, hold nothing the loop reads.
                _ => {}
            }
        }
        check_tool_calls(&blocks)?;
        let has_calls = blocks
            .iter()
            .any(|block| !matches!(block, Block::Text { .. }));
        let stop = stop_reason(closed, has_calls, refused)?;
        Ok(ModelReply {
            blocks,
            stop,
            usage: usage(&closed["usage"]),
            model,
            backend: None,
            provider_content: ProviderContent {
                provider: Provider::OpenaiResponses,
                message: Value::Array(self.items),
            },
        })
    }
}

/// Adds a message item's text as one text block. Returns whether the message holds a refusal,
/// whose text is kept too, so the user sees why.
fn add_message(blocks: &mut Vec<Block>, item: &Value) -> bool {
    let mut text = String::new();
    let mut refused = false;
    for part in item["content"].as_array().into_iter().flatten() {
        match part["type"].as_str() {
            Some("output_text") => text.push_str(part["text"].as_str().unwrap_or_default()),
            Some("refusal") => {
                refused = true;
                text.push_str(part["refusal"].as_str().unwrap_or_default());
            }
            _ => {}
        }
    }
    if !text.is_empty() {
        blocks.push(Block::Text { text });
    }
    refused
}

/// A function call item as the loop reads it. Arguments that are not a JSON object make a
/// malformed call, which the session answers with what was wrong.
fn function_call(item: &Value) -> Block {
    let id = item["call_id"].as_str().unwrap_or_default().to_owned();
    let name = item["name"].as_str().unwrap_or_default().to_owned();
    let arguments = item["arguments"].as_str().unwrap_or_default();
    // A tool that takes no arguments may be called with none at all.
    if arguments.trim().is_empty() {
        return Block::ToolCall {
            id,
            name,
            input: Value::Object(Map::new()),
        };
    }
    match serde_json::from_str::<Value>(arguments) {
        Ok(input @ Value::Object(_)) => Block::ToolCall { id, name, input },
        Ok(_) => Block::MalformedToolCall {
            id,
            name,
            arguments: arguments.to_owned(),
            error: "the arguments are not a JSON object".to_owned(),
        },
        Err(error) => Block::MalformedToolCall {
            id,
            name,
            arguments: arguments.to_owned(),
            error: error.to_string(),
        },
    }
}

/// The stop reason, read from the closed response's status together with what the reply holds.
fn stop_reason(closed: &Value, has_calls: bool, refused: bool) -> Result<StopReason, ModelFailure> {
    match closed["status"].as_str() {
        Some("completed") if refused => Ok(StopReason::Refused),
        Some("completed") if has_calls => Ok(StopReason::ToolUse),
        Some("completed") => Ok(StopReason::EndTurn),
        Some("incomplete") => match closed["incomplete_details"]["reason"].as_str() {
            // Reasoning can use the whole limit before any visible output, and that ends here
            // too.
            Some("max_output_tokens") => Ok(StopReason::OutputLimit),
            Some("content_filter") => Ok(StopReason::Refused),
            other => Err(bad_reply(format!(
                "the response is incomplete for a reason Halter does not know: {}",
                other.unwrap_or("none given")
            ))),
        },
        other => Err(bad_reply(format!(
            "the response closed with a status Halter does not know: {}",
            other.unwrap_or("none given")
        ))),
    }
}

/// The token counts in Halter's terms, or none when the response has no usage. `input_tokens`
/// is the total here, so the tokens read from and written to the cache are taken out of it.
fn usage(usage: &Value) -> Option<Usage> {
    if !usage.is_object() {
        return None;
    }
    let details = &usage["input_tokens_details"];
    let cache_read = details["cached_tokens"].as_u64().unwrap_or_default();
    // A host that does not report cache writes, such as DeepSeek, counts them as 0.
    let cache_write = details["cache_write_tokens"].as_u64().unwrap_or_default();
    let input = usage["input_tokens"].as_u64().unwrap_or_default();
    Some(Usage {
        input_tokens: input.saturating_sub(cache_read).saturating_sub(cache_write),
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        output_tokens: usage["output_tokens"].as_u64().unwrap_or_default(),
    })
}

fn bad_reply(message: String) -> ModelFailure {
    ModelFailure::BadReply { message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn applied(events: &[Value]) -> Result<ModelReply, ModelFailure> {
        let (deltas, _receiver) = DeltaSink::channel();
        let mut reply = ReplyBuilder::default();
        for event in events {
            if let Some(closed) = reply.apply(&event.to_string(), &deltas)? {
                return reply.finish(&closed);
            }
        }
        Err(ModelFailure::ConnectionLost)
    }

    fn done(item: &Value) -> Value {
        json!({"type": "response.output_item.done", "item": item})
    }

    fn closed(status: &str, details: &Value) -> Value {
        json!({"type": format!("response.{status}"), "response": {
            "model": "example-model", "status": status, "incomplete_details": details,
        }})
    }

    fn completed() -> Value {
        closed("completed", &Value::Null)
    }

    fn message(parts: &Value) -> Value {
        json!({"type": "message", "role": "assistant", "status": "completed", "content": parts})
    }

    fn call(call_id: &str, arguments: &str) -> Value {
        json!({"type": "function_call", "call_id": call_id, "name": "shell",
               "arguments": arguments, "status": "completed"})
    }

    #[test]
    fn a_completed_response_ends_its_turn_or_asks_for_its_tools() {
        let text = message(&json!([{"type": "output_text", "text": "Hi."}]));
        assert_eq!(
            applied(&[done(&text), completed()]).unwrap().stop,
            StopReason::EndTurn
        );
        assert_eq!(
            applied(&[done(&call("call_1", "{}")), completed()])
                .unwrap()
                .stop,
            StopReason::ToolUse
        );
    }

    #[test]
    fn an_incomplete_response_maps_by_its_reason() {
        let limit = closed("incomplete", &json!({"reason": "max_output_tokens"}));
        assert_eq!(applied(&[limit]).unwrap().stop, StopReason::OutputLimit);
        let filtered = closed("incomplete", &json!({"reason": "content_filter"}));
        assert_eq!(applied(&[filtered]).unwrap().stop, StopReason::Refused);
        let other = closed("incomplete", &json!({"reason": "max_messages"}));
        assert_eq!(
            applied(&[other]).unwrap_err(),
            bad_reply(
                "the response is incomplete for a reason Halter does not know: max_messages"
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_status_halter_does_not_know_is_a_bad_reply() {
        let mut cancelled = completed();
        cancelled["response"]["status"] = json!("cancelled");
        assert_eq!(
            applied(&[cancelled]).unwrap_err(),
            bad_reply(
                "the response closed with a status Halter does not know: cancelled".to_owned()
            )
        );
    }

    #[test]
    fn a_refusal_part_ends_the_reply_as_refused_and_keeps_its_text() {
        let refusal = message(&json!([{"type": "refusal", "refusal": "I can't help."}]));
        let reply = applied(&[done(&refusal), completed()]).unwrap();
        assert_eq!(reply.stop, StopReason::Refused);
        assert_eq!(
            reply.blocks,
            [Block::Text {
                text: "I can't help.".to_owned()
            }]
        );
    }

    #[test]
    fn arguments_that_are_not_a_json_object_make_a_malformed_call() {
        let reply = applied(&[
            done(&call("call_1", "[1, 2]")),
            done(&call("call_2", "{\"command\": ")),
            done(&call("call_3", " ")),
            completed(),
        ])
        .unwrap();
        assert_eq!(
            reply.blocks,
            [
                Block::MalformedToolCall {
                    id: "call_1".to_owned(),
                    name: "shell".to_owned(),
                    arguments: "[1, 2]".to_owned(),
                    error: "the arguments are not a JSON object".to_owned(),
                },
                Block::MalformedToolCall {
                    id: "call_2".to_owned(),
                    name: "shell".to_owned(),
                    arguments: "{\"command\": ".to_owned(),
                    error: "EOF while parsing a value at line 1 column 12".to_owned(),
                },
                Block::ToolCall {
                    id: "call_3".to_owned(),
                    name: "shell".to_owned(),
                    input: json!({}),
                },
            ]
        );
    }

    #[test]
    fn a_call_with_no_id_is_a_bad_reply() {
        let no_id = json!({"type": "function_call", "name": "shell", "arguments": "{}"});
        assert_eq!(
            applied(&[done(&no_id), completed()]).unwrap_err(),
            bad_reply("tool call 1 has no id".to_owned())
        );
    }

    #[test]
    fn the_model_comes_from_the_closing_event_or_an_earlier_one() {
        let created = json!({"type": "response.created", "response": {"model": "early-name"}});
        let mut nameless = completed();
        nameless["response"]["model"] = Value::Null;
        assert_eq!(
            applied(&[created.clone(), nameless.clone()]).unwrap().model,
            "early-name"
        );
        assert_eq!(
            applied(&[created, completed()]).unwrap().model,
            "example-model"
        );
        assert_eq!(
            applied(&[nameless]).unwrap_err(),
            bad_reply("the stream never named the model".to_owned())
        );
    }

    #[test]
    fn input_is_the_total_less_both_cache_counts() {
        let counts = json!({"input_tokens": 1000, "output_tokens": 50,
            "input_tokens_details": {"cached_tokens": 600, "cache_write_tokens": 300}});
        assert_eq!(
            usage(&counts),
            Some(Usage {
                input_tokens: 100,
                cache_read_tokens: 600,
                cache_write_tokens: 300,
                output_tokens: 50,
            })
        );
        let no_writes = json!({"input_tokens": 1000, "output_tokens": 50,
            "input_tokens_details": {"cached_tokens": 600}});
        assert_eq!(
            usage(&no_writes),
            Some(Usage {
                input_tokens: 400,
                cache_read_tokens: 600,
                cache_write_tokens: 0,
                output_tokens: 50,
            })
        );
        assert_eq!(usage(&Value::Null), None);
    }

    #[test]
    fn an_event_that_is_not_json_is_a_bad_reply() {
        let (deltas, _receiver) = DeltaSink::channel();
        assert_eq!(
            ReplyBuilder::default().apply("{\"type\": ", &deltas),
            Err(bad_reply("an event of the stream is not JSON".to_owned()))
        );
    }
}
