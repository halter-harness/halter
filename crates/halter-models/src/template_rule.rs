//! Decides which chat template a downloaded model is run with, since a changed one can carry
//! instructions of a stranger.

use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use crate::hugging_face::{HubError, HubFiles, HuggingFace, ModelLink, ModelPage};
use crate::known_publishers::KnownPublisher;
use crate::model_file::ModelFile;

/// The template for a conversation with tools. llama.cpp prefers it, and Halter always has tools.
const WITH_TOOLS: &str = "tool_use";

/// Where a repository can keep its template. The first of them that has one counts.
const TEMPLATE_FILES: [&str; 2] = [
    "additional_chat_templates/tool_use.jinja",
    "chat_template.jinja",
];
const SETTINGS_FILES: [&str; 2] = ["chat_template.json", "tokenizer_config.json"];

/// Which chat template a model is run with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateRule {
    /// The file's own, since Halter knows who uploaded it.
    OfTheFile,
    /// The original one of the model that this one was made from, in place of the file's own.
    OfTheMaker(MakerTemplate),
    /// The file's own, but only after the user read it.
    AfterReading(WhyReading),
}

/// The chat template of a maker that Halter knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MakerTemplate {
    /// The name of the maker.
    pub maker: &'static str,
    /// The maker's model.
    pub model: String,
    /// The template.
    pub text: String,
    /// Whether the file has a template that says something else.
    pub differs: bool,
}

/// Why there is no original template to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhyReading {
    /// The page names no model of a maker that Halter knows.
    NoKnownMaker,
    /// This model of a known maker shows its files only to accounts that accepted its terms.
    NeedsTerms(String),
    /// This model of a known maker has no template.
    NoOriginal(String),
}

/// The template of `file` that llama.cpp uses for a conversation with tools, or none when the file
/// has none.
pub fn template_in(file: &ModelFile) -> Option<&str> {
    let named = |name: Option<&str>| {
        let mut templates = file.chat_templates.iter();
        templates.find(|template| template.name.as_deref() == name)
    };
    let found = named(Some(WITH_TOOLS)).or_else(|| named(None))?;
    Some(&found.text)
}

/// Decides which template the model on `page` is run with, where `file` is the header of its first
/// file. The original is read from the site for `wait` at most.
///
/// Fails when the site can't be asked, so a broken connection never counts as an answer.
/// Dropping the future stops it.
pub async fn template_rule(
    page: &ModelPage,
    file: &ModelFile,
    site: &HuggingFace,
    files: &HubFiles,
    wait: Duration,
) -> Result<TemplateRule, HubError> {
    if KnownPublisher::of(&page.id).is_some() {
        return Ok(TemplateRule::OfTheFile);
    }
    let made_from = page.made_from.iter().find(|id| maker_of(id).is_some());
    let Some(link) = made_from.and_then(|id| ModelLink::named(id)) else {
        return Ok(TemplateRule::AfterReading(WhyReading::NoKnownMaker));
    };
    let until = Instant::now() + wait;
    let original = match site.page(&link, wait).await {
        Ok(original) => original,
        Err(HubError::NoSuchModel) => {
            return Ok(TemplateRule::AfterReading(WhyReading::NoKnownMaker));
        }
        Err(error) => return Err(error),
    };
    // A model can move to another account, and then the site answers with that one's.
    let Some(maker) = maker_of(&original.id) else {
        return Ok(TemplateRule::AfterReading(WhyReading::NoKnownMaker));
    };
    let read = tokio::time::timeout_at(until, original_template(&original, files)).await;
    let why = match read.unwrap_or(Err(HubError::TimedOut)) {
        Ok(Some(text)) => {
            let own = template_in(file);
            return Ok(TemplateRule::OfTheMaker(MakerTemplate {
                maker,
                model: original.id,
                // Converting a model can take the empty lines off the end.
                differs: own.is_some_and(|own| own.trim_end() != text.trim_end()),
                text,
            }));
        }
        Ok(None) => WhyReading::NoOriginal(original.id),
        Err(HubError::NotAllowed) => WhyReading::NeedsTerms(original.id),
        Err(error) => return Err(error),
    };
    Ok(TemplateRule::AfterReading(why))
}

/// The name of the maker that uploaded the model `id`, or none for anyone else.
fn maker_of(id: &str) -> Option<&'static str> {
    match KnownPublisher::of(id)? {
        KnownPublisher::Maker(name) => Some(name),
        KnownPublisher::Uploader(_) => None,
    }
}

/// The template that `page` has for a conversation with tools, or none when it has none. An empty
/// one is no template, since llama.cpp would take the file's own for it.
async fn original_template(page: &ModelPage, files: &HubFiles) -> Result<Option<String>, HubError> {
    for path in TEMPLATE_FILES {
        let text = files.small_file(page, path).await?;
        if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
            return Ok(Some(text));
        }
    }
    for path in SETTINGS_FILES {
        if let Some(settings) = files.small_file(page, path).await? {
            let settings = serde_json::from_str(&settings).map_err(|_| HubError::Unreadable)?;
            let text = template_of_settings(&settings);
            if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
                return Ok(Some(text.to_owned()));
            }
        }
    }
    Ok(None)
}

/// The template in `settings`, which has one or a list of named ones.
fn template_of_settings(settings: &Value) -> Option<&str> {
    let template = &settings["chat_template"];
    let named = |name: &str| {
        let mut listed = template.as_array()?.iter();
        listed.find(|one| one["name"] == name)?["template"].as_str()
    };
    let only = template.as_str();
    only.or_else(|| named(WITH_TOOLS))
        .or_else(|| named("default"))
}
