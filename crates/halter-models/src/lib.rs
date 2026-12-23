//! Halter's model adapters, one for each provider API.
//!
//! No provider's types, errors or field names leave this crate.

mod anthropic;
mod api_key;
mod client;
mod download;
mod error_response;
mod openai_compatible;
mod openai_responses;
mod request_text;
mod setup_error;
mod sse;
mod tool_call_ids;
#[cfg(test)]
mod turn_requests;

pub use anthropic::{ANTHROPIC_BASE_URL, AnthropicModel};
pub use download::{DownloadError, download_text};
pub use openai_compatible::OpenaiCompatibleModel;
pub use openai_responses::{OPENAI_BASE_URL, OpenaiResponsesModel};
pub use setup_error::SetupError;
