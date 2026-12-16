//! How the screen names keys, the way the user's keyboard labels them.

/// The names of the keys the screen mentions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyNames {
    /// The key that sends.
    pub(crate) send: &'static str,
    /// Control with J, which starts a new line.
    pub(crate) new_line: &'static str,
    /// Control with C, which stops a run.
    pub(crate) stop: &'static str,
    /// Control with D, which quits.
    pub(crate) quit: &'static str,
}

/// A Mac's labels. Its keyboard says return, and its system fonts have the ⌃ sign.
pub(crate) const MAC: KeyNames = KeyNames {
    send: "return",
    new_line: "⌃J",
    stop: "⌃C",
    quit: "⌃D",
};

/// The labels elsewhere, in plain letters that every font has.
pub(crate) const OTHER: KeyNames = KeyNames {
    send: "enter",
    new_line: "ctrl+j",
    stop: "ctrl+c",
    quit: "ctrl+d",
};

/// The labels for the machine Halter was built for.
pub(crate) fn this_machine() -> KeyNames {
    if cfg!(target_os = "macos") {
        MAC
    } else {
        OTHER
    }
}
