//! Shows text in the user's pager, where the terminal's own search and scrolling work.

use std::io::{self, Write};
use std::process::{Command, Stdio};

/// The pager used when `PAGER` is not set: less, passing colour codes through.
pub(crate) const DEFAULT_PAGER: &str = "less -R";

/// Runs `pager` through the shell, as `PAGER` is meant to be read, with `text` on its standard
/// input, and waits until the user closes it.
///
/// The caller gives the terminal back first and takes it again afterwards. A pager closed
/// before it read all the text is no failure. Fails when the shell cannot be started, or says
/// it could not find or run the pager.
pub(crate) fn show(pager: &str, text: &str) -> io::Result<()> {
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(pager)
        .stdin(Stdio::piped())
        .spawn()?;
    if let Some(mut input) = child.stdin.take() {
        // The user may quit the pager before it has read everything, which ends the write with
        // a broken pipe. What they saw is what they wanted.
        let _ = input.write_all(text.as_bytes());
    }
    let status = child.wait()?;
    match status.code() {
        Some(NOT_FOUND) => Err(io::Error::other("the shell found no such command")),
        Some(NOT_RUNNABLE) => Err(io::Error::other("the shell could not run it")),
        _ => Ok(()),
    }
}

/// The status a POSIX shell exits with when the command is not found.
const NOT_FOUND: i32 = 127;

/// The status a POSIX shell exits with when the command was found but could not be run.
const NOT_RUNNABLE: i32 = 126;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pager_gets_the_whole_text_on_its_input() {
        let folder = std::env::temp_dir().join(format!("halter-pager-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let shown = folder.join("shown.txt");

        show(
            &format!("cat > '{}'", shown.display()),
            "line one\nline two\n",
        )
        .unwrap();

        let written = std::fs::read_to_string(&shown).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(written, "line one\nline two\n");
    }

    #[test]
    fn a_pager_the_shell_cannot_find_is_a_failure() {
        let shown = show("halter-no-such-pager-command 2>/dev/null", "text\n");

        assert!(shown.is_err());
    }

    #[test]
    fn a_pager_the_shell_cannot_run_is_a_failure() {
        let folder = std::env::temp_dir().join(format!("halter-pager-run-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // A file that is there but may not be run.
        let pager = folder.join("pager");
        std::fs::write(&pager, "").unwrap();

        let shown = show(&format!("'{}' 2>/dev/null", pager.display()), "text\n");

        std::fs::remove_dir_all(&folder).unwrap();
        assert!(shown.is_err());
    }

    #[test]
    fn a_pager_that_quits_before_reading_is_no_failure() {
        let long = "x".repeat(1 << 20);

        assert!(show("true", &long).is_ok());
    }
}
