//! Which API key a model gets: the one in the environment, else the one the user stored.

use halter_core::key_address::KeyAddress;
use halter_core::key_store::{KeyOwner, KeyStore, places_with_keys};
use halter_core::model::Provider;
use halter_core::profile::ModelSettings;
use halter_core::sandbox_setting::SandboxSetting;
use halter_models::{ANTHROPIC_BASE_URL, OPENAI_BASE_URL};

use crate::halter_home::halter_home;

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

/// The key for `model`, or none for a server that needs none. A variable that is set comes first,
/// and then the key `stored` for exactly the address the profile names.
///
/// No message quotes a key, so a mistake cannot print it.
pub(crate) fn key_for(
    model: &ModelSettings,
    stored: Option<&KeyStore>,
) -> Result<Option<String>, String> {
    let Some(name) = &model.api_key_env else {
        return Ok(None);
    };
    match std::env::var(name) {
        // An empty variable counts as unset, as a shell's `KEY= halter` means.
        Ok(key) if !key.is_empty() => return Ok(Some(key)),
        Ok(_) | Err(std::env::VarError::NotPresent) => {}
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(format!(
                "the profile's key variable {name} is not valid UTF-8"
            ));
        }
    }
    let not_set = format!("the profile's key variable {name} is not set");
    let (Some(stored), Some(address)) = (stored, address(model)) else {
        return Err(not_set);
    };
    match stored.key_of(&KeyOwner::Address(address.clone())) {
        Ok(Some(key)) => Ok(Some(key.expose().to_owned())),
        Ok(None) => Err(format!("{not_set}, and no key is stored for {address}")),
        Err(error) => Err(format!("{not_set}, and {error}")),
    }
}

/// Whether a key stored for `owner` is the one that `model` gets, since no variable has one.
pub(crate) fn is_key_of(owner: &KeyOwner, model: &ModelSettings) -> bool {
    let variable = model.api_key_env.as_ref();
    variable.is_some_and(|name| std::env::var_os(name).is_none_or(|key| key.is_empty()))
        && address(model).is_some_and(|address| KeyOwner::Address(address) == *owner)
}

/// The address of the server `model` is reached at.
fn address(model: &ModelSettings) -> Option<KeyAddress> {
    let url = match model.provider {
        Provider::Anthropic => model.base_url.as_deref().unwrap_or(ANTHROPIC_BASE_URL),
        Provider::OpenaiResponses => model.base_url.as_deref().unwrap_or(OPENAI_BASE_URL),
        Provider::OpenaiCompatible => model.base_url.as_deref()?,
    };
    KeyAddress::of(url).ok()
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
