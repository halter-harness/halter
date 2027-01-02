//! Builds one reply from the chunks of a streamed chat completions response.
//!
//! A streamed reply never arrives as a whole message, only as pieces of one. The pieces are
//! joined into the assistant message the server would have sent unstreamed, reasoning fields
//! included, and that message is what goes back to the server on later turns. Each tool call's
//! arguments are kept as the exact text the model wrote, so they go back unchanged too, unless
//! they are not valid JSON.

use std::collections::BTreeMap;

use futures_util::Stream;
use halter_core::model::{
    Block, DeltaSink, ModelFailure, ModelProgress, ModelReply, Provider, ProviderContent,
    StopReason, Usage,
};
use serde_json::{Map, Value, json};

use super::failure;
use crate::sse::EventStream;
use crate::tool_call_ids::check_tool_calls;

/// The data of the event that ends every stream.
const END_OF_STREAM: &str = "[DONE]";

/// Reads chunks until the stream's end marker, and returns the whole reply.
///
/// A stream that ends before its end marker was cut off, so its reply is a lost connection,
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
        if event.data == END_OF_STREAM {
            return reply.finish();
        }
        reply.apply(&event.data, deltas)?;
    }
    Err(ModelFailure::ConnectionLost)
}

#[derive(Default)]
struct ReplyBuilder {
    model: Option<String>,
    /// The server's `system_fingerprint`, which DeepSeek describes as the backend configuration
    /// the model runs with.
    backend: Option<String>,
    /// The text, as parts of a message. Mistral's servers send lists of them, in which the
    /// reasoning is a part too.
    content: Vec<Value>,
    /// DeepSeek's and Kimi's reasoning text. `None` when the server sent none at all.
    reasoning_content: Option<String>,
    /// The same, under the name OpenRouter and some local servers use.
    reasoning: Option<String>,
    /// OpenRouter's structured reasoning, which has to go back unchanged and in order.
    reasoning_details: Vec<Value>,
    /// The tool calls so far, by the index the stream gives each one.
    tool_calls: BTreeMap<u64, PartialCall>,
    finish_reason: Option<String>,
    /// The token counts, or none until the server sends them.
    usage: Option<Usage>,
}

#[derive(Default)]
struct PartialCall {
    id: String,
    name: String,
    arguments: String,
    /// Any other field the server put on the call, kept so it goes back with it. Gemini, for
    /// one, puts a signature for its reasoning there.
    other_fields: Map<String, Value>,
}

impl ReplyBuilder {
    fn apply(&mut self, data: &str, deltas: &DeltaSink) -> Result<(), ModelFailure> {
        let chunk: Value = serde_json::from_str(data)
            .map_err(|_| bad_reply("a chunk of the stream is not JSON".to_owned()))?;
        // Most servers put an error under `error`. Some local servers send the error object
        // itself, marked by its `object` field.
        if !chunk["error"].is_null() || chunk["object"] == "error" {
            return Err(failure::from_error(None, &chunk, None));
        }
        if self.model.is_none() {
            self.model = chunk["model"].as_str().map(str::to_owned);
        }
        if self.backend.is_none() {
            self.backend = chunk["system_fingerprint"]
                .as_str()
                .filter(|fingerprint| !fingerprint.is_empty())
                .map(str::to_owned);
        }
        // With usage asked for, the counts come in a chunk of their own near the end. Some
        // servers send a count on every chunk instead, so the last one wins.
        if chunk["usage"].is_object() {
            let counts = usage(&chunk["usage"]);
            self.usage = Some(counts);
            deltas.report_usage(counts);
        }
        let reading = &chunk["prompt_progress"];
        if let (Some(read), Some(tokens)) =
            (reading["processed"].as_u64(), reading["total"].as_u64())
        {
            deltas.report_progress(ModelProgress::Reading { read, tokens });
        }
        for choice in chunk["choices"].as_array().into_iter().flatten() {
            self.apply_choice(choice, deltas)?;
        }
        Ok(())
    }

    fn apply_choice(&mut self, choice: &Value, deltas: &DeltaSink) -> Result<(), ModelFailure> {
        if choice["index"].as_u64().is_some_and(|index| index != 0) {
            return Err(bad_reply(
                "the stream holds more than one choice, and only one was asked for".to_owned(),
            ));
        }
        let delta = &choice["delta"];
        if let Some(text) = delta["content"].as_str() {
            self.add_text(text, deltas);
        }
        for part in delta["content"].as_array().into_iter().flatten() {
            if part["type"] == "text" {
                self.add_text(part["text"].as_str().unwrap_or_default(), deltas);
            } else {
                add_part(&mut self.content, part);
            }
        }
        append_reasoning(&mut self.reasoning_content, &delta["reasoning_content"]);
        append_reasoning(&mut self.reasoning, &delta["reasoning"]);
        for detail in delta["reasoning_details"].as_array().into_iter().flatten() {
            add_reasoning_detail(&mut self.reasoning_details, detail);
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            self.grow_call(call)?;
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finish_reason = Some(reason.to_owned());
        }
        Ok(())
    }

    fn add_text(&mut self, text: &str, deltas: &DeltaSink) {
        if text.is_empty() {
            return;
        }
        add_part(&mut self.content, &json!({"type": "text", "text": text}));
        deltas.push(text);
    }

    /// Adds one piece of a tool call. The first piece of a call carries its id and name, and
    /// every piece may carry more of its arguments.
    fn grow_call(&mut self, piece: &Value) -> Result<(), ModelFailure> {
        let index = self.call_index(piece)?;
        let call = self.tool_calls.entry(index).or_default();
        set_once(&mut call.id, piece["id"].as_str(), index, "id")?;
        let function = &piece["function"];
        set_once(&mut call.name, function["name"].as_str(), index, "name")?;
        if let Some(arguments) = function["arguments"].as_str() {
            call.arguments.push_str(arguments);
        }
        for (key, value) in piece.as_object().into_iter().flatten() {
            if !matches!(key.as_str(), "index" | "id" | "type" | "function") {
                call.other_fields.insert(key.clone(), value.clone());
            }
        }
        Ok(())
    }

    /// Which call a piece belongs to. Some servers send each call whole in one piece with no
    /// index, so a piece with an id and no index starts the next call.
    fn call_index(&self, piece: &Value) -> Result<u64, ModelFailure> {
        if let Some(index) = piece["index"].as_u64() {
            return Ok(index);
        }
        if piece["id"].as_str().is_some_and(|id| !id.is_empty()) {
            return Ok(self
                .tool_calls
                .last_key_value()
                .map_or(0, |(last, _)| last + 1));
        }
        Err(bad_reply(
            "a piece of a tool call has neither an index nor an id".to_owned(),
        ))
    }

    fn finish(self) -> Result<ModelReply, ModelFailure> {
        let model = self
            .model
            .ok_or_else(|| bad_reply("the stream never named the model".to_owned()))?;
        let stop = stop_reason(self.finish_reason.as_deref(), !self.tool_calls.is_empty())?;
        let text: String = (self.content.iter())
            .filter(|part| part["type"] == "text")
            .filter_map(|part| part["text"].as_str())
            .collect();
        let mut blocks = Vec::new();
        if !text.is_empty() {
            blocks.push(Block::Text { text: text.clone() });
        }
        let calls: Vec<Block> = self.tool_calls.values().map(tool_call).collect();
        check_tool_calls(&calls)?;
        let wire_calls: Vec<Value> = calls
            .iter()
            .zip(self.tool_calls.into_values())
            .map(|(block, mut call)| {
                // Arguments that are blank or not valid JSON go back as `{}`: a server whose
                // chat template parses them would refuse every later request. A malformed
                // call's result quotes the text the model wrote.
                if matches!(block, Block::MalformedToolCall { .. })
                    || call.arguments.trim().is_empty()
                {
                    "{}".clone_into(&mut call.arguments);
                }
                wire_call(call)
            })
            .collect();
        blocks.extend(calls);

        let content = if self.content.iter().all(|part| part["type"] == "text") {
            Value::String(text)
        } else {
            Value::Array(self.content.into_iter().map(finished_part).collect())
        };
        let mut message = json!({"role": "assistant", "content": content});
        if let Some(text) = self.reasoning_content {
            message["reasoning_content"] = Value::String(text);
        }
        if let Some(text) = self.reasoning {
            message["reasoning"] = Value::String(text);
        }
        if !self.reasoning_details.is_empty() {
            message["reasoning_details"] = Value::Array(self.reasoning_details);
        }
        if !wire_calls.is_empty() {
            message["tool_calls"] = Value::Array(wire_calls);
        }
        Ok(ModelReply {
            blocks,
            stop,
            usage: self.usage,
            model,
            backend: self.backend,
            provider_content: ProviderContent {
                provider: Provider::OpenaiCompatible,
                message,
            },
        })
    }
}

/// Takes a call's id or name from the first piece that has one. A later piece may repeat it,
/// but a different one means the stream mixed up two calls.
fn set_once(
    field: &mut String,
    piece: Option<&str>,
    index: u64,
    what: &str,
) -> Result<(), ModelFailure> {
    match piece {
        Some(value) if !value.is_empty() => {
            if field.is_empty() {
                value.clone_into(field);
            } else if field != value {
                return Err(bad_reply(format!("tool call {index} changed its {what}")));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The stop reason, read together with whether the reply holds tool calls.
fn stop_reason(reason: Option<&str>, has_calls: bool) -> Result<StopReason, ModelFailure> {
    match reason {
        // Gemini's OpenAI-style endpoint ends a reply that calls tools with `stop`.
        Some("stop" | "tool_calls") if has_calls => Ok(StopReason::ToolUse),
        Some("stop") => Ok(StopReason::EndTurn),
        Some("tool_calls") => Err(bad_reply(
            "the reply stopped to call tools but holds no tool call".to_owned(),
        )),
        Some("length") => Ok(StopReason::OutputLimit),
        Some("content_filter") => Ok(StopReason::Refused),
        // DeepSeek ends a reply this way when it ran short of capacity part way.
        Some("insufficient_system_resource") => Err(ModelFailure::Overloaded),
        Some(other) => Err(bad_reply(format!(
            "the reply stopped for a reason Halter does not know: {other:?}"
        ))),
        None => Err(bad_reply("the reply gave no finish reason".to_owned())),
    }
}

/// The call as the loop reads it, with its arguments parsed.
fn tool_call(call: &PartialCall) -> Block {
    // A tool that takes no arguments may stream none at all.
    let parsed = if call.arguments.trim().is_empty() {
        Ok(Value::Object(Map::new()))
    } else {
        serde_json::from_str(&call.arguments)
    };
    match parsed {
        Ok(input) => Block::ToolCall {
            id: call.id.clone(),
            name: call.name.clone(),
            input,
        },
        Err(error) => Block::MalformedToolCall {
            id: call.id.clone(),
            name: call.name.clone(),
            arguments: call.arguments.clone(),
            error: error.to_string(),
        },
    }
}

/// The call in the shape the server sends, with whatever arguments it is given.
fn wire_call(call: PartialCall) -> Value {
    let mut wire = call.other_fields;
    wire.insert("id".to_owned(), Value::String(call.id));
    wire.insert("type".to_owned(), json!("function"));
    wire.insert(
        "function".to_owned(),
        json!({"name": call.name, "arguments": call.arguments}),
    );
    Value::Object(wire)
}

/// Adds a piece of reasoning text, starting the text on the first piece, even an empty one,
/// so a server that sent the field gets it back.
fn append_reasoning(text: &mut Option<String>, piece: &Value) {
    if let Some(piece) = piece.as_str() {
        text.get_or_insert_with(String::new).push_str(piece);
    }
}

/// Adds a piece of content to the parts of a reply. Text joins text, and reasoning joins the
/// reasoning before it until that is closed. Anything else stays a part of its own.
fn add_part(parts: &mut Vec<Value>, piece: &Value) {
    let Some(last) = parts.last_mut().filter(|it| it["type"] == piece["type"]) else {
        parts.push(piece.clone());
        return;
    };
    match piece["type"].as_str() {
        Some("text") => join_text(last, piece),
        Some("thinking") if last["closed"] != true => join_thinking(last, piece),
        _ => parts.push(piece.clone()),
    }
}

/// Adds the text of `piece` to the text of `last`.
fn join_text(last: &mut Value, piece: &Value) {
    match (&mut last["text"], &piece["text"]) {
        (Value::String(text), Value::String(more)) => text.push_str(more),
        (_, Value::Null) => {}
        (text, more) => *text = more.clone(),
    }
}

/// Adds a piece of reasoning, whose text is a list of parts itself or plain text. A field such as
/// a signature arrives on a later piece and is kept.
fn join_thinking(last: &mut Value, piece: &Value) {
    for (key, value) in piece.as_object().into_iter().flatten() {
        match (&mut last[key], value) {
            (Value::Array(thinking), Value::Array(more)) => {
                for part in more {
                    add_part(thinking, part);
                }
            }
            (Value::String(thinking), Value::String(more)) if key == "thinking" => {
                thinking.push_str(more);
            }
            (_, Value::Null) => {}
            (field, value) => *field = value.clone(),
        }
    }
}

/// A part as it goes back to the server. Reasoning that is marked as open asks the server to go on
/// with it, and a reply that has ended has nothing open.
fn finished_part(mut part: Value) -> Value {
    if part["closed"] == false
        && let Some(fields) = part.as_object_mut()
    {
        fields.remove("closed");
    }
    part
}

/// Adds one of OpenRouter's reasoning details. A text or summary detail streams in pieces that
/// share a type and an index, and the pieces are joined into one detail, the way the server
/// would have sent it unstreamed. A field such as a signature arrives on a later piece and is
/// kept.
fn add_reasoning_detail(details: &mut Vec<Value>, piece: &Value) {
    let joined_field = match piece["type"].as_str() {
        Some("reasoning.text") => "text",
        Some("reasoning.summary") => "summary",
        _ => "",
    };
    if let Some(last) = details.last_mut()
        && !joined_field.is_empty()
        && last["type"] == piece["type"]
        && last["index"] == piece["index"]
        && let (Some(last), Some(piece)) = (last.as_object_mut(), piece.as_object())
    {
        for (key, value) in piece {
            match (last.get_mut(key), value) {
                (Some(Value::String(text)), Value::String(more)) if key == joined_field => {
                    text.push_str(more);
                }
                // A later piece that sends a field as null does not take back what came before.
                (_, Value::Null) => {}
                _ => {
                    last.insert(key.clone(), value.clone());
                }
            }
        }
        return;
    }
    details.push(piece.clone());
}

/// The token counts in Halter's terms. `prompt_tokens` counts cached input too, so the cached
/// share is taken out of it. Servers report that share under different names, or not at all.
fn usage(usage: &Value) -> Usage {
    let prompt = usage["prompt_tokens"].as_u64().unwrap_or_default();
    let cached = usage["prompt_tokens_details"]["cached_tokens"]
        .as_u64()
        .or_else(|| usage["prompt_cache_hit_tokens"].as_u64())
        .unwrap_or_default();
    Usage {
        input_tokens: prompt.saturating_sub(cached),
        cache_read_tokens: cached,
        // These servers cache on their own and do not charge for writing to the cache.
        cache_write_tokens: 0,
        output_tokens: usage["completion_tokens"].as_u64().unwrap_or_default(),
    }
}

fn bad_reply(message: String) -> ModelFailure {
    ModelFailure::BadReply { message }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_all(chunks: &[Value]) -> Result<ReplyBuilder, ModelFailure> {
        let (deltas, _receiver) = DeltaSink::channel();
        let mut reply = ReplyBuilder::default();
        for chunk in chunks {
            reply.apply(&chunk.to_string(), &deltas)?;
        }
        Ok(reply)
    }

    fn finished(chunks: &[Value]) -> Result<ModelReply, ModelFailure> {
        apply_all(chunks)?.finish()
    }

    fn piece(delta: &Value) -> Value {
        json!({"model": "example-model", "choices": [{"index": 0, "delta": delta}]})
    }

    fn end(reason: &str) -> Value {
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]})
    }

    fn call_piece(index: u64, id: Option<&str>, name: Option<&str>, arguments: &str) -> Value {
        let mut call = json!({"index": index, "function": {"arguments": arguments}});
        if let Some(id) = id {
            call["id"] = json!(id);
            call["type"] = json!("function");
        }
        if let Some(name) = name {
            call["function"]["name"] = json!(name);
        }
        piece(&json!({"tool_calls": [call]}))
    }

    #[test]
    fn each_finish_reason_maps_to_its_stop() {
        for (reason, has_calls, stop) in [
            ("stop", false, StopReason::EndTurn),
            ("stop", true, StopReason::ToolUse),
            ("tool_calls", true, StopReason::ToolUse),
            ("length", false, StopReason::OutputLimit),
            ("length", true, StopReason::OutputLimit),
            ("content_filter", false, StopReason::Refused),
        ] {
            assert_eq!(stop_reason(Some(reason), has_calls), Ok(stop), "{reason}");
        }
    }

    #[test]
    fn a_finish_reason_that_does_not_fit_is_a_failure() {
        assert_eq!(
            stop_reason(Some("insufficient_system_resource"), false),
            Err(ModelFailure::Overloaded)
        );
        assert_eq!(
            stop_reason(Some("tool_calls"), false),
            Err(bad_reply(
                "the reply stopped to call tools but holds no tool call".to_owned()
            ))
        );
        assert_eq!(
            stop_reason(Some("function_call"), true),
            Err(bad_reply(
                "the reply stopped for a reason Halter does not know: \"function_call\"".to_owned()
            ))
        );
        assert_eq!(
            stop_reason(None, false),
            Err(bad_reply("the reply gave no finish reason".to_owned()))
        );
    }

    #[test]
    fn cached_input_is_taken_out_of_the_prompt_count_under_either_name() {
        let openai = json!({"prompt_tokens": 1000, "completion_tokens": 50,
            "prompt_tokens_details": {"cached_tokens": 800}});
        let deepseek = json!({"prompt_tokens": 1000, "completion_tokens": 50,
            "prompt_cache_hit_tokens": 800, "prompt_cache_miss_tokens": 200});
        let expected = Usage {
            input_tokens: 200,
            cache_read_tokens: 800,
            cache_write_tokens: 0,
            output_tokens: 50,
        };
        assert_eq!(usage(&openai), expected);
        assert_eq!(usage(&deepseek), expected);

        let uncached = json!({"prompt_tokens": 1000, "completion_tokens": 50});
        assert_eq!(usage(&uncached).input_tokens, 1000);
    }

    #[test]
    fn pieces_of_tool_calls_join_by_index_and_parse_at_the_end() {
        let reply = finished(&[
            call_piece(0, Some("call_a"), Some("shell"), ""),
            call_piece(1, Some("call_b"), Some("shell"), "{\"command\":"),
            call_piece(0, None, None, "{\"command\": \"ls\"}"),
            call_piece(1, None, None, " \"pwd\""),
            end("tool_calls"),
        ])
        .unwrap();
        assert_eq!(
            reply.blocks,
            vec![
                Block::ToolCall {
                    id: "call_a".to_owned(),
                    name: "shell".to_owned(),
                    input: json!({"command": "ls"}),
                },
                Block::MalformedToolCall {
                    id: "call_b".to_owned(),
                    name: "shell".to_owned(),
                    arguments: "{\"command\": \"pwd\"".to_owned(),
                    error: "EOF while parsing an object at line 1 column 17".to_owned(),
                },
            ]
        );
        assert_eq!(
            reply.provider_content.message["tool_calls"][1]["function"]["arguments"],
            "{}"
        );
    }

    #[test]
    fn invalid_or_blank_arguments_go_back_as_an_empty_object() {
        let reply = finished(&[
            call_piece(0, Some("call_a"), Some("shell"), "{\"command\": "),
            call_piece(1, Some("call_b"), Some("list"), " "),
            call_piece(2, Some("call_c"), Some("shell"), "{\"command\":  \"ls\"}"),
            end("tool_calls"),
        ])
        .unwrap();
        let arguments: Vec<&Value> = reply.provider_content.message["tool_calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|call| &call["function"]["arguments"])
            .collect();
        assert_eq!(
            arguments,
            [&json!("{}"), &json!("{}"), &json!("{\"command\":  \"ls\"}")]
        );
    }

    #[test]
    fn a_call_with_no_arguments_has_an_empty_input() {
        let reply =
            finished(&[call_piece(0, Some("call_a"), Some("list"), ""), end("stop")]).unwrap();
        assert_eq!(
            reply.blocks,
            vec![Block::ToolCall {
                id: "call_a".to_owned(),
                name: "list".to_owned(),
                input: json!({}),
            }]
        );
    }

    #[test]
    fn a_call_with_no_id_or_no_name_is_a_bad_reply() {
        assert_eq!(
            finished(&[call_piece(0, None, Some("shell"), "{}"), end("tool_calls")]).err(),
            Some(bad_reply("tool call 1 has no id".to_owned()))
        );
        assert_eq!(
            finished(&[
                call_piece(0, Some(""), Some("shell"), "{}"),
                end("tool_calls")
            ])
            .err(),
            Some(bad_reply("tool call 1 has no id".to_owned()))
        );
        assert_eq!(
            finished(&[call_piece(0, Some("call_a"), None, "{}"), end("tool_calls")]).err(),
            Some(bad_reply("tool call \"call_a\" names no tool".to_owned()))
        );
    }

    #[test]
    fn a_piece_that_changes_a_calls_id_or_name_is_a_bad_reply() {
        assert_eq!(
            apply_all(&[
                call_piece(0, Some("call_a"), Some("shell"), ""),
                call_piece(0, Some("call_a"), Some("shell"), "{}"),
                call_piece(0, Some("call_b"), None, ""),
            ])
            .err(),
            Some(bad_reply("tool call 0 changed its id".to_owned()))
        );
        assert_eq!(
            apply_all(&[
                call_piece(0, Some("call_a"), Some("shell"), ""),
                call_piece(0, None, Some("other"), ""),
            ])
            .err(),
            Some(bad_reply("tool call 0 changed its name".to_owned()))
        );
    }

    #[test]
    fn whole_calls_with_no_index_take_the_next_places_in_order() {
        let whole = |id: &str, command: &str| {
            piece(
                &json!({"tool_calls": [{"id": id, "type": "function", "function": {
                    "name": "shell", "arguments": format!("{{\"command\": \"{command}\"}}"),
                }}]}),
            )
        };
        let reply =
            finished(&[whole("call_a", "ls"), whole("call_b", "pwd"), end("stop")]).unwrap();
        assert_eq!(
            reply.blocks,
            vec![
                Block::ToolCall {
                    id: "call_a".to_owned(),
                    name: "shell".to_owned(),
                    input: json!({"command": "ls"}),
                },
                Block::ToolCall {
                    id: "call_b".to_owned(),
                    name: "shell".to_owned(),
                    input: json!({"command": "pwd"}),
                },
            ]
        );
    }

    #[test]
    fn a_piece_of_a_call_with_no_index_and_no_id_is_a_bad_reply() {
        let chunk = piece(&json!({"tool_calls": [{"function": {"arguments": "{}"}}]}));
        assert_eq!(
            apply_all(&[chunk]).err(),
            Some(bad_reply(
                "a piece of a tool call has neither an index nor an id".to_owned()
            ))
        );
    }

    #[test]
    fn later_pieces_with_an_empty_id_or_name_change_nothing() {
        let reply = finished(&[
            call_piece(0, Some("call_a"), Some("shell"), ""),
            call_piece(0, Some(""), Some(""), "{}"),
            end("tool_calls"),
        ])
        .unwrap();
        assert_eq!(
            reply.blocks,
            vec![Block::ToolCall {
                id: "call_a".to_owned(),
                name: "shell".to_owned(),
                input: json!({}),
            }]
        );
    }

    #[test]
    fn other_fields_on_a_call_go_back_with_it() {
        let mut first = call_piece(0, Some("call_a"), Some("shell"), "{}");
        first["choices"][0]["delta"]["tool_calls"][0]["extra_content"] =
            json!({"google": {"thought_signature": "c2lnbmF0dXJl"}});
        let reply = finished(&[first, end("stop")]).unwrap();
        assert_eq!(
            reply.provider_content.message["tool_calls"],
            json!([{
                "id": "call_a",
                "type": "function",
                "function": {"name": "shell", "arguments": "{}"},
                "extra_content": {"google": {"thought_signature": "c2lnbmF0dXJl"}},
            }])
        );
    }

    #[test]
    fn reasoning_text_is_kept_under_the_name_it_came_with() {
        let reply = finished(&[
            piece(&json!({"reasoning_content": "", "content": null})),
            piece(&json!({"reasoning_content": "Check the tests."})),
            piece(&json!({"reasoning": "Then run them."})),
            piece(&json!({"content": "Done."})),
            end("stop"),
        ])
        .unwrap();
        assert_eq!(
            reply.provider_content.message,
            json!({
                "role": "assistant",
                "content": "Done.",
                "reasoning_content": "Check the tests.",
                "reasoning": "Then run them.",
            })
        );
    }

    #[test]
    fn reasoning_that_comes_as_parts_of_the_content_goes_back_as_one_part_before_the_text() {
        let thinking = |text: &str, more: Value| {
            let mut part =
                json!({"type": "thinking", "thinking": [{"type": "text", "text": text}]});
            for (key, value) in more.as_object().into_iter().flatten() {
                part[key] = value.clone();
            }
            part
        };
        let (deltas, mut receiver) = DeltaSink::channel();
        let mut reply = ReplyBuilder::default();
        for chunk in [
            piece(&json!({"role": "assistant", "content": ""})),
            piece(&json!({"content": [thinking("Check ", json!({"closed": false}))]})),
            piece(&json!({"content": [thinking("the tests.", json!({"closed": false}))]})),
            piece(&json!({"content": [
                thinking("", json!({"closed": true, "signature": "c2ln"})),
                {"type": "text", "text": "All "},
            ]})),
            piece(&json!({"content": "pass."})),
            end("stop"),
        ] {
            reply.apply(&chunk.to_string(), &deltas).unwrap();
        }
        let reply = reply.finish().unwrap();
        assert_eq!(
            reply.blocks,
            vec![Block::Text {
                text: "All pass.".to_owned()
            }]
        );
        assert_eq!(receiver.try_recv().unwrap(), "All ");
        assert_eq!(receiver.try_recv().unwrap(), "pass.");
        assert!(receiver.try_recv().is_err());
        assert_eq!(
            reply.provider_content.message,
            json!({"role": "assistant", "content": [
                thinking("Check the tests.", json!({"closed": true, "signature": "c2ln"})),
                {"type": "text", "text": "All pass."},
            ]})
        );
    }

    #[test]
    fn reasoning_left_open_before_a_tool_call_goes_back_without_the_mark() {
        let thought = json!([{"type": "text", "text": "List the files."}]);
        let open = json!({"type": "thinking", "thinking": thought, "closed": false});
        let reply = finished(&[
            piece(&json!({"content": [open]})),
            call_piece(0, Some("call_a"), Some("list"), "{}"),
            end("tool_calls"),
        ])
        .unwrap();
        assert_eq!(reply.blocks.len(), 1, "the reasoning is no text");
        assert_eq!(
            reply.provider_content.message["content"],
            json!([{"type": "thinking", "thinking": thought}])
        );
    }

    #[test]
    fn closed_reasoning_and_parts_of_other_kinds_stay_apart_in_order() {
        let thinking = |text: &str| {
            json!({"type": "thinking", "closed": true,
                "thinking": [{"type": "text", "text": text}]})
        };
        let source = |id: u32| json!({"type": "reference", "reference_ids": [id]});
        let parts = json!([thinking("One."), thinking("Two."), source(1), source(2)]);
        let reply = finished(&[piece(&json!({"content": parts})), end("stop")]).unwrap();
        assert_eq!(reply.provider_content.message["content"], parts);
    }

    #[test]
    fn a_later_field_sent_as_null_keeps_what_came_before() {
        let part = |signature: Value| json!({"content": [{"type": "thinking", "thinking": [], "signature": signature}]});
        let chunks = [
            piece(&part(json!("c2ln"))),
            piece(&part(Value::Null)),
            end("stop"),
        ];
        let message = finished(&chunks).unwrap().provider_content.message;
        assert_eq!(message["content"][0]["signature"], "c2ln");
    }

    #[test]
    fn reasoning_that_is_plain_text_in_its_part_joins_too() {
        let part = |text: &str| json!({"content": [{"type": "thinking", "thinking": text}]});
        let chunks = [
            piece(&part("Check ")),
            piece(&part("the tests.")),
            end("stop"),
        ];
        let message = finished(&chunks).unwrap().provider_content.message;
        assert_eq!(
            message["content"],
            json!([{"type": "thinking", "thinking": "Check the tests."}])
        );
    }

    #[test]
    fn a_part_whose_text_is_null_takes_nothing_from_its_neighbours() {
        let part = |text: Value| json!({"type": "text", "text": text});
        let thinking = |text: Value| json!({"type": "thinking", "thinking": [part(text)]});
        let reply = finished(&[
            piece(&json!({"content": [thinking(Value::Null), thinking(json!("Check."))]})),
            piece(&json!({"content": [thinking(Value::Null), part(Value::Null)]})),
            piece(&json!({"content": "All pass."})),
            end("stop"),
        ])
        .unwrap();
        assert_eq!(
            reply.provider_content.message["content"],
            json!([thinking(json!("Check.")), part(json!("All pass."))])
        );
    }

    #[test]
    fn text_that_comes_as_parts_goes_back_as_plain_text() {
        let text = |text: &str| piece(&json!({"content": [{"type": "text", "text": text}]}));
        let reply = finished(&[text("All "), text("pass."), end("stop")]).unwrap();
        assert_eq!(
            reply.provider_content.message,
            json!({"role": "assistant", "content": "All pass."})
        );
    }

    #[test]
    fn a_reply_with_no_reasoning_sends_no_reasoning_fields() {
        let reply = finished(&[piece(&json!({"content": "Hi."})), end("stop")]).unwrap();
        assert_eq!(
            reply.provider_content.message,
            json!({"role": "assistant", "content": "Hi."})
        );
    }

    #[test]
    fn pieces_of_one_text_or_summary_detail_join_and_others_stay_apart_in_order() {
        let reply = finished(&[
            piece(&json!({"reasoning_details": [
                {"type": "reasoning.text", "index": 0, "text": "First ", "format": "example-v1"},
            ]})),
            piece(&json!({"reasoning_details": [
                {"type": "reasoning.text", "index": 0, "text": "thought."},
                {"type": "reasoning.text", "index": 0, "text": "", "signature": "c2ln"},
                {"type": "reasoning.text", "index": 0, "text": "", "signature": null},
            ]})),
            piece(&json!({"reasoning_details": [
                {"type": "reasoning.encrypted", "index": 1, "data": "ZW5j"},
                {"type": "reasoning.encrypted", "index": 1, "data": "bW9yZQ=="},
                {"type": "reasoning.summary", "index": 2, "summary": "Checked "},
                {"type": "reasoning.summary", "index": 2, "summary": "the tests."},
                {"type": "reasoning.text", "index": 3, "text": "Second."},
            ]})),
            end("stop"),
        ])
        .unwrap();
        assert_eq!(
            reply.provider_content.message["reasoning_details"],
            json!([
                {"type": "reasoning.text", "index": 0, "text": "First thought.",
                 "format": "example-v1", "signature": "c2ln"},
                {"type": "reasoning.encrypted", "index": 1, "data": "ZW5j"},
                {"type": "reasoning.encrypted", "index": 1, "data": "bW9yZQ=="},
                {"type": "reasoning.summary", "index": 2, "summary": "Checked the tests."},
                {"type": "reasoning.text", "index": 3, "text": "Second."},
            ])
        );
    }

    #[test]
    fn a_second_choice_is_a_bad_reply() {
        let chunk = json!({"model": "m", "choices": [{"index": 1, "delta": {"content": "x"}}]});
        assert_eq!(
            apply_all(&[chunk]).err(),
            Some(bad_reply(
                "the stream holds more than one choice, and only one was asked for".to_owned()
            ))
        );
    }

    #[test]
    fn an_error_chunk_in_either_shape_is_the_failure_it_names() {
        let nested = json!({"error": {"code": 503, "message": "busy"}});
        let top_level = json!({"object": "error", "message": "boom", "code": 500});
        assert_eq!(apply_all(&[nested]).err(), Some(ModelFailure::Overloaded));
        assert_eq!(
            apply_all(&[top_level]).err(),
            Some(ModelFailure::ServerError)
        );
    }

    #[test]
    fn a_chunk_that_is_not_json_is_a_bad_reply() {
        let (deltas, _receiver) = DeltaSink::channel();
        assert_eq!(
            ReplyBuilder::default().apply("{\"choices\": [", &deltas),
            Err(bad_reply("a chunk of the stream is not JSON".to_owned()))
        );
    }

    #[test]
    fn a_stream_that_never_names_the_model_is_a_bad_reply() {
        let chunk =
            json!({"choices": [{"index": 0, "delta": {"content": "x"}, "finish_reason": "stop"}]});
        assert_eq!(
            finished(&[chunk]).err(),
            Some(bad_reply("the stream never named the model".to_owned()))
        );
    }

    #[test]
    fn the_first_fingerprint_the_stream_names_is_the_backend() {
        let first = json!({"model": "m", "system_fingerprint": "fp_example_1", "choices": [
            {"index": 0, "delta": {"content": "x"}}]});
        let later = json!({"model": "m", "system_fingerprint": "fp_example_2", "choices": []});
        let reply = finished(&[first, later, end("stop")]).unwrap();
        assert_eq!(reply.backend.as_deref(), Some("fp_example_1"));
    }

    #[test]
    fn a_stream_with_no_fingerprint_or_an_empty_one_has_no_backend() {
        let empty = json!({"model": "m", "system_fingerprint": "", "choices": [
            {"index": 0, "delta": {"content": "x"}}]});
        assert_eq!(finished(&[empty, end("stop")]).unwrap().backend, None);
        assert_eq!(
            finished(&[piece(&json!({"content": "x"})), end("stop")])
                .unwrap()
                .backend,
            None
        );
    }
}
