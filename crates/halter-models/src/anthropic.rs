//! The adapter for Anthropic's Messages API.

mod failure;
mod reply;
mod request;

use std::pin::pin;

use futures_util::StreamExt;
use halter_core::model::{DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest};
use reqwest::Url;
use reqwest::header::{CONTENT_TYPE, HeaderValue};

use crate::api_key::ApiKey;
use crate::client::{self, STALL_LIMIT, client_for, endpoint, transport_failure};
use crate::request_text::request_text;
use crate::setup_error::SetupError;
use crate::sse::EventStream;

/// Where Anthropic's own API is, for a model with no base URL.
pub const ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com";

/// The API version every request asks for. A newer version can change what a request means, so
/// it changes only with this line.
pub(crate) const API_VERSION: &str = "2026-10-21";

/// A Claude model, reached through Anthropic's Messages API.
///
/// Each call streams the reply and returns it whole. The reply's own copy, thinking blocks and
/// their signatures included, is sent back unchanged on later turns.
///
/// Old results the record has cleared are cleared by the server. A reply that reports a
/// different number of cleared results is a failed call, since the model then saw a context
/// the record does not describe.
///
/// A failure's text never holds the API key, even when the server quotes it back.
#[derive(Debug, Clone)]
pub struct AnthropicModel {
    client: reqwest::Client,
    url: Url,
    model: String,
    // Marked sensitive, so the key never shows in `Debug` output.
    api_key: HeaderValue,
    key_in_failures: ApiKey,
}

impl AnthropicModel {
    /// Sets up calls to `model` at `base_url`, or at Anthropic's own API when it is `None`.
    pub fn new(model: &str, base_url: Option<&str>, api_key: &str) -> Result<Self, SetupError> {
        let key_in_failures = ApiKey::new(api_key);
        let mut api_key = HeaderValue::from_str(api_key).map_err(|_| SetupError::InvalidApiKey)?;
        api_key.set_sensitive(true);
        let url = endpoint(base_url.unwrap_or(ANTHROPIC_BASE_URL), "v1/messages")?;
        Ok(Self {
            client: client_for(&url)?,
            url,
            model: model.to_owned(),
            api_key,
            key_in_failures,
        })
    }

    async fn send(&self, request: &ModelRequest) -> Result<reqwest::Response, ModelFailure> {
        let body = request::body(&self.model, request);
        let mut sending = self
            .client
            .post(self.url.clone())
            .header("x-api-key", self.api_key.clone())
            .header("anthropic-version", API_VERSION)
            .header(CONTENT_TYPE, "application/json");
        if body.get("context_management").is_some() {
            sending = sending.header("anthropic-beta", request::CLEARING_BETA);
        }
        let sending = sending.body(request_text(body));
        let response = client::send(sending).await?;
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(failure::from_response(response, &self.key_in_failures).await)
        }
    }

    async fn stream(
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
        let (cleared, _) = request::cleared_and_kept(request);
        reply::read(&mut events, deltas, cleared).await
    }
}

impl ModelClient for AnthropicModel {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        self.stream(request, deltas)
            .await
            .map_err(|failure| self.key_in_failures.hide_in(failure))
    }
}
