//! Why a session at the terminal takes no prompt until the user picks another model or adds a key.

use halter_core::policy::OnlyLocal;
use halter_core::profile::ModelSettings;

use crate::only_local::why_prompts_wait;
use crate::stored_keys::MissingKey;
use crate::ui::item_lines::plain;

/// Why the model of an open session can't be sent anything. Each `why` is the end of a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HeldPrompts {
    /// Its key is not there.
    NoKey(MissingKey),
    /// A policy file allows only local models, and it is none.
    NotLocal {
        /// What is known of where it runs.
        why: String,
    },
}

impl HeldPrompts {
    /// Why the session on `model` takes no prompt, or none when it does. `no_key` is its key, when
    /// that is nowhere. Asks the model's server when `only_local` is on, which takes seconds at most.
    pub(crate) fn of(
        model: &ModelSettings,
        no_key: Option<&MissingKey>,
        only_local: OnlyLocal,
    ) -> Option<HeldPrompts> {
        match no_key {
            Some(key) => Some(HeldPrompts::NoKey(key.clone())),
            None => why_prompts_wait(only_local, model).map(|why| HeldPrompts::NotLocal { why }),
        }
    }

    /// What the user reads of it under the conversation, where one line has room.
    pub(crate) fn note(&self) -> String {
        match self {
            HeldPrompts::NoKey(key) => {
                let helps = if key.can_be_added {
                    "adds one or picks another"
                } else {
                    "picks another model"
                };
                format!("{} has no key. /model {helps}.", plain(&key.model))
            }
            HeldPrompts::NotLocal { why } => format!(
                "Only local models are allowed, and {}. /model picks another.",
                plain(why)
            ),
        }
    }

    /// What the user reads of it on the page of models.
    pub(crate) fn on_the_page(&self) -> String {
        match self {
            HeldPrompts::NoKey(key) => {
                let helps = if key.can_be_added {
                    "Add a key or pick another model.".to_owned()
                } else {
                    format!(
                        "Pick another model, or set {} and start Halter again.",
                        plain(&key.variable)
                    )
                };
                format!("Nothing can be sent yet: {}. {helps}", plain(&key.why))
            }
            HeldPrompts::NotLocal { why } => format!("Nothing can be sent yet: {}.", plain(why)),
        }
    }
}
