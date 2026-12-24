//! Tells a link to a model on Hugging Face from words to search for.

use halter_core::unseen_characters::is_unseen;
use reqwest::Url;

/// The names the site answers to.
const HOSTS: [&str; 3] = ["huggingface.co", "www.huggingface.co", "hf.co"];

/// What the site keeps under addresses that look like a model's.
const NOT_OWNERS: [&str; 6] = ["api", "collections", "datasets", "docs", "papers", "spaces"];

/// The longest name of an owner or a model.
const LONGEST_NAME: usize = 96;

/// What a user typed or pasted where models are searched for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchText {
    /// Words to search for.
    Words(String),
    /// A link to a model on Hugging Face, or to one of its files.
    Link(ModelLink),
    /// A link to something else.
    OtherLink,
}

impl SearchText {
    /// Tells what `typed` is. A name such as `example-lab/example-8b` without the site is searched
    /// for, since it may be only half typed.
    pub fn of(typed: &str) -> SearchText {
        let typed = typed.trim();
        let has_scheme = typed.contains("://");
        let host = typed.split('/').next().unwrap_or_default();
        if !has_scheme && !HOSTS.contains(&host.to_ascii_lowercase().as_str()) {
            return SearchText::Words(typed.to_owned());
        }
        let link = if has_scheme {
            ModelLink::of(typed)
        } else {
            ModelLink::of(&format!("https://{typed}"))
        };
        link.map_or(SearchText::OtherLink, SearchText::Link)
    }
}

/// The place of a model on Hugging Face, and of one of its files where a link names one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelLink {
    owner: String,
    name: String,
    revision: Option<String>,
    file: Option<String>,
}

impl ModelLink {
    /// The model called `id`, such as `example-lab/example-8b`, or none when nothing can be called
    /// that.
    pub fn named(id: &str) -> Option<ModelLink> {
        let (owner, name) = id.split_once('/')?;
        (is_name(owner) && is_name(name)).then(|| ModelLink {
            owner: owner.to_owned(),
            name: name.to_owned(),
            revision: None,
            file: None,
        })
    }

    /// The model that `address` leads to, or none when it is no page of a model.
    fn of(address: &str) -> Option<ModelLink> {
        let url = Url::parse(address).ok()?;
        if !matches!(url.scheme(), "http" | "https") || !HOSTS.contains(&url.host_str()?) {
            return None;
        }
        let mut steps = url.path_segments()?.filter(|step| !step.is_empty());
        let (owner, name) = (steps.next()?, steps.next()?);
        if NOT_OWNERS.contains(&owner) {
            return None;
        }
        let mut link = ModelLink::named(&format!("{owner}/{name}"))?;
        if matches!(steps.next(), Some("tree" | "blob" | "resolve" | "raw")) {
            let revision = steps.next().map_or(Some("main".to_owned()), decoded)?;
            link.revision = Some(revision).filter(|revision| revision != "main");
            let file: Vec<_> = steps.map(decoded).collect::<Option<_>>()?;
            // A folder is no file, and its page shows the model's files as well.
            link.file = Some(file.join("/")).filter(|file| is_model_file(file));
        }
        Some(link)
    }

    /// Whose model it is.
    pub(super) fn owner(&self) -> &str {
        &self.owner
    }

    /// The model's name without its owner's.
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// The version of the repository that the link names, unless it is the newest.
    pub(super) fn revision(&self) -> Option<&str> {
        self.revision.as_deref()
    }

    /// The file in the repository that the link names.
    pub(super) fn file(&self) -> Option<&str> {
        self.file.as_deref()
    }
}

/// Whether `path` names a file in the GGUF format.
pub(super) fn is_model_file(path: &str) -> bool {
    let ending = path.rsplit_once('.').map(|(_, ending)| ending);
    ending.is_some_and(|ending| ending.eq_ignore_ascii_case("gguf"))
}

/// Whether an owner or a model can be called `name`. A name of dots would lead to another folder.
fn is_name(name: &str) -> bool {
    let is_allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
    (1..=LONGEST_NAME).contains(&name.len())
        && name.bytes().all(is_allowed)
        && name.bytes().any(|byte| byte != b'.')
}

/// `step` of an address with its `%` codes read, or none when they stand for no text or for
/// characters that can't be seen.
fn decoded(step: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = step.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let (byte, after) = if *first == b'%' {
            let code = std::str::from_utf8(after.get(..2)?).ok()?;
            (u8::from_str_radix(code, 16).ok()?, &after[2..])
        } else {
            (*first, after)
        };
        bytes.push(byte);
        rest = after;
    }
    let text = String::from_utf8(bytes).ok()?;
    (!text.contains(is_unseen)).then_some(text)
}
