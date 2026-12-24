//! The tools that an open session was given after its start.

use std::borrow::Cow;
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::changed_profile::{ChangedProfile, last_change};
use crate::event::{Entry, Line};
use crate::extensions::{Extensions, OfferedServer, SearchService};
use crate::manifest::Manifest;
use crate::session_skills::{SessionSkill, recorded_skills};
use crate::tool::ToolSpec;

/// Tools that the model is offered from the next request on, beside those it had.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MoreTools {
    /// Their texts, in the order they follow the others.
    pub specs: Vec<ToolSpec>,
    /// The MCP servers that some of them belong to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<OfferedServer>,
    /// The search service that answers the web tools among them, or none without those.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SearchService")]
    pub search: Option<SearchService>,
    /// What the system prompt says of them at its end from here on, or none when it says so
    /// already. `StoppedSession::offer` sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub prompt_end: Option<String>,
}

/// What each line of `lines` added. A rewind takes none of it back.
pub(crate) fn added(lines: &[Line]) -> impl Iterator<Item = &MoreTools> {
    lines.iter().filter_map(|line| match &line.entry {
        Entry::SessionChanged(change) => change.more_tools.as_deref(),
        _ => None,
    })
}

/// The number of the newest line of `lines` that added something. Every request since then has other
/// tools or another system prompt than the ones before it, and still has after a rewind.
pub(crate) fn last_added(lines: &[Line]) -> Option<u64> {
    let adds = |line: &&Line| matches!(&line.entry, Entry::SessionChanged(change) if change.more_tools.is_some());
    lines.iter().rfind(adds).map(|line| line.seq)
}

/// The tools the model is offered after `lines`, whose session began as `manifest` says.
pub(crate) fn offered_tools<'a>(manifest: &'a Manifest, lines: &'a [Line]) -> Cow<'a, [ToolSpec]> {
    let more: Vec<&ToolSpec> = added(lines).flat_map(|more| &more.specs).collect();
    if more.is_empty() {
        return Cow::Borrowed(&manifest.tools);
    }
    Cow::Owned(manifest.tools.iter().chain(more).cloned().collect())
}

/// The system prompt after `lines`, whose session began as `manifest` says.
pub(crate) fn system_prompt_now(manifest: &Manifest, lines: &[Line]) -> String {
    let ends = added(lines).filter_map(|more| more.prompt_end.as_deref());
    [manifest.prompt.text.as_str()]
        .into_iter()
        .chain(ends)
        .collect()
}

/// The run manifest of the session of `lines`, with what the session was given since its start and
/// the profile it goes by now, or none when the first line holds none.
pub fn manifest_now(lines: &[Line]) -> Option<Manifest> {
    let Entry::SessionStarted(manifest) = &lines.first()?.entry else {
        return None;
    };
    let mut manifest = (**manifest).clone();
    for more in added(lines) {
        manifest.add(more);
    }
    manifest.add_skills(recorded_skills(lines));
    if let Some(change) = last_change(lines) {
        manifest.take_profile(change);
    }
    Some(manifest)
}

impl Manifest {
    /// Takes in the profile that the session goes by in place of the one before.
    pub(crate) fn take_profile(&mut self, change: &ChangedProfile) {
        self.profile_sha256.clone_from(&change.sha256);
        self.profile.clone_from(&change.settings);
        self.profile_defaults.clone_from(&change.defaults);
    }

    /// Takes in what the session was given after its start.
    pub(crate) fn add(&mut self, more: &MoreTools) {
        self.tools.extend_from_slice(&more.specs);
        if more.servers.is_empty() && more.search.is_none() {
            return;
        }
        let extensions = self.extensions.get_or_insert_with(Extensions::default);
        extensions.servers.extend_from_slice(&more.servers);
        extensions.search = more.search.or(extensions.search);
    }

    /// Takes in `skills`, which are all that the session has been given, in their last version.
    fn add_skills(&mut self, mut skills: BTreeMap<String, SessionSkill>) {
        if skills.is_empty() {
            return;
        }
        let extensions = self.extensions.get_or_insert_with(Extensions::default);
        for skill in &mut extensions.skills {
            if let Some(now) = skills.remove(&skill.name) {
                *skill = now.skill;
            }
        }
        let new = skills.into_values().map(|new| new.skill);
        extensions.skills.extend(new);
    }
}
