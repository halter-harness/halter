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
    /// Escape, pressed twice to stop a run.
    pub(crate) escape: &'static str,
    /// Control with O, which steps to the next view.
    pub(crate) view: &'static str,
    /// The keys that scroll a page: page up and page down, which a Mac without them sends as fn with
    /// the up and down arrows.
    pub(crate) page: &'static str,
    /// The key that goes back to the newest line: End, which a Mac without one sends as fn
    /// with the right arrow.
    pub(crate) newest: &'static str,
}

/// A Mac's labels. Its keyboard says return, and its system fonts have the ⌃ sign.
pub(crate) const MAC: KeyNames = KeyNames {
    send: "return",
    new_line: "⌃J",
    stop: "⌃C",
    quit: "⌃D",
    newest: "fn→",
    view: "⌃O",
    page: "fn↑ fn↓",
    escape: "esc",
};

/// The labels elsewhere, in plain letters that every font has.
pub(crate) const OTHER: KeyNames = KeyNames {
    send: "enter",
    new_line: "ctrl+j",
    stop: "ctrl+c",
    quit: "ctrl+d",
    newest: "end",
    view: "ctrl+o",
    page: "pgup pgdn",
    escape: "esc",
};

/// The labels for the machine Halter was built for.
pub(crate) fn this_machine() -> KeyNames {
    if cfg!(target_os = "macos") {
        MAC
    } else {
        OTHER
    }
}
