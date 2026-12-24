//! The profile that an open session goes by, which the user can change after its start.

use std::collections::HashSet;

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

    /// The change as a session that goes by `now` makes it. A change to another model gets limits
    /// that fit that one's window, since they may have been written for the one before.
    pub(crate) fn applied_over(&self, now: &Profile) -> ChangedProfile {
        if is_same_model(now, &self.settings) {
            self.clone()
        } else {
            self.fitted()
        }
    }

    /// The same change with limits that fit the window of its model, when that is known. A reply
    /// may hold a quarter of it at most.
    fn fitted(&self) -> ChangedProfile {
        let mut settings = self.settings.clone();
        settings.fit_to_window();
        ChangedProfile::new(settings, self.defaults.clone())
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

/// Every profile that the session of `lines` has gone by, the first one first, each with what
/// Halter filled in it from a catalog.
pub fn profiles_so_far(
    lines: &[Line],
) -> impl Iterator<Item = (&Profile, Option<&ProfileDefaults>)> {
    lines.iter().filter_map(|line| match &line.entry {
        Entry::SessionStarted(manifest) => {
            Some((&manifest.profile, manifest.profile_defaults.as_ref()))
        }
        Entry::SessionChanged(change) => change
            .profile
            .as_deref()
            .map(|change| (&change.settings, change.defaults.as_ref())),
        _ => None,
    })
}

/// The key variables of every profile that the session of `lines` has gone by, each once, the
/// first profile's first. No command may see one of them, since a key stays the user's after a
/// change to another model.
pub fn key_variables(lines: &[Line]) -> Vec<String> {
    let mut names = Vec::new();
    for (profile, _) in profiles_so_far(lines) {
        if let Some(name) = &profile.model.api_key_env
            && !names.contains(name)
        {
            names.push(name.clone());
        }
    }
    names
}

/// Whether two profiles name the same model at the same address or in the same file, so what one gave is the other's
/// own: its cache and its reasoning.
pub fn is_same_model(one: &Profile, other: &Profile) -> bool {
    let (one, other) = (&one.model, &other.model);
    one.provider == other.provider
        && one.id == other.id
        && one.base_url == other.base_url
        && one.file_sha256 == other.file_sha256
}

/// How the replies of a record stand to the profile in force after it.
#[derive(Debug, Default)]
pub(crate) struct RepliesNow {
    /// The `seq` of each reply that another model gave, and of each of its calls that brought none.
    pub(crate) of_other_models: HashSet<u64>,
    /// The `seq` of each reply whose request showed pictures where one of now leaves them out, or
    /// left them out where one of now shows them.
    pub(crate) with_other_pictures: HashSet<u64>,
    /// Whether a request of now leaves the pictures out.
    pub(crate) leaves_pictures_out: bool,
}

impl RepliesNow {
    /// Goes through `lines`, the whole record, whose changes hold for every branch.
    pub(crate) fn of(lines: &[Line]) -> RepliesNow {
        let mut replies = RepliesNow::default();
        let Some(now) = profile_now(lines) else {
            return replies;
        };
        replies.leaves_pictures_out = leaves_pictures_out_now(lines);
        let mut is_other = false;
        let mut left_out = false;
        for line in lines {
            match &line.entry {
                Entry::SessionStarted(manifest) => {
                    is_other = !is_same_model(&manifest.profile, now);
                }
                Entry::SessionChanged(change) => {
                    if let Some(change) = &change.profile {
                        is_other = !is_same_model(&change.settings, now);
                        left_out = leaves_pictures_out(change);
                    }
                }
                Entry::ModelCallFailed { .. } | Entry::ModelCallStopped { .. } if is_other => {
                    replies.of_other_models.insert(line.seq);
                }
                Entry::AssistantMessage { .. } => {
                    if is_other {
                        replies.of_other_models.insert(line.seq);
                    }
                    if left_out != replies.leaves_pictures_out {
                        replies.with_other_pictures.insert(line.seq);
                    }
                }
                _ => {}
            }
        }
        replies
    }
}

/// Whether the next request of the record `lines` leaves out every picture so far.
pub(crate) fn leaves_pictures_out_now(lines: &[Line]) -> bool {
    last_change(lines).is_some_and(leaves_pictures_out)
}

/// Whether requests leave out the pictures so far after `change`: its model isn't known to read
/// any. The model of line 0 needs no such rule, since it was shown only what it reads.
fn leaves_pictures_out(change: &ChangedProfile) -> bool {
    change.settings.model.reads_pictures != Some(true)
}
