//! Builds one reply from the events of a streamed Messages API response.
//!
//! The stream opens a block, grows it with deltas and closes it, one block after another. The
//! blocks are kept in the API's own shape, every field included, so the reply can go back to the
//! API unchanged on the next turn. The plain blocks the loop reads are taken from them at the end.

use std::collections::BTreeMap;

use futures_util::Stream;
use halter_core::model::{
    Block, DeltaSink, ModelFailure, ModelReply, Provider, ProviderContent, StopReason, Usage,
};
use serde_json::{Map, Value, json};

use super::failure;
use crate::sse::{EventStream, SseEvent};
use crate::tool_call_ids::check_tool_calls;

/// Reads events until the message ends, and returns the whole reply.
///
/// A stream that ends before its `message_stop` event was cut off, so its reply is a lost
/// connection, however much of it arrived. A reply whose server cleared a number of old tool
/// results other than `cleared` is a bad reply that says so.
pub(super) async fn read<S, B>(
    events: &mut EventStream<S>,
    deltas: &DeltaSink,
    cleared: u64,
) -> Result<ModelReply, ModelFailure>
where
    S: Stream<Item = Result<B, ModelFailure>> + Unpin,
    B: AsRef<[u8]>,
{
    let mut reply = ReplyBuilder::default();
    while let Some(event) = events.next_event().await? {
        if reply.apply(&event, deltas)? == Progress::Finished {
            return reply.finish(cleared);
        }
    }
    Err(ModelFailure::ConnectionLost)
}

#[derive(Debug, PartialEq, Eq)]
enum Progress {
    Continues,
    Finished,
}

#[derive(Default)]
struct ReplyBuilder {
    model: Option<String>,
    /// The content blocks in the API's shape, in the order of their index.
    content: Vec<Value>,
    /// The input text of each tool call so far, by block index. It is parsed once it is whole.
    tool_inputs: BTreeMap<usize, String>,
    stop_reason: Option<String>,
    usage: Usage,
    /// How many old tool results the server said it cleared from the request.
    cleared: u64,
}

impl ReplyBuilder {
    fn apply(&mut self, event: &SseEvent, deltas: &DeltaSink) -> Result<Progress, ModelFailure> {
        let data: Value = serde_json::from_str(&event.data)
            .map_err(|_| bad_reply(format!("the data of a {} event is not JSON", event.name)))?;
        match data["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.start(&data["message"]);
                deltas.report_usage(self.usage);
            }
            "content_block_start" => self.start_block(&data)?,
            "content_block_delta" => self.grow_block(&data, deltas)?,
            "message_delta" => {
                self.stop_reason = data["delta"]["stop_reason"].as_str().map(str::to_owned);
                read_usage(&mut self.usage, &data["usage"]);
                deltas.report_usage(self.usage);
                if let Some(edits) = data.get("context_management") {
                    self.cleared = cleared_tool_uses(edits);
                }
            }
            "message_stop" => return Ok(Progress::Finished),
            "error" => return Err(failure::from_error(None, &data, None)),
            // `ping` keeps the connection open, `content_block_stop` needs nothing because a
            // block is whole once the next one starts, and the API may add event types.
            _ => {}
        }
        Ok(Progress::Continues)
    }

    fn start(&mut self, message: &Value) {
        self.model = message["model"].as_str().map(str::to_owned);
        read_usage(&mut self.usage, &message["usage"]);
    }

    fn start_block(&mut self, data: &Value) -> Result<(), ModelFailure> {
        let index = block_index(data)?;
        if index != self.content.len() {
            return Err(bad_reply(format!(
                "block {index} started when block {} was next",
                self.content.len()
            )));
        }
        let block = &data["content_block"];
        if !block.is_object() {
            return Err(bad_reply(format!("block {index} is not an object")));
        }
        self.content.push(block.clone());
        Ok(())
    }

    fn grow_block(&mut self, data: &Value, deltas: &DeltaSink) -> Result<(), ModelFailure> {
        let index = block_index(data)?;
        let block = self.content.get_mut(index).ok_or_else(|| {
            bad_reply(format!(
                "a delta came for block {index}, which never started"
            ))
        })?;
        let delta = &data["delta"];
        let kind = delta["type"].as_str().unwrap_or_default();
        match kind {
            "text_delta" => {
                let text = delta_text(delta, "text")?;
                append(block, "text", text);
                deltas.push(text);
            }
            "thinking_delta" => append(block, "thinking", delta_text(delta, "thinking")?),
            "signature_delta" => append(block, "signature", delta_text(delta, "signature")?),
            "input_json_delta" => self
                .tool_inputs
                .entry(index)
                .or_default()
                .push_str(delta_text(delta, "partial_json")?),
            _ => return Err(bad_reply(format!("a delta of unknown type {kind:?}"))),
        }
        Ok(())
    }

    fn finish(mut self, cleared: u64) -> Result<ModelReply, ModelFailure> {
        let model = self
            .model
            .take()
            .ok_or_else(|| bad_reply("the stream had no message_start event".to_owned()))?;
        if self.cleared != cleared {
            return Err(bad_reply(format!(
                "the server cleared {} old tool results where the record has {cleared} cleared",
                self.cleared
            )));
        }
        let stop = stop_reason(self.stop_reason.as_deref())?;
        let mut blocks = Vec::new();
        for (index, block) in self.content.iter_mut().enumerate() {
            match block["type"].as_str().unwrap_or_default() {
                "text" => blocks.push(Block::Text {
                    text: string_field(block, "text"),
                }),
                "tool_use" => {
                    let input = self.tool_inputs.remove(&index).unwrap_or_default();
                    blocks.push(tool_call(block, input));
                }
                // Thinking and any other kind of block only go back to the API. The loop has no
                // use for them.
                _ => {}
            }
        }
        check_tool_calls(&blocks)?;
        Ok(ModelReply {
            blocks,
            stop,
            usage: Some(self.usage),
            model,
            backend: None,
            provider_content: ProviderContent {
                provider: Provider::Anthropic,
                message: json!({"role": "assistant", "content": self.content}),
            },
        })
    }
}

/// How many tool results the server's applied edits cleared, 0 when it reported none.
fn cleared_tool_uses(context_management: &Value) -> u64 {
    context_management["applied_edits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|edit| edit["type"] == "clear_tool_uses_20250919")
        .filter_map(|edit| edit["cleared_tool_uses"].as_u64())
        // Saturating, so counts too large to add up are a mismatch rather than a panic.
        .fold(0, u64::saturating_add)
}

/// The tool call in a `tool_use` block, with its input text parsed. The block's own input is
/// set to the parsed value, so the copy sent back to the API holds it.
fn tool_call(block: &mut Value, input: String) -> Block {
    let id = string_field(block, "id");
    let name = string_field(block, "name");
    // A tool that takes no arguments may stream no input at all.
    let parsed = if input.trim().is_empty() {
        Ok(Value::Object(Map::new()))
    } else {
        serde_json::from_str(&input)
    };
    match parsed {
        Ok(input) => {
            block["input"] = input.clone();
            Block::ToolCall { id, name, input }
        }
        Err(error) => Block::MalformedToolCall {
            id,
            name,
            arguments: input,
            error: error.to_string(),
        },
    }
}

fn stop_reason(reason: Option<&str>) -> Result<StopReason, ModelFailure> {
    match reason {
        Some("end_turn") => Ok(StopReason::EndTurn),
        Some("tool_use") => Ok(StopReason::ToolUse),
        Some("max_tokens") => Ok(StopReason::OutputLimit),
        Some("model_context_window_exceeded") => Ok(StopReason::ContextFull),
        Some("refusal") => Ok(StopReason::Refused),
        // `pause_turn` and `stop_sequence` belong to features Halter does not ask for.
        Some(other) => Err(bad_reply(format!(
            "the reply stopped for a reason Halter does not use: {other:?}"
        ))),
        None => Err(bad_reply("the reply gave no stop reason".to_owned())),
    }
}

/// Copies the token counts that `usage` holds. A count it leaves out keeps its last value,
/// because the closing event repeats only some of them.
fn read_usage(totals: &mut Usage, usage: &Value) {
    for (field, total) in [
        ("input_tokens", &mut totals.input_tokens),
        ("cache_read_input_tokens", &mut totals.cache_read_tokens),
        (
            "cache_creation_input_tokens",
            &mut totals.cache_write_tokens,
        ),
        ("output_tokens", &mut totals.output_tokens),
    ] {
        if let Some(count) = usage[field].as_u64() {
            *total = count;
        }
    }
}

fn block_index(data: &Value) -> Result<usize, ModelFailure> {
    data["index"]
        .as_u64()
        .and_then(|index| usize::try_from(index).ok())
        .ok_or_else(|| bad_reply("a block event has no index".to_owned()))
}

fn delta_text<'a>(delta: &'a Value, field: &str) -> Result<&'a str, ModelFailure> {
    delta[field]
        .as_str()
        .ok_or_else(|| bad_reply(format!("a delta has no {field} text")))
}

/// Adds `piece` to the end of a block's text field, starting the field if it is missing.
fn append(block: &mut Value, field: &str, piece: &str) {
    match &mut block[field] {
        Value::String(text) => text.push_str(piece),
        other => *other = Value::String(piece.to_owned()),
    }
}

fn string_field(block: &Value, field: &str) -> String {
    block[field].as_str().unwrap_or_default().to_owned()
}

fn bad_reply(message: String) -> ModelFailure {
    ModelFailure::BadReply { message }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(data: &Value) -> SseEvent {
        SseEvent {
            name: data["type"].as_str().unwrap().to_owned(),
            data: data.to_string(),
        }
    }

    fn apply_all(events: &[Value]) -> Result<ReplyBuilder, ModelFailure> {
        let (deltas, _receiver) = DeltaSink::channel();
        let mut reply = ReplyBuilder::default();
        for data in events {
            reply.apply(&event(data), &deltas)?;
        }
        Ok(reply)
    }

    fn start() -> Value {
        json!({"type": "message_start", "message": {"model": "claude-example-1", "usage": {"input_tokens": 3}}})
    }

    fn stop(reason: &str) -> Value {
        json!({"type": "message_delta", "delta": {"stop_reason": reason}, "usage": {"output_tokens": 1}})
    }

    #[test]
    fn each_stop_reason_maps_to_its_own() {
        for (reason, stop_as) in [
            ("end_turn", StopReason::EndTurn),
            ("tool_use", StopReason::ToolUse),
            ("max_tokens", StopReason::OutputLimit),
            ("model_context_window_exceeded", StopReason::ContextFull),
            ("refusal", StopReason::Refused),
        ] {
            let reply = apply_all(&[start(), stop(reason)])
                .unwrap()
                .finish(0)
                .unwrap();
            assert_eq!(reply.stop, stop_as, "{reason}");
        }
    }

    #[test]
    fn a_stop_reason_halter_does_not_use_is_a_bad_reply_that_names_it() {
        for reason in ["pause_turn", "stop_sequence"] {
            let failure = apply_all(&[start(), stop(reason)])
                .unwrap()
                .finish(0)
                .unwrap_err();
            assert_eq!(
                failure,
                bad_reply(format!(
                    "the reply stopped for a reason Halter does not use: {reason:?}"
                ))
            );
        }
    }

    #[test]
    fn a_reply_with_no_stop_reason_or_no_start_is_a_bad_reply() {
        let failure = apply_all(&[start()]).unwrap().finish(0).unwrap_err();
        assert_eq!(
            failure,
            bad_reply("the reply gave no stop reason".to_owned())
        );
        let failure = apply_all(&[stop("end_turn")])
            .unwrap()
            .finish(0)
            .unwrap_err();
        assert_eq!(
            failure,
            bad_reply("the stream had no message_start event".to_owned())
        );
    }

    #[test]
    fn a_block_out_of_order_is_a_bad_reply() {
        let failure = apply_all(&[
            start(),
            json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}),
        ])
        .err()
        .unwrap();
        assert_eq!(
            failure,
            bad_reply("block 1 started when block 0 was next".to_owned())
        );
    }

    #[test]
    fn a_delta_for_a_block_that_never_started_is_a_bad_reply() {
        let failure = apply_all(&[
            start(),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "x"}}),
        ])
        .err()
        .unwrap();
        assert_eq!(
            failure,
            bad_reply("a delta came for block 0, which never started".to_owned())
        );
    }

    #[test]
    fn a_delta_of_unknown_type_is_a_bad_reply() {
        let failure = apply_all(&[
            start(),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "citations_delta"}}),
        ])
        .err()
        .unwrap();
        assert_eq!(
            failure,
            bad_reply("a delta of unknown type \"citations_delta\"".to_owned())
        );
    }

    #[test]
    fn data_that_is_not_json_is_a_bad_reply() {
        let (deltas, _receiver) = DeltaSink::channel();
        let not_json = SseEvent {
            name: "message_start".to_owned(),
            data: "{".to_owned(),
        };
        let failure = ReplyBuilder::default()
            .apply(&not_json, &deltas)
            .unwrap_err();
        assert_eq!(
            failure,
            bad_reply("the data of a message_start event is not JSON".to_owned())
        );
    }

    #[test]
    fn unknown_events_are_skipped() {
        let reply = apply_all(&[
            start(),
            json!({"type": "ping"}),
            json!({"type": "something_new", "index": 9}),
            stop("end_turn"),
        ])
        .unwrap();
        assert_eq!(reply.finish(0).unwrap().stop, StopReason::EndTurn);
    }

    #[test]
    fn a_tool_with_no_streamed_input_gets_an_empty_object() {
        let reply = apply_all(&[
            start(),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "toolu_1", "name": "list", "input": {}}}),
            stop("tool_use"),
        ])
        .unwrap()
        .finish(0)
        .unwrap();
        assert_eq!(
            reply.blocks,
            [Block::ToolCall {
                id: "toolu_1".to_owned(),
                name: "list".to_owned(),
                input: json!({}),
            }]
        );
    }

    #[test]
    fn closing_usage_replaces_the_counts_it_names_and_keeps_the_rest() {
        let reply = apply_all(&[
            json!({"type": "message_start", "message": {"model": "m", "usage": {
                "input_tokens": 10, "cache_read_input_tokens": 20, "cache_creation_input_tokens": 30, "output_tokens": 1,
            }}}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 40, "input_tokens": 11}}),
        ])
        .unwrap()
        .finish(0)
        .unwrap();
        assert_eq!(
            reply.usage,
            Some(Usage {
                input_tokens: 11,
                cache_read_tokens: 20,
                cache_write_tokens: 30,
                output_tokens: 40,
            })
        );
    }

    #[test]
    fn two_tool_calls_with_one_id_are_a_bad_reply() {
        let tool_use = |index: usize| {
            json!({"type": "content_block_start", "index": index, "content_block":
                {"type": "tool_use", "id": "toolu_same", "name": "shell", "input": {}}})
        };
        let reply = apply_all(&[
            json!({"type": "message_start", "message": {"model": "claude-example-1", "usage": {}}}),
            tool_use(0),
            tool_use(1),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {}}),
        ])
        .unwrap()
        .finish(0);
        assert_eq!(
            reply.err(),
            Some(bad_reply(
                "two tool calls share the id \"toolu_same\"".to_owned()
            ))
        );
    }

    #[test]
    fn the_cleared_count_adds_up_the_tool_result_edits_and_ignores_the_rest() {
        let cleared = json!({"applied_edits": [
            {"type": "clear_thinking_20251015", "cleared_thinking_turns": 4},
            {"type": "clear_tool_uses_20250919", "cleared_tool_uses": 2},
            {"type": "clear_tool_uses_20250919", "cleared_tool_uses": 3},
        ]});
        assert_eq!(cleared_tool_uses(&cleared), 5);
        assert_eq!(cleared_tool_uses(&json!({})), 0);
        let too_many = json!({"applied_edits": [
            {"type": "clear_tool_uses_20250919", "cleared_tool_uses": u64::MAX},
            {"type": "clear_tool_uses_20250919", "cleared_tool_uses": 1},
        ]});
        assert_eq!(cleared_tool_uses(&too_many), u64::MAX);
    }

    #[test]
    fn a_later_delta_without_edits_keeps_the_cleared_count() {
        let reply = apply_all(&[
            start(),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {},
            "context_management": {"applied_edits": [
                {"type": "clear_tool_uses_20250919", "cleared_tool_uses": 2},
            ]}}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {}}),
        ])
        .unwrap();
        assert_eq!(reply.finish(2).unwrap().stop, StopReason::EndTurn);
    }
}
