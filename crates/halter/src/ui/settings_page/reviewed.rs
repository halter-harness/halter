//! What a review on the settings page has shown the user, and the question whether they approve it.

use std::path::Path;

use halter_core::clock::Clock;
use halter_core::skills::FoundSkill;

use super::{hooks, skills};
use crate::hooks::ReadHook;
use crate::listed_hooks::PinnedSettings;
use crate::skills_review::ReadSkill;

/// Something that waits for a review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ToReview {
    /// The skill that was found there.
    Skill(FoundSkill),
    /// The hook with these settings.
    Hook(PinnedSettings),
}

impl ToReview {
    /// Reads it for the project in `workspace`, with all that there is to show of it in rows of at
    /// most `width` columns. Fails with a sentence on why it can't be shown.
    pub(crate) fn read(self, workspace: &Path, width: usize) -> Result<(Reviewed, String), String> {
        match self {
            ToReview::Skill(found) => {
                let name = found.name.clone();
                let read = ReadSkill::read(found, workspace, width);
                let (skill, page) = read.map_err(|why| skills::skill_not_shown(&name, &why))?;
                Ok((Reviewed::Skill(Box::new(skill)), page))
            }
            ToReview::Hook(settings) => {
                let read = ReadHook::read(&settings, width);
                let (hook, page) = read.map_err(|why| hooks::hook_not_shown(&settings, &why))?;
                Ok((Reviewed::Hook(Box::new(hook)), page))
            }
        }
    }
}

/// Something as the user was shown it, which is what a yes to it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reviewed {
    Skill(Box<ReadSkill>),
    Hook(Box<ReadHook>),
}

impl Reviewed {
    /// Its name as the page shows it.
    fn name(&self) -> String {
        match self {
            Reviewed::Skill(skill) => skills::shown_name(&skill.found.name),
            Reviewed::Hook(hook) => hooks::name(&hook.settings.command),
        }
    }

    pub(super) fn title(&self) -> String {
        format!("Approve {}?", self.name())
    }

    /// What a yes to it means.
    pub(super) fn words(&self) -> String {
        match self {
            Reviewed::Skill(_) => skills::APPROVE_WORDS.to_owned(),
            Reviewed::Hook(hook) => hooks::approve_words(&hook.settings),
        }
    }

    /// What `y` does.
    pub(super) fn yes(&self) -> &'static str {
        match self {
            Reviewed::Hook(hook) if hook.settings.enabled => "approve it",
            Reviewed::Skill(_) | Reviewed::Hook(_) => "approve it and turn it on",
        }
    }

    /// What Esc does.
    pub(super) fn no(&self) -> &'static str {
        match self {
            Reviewed::Skill(_) => "leave it out",
            Reviewed::Hook(_) => "leave it as it is",
        }
    }

    /// Keeps the user's yes to it, given at the time of `clock`.
    pub(crate) fn approve(&self, clock: &impl Clock) -> Result<(), String> {
        match self {
            Reviewed::Skill(skill) => skill.approve(clock),
            Reviewed::Hook(hook) => hook.approve(clock),
        }
    }

    /// What the page says once the user approved it, with what it says of turning it on.
    pub(crate) fn approved(&self, then: &str) -> String {
        format!("{} is approved. {then}", self.name())
    }

    /// What the page says when the yes could not be kept for the reason `why`.
    pub(crate) fn not_approved(&self, why: &str) -> String {
        format!("Your yes to {} was not kept: {why}.", self.name())
    }
}
