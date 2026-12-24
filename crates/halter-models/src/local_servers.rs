//! Finds the model servers that run on this machine, and what each says about its models.

use std::time::Duration;

use futures_util::StreamExt;
use futures_util::future::join_all;
use futures_util::stream;
use halter_core::server_url::ServerUrl;
use halter_core::unseen_characters::is_unseen;
use reqwest::Url;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::client::{client_for, plain_local_client};
use crate::limited_body::limited_body;
use crate::setup_error::SetupError;

/// The most that is read of one answer. Any program can sit behind a port.
const MOST_BYTES: usize = 4 * 1024 * 1024;

/// The most models that are taken from one server.
const MOST_MODELS: usize = 200;

/// How many models are asked about at the same time, each on a connection of its own.
const ASKED_AT_ONCE: usize = 8;

/// The smallest context window a model needs, in tokens. Halter's own prompt and a few files fill
/// a smaller one at once.
pub const SMALLEST_WINDOW: u64 = 32 * 1024;

/// The programs that serve models on a user's machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalServerKind {
    /// Ollama.
    Ollama,
    /// LM Studio.
    LmStudio,
    /// llama.cpp's own server.
    LlamaCpp,
    /// vLLM.
    Vllm,
    /// Docker Model Runner.
    Docker,
}

/// The five ports that model servers use when the user doesn't choose another: Ollama's, LM
/// Studio's, llama.cpp's, vLLM's and Docker Model Runner's.
pub const USUAL_PORTS: [u16; 5] = [11434, 1234, 8080, 8000, 12434];

/// A model server that answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalServer {
    /// Which program it says it is, or none when it can't be told. Any program can claim to be one.
    pub kind: Option<LocalServerKind>,
    /// The port it answered on.
    pub port: u16,
    /// Its endpoint for chat completions, as a profile's `base_url` names it.
    pub base_url: String,
    /// The models it offers. Those that can't chat, such as embedding models, are left out where the
    /// server says so, and many servers don't.
    pub models: Vec<LocalModel>,
}

/// What a server says about one of its models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalModel {
    /// The id a request names it by.
    pub id: String,
    /// Its size on disk in bytes, if the server says.
    pub size_bytes: Option<u64>,
    /// The context window the server gives it, in tokens. None when the server doesn't say, as for
    /// one that isn't loaded yet. What the model could do with other settings is not told here.
    pub window_tokens: Option<u64>,
    /// Whether it supports tool calling, if the server says.
    pub calls_tools: Option<bool>,
    /// Whether the server passes the conversation on to another machine, or none when that can't be
    /// told.
    pub leaves_this_machine: Option<bool>,
}

/// Why Halter can't work with a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CannotUse {
    /// It has no tool calling.
    NoToolCalling,
    /// Its context window is under the smallest that works.
    SmallWindow {
        /// The window in tokens.
        tokens: u64,
    },
}

impl LocalModel {
    /// Why Halter can't work with this model, or none when nothing the server said speaks against
    /// it.
    pub fn cannot_use(&self) -> Option<CannotUse> {
        if self.calls_tools == Some(false) {
            return Some(CannotUse::NoToolCalling);
        }
        self.window_tokens
            .filter(|tokens| *tokens < SMALLEST_WINDOW)
            .map(|tokens| CannotUse::SmallWindow { tokens })
    }
}

/// Asks each of `ports` on this machine for its list of models, all at once, and returns the
/// servers that gave one, in the order of `ports`.
///
/// It takes `wait` at most. What a server had not said about a model by then stays unknown. No key
/// is sent, nothing is loaded or changed, and no proxy sees the requests. An error means that nothing
/// was looked at. Dropping the future stops the search.
pub async fn local_servers(ports: &[u16], wait: Duration) -> Result<Vec<LocalServer>, SetupError> {
    let client = plain_local_client()?;
    let until = Instant::now() + wait;
    let looks = ports.iter().map(|port| {
        let asker = Asker {
            client: client.clone(),
            port: *port,
            // Not `localhost`, which another program could answer on the other kind of address.
            root: format!("http://127.0.0.1:{port}"),
            until,
        };
        async move { asker.server().await }
    });
    Ok(join_all(looks).await.into_iter().flatten().collect())
}

/// Asks the server on this machine that `address` leads to what it runs, at that very address, or
/// returns none when nothing answers there. One that answers and lists no models, as when it wants a
/// key, is returned with none.
///
/// It keeps what [`local_servers`] says of the time, the key and the proxy. An error means that
/// nothing was asked, as for an address that leads to another machine.
pub async fn local_server_at(
    address: &ServerUrl,
    wait: Duration,
) -> Result<Option<LocalServer>, SetupError> {
    let port = address.loopback_port().ok_or(SetupError::InvalidBaseUrl)?;
    let url = Url::parse(address.as_str()).map_err(|_| SetupError::InvalidBaseUrl)?;
    let asker = Asker {
        client: client_for(&url)?,
        port,
        root: url.origin().ascii_serialization(),
        until: Instant::now() + wait,
    };
    if let Some(server) = asker.server().await {
        return Ok(Some(server));
    }
    let answers = asker.answers().await;
    Ok(answers.then(|| asker.found(None, "v1", Vec::new())))
}

/// Asks one server, until one moment.
struct Asker {
    client: reqwest::Client,
    port: u16,
    /// Its address without a path.
    root: String,
    until: Instant,
}

impl Asker {
    /// The server behind the port, or none when nothing there lists models.
    async fn server(&self) -> Option<LocalServer> {
        // Ollama is asked for first and by its own API. In OpenAI's list it writes each model's
        // publisher as the owner, who could pick another program's name.
        let version = self.get("api/version").await;
        let is_ollama = version.is_some_and(|answer| answer["version"].is_string());
        if is_ollama && let Some(models) = self.ollama_models().await {
            return Some(self.found(Some(LocalServerKind::Ollama), "v1", models));
        }
        let list = self.get("v1/models").await;
        let owner = list
            .as_ref()
            .filter(|_| !is_ollama)
            .and_then(|list| kind_of_owner(&list["data"][0]));
        if owner.is_none()
            && let Some(models) = self.lm_studio_models().await
        {
            return Some(self.found(Some(LocalServerKind::LmStudio), "v1", models));
        }
        if let Some(listed) = list.as_ref().and_then(|list| list["data"].as_array()) {
            let mut models = listed_models(listed, owner);
            if owner == Some(LocalServerKind::LlamaCpp) {
                self.add_llama_cpp_facts(&mut models).await;
            }
            let kind = owner.or(is_ollama.then_some(LocalServerKind::Ollama));
            return Some(self.found(kind, "v1", models));
        }
        if is_ollama {
            return Some(self.found(Some(LocalServerKind::Ollama), "v1", Vec::new()));
        }
        let list = self.get("engines/v1/models").await?;
        let docker = Some(LocalServerKind::Docker);
        let models = listed_models(list["data"].as_array()?, docker);
        Some(self.found(docker, "engines/v1", models))
    }

    fn found(
        &self,
        kind: Option<LocalServerKind>,
        path: &str,
        mut models: Vec<LocalModel>,
    ) -> LocalServer {
        // An id goes into requests as it is, so one that can't be shown whole is left out.
        models.retain(|model| !model.id.is_empty() && !model.id.contains(is_unseen));
        models.truncate(MOST_MODELS);
        LocalServer {
            kind,
            port: self.port,
            base_url: format!("{}/{path}", self.root),
            models,
        }
    }

    /// Ollama's models that can chat, with the window each one runs with where Ollama tells it.
    async fn ollama_models(&self) -> Option<Vec<LocalModel>> {
        let tags = self.get("api/tags").await?;
        let listed = tags["models"].as_array()?;
        let running = self.get("api/ps").await.unwrap_or_default();
        let named = listed
            .iter()
            .take(MOST_MODELS)
            .filter_map(|tag| Some((tag["name"].as_str()?, tag)));
        let models = stream::iter(named)
            .map(|(id, tag)| self.ollama_model(id, tag, &running))
            .buffered(ASKED_AT_ONCE)
            .collect::<Vec<_>>()
            .await;
        Some(models.into_iter().flatten().collect())
    }

    async fn ollama_model(&self, id: &str, tag: &Value, running: &Value) -> Option<LocalModel> {
        let answer = self.post("api/show", &json!({"model": id})).await;
        let was_told = answer.is_some();
        let shown = answer.unwrap_or_default();
        let abilities = shown["capabilities"]
            .as_array()
            .or_else(|| tag["capabilities"].as_array());
        let can = |ability: &str| {
            abilities.map(|abilities| abilities.iter().any(|listed| listed == ability))
        };
        if can("completion") == Some(false) {
            return None;
        }
        let runs = running["models"]
            .as_array()
            .and_then(|models| models.iter().find(|model| model["name"] == id));
        // Another program can have loaded the model with a window of its own. Ollama loads it again
        // for a request that asks for none, with the window from the settings.
        let window = tokens(&shown["serving_context_length"])
            .or_else(|| shown["parameters"].as_str().and_then(window_setting))
            .or_else(|| runs.and_then(|runs| tokens(&runs["context_length"])));
        let is_remote = [tag, &shown].iter().any(|answer| {
            let host = answer["remote_host"].as_str();
            host.is_some_and(|host| !host.is_empty())
        });
        Some(LocalModel {
            id: id.to_owned(),
            size_bytes: tag["size"].as_u64(),
            window_tokens: window,
            calls_tools: can("tools"),
            leaves_this_machine: (was_told || is_remote).then_some(is_remote),
        })
    }

    /// LM Studio's language models, with the window of each one that is loaded.
    async fn lm_studio_models(&self) -> Option<Vec<LocalModel>> {
        let answer = self.get("api/v1/models").await?;
        let listed = answer["models"].as_array()?;
        let models = listed.iter().filter(|model| model["type"] == "llm");
        Some(
            models
                .filter_map(|model| {
                    Some(LocalModel {
                        id: model["key"].as_str()?.to_owned(),
                        size_bytes: model["size_bytes"].as_u64(),
                        window_tokens: tokens(
                            &model["loaded_instances"][0]["config"]["context_length"],
                        ),
                        calls_tools: model["capabilities"]["trained_for_tool_use"].as_bool(),
                        leaves_this_machine: Some(false),
                    })
                })
                .collect(),
        )
    }

    /// Adds what llama.cpp's server says about the one model it runs. One that serves several says
    /// nothing here.
    async fn add_llama_cpp_facts(&self, models: &mut [LocalModel]) {
        let [model] = models else {
            return;
        };
        let props = self.get("props").await.unwrap_or_default();
        model.window_tokens = tokens(&props["default_generation_settings"]["n_ctx"]);
        model.calls_tools = props["chat_template_caps"]["supports_tools"].as_bool();
    }

    async fn get(&self, path: &str) -> Option<Value> {
        self.answer(self.client.get(self.url(path))).await
    }

    async fn post(&self, path: &str, body: &Value) -> Option<Value> {
        self.answer(self.client.post(self.url(path)).body(body.to_string()))
            .await
    }

    /// Whether anything answers here in HTTP, whatever it says.
    async fn answers(&self) -> bool {
        let asking = self.client.get(self.url("v1/models")).send();
        let answer = tokio::time::timeout_at(self.until, asking).await;
        answer.is_ok_and(|answer| answer.is_ok())
    }

    /// The JSON a request is answered with, or none when no such answer comes in time.
    async fn answer(&self, request: reqwest::RequestBuilder) -> Option<Value> {
        let asking = async {
            let response = request.send().await.ok()?;
            if !response.status().is_success() {
                return None;
            }
            let body = limited_body(response, MOST_BYTES).await.ok()?;
            serde_json::from_slice(&body).ok()
        };
        tokio::time::timeout_at(self.until, asking)
            .await
            .ok()
            .flatten()
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.root)
    }
}

/// The program that lists `model`, by the owner it writes for each of its models.
fn kind_of_owner(model: &Value) -> Option<LocalServerKind> {
    match model["owned_by"].as_str()? {
        "llamacpp" => Some(LocalServerKind::LlamaCpp),
        "vllm" => Some(LocalServerKind::Vllm),
        "docker" => Some(LocalServerKind::Docker),
        _ => None,
    }
}

/// The models of a list in OpenAI's form from a server of `kind`, with the window where it adds one.
fn listed_models(listed: &[Value], kind: Option<LocalServerKind>) -> Vec<LocalModel> {
    listed
        .iter()
        .filter_map(|model| {
            Some(LocalModel {
                id: model["id"].as_str()?.to_owned(),
                size_bytes: None,
                window_tokens: tokens(&model["max_model_len"])
                    .or_else(|| tokens(&model["dmr"]["context_window"])),
                calls_tools: None,
                // The programs that Halter knows by this list run their models themselves.
                leaves_this_machine: kind.map(|_| false),
            })
        })
        .collect()
}

/// A count of tokens. Servers write 0 for one they don't know.
fn tokens(value: &Value) -> Option<u64> {
    value.as_u64().filter(|tokens| *tokens > 0)
}

/// The window that the settings of an Ollama model give it, one setting to a line.
fn window_setting(settings: &str) -> Option<u64> {
    settings.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next() == Some("num_ctx")).then(|| words.next()?.parse().ok())?
    })
}
