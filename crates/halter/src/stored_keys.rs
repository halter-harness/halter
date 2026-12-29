//! Which API key a model gets: the one in the environment, else the one the user stored.

use std::fmt;

use halter_core::key_address::KeyAddress;
use halter_core::key_store::{KeyOwner, KeyStore, places_with_keys};
use halter_core::model::Provider;
use halter_core::profile::ModelSettings;
use halter_core::sandbox_setting::SandboxSetting;
use halter_models::{ANTHROPIC_BASE_URL, KNOWN_PROVIDERS, OPENAI_BASE_URL};

use crate::halter_home::halter_home;
use crate::key_test::owner_of;

/// Why a model does not get its key. Shown, it is the end of a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoKey {
    /// There is none.
    Missing(MissingKey),
    /// There may be one, but it can't be read, for this reason.
    Unreadable(String),
}

impl fmt::Display for NoKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoKey::Missing(key) => out.write_str(&key.why),
            NoKey::Unreadable(why) => out.write_str(why),
        }
    }
}

/// The key that a model names and that is nowhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MissingKey {
    /// The model's id.
    pub(crate) model: String,
    /// The environment variable its profile names.
    pub(crate) variable: String,
    /// Where it was looked for, as the end of a sentence.
    pub(crate) why: String,
    /// Whether the page of models has a row where the user can add it.
    pub(crate) can_be_added: bool,
}

/// The stored keys a session in `setting` may use, or none in the `outside` setting. There,
/// commands have the same rights as Halter and could read what it stores.
pub(crate) fn stored_keys(setting: SandboxSetting) -> Option<KeyStore> {
    match setting {
        SandboxSetting::Os => halter_home()
            .ok()
            .map(|home| KeyStore::of_this_system(&home)),
        SandboxSetting::Outside => None,
    }
}

/// What the provider lists say of its saved keys. A usable older credential need not be saved.
pub(crate) fn saved_key_summary(accounts: &[String]) -> String {
    if accounts.is_empty() {
        "Not saved".to_owned()
    } else {
        accounts.join(", ")
    }
}

/// The key for `model`, or none for a server that needs none.
///
/// When the profile has `key = "work"`, that named key is looked up in the store and never falls
/// back to a variable or another key. When it has `api_key_env`, a set variable comes first and
/// the stored default key is the fallback, as before. With neither selector, no key is used.
///
/// No message quotes a key, so a mistake cannot print it.
pub(crate) fn key_for(
    model: &ModelSettings,
    stored: Option<&KeyStore>,
) -> Result<Option<String>, NoKey> {
    if let Some(key_name) = &model.key {
        return named_key(model, stored, key_name);
    }
    let Some(name) = &model.api_key_env else {
        return Ok(None);
    };
    match std::env::var(name) {
        Ok(key) if !key.is_empty() => return Ok(Some(key)),
        Ok(_) | Err(std::env::VarError::NotPresent) => {}
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(NoKey::Unreadable(format!(
                "the profile's key variable {name} is not valid UTF-8"
            )));
        }
    }
    let missing = |why: String, can_be_added: bool| {
        NoKey::Missing(MissingKey {
            model: model.id.clone(),
            variable: name.clone(),
            why,
            can_be_added,
        })
    };
    let not_set = format!("the profile's key variable {name} is not set");
    let (Some(stored), Some(address)) = (stored, address(model)) else {
        return Err(missing(not_set, false));
    };
    let owner = KeyOwner::Address(address.clone());
    match stored.key_of(&owner) {
        Ok(Some(key)) => Ok(Some(key.expose().to_owned())),
        Ok(None) => Err(missing(
            format!("{not_set}, and no key is stored for {address}"),
            can_be_added(&owner, is_set),
        )),
        Err(error) => Err(NoKey::Unreadable(format!("{not_set}, and {error}"))),
    }
}

/// Looks up the named key `key_name` for `model` in `stored`. Fails when the key is not there,
/// never falling back to a variable or another key.
fn named_key(
    model: &ModelSettings,
    stored: Option<&KeyStore>,
    key_name: &str,
) -> Result<Option<String>, NoKey> {
    let Some(address) = address(model) else {
        return Err(NoKey::Missing(MissingKey {
            model: model.id.clone(),
            variable: format!("key = \"{key_name}\""),
            why: "the profile names a stored key, but the model has no address".to_owned(),
            can_be_added: false,
        }));
    };
    let Some(stored) = stored else {
        return Err(NoKey::Missing(MissingKey {
            model: model.id.clone(),
            variable: format!("key = \"{key_name}\""),
            why: "the profile names a stored key, but stored keys are not used in this setting"
                .to_owned(),
            can_be_added: false,
        }));
    };
    match stored.key_named(&address, key_name) {
        Ok(Some(key)) => Ok(Some(key.expose().to_owned())),
        Ok(None) => Err(NoKey::Missing(MissingKey {
            model: model.id.clone(),
            variable: format!("key = \"{key_name}\""),
            why: format!("no key named {key_name} is stored for {address}"),
            can_be_added: true,
        })),
        Err(error) => Err(NoKey::Unreadable(format!(
            "cannot read the stored key named {key_name}: {error}"
        ))),
    }
}

/// Whether the page of models takes a key for `owner`: a provider Halter knows, none of whose own
/// variables has a value, as `is_set` tells.
fn can_be_added(owner: &KeyOwner, is_set: impl Fn(&str) -> bool) -> bool {
    KNOWN_PROVIDERS.iter().any(|provider| {
        owner_of(provider).as_ref() == Some(owner)
            && !provider.key_names.iter().any(|name| is_set(name))
    })
}

/// Whether the environment has a value for the variable `name`. An empty one counts as unset.
fn is_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty())
}

/// The environment variable that the key of `model` comes from, when it comes from one.
/// None when the profile uses a named stored key instead.
pub(crate) fn variable_with_key(model: &ModelSettings) -> Option<&str> {
    if model.key.is_some() {
        return None;
    }
    model.api_key_env.as_deref().filter(|name| is_set(name))
}

/// Whether a key stored for `owner` is the one that `model` gets, since no variable has one
/// and no named key is set.
pub(crate) fn is_key_of(owner: &KeyOwner, model: &ModelSettings) -> bool {
    if model.key.is_some() {
        return false;
    }
    model.api_key_env.as_ref().is_some_and(|name| !is_set(name))
        && address(model).is_some_and(|address| KeyOwner::Address(address) == *owner)
}

/// The address of the server `model` is reached at.
pub(crate) fn address(model: &ModelSettings) -> Option<KeyAddress> {
    let url = match model.provider {
        Provider::Anthropic => model.base_url.as_deref().unwrap_or(ANTHROPIC_BASE_URL),
        Provider::OpenaiResponses => model.base_url.as_deref().unwrap_or(OPENAI_BASE_URL),
        Provider::OpenaiCompatible => model.base_url.as_deref()?,
        Provider::Local => return None,
    };
    KeyAddress::of(url).ok()
}

/// The selected store label, or none when no key is needed or the environment supplies it.
pub(crate) fn saved_label(model: &ModelSettings) -> Option<&str> {
    model.key.as_deref().or_else(|| {
        model.api_key_env.as_deref().filter(|name| !is_set(name))?;
        Some(halter_core::key_store::DEFAULT_NAME)
    })
}

/// The warning before a session in `setting` whose commands could read the stored keys, or none.
pub(crate) fn readable_keys_warning(setting: SandboxSetting) -> Option<String> {
    match setting {
        SandboxSetting::Os => None,
        SandboxSetting::Outside => {
            let places = places_with_keys(&halter_home().ok()?);
            (!places.is_empty()).then(|| {
                format!(
                    "The sandbox is outside, so commands can read the API keys stored in {}. \
                     Halter does not use them here. Remove them, and give each key in an \
                     environment variable.",
                    places.join(" and ")
                )
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(text: &str) -> ModelSettings {
        let profile = format!("schema_version = 1\n[model]\nid = \"example-1\"\n{text}\n");
        halter_core::profile::Profile::from_toml(&profile)
            .unwrap()
            .model
    }

    #[test]
    fn a_stored_key_is_that_of_a_model_at_its_address_without_a_variable() {
        let owner = |url: &str| KeyOwner::Address(KeyAddress::of(url).unwrap());
        let ours = owner(ANTHROPIC_BASE_URL);
        let with = |variable: &str| {
            model(&format!(
                "provider = \"anthropic\"\neffort = \"high\"\n{variable}"
            ))
        };
        let unset = with("api_key_env = \"HALTER_TEST_KEY_NOBODY_SETS\"");
        assert!(is_key_of(&ours, &unset));
        assert!(!is_key_of(&owner("https://a.example"), &unset));
        // Every process of a test has this one.
        assert!(!is_key_of(&ours, &with("api_key_env = \"PATH\"")));
        assert!(!is_key_of(&ours, &with("")));
    }

    #[test]
    fn the_variable_of_a_key_is_named_only_when_it_has_one() {
        let with = |variable: &str| {
            model(&format!(
                "provider = \"openai-responses\"\napi_key_env = \"{variable}\""
            ))
        };
        // Every process of a test has this one.
        assert_eq!(variable_with_key(&with("PATH")), Some("PATH"));
        assert_eq!(
            variable_with_key(&with("HALTER_TEST_KEY_NOBODY_SETS")),
            None
        );
    }

    #[test]
    fn a_key_is_added_for_a_known_provider_none_of_whose_variables_is_set() {
        let owner = |url: &str| KeyOwner::Address(KeyAddress::of(url).unwrap());
        let known = owner(ANTHROPIC_BASE_URL);
        assert!(can_be_added(&known, |_| false));
        assert!(!can_be_added(&known, |name| name == "ANTHROPIC_API_KEY"));
        assert!(can_be_added(&known, |name| name == "OPENAI_API_KEY"));
        assert!(!can_be_added(&owner("https://a.example"), |_| false));
    }

    #[test]
    fn a_model_without_a_base_url_is_at_its_provider_s_own_address() {
        for (settings, expected) in [
            (
                "provider = \"anthropic\"\neffort = \"high\"",
                "https://api.anthropic.com:443",
            ),
            (
                "provider = \"openai-responses\"",
                "https://api.openai.com:443",
            ),
            (
                "provider = \"anthropic\"\neffort = \"high\"\nbase_url = \"https://a.example\"",
                "https://a.example:443",
            ),
            (
                "provider = \"openai-responses\"\nbase_url = \"https://b.example/v1\"",
                "https://b.example:443",
            ),
            (
                "provider = \"openai-compatible\"\nbase_url = \"http://127.0.0.1:8080/v1\"",
                "http://127.0.0.1:8080",
            ),
        ] {
            let address = address(&model(settings)).unwrap();
            assert_eq!(address.to_string(), expected);
        }
    }

    #[test]
    fn stored_keys_are_for_the_os_sandbox_alone() {
        assert!(stored_keys(SandboxSetting::Outside).is_none());
    }
}
