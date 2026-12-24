//! The model interface: one call to a model, its reply and its failures, in Halter's own terms.
//!
//! Each adapter converts its provider's reply into these types, so no provider's field names
//! reach the record or the loop.

use std::fmt;
use std::sync::{Mutex, PoisonError};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

use crate::picture::Picture;
use crate::tool::ToolSpec;

/// The API format a model is reached through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    /// Anthropic's Messages API.
    Anthropic,
    /// Any server that speaks OpenAI's chat completions format.
    OpenaiCompatible,
    /// Any server that speaks OpenAI's Responses format, OpenAI's own API included.
    OpenaiResponses,
    /// A model file on this machine, which Halter runs itself.
    Local,
}

/// How hard the model is asked to think before it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    /// The least thinking.
    Low,
    /// A middle level.
    Medium,
    /// More thinking than medium.
    High,
    /// More thinking than high.
    XHigh,
    /// The most thinking the model offers.
    Max,
}

impl Effort {
    /// Every level, the lowest first.
    pub const ALL: [Effort; 5] = [
        Effort::Low,
        Effort::Medium,
        Effort::High,
        Effort::XHigh,
        Effort::Max,
    ];

    /// The level's name, as a profile and a provider write it.
    pub fn name(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::XHigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// One piece of a model's reply.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    /// Text for the user.
    Text {
        /// The text itself.
        text: String,
    },
    /// A request to run a tool.
    ToolCall {
        /// The id the provider gave the call. Its result goes back under the same id.
        id: String,
        /// The tool to run.
        name: String,
        /// The tool's input, as the model wrote it.
        input: serde_json::Value,
    },
    /// A request to run a tool whose input is not valid JSON.
    ///
    /// Kept as written, so the call can be answered with a rejection the model can learn from.
    MalformedToolCall {
        /// The id the provider gave the call. Its result goes back under the same id.
        id: String,
        /// The tool the model named.
        name: String,
        /// The input text exactly as the model wrote it.
        arguments: String,
        /// Why the text is not valid JSON.
        error: String,
    },
}

/// Why the model stopped writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The reply is finished and asks for no tool.
    EndTurn,
    /// The reply asks for one or more tools to run.
    ToolUse,
    /// The reply was cut off at the output token limit.
    OutputLimit,
    /// The reply was cut off because the context window was full.
    ContextFull,
    /// The model declined to answer.
    Refused,
}

/// Tokens used by one model call. Every adapter fills these the same way, so a cost worked out
/// from them means the same thing for every provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    /// Input tokens the provider did not read from its prompt cache.
    pub input_tokens: u64,
    /// Input tokens read from the provider's prompt cache.
    pub cache_read_tokens: u64,
    /// Input tokens written to the provider's prompt cache.
    pub cache_write_tokens: u64,
    /// Tokens the model wrote, thinking included.
    pub output_tokens: u64,
}

/// The assistant message in the provider's own shape, with every field it sent.
///
/// The adapter that produced it sends it back on later turns, because some providers refuse a
/// history whose reasoning was changed or left out. Field order and number formatting are not
/// kept, and the providers check neither. Any other adapter uses the plain blocks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderContent {
    /// The API format the message came from.
    pub provider: Provider,
    /// The message in that provider's own shape.
    pub message: serde_json::Value,
}

/// A model call that failed, named so the loop can decide what to do next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModelFailure {
    /// The provider asked for fewer requests.
    RateLimited {
        /// How long the provider asked to wait, when it said.
        retry_after_ms: Option<u64>,
    },
    /// The provider was too busy to answer.
    Overloaded,
    /// The provider failed with a server error.
    ServerError,
    /// The connection dropped, or the reply ended before its last event.
    ConnectionLost,
    /// No bytes arrived for too long.
    Stalled,
    /// The account's credit or spending limit is used up.
    QuotaExhausted,
    /// The provider refused the API key.
    AuthFailed,
    /// The server answered 404: it does not know the model id, or the base URL points at the
    /// wrong path.
    ModelNotFound {
        /// What the server said, which tells the two apart.
        message: String,
    },
    /// The request is longer than the model's context window.
    ContextTooLong,
    /// The server's TLS certificate is not trusted.
    CertificateRejected {
        /// What the TLS library said.
        message: String,
    },
    /// The provider refused the request as malformed.
    BadRequest {
        /// What the provider said.
        message: String,
    },
    /// The server answered with an HTTP status that names none of the other failures, such as
    /// a redirect or a conflict, so it says nothing about the request Halter built.
    UnexpectedStatus {
        /// The HTTP status.
        status: u16,
        /// What the server said.
        message: String,
    },
    /// The program that runs the model on this machine did not start, or ended twice.
    LocalModelStopped {
        /// Why, or the last words of the program.
        message: String,
    },
    /// The reply could not be understood.
    BadReply {
        /// What was wrong with it.
        message: String,
    },
}

/// Why the call failed, in words that go on after a colon.
impl fmt::Display for ModelFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelFailure::RateLimited { .. } => f.write_str("the provider is rate limiting"),
            ModelFailure::Overloaded => f.write_str("the provider is overloaded"),
            ModelFailure::ServerError => f.write_str("the provider had a server error"),
            ModelFailure::ConnectionLost => f.write_str("the connection dropped"),
            ModelFailure::Stalled => f.write_str("nothing arrived for too long"),
            ModelFailure::QuotaExhausted => {
                f.write_str("the account's credit or spending limit is used up")
            }
            ModelFailure::AuthFailed => f.write_str("the provider refused the API key"),
            ModelFailure::ModelNotFound { message } => {
                write!(
                    f,
                    "the server does not know the model or the path ({message})"
                )
            }
            ModelFailure::ContextTooLong => {
                f.write_str("the request is longer than the model's window")
            }
            ModelFailure::CertificateRejected { .. } => {
                f.write_str("the server's certificate is not trusted")
            }
            ModelFailure::BadRequest { message } => {
                write!(f, "the provider refused the request ({message})")
            }
            ModelFailure::UnexpectedStatus { status, message } => {
                write!(
                    f,
                    "the server answered with HTTP status {status} ({message})"
                )
            }
            ModelFailure::LocalModelStopped { message } => {
                write!(f, "the model on this machine doesn't run ({message})")
            }
            ModelFailure::BadReply { message } => {
                write!(f, "the reply could not be understood ({message})")
            }
        }
    }
}

/// One call to a model: everything the adapter sends, apart from the model id and the endpoint,
/// which the adapter was set up with.
///
/// Its JSON form is Halter's own, not any provider's, so its hash in the record does not change
/// with the adapter.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelRequest {
    /// The system prompt.
    pub system: String,
    /// The tools the model may call.
    pub tools: Vec<ToolSpec>,
    /// The conversation so far, oldest first.
    pub messages: Vec<Message>,
    /// The most tokens the reply may hold, thinking included.
    pub max_output_tokens: u32,
    /// How hard the model is asked to think, or none for the provider's default.
    pub effort: Option<Effort>,
}

/// One message of the conversation sent to a model.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    /// What the user asked.
    User {
        /// The user's text.
        text: String,
        /// The pictures the user added to it, in their order.
        // Left out of the JSON when there are none, so a request without one keeps its hash.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pictures: Vec<Picture>,
    },
    /// An earlier reply from the model.
    Assistant {
        /// The reply's text and tool calls.
        blocks: Vec<Block>,
        /// The reply as the provider sent it. The adapter for that provider sends this back
        /// instead of `blocks`. None when another model gave the reply: its reasoning means
        /// nothing to this one, and a provider can refuse it.
        provider_content: Option<ProviderContent>,
        /// Whether something before this reply has changed since the model gave it, so that its
        /// reasoning is about what is no longer there. A provider can refuse such reasoning, so it
        /// is not sent back.
        #[serde(skip_serializing_if = "is_false")]
        earlier_changed: bool,
    },
    /// The results of the tool calls in the reply before.
    ToolResults {
        /// One result for each tool call, in the order of the calls.
        results: Vec<ToolResult>,
    },
}

/// The line the model is shown in place of a result's output once it was cleared, where Halter
/// replaces the output itself. A provider that clears on its server shows its own line.
pub const CLEARED_LINE: &str =
    "[Old tool output cleared to save context. Run the command again if you need it.]";

/// The line in place of a cleared result of a tool beyond the two whose output was saved.
/// `{file}` stands for the file's name.
pub(crate) const CLEARED_SAVED_LINE: &str = "[Old tool output cleared to save context. What was \
    saved of it is in $HALTER_OUTPUTS/{file}]";

/// The line in place of a cleared result of a tool beyond the two with no saved output.
pub(crate) const CLEARED_NOT_SAVED_LINE: &str = "[Old tool output cleared to save context.]";

/// The line in place of a picture that was cleared. `{file}` stands for the name of its saved copy.
pub(crate) const CLEARED_PICTURE_LINE: &str = "[Old picture cleared to save context. View \
    $HALTER_OUTPUTS/{file} if you need it.]";

/// The line in place of a picture whose saved copy is gone or changed.
pub(crate) const MISSING_PICTURE_LINE: &str = "[The saved copy of this picture is gone or was \
    changed, so it can't be shown. Open the file again if you need it.]";

/// The line in place of a picture when the session has changed to a model that reads none. `{file}`
/// stands for the name of its saved copy.
pub(crate) const UNREADABLE_PICTURE_LINE: &str = "[You can't read pictures, so this one is left \
    out. Its copy is in $HALTER_OUTPUTS/{file}]";

/// The line before the pictures of a call that go in a user message, where a host takes none in a
/// tool result. `{call_id}` stands for the call's id.
pub const PICTURES_OF_CALL_LINE: &str = "[From Halter, not typed by the user. From here to the \
    next text is what tool call {call_id} shows.]";

/// What one tool call gave back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolResult {
    /// The id of the tool call this answers.
    pub call_id: String,
    /// The output as the record holds it.
    pub output: String,
    /// Whether the call failed, so the provider can mark the result as an error.
    pub is_error: bool,
    /// Whether the output was cleared to save context, so the model is shown a short line in
    /// its place, such as `CLEARED_LINE`.
    // Left out of the JSON when false, so a request with nothing cleared keeps the hash it had
    // before clearing existed.
    #[serde(skip_serializing_if = "is_false")]
    pub cleared: bool,
    /// The line shown in place of a cleared output when it is not `CLEARED_LINE`: running the
    /// call again may repeat what it did, so the line says where the output was saved instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleared_line: Option<String>,
    /// The pictures that go with the output, in their order.
    // Left out of the JSON when there are none, so a request without one keeps its hash.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Picture>,
}

impl ToolResult {
    /// The text an adapter that replaces cleared output itself shows the model: the output, or
    /// once cleared its own line or `CLEARED_LINE`.
    pub fn shown(&self) -> &str {
        if self.cleared {
            self.cleared_line.as_deref().unwrap_or(CLEARED_LINE)
        } else {
            &self.output
        }
    }

    /// The pictures such an adapter shows the model with that text: none once the output is
    /// cleared.
    pub fn shown_pictures(&self) -> &[Picture] {
        if self.cleared { &[] } else { &self.pictures }
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// A model's whole reply to one call.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelReply {
    /// The text and tool calls, in the order the model wrote them.
    pub blocks: Vec<Block>,
    /// Why the model stopped.
    pub stop: StopReason,
    /// The tokens the call used, or none when the server did not report them.
    pub usage: Option<Usage>,
    /// The model that answered, as the provider named it.
    pub model: String,
    /// The provider's own id for the backend that answered, or none when it sends no such id.
    /// A model name can be an alias that moves to a new snapshot, and this can tell them apart.
    pub backend: Option<String>,
    /// The reply as the provider sent it, to be sent back on later turns.
    pub provider_content: ProviderContent,
}

impl ModelReply {
    /// The same reply with the fields of its tool inputs and of its stored message in the order
    /// of their names.
    ///
    /// The hash of a request and the hash of a call a person is asked about then don't depend on
    /// the order the model happened to write them in.
    pub(crate) fn in_name_order(mut self) -> ModelReply {
        for block in &mut self.blocks {
            match block {
                Block::ToolCall { input, .. } => input.sort_all_objects(),
                // The arguments of a malformed call stay as the text the model wrote.
                Block::Text { .. } | Block::MalformedToolCall { .. } => {}
            }
        }
        self.provider_content.message.sort_all_objects();
        self
    }
}

/// A model that Halter can call.
///
/// A caller can rely on this:
/// - The call resolves to a whole reply or to one named failure, never to part of a reply.
/// - Text is pushed to `deltas` as it arrives, before the call resolves. When the call fails,
///   the text it pushed belongs to no reply, and the caller discards it.
/// - Token counts are reported to `deltas` as soon as they are read, so a call that fails or is
///   dropped part way still shows what it used, as far as the server said.
/// - Dropping the future cancels the call. Nothing is left running, and nothing more is pushed.
/// - The future can move between threads, so the loop can run as a task on any of them.
pub trait ModelClient {
    /// Sends one request and waits for the whole reply.
    fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> impl Future<Output = Result<ModelReply, ModelFailure>> + Send;
}

/// Where an adapter puts a reply's text as it streams in, so a client can show it early.
///
/// Make a new sink for each call. The text of a failed attempt then never mixes with the text of
/// the next one, and the caller drops it by dropping that attempt's receiver.
///
/// The channel has no bound. One call's text adds up to no more than the reply itself, and a push
/// that waited for a slow client would hold up reading the stream.
#[derive(Debug)]
pub struct DeltaSink {
    sender: UnboundedSender<String>,
    /// The latest token counts the call reported. The provider bills a call that fails part way
    /// too, so the caller reads these after a failure or a cancel.
    usage: Mutex<Option<Usage>>,
    progress: watch::Sender<Option<ModelProgress>>,
}

/// What a model that runs on this machine does before its reply begins, which can take minutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelProgress {
    /// It is being started, and reads its file into memory.
    Loading,
    /// It reads the conversation.
    Reading {
        /// How many of the tokens it has read, those that it still knew included.
        read: u64,
        /// How many tokens the conversation has.
        tokens: u64,
    },
}

impl DeltaSink {
    /// Makes a sink and the receiver that gets everything pushed into it, in order.
    pub fn channel() -> (Self, UnboundedReceiver<String>) {
        let (sender, receiver) = unbounded_channel();
        let sink = Self {
            sender,
            usage: Mutex::new(None),
            progress: watch::Sender::new(None),
        };
        (sink, receiver)
    }

    /// Records the call's token counts so far. A later report replaces an earlier one, since a
    /// provider's counts only grow.
    pub fn report_usage(&self, usage: Usage) {
        *self.usage.lock().unwrap_or_else(PoisonError::into_inner) = Some(usage);
    }

    /// The latest token counts reported, or none if the call reported none.
    pub fn usage_seen(&self) -> Option<Usage> {
        *self.usage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Says how far the model is. A later report replaces an earlier one that nobody has seen yet.
    pub fn report_progress(&self, progress: ModelProgress) {
        self.progress.send_replace(Some(progress));
    }

    /// Gets each report of how far the model is that comes from now on, or the newest of those that
    /// came since it last looked.
    pub fn progress(&self) -> watch::Receiver<Option<ModelProgress>> {
        self.progress.subscribe()
    }

    /// Passes on a piece of the reply's text.
    pub fn push(&self, text: &str) {
        // The receiver is gone only when nobody is watching the text any more. The reply is still
        // returned in full, so the text is safe to drop.
        let _ = self.sender.send(text.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_failure_says_what_went_wrong_and_what_the_server_said() {
        let refused = ModelFailure::BadRequest {
            message: "no such tool".to_owned(),
        };
        let unexpected = ModelFailure::UnexpectedStatus {
            status: 418,
            message: "a teapot".to_owned(),
        };
        for (failure, words) in [
            (ModelFailure::AuthFailed, "the provider refused the API key"),
            (refused, "the provider refused the request (no such tool)"),
            (
                unexpected,
                "the server answered with HTTP status 418 (a teapot)",
            ),
        ] {
            assert_eq!(failure.to_string(), words);
        }
    }

    #[test]
    fn a_reply_has_its_inputs_and_its_stored_message_in_name_order() {
        let input = json!({"timeout_seconds": 5, "command": "ls"});
        let reply = ModelReply {
            blocks: vec![Block::ToolCall {
                id: "call_1".to_owned(),
                name: "shell".to_owned(),
                input: input.clone(),
            }],
            stop: StopReason::ToolUse,
            usage: None,
            model: "example-model-1".to_owned(),
            backend: None,
            provider_content: ProviderContent {
                provider: Provider::Anthropic,
                message: json!({"role": "assistant", "content": [{"input": input}]}),
            },
        }
        .in_name_order();

        let sorted = r#"{"command":"ls","timeout_seconds":5}"#;
        let [Block::ToolCall { input, .. }] = reply.blocks.as_slice() else {
            panic!("the call is gone: {:?}", reply.blocks);
        };
        assert_eq!(input.to_string(), sorted);
        assert_eq!(
            reply.provider_content.message.to_string(),
            format!(r#"{{"content":[{{"input":{sorted}}}],"role":"assistant"}}"#)
        );
    }

    #[test]
    fn a_sink_keeps_the_latest_token_counts_reported() {
        let (sink, _receiver) = DeltaSink::channel();
        assert_eq!(sink.usage_seen(), None);

        let first = Usage {
            input_tokens: 10,
            ..Usage::default()
        };
        let later = Usage {
            output_tokens: 5,
            ..first
        };
        sink.report_usage(first);
        sink.report_usage(later);

        assert_eq!(sink.usage_seen(), Some(later));
    }
}
