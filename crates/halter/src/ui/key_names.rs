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
    /// Shift with the send key, which starts a new line where the terminal reports it.
    pub(crate) shift_send: &'static str,
    /// Shift with the tab key, which switches between the modes.
    pub(crate) switch_mode: &'static str,
    /// Control with G, which opens the user's editor.
    pub(crate) editor: &'static str,
    /// Control with T, which opens the pager.
    pub(crate) pager: &'static str,
    /// Control with Y, which copies the latest reply.
    pub(crate) copy: &'static str,
    /// Control with S, which opens the newest picture or page.
    pub(crate) open_picture: &'static str,
    /// Control with V, which takes the picture on the clipboard.
    pub(crate) paste_picture: &'static str,
    /// Control with L, which redraws the screen.
    pub(crate) redraw: &'static str,
    /// What scrolls by a few rows: a Mac's trackpad, or a mouse's wheel.
    pub(crate) wheel: &'static str,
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
    shift_send: "⇧return",
    switch_mode: "⇧tab",
    editor: "⌃G",
    pager: "⌃T",
    copy: "⌃Y",
    open_picture: "⌃S",
    paste_picture: "⌃V",
    redraw: "⌃L",
    wheel: "trackpad",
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
    shift_send: "shift+enter",
    switch_mode: "shift+tab",
    editor: "ctrl+g",
    pager: "ctrl+t",
    copy: "ctrl+y",
    open_picture: "ctrl+s",
    paste_picture: "ctrl+v",
    redraw: "ctrl+l",
    wheel: "wheel",
};

/// The labels for the machine Halter was built for.
pub(crate) fn this_machine() -> KeyNames {
    if cfg!(target_os = "macos") {
        MAC
    } else {
        OTHER
    }
}
