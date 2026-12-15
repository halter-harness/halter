//! The adapter for Anthropic's Messages API.

mod failure;
mod reply;
mod request;

use std::pin::pin;

use futures_util::StreamExt;
use halter_core::model::{DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest};
use reqwest::Url;
use reqwest::header::{CONTENT_TYPE, HeaderValue};

use crate::client::{STALL_LIMIT, endpoint, http_client, transport_failure};
use crate::setup_error::SetupError;
use crate::sse::EventStream;

/// Where the API is when the profile names no base URL.
const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";

/// The API version every request asks for. A newer version can change what a request means, so
/// it changes only with this line.
const API_VERSION: &str = "2026-10-21";

/// A Claude model, reached through Anthropic's Messages API.
///
/// Each call streams the reply and returns it whole. The reply's own copy, thinking blocks and
/// their signatures included, is sent back unchanged on later turns.
#[derive(Debug)]
pub struct AnthropicModel {
    client: reqwest::Client,
    url: Url,
    model: String,
    // Marked sensitive, so the key never shows in `Debug` output.
    api_key: HeaderValue,
}

impl AnthropicModel {
    /// Sets up calls to `model` at `base_url`, or at Anthropic's own API when it is `None`.
    pub fn new(model: &str, base_url: Option<&str>, api_key: &str) -> Result<Self, SetupError> {
        let mut api_key = HeaderValue::from_str(api_key).map_err(|_| SetupError::InvalidApiKey)?;
        api_key.set_sensitive(true);
        Ok(Self {
            client: http_client()?,
            url: endpoint(base_url.unwrap_or(DEFAULT_BASE_URL), "v1/messages")?,
            model: model.to_owned(),
            api_key,
        })
    }

    async fn send(&self, request: &ModelRequest) -> Result<reqwest::Response, ModelFailure> {
        let sending = self
            .client
            .post(self.url.clone())
            .header("x-api-key", self.api_key.clone())
            .header("anthropic-version", API_VERSION)
            .header(CONTENT_TYPE, "application/json")
            .body(request::body(&self.model, request).to_string())
            .send();
        let Ok(sent) = tokio::time::timeout(STALL_LIMIT, sending).await else {
            return Err(ModelFailure::Stalled);
        };
        let response = sent.map_err(|error| transport_failure(&error))?;
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(failure::from_response(response).await)
        }
    }
}

impl ModelClient for AnthropicModel {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        let response = self.send(request).await?;
        let chunks = pin!(
            response
                .bytes_stream()
                .map(|chunk| chunk.map_err(|error| transport_failure(&error)))
        );
        let mut events = EventStream::new(chunks, STALL_LIMIT);
        reply::read(&mut events, deltas).await
    }
}
