//! The adapter for servers that speak OpenAI's chat completions format.

mod failure;
mod reply;
mod request;

use std::pin::pin;

use futures_util::StreamExt;
use halter_core::model::{DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest};
use reqwest::Url;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};

use crate::api_key::ApiKey;
use crate::client::{self, STALL_LIMIT, endpoint, http_client, transport_failure};
use crate::setup_error::SetupError;
use crate::sse::EventStream;

/// A model behind any server that speaks OpenAI's chat completions format, such as DeepSeek,
/// OpenRouter, Gemini's OpenAI-style endpoint or a local server.
///
/// Each call streams the reply and returns it whole. The reply's own copy, its reasoning fields
/// included, is sent back on later turns, because some servers refuse a history without them.
///
/// A failure's text never holds the API key, even when the server quotes it back.
#[derive(Debug)]
pub struct OpenaiCompatibleModel {
    client: reqwest::Client,
    url: Url,
    model: String,
    // Marked sensitive, so the key never shows in `Debug` output.
    authorization: Option<HeaderValue>,
    key_in_failures: ApiKey,
}

impl OpenaiCompatibleModel {
    /// Sets up calls to `model` at `base_url`, such as `https://api.deepseek.com`.
    ///
    /// There is no default server, so the base URL is always named. `api_key` is `None` for a
    /// local server that takes no key.
    pub fn new(model: &str, base_url: &str, api_key: Option<&str>) -> Result<Self, SetupError> {
        let authorization = api_key.map(bearer).transpose()?;
        Ok(Self {
            client: http_client()?,
            url: endpoint(base_url, "chat/completions")?,
            model: model.to_owned(),
            authorization,
            // A server that takes no key gets none, so an empty one hides nothing.
            key_in_failures: ApiKey::new(api_key.unwrap_or_default()),
        })
    }

    async fn send(&self, request: &ModelRequest) -> Result<reqwest::Response, ModelFailure> {
        let mut sending = self
            .client
            .post(self.url.clone())
            .header(CONTENT_TYPE, "application/json")
            .body(request::body(&self.model, request).to_string());
        if let Some(authorization) = &self.authorization {
            sending = sending.header(AUTHORIZATION, authorization.clone());
        }
        let response = client::send(sending).await?;
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(failure::from_response(response).await)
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
        reply::read(&mut events, deltas).await
    }
}

fn bearer(api_key: &str) -> Result<HeaderValue, SetupError> {
    let mut value = HeaderValue::from_str(&format!("Bearer {api_key}"))
        .map_err(|_| SetupError::InvalidApiKey)?;
    value.set_sensitive(true);
    Ok(value)
}

impl ModelClient for OpenaiCompatibleModel {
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
