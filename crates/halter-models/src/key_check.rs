//! Tries an API key with one free request to its provider, before the key is stored.

use std::time::Duration;

use futures_util::StreamExt;
use halter_core::model::{ModelFailure, Provider};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use reqwest::{Response, StatusCode};
use serde_json::{Value, json};

use crate::anthropic::API_VERSION;
use crate::client::{bearer, http_client, send, transport_failure};
use crate::providers::KnownProvider;
use crate::setup_error::SetupError;

/// The most of an answer that is read. What Halter looks for comes in the first few kilobytes.
const MOST_READ: usize = 64 * 1024;

/// The free request that shows whether a provider takes a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyCheck {
    /// Where the request goes. It is the provider's own server, and it answers a wrong key with a
    /// failure.
    pub url: &'static str,
    /// How the request is made and its answer read.
    pub kind: KeyCheckKind,
}

/// The ways in which providers answer a key check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCheckKind {
    /// The URL is read, and only 401 means a refused key.
    Plain,
    /// The URL is read, and a wrong key is called a bad request, with words that name the key.
    /// Other bad requests, such as one from a country without the service, don't name it.
    WrongKeyIsBadRequest,
    /// The URL says which permissions a Hugging Face token has.
    HuggingFaceToken,
    /// The URL says what kind of OpenRouter key it is.
    OpenrouterKey,
    /// The model named here is asked for one token through the chat completions endpoint at the
    /// URL. It is free. 403 means a key without the right to use models.
    OneFreeToken(&'static str),
}

/// What a provider said about a key.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyVerdict {
    /// The provider takes the key.
    Accepted,
    /// The provider doesn't take the key.
    Refused,
    /// The key is real but may not call models, so its owner has to give it that right or make
    /// another.
    MayNotCallModels,
    /// The provider answered with a status that says nothing about the key, such as a server
    /// error.
    Unclear {
        /// The HTTP status.
        status: u16,
    },
    /// No whole answer came.
    NoAnswer(ModelFailure),
}

impl KeyCheckKind {
    /// Whether an answer with `status` has to be read to know what it says.
    fn reads_body(self, status: StatusCode) -> bool {
        match self {
            KeyCheckKind::Plain | KeyCheckKind::OneFreeToken(_) => false,
            KeyCheckKind::WrongKeyIsBadRequest => status == StatusCode::BAD_REQUEST,
            KeyCheckKind::HuggingFaceToken | KeyCheckKind::OpenrouterKey => status.is_success(),
        }
    }

    /// What an answer with `status` says. `body` is empty when it wasn't read.
    fn verdict(self, status: StatusCode, body: &str) -> KeyVerdict {
        let unclear = KeyVerdict::Unclear {
            status: status.as_u16(),
        };
        if status == StatusCode::UNAUTHORIZED {
            return KeyVerdict::Refused;
        }
        let limited = match self {
            KeyCheckKind::Plain => false,
            KeyCheckKind::WrongKeyIsBadRequest => {
                if status == StatusCode::BAD_REQUEST && body.contains("API key") {
                    return KeyVerdict::Refused;
                }
                false
            }
            KeyCheckKind::HuggingFaceToken => lacks_inference(body),
            KeyCheckKind::OpenrouterKey => is_management_key(body),
            KeyCheckKind::OneFreeToken(_) => status == StatusCode::FORBIDDEN,
        };
        if limited {
            KeyVerdict::MayNotCallModels
        } else if status.is_success() {
            KeyVerdict::Accepted
        } else {
            unclear
        }
    }
}

/// Whether a Hugging Face answer describes a fine-grained token without the right to call models.
/// The older kinds, read and write, have it.
fn lacks_inference(body: &str) -> bool {
    let answer: Value = serde_json::from_str(body).unwrap_or_default();
    let token = &answer["auth"]["accessToken"];
    token["role"] == "fineGrained"
        && !token["fineGrained"]
            .to_string()
            .contains("\"inference.serverless.write\"")
}

/// Whether an OpenRouter answer describes a key that only manages other keys.
fn is_management_key(body: &str) -> bool {
    let answer: Value = serde_json::from_str(body).unwrap_or_default();
    answer["data"]["is_management_key"] == true
}

/// Asks `provider` whether it takes `key`, waiting no longer than `wait`.
///
/// It costs nothing. The key goes to the provider's own address and to no redirect, and nothing
/// the provider says is passed on, so no part of the key comes back. An error means that no request
/// was sent. Dropping the future stops the check.
pub async fn check_key(
    provider: &KnownProvider,
    key: &str,
    wait: Duration,
) -> Result<KeyVerdict, SetupError> {
    let check = provider.key_check;
    let client = http_client()?;
    let request = match check.kind {
        KeyCheckKind::OneFreeToken(model) => {
            let body = json!({
                "model": model,
                "messages": [{"role": "user", "content": "hi"}],
                "max_tokens": 1,
            });
            client
                .post(check.url)
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_string())
        }
        KeyCheckKind::Plain
        | KeyCheckKind::WrongKeyIsBadRequest
        | KeyCheckKind::HuggingFaceToken
        | KeyCheckKind::OpenrouterKey => client.get(check.url),
    };
    let request = match provider.format {
        Provider::Anthropic => request
            .header("x-api-key", secret(key)?)
            .header("anthropic-version", API_VERSION),
        Provider::OpenaiCompatible | Provider::OpenaiResponses | Provider::Local => {
            request.header(AUTHORIZATION, bearer(key)?)
        }
    };
    let asking = async {
        let response = send(request).await?;
        let status = response.status();
        let body = if check.kind.reads_body(status) {
            first_part(response).await?
        } else {
            String::new()
        };
        Ok(check.kind.verdict(status, &body))
    };
    Ok(tokio::time::timeout(wait, asking)
        .await
        .unwrap_or(Err(ModelFailure::Stalled))
        .unwrap_or_else(KeyVerdict::NoAnswer))
}

/// The start of the answer's text, up to the most that is read.
async fn first_part(response: Response) -> Result<String, ModelFailure> {
    let mut body = Vec::new();
    let mut pieces = response.bytes_stream();
    while body.len() < MOST_READ
        && let Some(piece) = pieces.next().await
    {
        body.extend_from_slice(&piece.map_err(|error| transport_failure(&error))?);
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// `key` as a header of its own, marked so it never shows in `Debug` output.
fn secret(key: &str) -> Result<HeaderValue, SetupError> {
    let mut value = HeaderValue::from_str(key).map_err(|_| SetupError::InvalidApiKey)?;
    value.set_sensitive(true);
    Ok(value)
}
