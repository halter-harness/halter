//! Where the person is who answers a session's questions as they come.

/// Where a person answers what a session that stays open asks. Who answers at all is the
/// session's `WhenAsked`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersonAt {
    /// Nowhere while the session runs. A host the proxy refused then stays refused.
    Nowhere,
    /// At Halter's own terminal.
    Terminal,
    /// At the editor of this name, by the user's own word. The record names the editor with each
    /// answer.
    Editor(String),
    /// Perhaps at the editor of this name, which may also be set to say yes by itself. So it is
    /// asked about commands, tool calls and the first use of a key only: a yes to a new host or to an address nobody gave
    /// could send the project's text anywhere.
    PerhapsEditor(String),
}

impl PersonAt {
    /// Whether a person answers for certain, which a new host and an address nobody gave need.
    #[must_use]
    pub fn is_certain(&self) -> bool {
        match self {
            PersonAt::Terminal | PersonAt::Editor(_) => true,
            PersonAt::Nowhere | PersonAt::PerhapsEditor(_) => false,
        }
    }

    /// The editor the answers come through.
    pub(crate) fn editor(&self) -> Option<&str> {
        match self {
            PersonAt::Editor(name) | PersonAt::PerhapsEditor(name) => Some(name),
            PersonAt::Nowhere | PersonAt::Terminal => None,
        }
    }
}
