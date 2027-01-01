//! The adapter for servers that speak OpenAI's Responses format, OpenAI's own API included.

mod failure;
mod reply;
mod request;

use std::pin::pin;

use futures_util::StreamExt;
use halter_core::model::{DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest};
use reqwest::Url;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};

use crate::api_key::ApiKey;
use crate::client::{self, STALL_LIMIT, bearer, client_for, endpoint, transport_failure};
use crate::request_text::request_text;
use crate::setup_error::SetupError;
use crate::sse::EventStream;

/// Where OpenAI's own API is, for a model with no base URL.
pub const OPENAI_BASE_URL: &str = "https://api.openai.com/v1";

/// A model behind any server that speaks OpenAI's Responses format, such as OpenAI's own API or
/// DeepSeek's Responses endpoint.
///
/// Each call streams the reply and returns it whole. Nothing is kept on the server: every
/// request carries the whole conversation, so the session record stays the only copy and a
/// resume works after any gap.
///
/// A failure's text never holds the API key, even when the server quotes it back.
#[derive(Debug, Clone)]
pub struct OpenaiResponsesModel {
    client: reqwest::Client,
    url: Url,
    model: String,
    // Marked sensitive, so the key never shows in `Debug` output.
    authorization: Option<HeaderValue>,
    key_in_failures: ApiKey,
}

impl OpenaiResponsesModel {
    /// Sets up calls to `model` at `base_url`, or at OpenAI's own API when it is `None`.
    ///
    /// `api_key` is `None` for a local server that takes no key.
    pub fn new(
        model: &str,
        base_url: Option<&str>,
        api_key: Option<&str>,
    ) -> Result<Self, SetupError> {
        let authorization = api_key.map(bearer).transpose()?;
        let url = endpoint(base_url.unwrap_or(OPENAI_BASE_URL), "responses")?;
        Ok(Self {
            client: client_for(&url)?,
            url,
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
            .body(request_text(request::body(&self.model, request)));
        if let Some(authorization) = &self.authorization {
            sending = sending.header(AUTHORIZATION, authorization.clone());
        }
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
        reply::read(&mut events, deltas).await
    }
}

impl ModelClient for OpenaiResponsesModel {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_no_base_url_the_calls_go_to_openai() {
        let model = OpenaiResponsesModel::new("example-model", None, Some("made-up")).unwrap();
        assert_eq!(model.url.as_str(), "https://api.openai.com/v1/responses");

        let local = OpenaiResponsesModel::new("m", Some("http://localhost:8080/v1"), None).unwrap();
        assert_eq!(local.url.as_str(), "http://localhost:8080/v1/responses");
    }
}
