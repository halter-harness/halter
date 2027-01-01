//! Opens files in the programs that the user's desktop has for them.

use std::path::Path;
use std::process::{ExitStatus, Stdio};

use tokio::process::Command;

use crate::ui::clipboard::is_over_ssh;
use crate::ui::foreground::OUTSIDE_ANY_PROJECT;

/// The command that opens a file in the program the user chose for its kind, when one can run here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DesktopOpener(pub(crate) Option<&'static str>);

impl DesktopOpener {
    /// The one of this machine, from the operating system `os`, as `std::env::consts::OS` names it,
    /// and the environment that `variable` reads. Over SSH a program would open where nobody sees it.
    pub(crate) fn for_this_machine(
        os: &str,
        variable: impl Fn(&str) -> Option<String>,
    ) -> DesktopOpener {
        let set = |name: &str| variable(name).is_some_and(|value| !value.is_empty());
        DesktopOpener(match os {
            _ if is_over_ssh(&variable) => None,
            "macos" => Some("open"),
            _ if set("WAYLAND_DISPLAY") || set("DISPLAY") => Some("xdg-open"),
            _ => None,
        })
    }
}

/// Opens the file at `place` with `command`, and waits until that has ended, which some do only once
/// the user closes the program. Returns whether it went well. Dropping the future leaves the program
/// open.
pub(crate) async fn open_with(command: &str, place: &Path) -> bool {
    // Like the pager, it starts outside the workspace. A process group of its own keeps the
    // terminal's signals from it.
    let ended = Command::new(command)
        .arg(place)
        .current_dir(OUTSIDE_ANY_PROJECT)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .status()
        .await;
    ended.as_ref().is_ok_and(ExitStatus::success)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_machine_has_its_own_program_where_the_user_can_see_it() {
        let machine = |os: &str, set: &'static str| {
            let variable = |name: &str| (name == set).then(|| "here".to_owned());
            DesktopOpener::for_this_machine(os, variable).0
        };
        assert_eq!(machine("macos", ""), Some("open"));
        assert_eq!(machine("linux", "DISPLAY"), Some("xdg-open"));
        assert_eq!(machine("linux", "WAYLAND_DISPLAY"), Some("xdg-open"));
        assert_eq!(machine("linux", ""), None);
        assert_eq!(machine("macos", "SSH_TTY"), None);
    }
}
