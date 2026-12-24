//! Keeps the commands Halter runs out of Halter's own process, where the API key is.

/// Stops other processes of the same user, such as the model's commands, from reading this
/// process's environment or memory.
///
/// A command could otherwise read the key from `/proc/<halter's pid>/environ`, which shows the
/// environment the process started with, whatever it has removed since. Linux then makes the
/// process's `/proc` files root's. It does not keep out a command running as root, which can
/// still read them.
#[cfg(target_os = "linux")]
pub(crate) fn make_private() -> Result<(), String> {
    nix::sys::prctl::set_dumpable(false)
        .map_err(|error| format!("cannot hide the process from its commands: {error}"))
}

/// Does nothing. Systems other than Linux get no such switch here. On macOS the sandbox's profile
/// keeps a command from the environment and memory of a process outside its sandbox. A command
/// that runs without a sandbox may still read the environment, as `ps eww` shows it.
#[cfg(not(target_os = "linux"))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the result has the Linux version's shape, so the caller is the same on every system"
)]
pub(crate) fn make_private() -> Result<(), String> {
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn the_process_is_no_longer_dumpable() {
        make_private().unwrap();
        assert!(!nix::sys::prctl::get_dumpable().unwrap());
    }
}
