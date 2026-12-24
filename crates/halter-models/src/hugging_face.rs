//! Finds open models on Hugging Face, and reads which files each one has.

mod files;
mod link;
mod versions;

use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream;
use halter_core::server_url::ServerUrl;
use reqwest::header::LOCATION;
use reqwest::{Response, StatusCode, Url};
use serde_json::Value;
use tokio::time::Instant;

use crate::client::client_for;
use crate::limited_body::{BodyError, limited_body};
use crate::setup_error::SetupError;

pub use files::{HeaderError, HubFiles};
pub(crate) use link::is_model_file;
pub use link::{ModelLink, SearchText};
pub use versions::{ModelVersion, RepositoryFile};
pub(crate) use versions::{is_companion, part_of};

/// The site itself.
const SITE: &str = "https://huggingface.co";

/// The most that is read of one answer. A model's page can hold a long chat template and hundreds of
/// file names.
const MOST_BYTES: usize = 8 * 1024 * 1024;

/// How many models a search asks for. Those that can't chat are left out of them.
const MOST_LISTED: &str = "50";

/// The most models of a search whose files are looked at.
const MOST_READ: usize = 20;

/// How many models are read at the same time.
const READ_AT_ONCE: usize = 8;

/// What Hugging Face calls the models that can hold a conversation.
const CHAT_TASKS: [&str; 4] = [
    "text-generation",
    "image-text-to-text",
    "video-text-to-text",
    "any-to-any",
];

/// A repository with an open model in the GGUF format. Apart from the commit, the sizes, the
/// checksums and the count of downloads, all of it is the word of whoever uploaded it.
/// It is always the main version of the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPage {
    /// Its name with that of its uploader, such as `example-lab/example-8b-GGUF`. Both are made of
    /// letters, digits, `-`, `_` and `.`.
    pub id: String,
    /// The exact version of the repository that the rest was read from.
    pub commit: String,
    /// The models it says it was made from, by their ids.
    pub made_from: Vec<String>,
    /// The licence it names, which can hold any character.
    pub license: Option<String>,
    /// How often it was downloaded in the last 30 days.
    pub downloads: Option<u64>,
    /// Whether its files are only for accounts that accepted its terms.
    pub asks_for_terms: bool,
    /// The same model at different sizes, the largest first.
    pub versions: Vec<ModelVersion>,
}

/// What a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundModels {
    /// The models with a file that llama.cpp could run, the most downloaded first.
    pub models: Vec<ModelPage>,
    /// How many were left out since they do something other than chat, such as speech.
    pub other_tasks: usize,
    /// How many could not be read, or not in time.
    pub unread: usize,
}

/// Why Hugging Face told nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HubError {
    /// The site could not be reached, or the connection broke part way.
    #[error("Hugging Face could not be reached")]
    Unreachable,
    /// No whole answer came in time.
    #[error("Hugging Face took too long to answer")]
    TimedOut,
    /// There is no such model for a visitor without an account.
    #[error("Hugging Face has no such model, or it is private")]
    NoSuchModel,
    /// The files are for accounts that accepted the model's terms on its page.
    #[error("the files need a Hugging Face key whose account accepted the model's terms")]
    NotAllowed,
    /// Too many requests came from this address.
    #[error("Hugging Face asks to wait before the next search")]
    TooManyRequests,
    /// The site answered with another failure.
    #[error("Hugging Face answered with status {0}")]
    Status(u16),
    /// The answer isn't what Halter knows how to read.
    #[error("Hugging Face gave an answer that Halter can't read")]
    Unreadable,
}

/// Hugging Face, asked as a visitor without an account. No key is sent. The only redirect that is
/// followed is the one to a model's new name, on the same server.
#[derive(Debug, Clone)]
pub struct HuggingFace {
    client: reqwest::Client,
    root: Url,
}

impl HuggingFace {
    /// The site itself.
    pub fn new() -> Result<HuggingFace, SetupError> {
        HuggingFace::with_root(SITE)
    }

    /// A server at `address` that answers as the site does.
    pub fn at(address: &ServerUrl) -> Result<HuggingFace, SetupError> {
        HuggingFace::with_root(address.as_str())
    }

    fn with_root(root: &str) -> Result<HuggingFace, SetupError> {
        let root = Url::parse(root).map_err(|_| SetupError::InvalidBaseUrl)?;
        Ok(HuggingFace {
            client: client_for(&root)?,
            root,
        })
    }

    /// Searches for models whose name has `words` in it, for `wait` at most.
    ///
    /// The words are all that is sent. A model that could not be read by then is counted and left out,
    /// and it is a failure when that goes for all of them.
    /// Dropping the future stops the search.
    pub async fn search(&self, words: &str, wait: Duration) -> Result<FoundModels, HubError> {
        let until = Instant::now() + wait;
        let mut url = self.url(&["api", "models"]);
        url.query_pairs_mut()
            .append_pair("search", words)
            .append_pair("filter", "gguf")
            .append_pair("sort", "downloads")
            .append_pair("direction", "-1")
            .append_pair("limit", MOST_LISTED)
            .append_pair("full", "true");
        let answer = self.get(url, until).await?;
        let listed = answer.as_array().ok_or(HubError::Unreadable)?;
        let (chat, other): (Vec<&Value>, Vec<&Value>) =
            listed.iter().partition(|one| can_chat(one));
        let links = chat
            .iter()
            .filter_map(|one| ModelLink::named(one["id"].as_str()?))
            .take(MOST_READ);
        // An iterator over borrowed values can't wait in a task that moves between threads.
        let links: Vec<_> = links.collect();
        let read: Vec<_> = stream::iter(links)
            .map(|link| async move { self.read(&link, until).await })
            .buffered(READ_AT_ONCE)
            .collect()
            .await;
        let failures = || read.iter().filter_map(|page| page.as_ref().err());
        let unread = failures().count();
        // One that is gone or private says nothing about the site.
        let failure = failures().find(|failure| **failure != HubError::NoSuchModel);
        if let Some(failure) = failure.filter(|_| unread == read.len()) {
            return Err(failure.clone());
        }
        let models = read
            .into_iter()
            .flatten()
            .filter(|page| !page.versions.is_empty());
        Ok(FoundModels {
            models: models.collect(),
            other_tasks: other.len(),
            unread,
        })
    }

    /// Reads the page of the model that `link` leads to, for `wait` at most. A link to one file leaves
    /// only the version with that file. There can be no version at all, as for a model in another
    /// format.
    ///
    /// Dropping the future stops it.
    pub async fn page(&self, link: &ModelLink, wait: Duration) -> Result<ModelPage, HubError> {
        self.read(link, Instant::now() + wait).await
    }

    async fn read(&self, link: &ModelLink, until: Instant) -> Result<ModelPage, HubError> {
        let mut url = self.url(&["api", "models", link.owner(), link.name()]);
        url.query_pairs_mut().append_pair("blobs", "true");
        let answer = self.get(url, until).await?;
        let mut page = page_of(&answer).ok_or(HubError::Unreadable)?;
        if let Some(file) = link.file() {
            page.versions.retain(|version| version.has(file));
        }
        Ok(page)
    }

    /// The address of `path` on the site. Each step of it is encoded, so none can lead elsewhere.
    fn url(&self, path: &[&str]) -> Url {
        let mut url = self.root.clone();
        url.path_segments_mut()
            .expect("an http address has a path")
            .pop_if_empty()
            .extend(path);
        url
    }

    async fn get(&self, url: Url, until: Instant) -> Result<Value, HubError> {
        let asking = async {
            let mut response = self.sent(url).await?;
            if let Some(new_name) = self.new_name_in(&response) {
                response = self.sent(new_name).await?;
            }
            match response.status() {
                StatusCode::OK => {}
                // The site says 401 of a model that isn't there, since it could be a private one.
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
                    return Err(HubError::NoSuchModel);
                }
                StatusCode::TOO_MANY_REQUESTS => return Err(HubError::TooManyRequests),
                other => return Err(HubError::Status(other.as_u16())),
            }
            let body = limited_body(response, MOST_BYTES).await;
            let body = body.map_err(|error| match error {
                BodyError::Broken => HubError::Unreachable,
                BodyError::TooLarge => HubError::Unreadable,
            })?;
            serde_json::from_slice(&body).map_err(|_| HubError::Unreadable)
        };
        tokio::time::timeout_at(until, asking)
            .await
            .unwrap_or(Err(HubError::TimedOut))
    }

    async fn sent(&self, url: Url) -> Result<Response, HubError> {
        let response = self.client.get(url).send().await;
        response.map_err(|_| HubError::Unreachable)
    }

    /// Where `response` says that a renamed model is now, or none when it says something else or
    /// leads off the site.
    fn new_name_in(&self, response: &Response) -> Option<Url> {
        let to = response.headers().get(LOCATION)?.to_str().ok()?;
        let to = response.url().join(to).ok()?;
        let models = self.url(&["api", "models", ""]);
        let is_model = to.origin() == models.origin() && to.path().starts_with(models.path());
        (response.status().is_redirection() && is_model).then_some(to)
    }
}

/// Whether the listed model `one` can hold a conversation, or doesn't say what it does.
fn can_chat(one: &Value) -> bool {
    let task = one["pipeline_tag"].as_str();
    task.is_none_or(|task| CHAT_TASKS.contains(&task))
}

/// The page that `answer` describes, or none when it lacks what every page has.
fn page_of(answer: &Value) -> Option<ModelPage> {
    let id = answer["id"].as_str()?;
    ModelLink::named(id)?;
    let commit = answer["sha"].as_str().filter(|commit| {
        commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
    })?;
    let card = &answer["cardData"];
    // One without a common licence is called `other`, with its real name beside it.
    let license = card["license_name"]
        .as_str()
        .filter(|_| card["license"] == "other")
        .or_else(|| card["license"].as_str());
    Some(ModelPage {
        id: id.to_owned(),
        commit: commit.to_owned(),
        made_from: ids_in(&card["base_model"]),
        license: license.map(str::to_owned),
        downloads: answer["downloads"].as_u64(),
        // `false`, or how the terms are accepted.
        asks_for_terms: answer["gated"] != false,
        versions: versions::versions_in(answer["siblings"].as_array()?),
    })
}

/// The ids of models in `value`, which is one or a list.
fn ids_in(value: &Value) -> Vec<String> {
    let listed = value
        .as_array()
        .map_or(std::slice::from_ref(value), Vec::as_slice);
    let ids = listed.iter().filter_map(Value::as_str);
    ids.filter(|id| ModelLink::named(id).is_some())
        .map(str::to_owned)
        .collect()
}
