//! Finds the models that the open session can change to, from what is on this machine.

use std::path::Path;

use halter_core::changed_profile::profiles_so_far;
use halter_core::event::Line;
use halter_core::key_address::KeyAddress;
use halter_core::key_store::KeyOwner;
use halter_core::model_list::ModelList;
use halter_core::profile::Profile;
use halter_core::sandbox_setting::SandboxSetting;
use halter_models::{KNOWN_PROVIDERS, KnownProvider};
use jiff::Timestamp;

use crate::halter_home::halter_home;
use crate::model_catalog::listed_model;
use crate::model_choices::{KeyPlace, ModelChoices, Sources, WithKey, model_choices};
use crate::price_list;
use crate::run::utc_day;
use crate::stored_keys::stored_keys;

/// What the session of `lines` can change to, and a sentence on what could not be read, if
/// anything. `setting` is its sandbox, and `profile_file` is where new sessions have theirs from.
///
/// It looks at the key variables of the providers Halter knows, its stored keys and the price
/// lists it kept. Nothing is sent anywhere.
pub(crate) fn models_here(
    lines: &[Line],
    setting: SandboxSetting,
    profile_file: Option<&Path>,
    now: Timestamp,
) -> (ModelChoices, Option<String>) {
    let mut problem = None;
    let used = halter_home().map_or_else(Err, |home| {
        ModelList::read(&home).map_err(|error| error.to_string())
    });
    let used = used.map_or_else(
        |why| {
            problem = Some(format!("The models used before are missing: {why}."));
            Vec::new()
        },
        |list| list.used,
    );
    let stored = stored_keys(setting).map(|store| store.with_a_key(owners()));
    let stored = match stored {
        None => Vec::new(),
        Some(Ok(stored)) => stored,
        Some(Err(why)) => {
            problem = Some(format!("The stored keys can't be used: {why}."));
            Vec::new()
        }
    };
    let is_set = |name: &str| std::env::var(name).is_ok_and(|key| !key.is_empty());
    let providers = KNOWN_PROVIDERS.iter().filter_map(|provider| {
        Some(WithKey {
            key: key_place(provider, is_set, &stored)?,
            list: price_list::at_hand_in_home(provider.catalog_id),
            provider,
        })
    });
    let providers: Vec<WithKey> = providers.collect();
    // One that can't be read stops the next new session, which says what is wrong with it.
    let of_new_sessions = profile_file
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| Profile::from_toml(&text).ok());
    let session: Vec<_> = profiles_so_far(lines).collect();
    let today = utc_day(now);
    let sources = Sources {
        session: &session,
        of_new_sessions: of_new_sessions.as_ref(),
        used: &used,
        providers: &providers,
        listed: &|profile| listed_model(profile, price_list::at_hand_in_home, &today),
    };
    (model_choices(&sources, &today), problem)
}

/// Where each provider's key is stored when it is.
fn owners() -> Vec<KeyOwner> {
    KNOWN_PROVIDERS.iter().filter_map(owner).collect()
}

fn owner(provider: &KnownProvider) -> Option<KeyOwner> {
    KeyAddress::of(provider.base_url)
        .ok()
        .map(KeyOwner::Address)
}

/// Where `provider`'s key comes from: the first of its variables that `is_set`, or else the
/// store, when it is one of those `stored`.
fn key_place(
    provider: &KnownProvider,
    is_set: impl Fn(&str) -> bool,
    stored: &[KeyOwner],
) -> Option<KeyPlace> {
    let mut names = provider.key_names.iter().copied();
    if let Some(name) = names.clone().find(|name| is_set(name)) {
        return Some(KeyPlace::Variable(name));
    }
    let is_stored = owner(provider).is_some_and(|owner| stored.contains(&owner));
    names.next().filter(|_| is_stored).map(KeyPlace::Stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_key_is_looked_for_at_the_address_of_every_provider() {
        let owners = owners();
        assert_eq!(owners.len(), KNOWN_PROVIDERS.len());
        assert!(owners.contains(&owner(&KNOWN_PROVIDERS[0]).unwrap()));
    }

    #[test]
    fn a_variable_that_is_set_comes_before_a_stored_key() {
        let google = KNOWN_PROVIDERS
            .iter()
            .find(|provider| provider.key_names.len() > 1)
            .unwrap();
        let (first, second) = (google.key_names[0], google.key_names[1]);
        let stored = [owner(google).unwrap()];

        let place = |set: &str, stored: &[KeyOwner]| key_place(google, |name| name == set, stored);

        assert_eq!(place(second, &stored), Some(KeyPlace::Variable(second)));
        assert_eq!(place("OTHER", &stored), Some(KeyPlace::Stored(first)));
        assert_eq!(place("OTHER", &[]), None);
        let another = owner(&KNOWN_PROVIDERS[0]).unwrap();
        assert_eq!(place("OTHER", &[another]), None);
    }
}
