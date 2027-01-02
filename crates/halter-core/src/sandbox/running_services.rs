//! Where the services listen that start programs for the user when they are asked to. They run already, so
//! what they start has no wall around it.

use std::path::PathBuf;

use nix::unistd::Uid;

/// Those on Linux that are there now for `user`, each a folder or a socket: systemd, which a message bus
/// leads to as well, screen, and tmux where nobody moved it.
pub(crate) fn on_linux(user: Uid) -> Vec<PathBuf> {
    let places = [
        "/run/dbus".to_owned(),
        "/run/systemd/private".to_owned(),
        format!("/run/user/{user}/bus"),
        format!("/run/user/{user}/systemd"),
        "/run/screen".to_owned(),
        format!("/tmp/tmux-{user}"),
    ];
    // By their real place, since bubblewrap follows no link to put something there.
    let there = places
        .iter()
        .filter_map(|place| std::fs::canonicalize(place).ok());
    there.collect()
}

/// The folder in which tmux listens for `user` on a Mac, where nobody moved it.
pub(crate) fn of_tmux_on_a_mac(user: Uid) -> PathBuf {
    PathBuf::from(format!("/private/tmp/tmux-{user}"))
}
