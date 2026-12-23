//! The profile that an open session goes by, which the user can change after its start.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::event::{Entry, Line};
use crate::manifest::ProfileDefaults;
use crate::profile::Profile;

/// The profile a session goes by from its next request on, in place of the one before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedProfile {
    /// The SHA-256 of the profile as applied, in lowercase hex.
    pub sha256: String,
    /// The profile as applied, in full.
    pub settings: Profile,
    /// The settings the profile left out that Halter filled from a catalog of models, or none
    /// when it filled nothing. The profile above holds the values used.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProfileDefaults")]
    pub defaults: Option<ProfileDefaults>,
}

impl ChangedProfile {
    /// The change to `settings`, of which a catalog filled `defaults`.
    pub fn new(settings: Profile, defaults: Option<ProfileDefaults>) -> ChangedProfile {
        ChangedProfile {
            sha256: settings.sha256(),
            settings,
            defaults,
        }
    }
}

/// The last change of the profile in `lines`, or none when the session goes by the profile of
/// line 0. A rewind takes no change back, since the user chose the model and not the moment.
pub(crate) fn last_change(lines: &[Line]) -> Option<&ChangedProfile> {
    lines.iter().rev().find_map(|line| match &line.entry {
        Entry::SessionChanged(change) => change.profile.as_deref(),
        _ => None,
    })
}

/// The profile that the session of `lines` goes by after them, or none when the first line isn't
/// a session's start.
pub fn profile_now(lines: &[Line]) -> Option<&Profile> {
    let Entry::SessionStarted(manifest) = &lines.first()?.entry else {
        return None;
    };
    Some(last_change(lines).map_or(&manifest.profile, |change| &change.settings))
}

/// The key variables of every profile that the session of `lines` has gone by, each once, the
/// first profile's first. No command may see one of them, since a key stays the user's after a
/// change to another model.
pub fn key_variables(lines: &[Line]) -> Vec<String> {
    let mut names = Vec::new();
    for line in lines {
        let profile = match &line.entry {
            Entry::SessionStarted(manifest) => Some(&manifest.profile),
            Entry::SessionChanged(change) => {
                change.profile.as_deref().map(|change| &change.settings)
            }
            _ => None,
        };
        if let Some(name) = profile.and_then(|profile| profile.model.api_key_env.as_ref())
            && !names.contains(name)
        {
            names.push(name.clone());
        }
    }
    names
}
