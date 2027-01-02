//! The adapter for servers that speak OpenAI's chat completions format.

mod failure;
mod reply;
mod request;

use std::path::Path;
use std::pin::pin;

use futures_util::StreamExt;
use halter_core::model::{DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest};
use reqwest::Url;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};

use self::request::HostHabits;
pub use self::request::PicturePlace;
use crate::api_key::ApiKey;
use crate::client::{
    self, STALL_LIMIT, bearer, client_for, endpoint, socket_client, transport_failure,
};
use crate::request_text::request_text;
use crate::setup_error::SetupError;
use crate::sse::EventStream;

/// The hosts whose own pages say that a tool result may hold pictures. On any other a result with
/// one could be refused, so its pictures go in a user message there.
const HOSTS_WITH_PICTURES_IN_RESULTS: &[&str] = &["api.deepseek.com"];

/// The hosts that refuse a conversation with tools in which an earlier reply has no reasoning
/// field. Others may refuse a field they don't know, so only these get a blank one.
const HOSTS_THAT_NEED_REASONING: &[&str] =
    &["api.deepseek.com", "api.moonshot.ai", "api.moonshot.cn"];

/// The hosts that refuse a request with a field they don't know, and the option that asks for the
/// token counts is one. They send the counts without being asked.
const HOSTS_THAT_COUNT_UNASKED: &[&str] = &["api.mistral.ai"];

/// A model behind any server that speaks OpenAI's chat completions format, such as DeepSeek,
/// OpenRouter, Gemini's OpenAI-style endpoint or a local server.
///
/// Each call streams the reply and returns it whole. The reply's own copy, its reasoning fields
/// included, is sent back on later turns, because some servers refuse a history without them.
///
/// A failure's text never holds the API key, even when the server quotes it back.
#[derive(Debug, Clone)]
pub struct OpenaiCompatibleModel {
    client: reqwest::Client,
    url: Url,
    model: String,
    habits: HostHabits,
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
        let url = endpoint(base_url, "chat/completions")?;
        let is_one_of = |hosts: &[&str]| url.host_str().is_some_and(|host| hosts.contains(&host));
        let habits = HostHabits {
            pictures_in: if is_one_of(HOSTS_WITH_PICTURES_IN_RESULTS) {
                PicturePlace::ToolResult
            } else {
                PicturePlace::UserMessage
            },
            needs_reasoning: is_one_of(HOSTS_THAT_NEED_REASONING),
            counts_unasked: is_one_of(HOSTS_THAT_COUNT_UNASKED),
            reports_reading: false,
        };
        Ok(Self {
            client: client_for(&url)?,
            url,
            model: model.to_owned(),
            habits,
            authorization,
            // A server that takes no key gets none, so an empty one hides nothing.
            key_in_failures: ApiKey::new(api_key.unwrap_or_default()),
        })
    }

    /// Sets up calls to `model` in the program that listens on the Unix socket `path`.
    pub(crate) fn on_socket(model: &str, path: &Path) -> Result<Self, SetupError> {
        let on_this_machine = OpenaiCompatibleModel::new(model, "http://localhost/v1", None)?;
        Ok(Self {
            client: socket_client(path)?,
            habits: HostHabits {
                reports_reading: true,
                ..on_this_machine.habits
            },
            ..on_this_machine
        })
    }

    /// The same model with the pictures of tool results in `place`, whatever its host is known to
    /// take.
    #[must_use]
    pub fn with_pictures_in(mut self, place: PicturePlace) -> Self {
        self.habits.pictures_in = place;
        self
    }

    async fn send(&self, request: &ModelRequest) -> Result<reqwest::Response, ModelFailure> {
        let mut sending = self
            .client
            .post(self.url.clone())
            .header(CONTENT_TYPE, "application/json")
            .body(request_text(request::body(
                &self.model,
                request,
                self.habits,
            )));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_host_known_to_take_pictures_in_results_gets_them_there() {
        let place = |base_url| {
            OpenaiCompatibleModel::new("example-model", base_url, None)
                .map(|it| it.habits.pictures_in)
        };
        for base_url in ["https://api.deepseek.com", "https://api.deepseek.com/v1"] {
            assert_eq!(place(base_url).unwrap(), PicturePlace::ToolResult);
        }
        for base_url in [
            "http://localhost:8080/v1",
            "https://api.deepseek.com.example.org",
            "https://example.org/api.deepseek.com",
        ] {
            assert_eq!(place(base_url).unwrap(), PicturePlace::UserMessage);
        }
    }

    #[test]
    fn only_a_host_known_to_need_a_reasoning_field_gets_a_blank_one() {
        let needs_one = |base_url| {
            OpenaiCompatibleModel::new("example-model", base_url, None)
                .map(|it| it.habits.needs_reasoning)
        };
        for base_url in [
            "https://api.deepseek.com",
            "https://api.moonshot.ai/v1",
            "https://api.moonshot.cn/v1",
        ] {
            assert!(needs_one(base_url).unwrap());
        }
        for base_url in ["http://localhost:8080/v1", "https://api.mistral.ai/v1"] {
            assert!(!needs_one(base_url).unwrap());
        }
    }

    #[test]
    fn only_mistrals_own_api_is_not_asked_for_token_counts() {
        let counts_unasked = |base_url| {
            OpenaiCompatibleModel::new("example-model", base_url, None)
                .map(|it| it.habits.counts_unasked)
        };
        assert!(counts_unasked("https://api.mistral.ai/v1").unwrap());
        for base_url in [
            "https://api.deepseek.com",
            "http://localhost:8080/v1",
            "https://example.org/api.mistral.ai",
        ] {
            assert!(!counts_unasked(base_url).unwrap());
        }
    }

    #[test]
    fn the_live_check_can_name_the_place() {
        let model = OpenaiCompatibleModel::new("example-model", "https://api.deepseek.com", None)
            .unwrap()
            .with_pictures_in(PicturePlace::UserMessage);
        assert_eq!(model.habits.pictures_in, PicturePlace::UserMessage);
    }
}
