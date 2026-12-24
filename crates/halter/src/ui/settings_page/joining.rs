//! What the settings page says of something that the open session lacks and gets with its next
//! prompt.

use halter_core::sandbox_setting::SandboxSetting;

use super::InForce;
use crate::additions::Addition;

/// The status of something that is on in the policy file and that the open session is about to
/// get.
pub(super) const ON_FROM_THE_NEXT_PROMPT: &str = "On from the next prompt";

impl InForce {
    /// Whether the session can be given tools that it runs without, which Halter runs in its
    /// sandbox.
    pub(crate) fn can_be_given_tools(&self) -> bool {
        self.sandbox == SandboxSetting::Os
    }

    /// Whether the session can be given `addition`. One that has read text from outside proposes no
    /// notes, and one that began with a version of a server gets no other version of it.
    pub(crate) fn can_get(&self, addition: &Addition) -> bool {
        let is_kept_from_it = match addition {
            Addition::WebSearch | Addition::Explorers | Addition::Advisor => false,
            Addition::ProposedNotes => self.has_outside_text,
            Addition::Server(name) => {
                self.approved_anew.contains(name) && self.began_with(name) && !self.has(addition)
            }
        };
        self.can_be_given_tools() && !is_kept_from_it
    }

    /// Whether the server `name` is in the session's first prompt.
    pub(super) fn began_with(&self, name: &str) -> bool {
        self.first_servers.iter().any(|server| server == name)
    }

    /// Whether the session was set up with `addition`, also while the user has it off.
    pub(crate) fn has(&self, addition: &Addition) -> bool {
        match addition {
            Addition::WebSearch => self.has_the_search(),
            Addition::ProposedNotes => self.can_propose_notes(),
            Addition::Explorers => self.can_ask_explorers(),
            Addition::Advisor => self.can_ask_the_advisor(),
            Addition::Server(name) => self.servers.contains(name),
        }
    }

    /// Whether the session gets `addition` with its next prompt.
    pub(super) fn is_getting(&self, addition: &Addition) -> bool {
        self.joining.contains(addition)
    }
}

/// What the page says once `name` is on in the open session from the next prompt on, or no longer
/// is, with the policy file as it was.
pub(super) fn switched_at_the_next_prompt(name: &str, on: bool) -> String {
    if on {
        format!("{name} is on in this session from the next prompt on.")
    } else {
        format!("{name} stays off in this session.")
    }
}

/// When the session gets what is turned on now and what that costs. `is_in_the_prompt` says that
/// its model has been told of the tools already.
pub(super) fn from_the_next_prompt(is_in_the_prompt: bool, in_force: &InForce) -> String {
    let cost = match (&in_force.uncached_once, is_in_the_prompt) {
        (_, true) => " It costs nothing, since its tools are still in the prompt.".to_owned(),
        (Some(cost), false) => {
            format!(" One model call then reads the whole conversation without the cache: {cost}.")
        }
        (None, false) => String::new(),
    };
    format!(
        "This session gets it from the next prompt on, with the rest of policy.toml as it is \
         now.{cost}"
    )
}
