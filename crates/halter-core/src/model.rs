//! The parts of a model call that the session record keeps, in Halter's own terms.
//!
//! Each adapter converts its provider's reply into these types, so no provider's field names
//! reach the record or the loop.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The API format a model is reached through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    /// Anthropic's Messages API.
    Anthropic,
    /// Any server that speaks OpenAI's chat completions format.
    OpenaiCompatible,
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
    /// The provider does not know the model id.
    ModelNotFound,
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
    /// The reply could not be understood.
    BadReply {
        /// What was wrong with it.
        message: String,
    },
}
