//! Lets the user write their message in their own editor, through a file the editor opens.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::fd::BorrowedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::ui::foreground::{self, OpenProgram};

/// The editor used when neither `VISUAL` nor `EDITOR` is set.
pub(crate) const DEFAULT_EDITOR: &str = "vi";

/// Opens `text` in `editor`, run through the shell with the file's path after it, and returns
/// the text as the editor left it once it closes. `file` is where the text is kept meanwhile,
/// and `open` lets another thread end the editor.
///
/// The file is made new, readable by its owner only, and removed afterwards. The one line end
/// that editors add at the end is taken off. The caller gives the terminal back first and takes
/// it again afterwards. Fails, and the caller keeps the text it had, when the file is already
/// there or cannot be written or read, when the shell cannot find or run the editor, or when
/// the editor ends with a failure or is ended through `open`.
pub(crate) fn edit(
    editor: &str,
    text: &str,
    file: &Path,
    terminal: BorrowedFd,
    open: &OpenProgram,
) -> io::Result<String> {
    // A file made new cannot be one that someone else put there, or a link to elsewhere.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?
        .write_all(text.as_bytes())?;
    let edited = run_editor(editor, file, terminal, open).and_then(|()| fs::read_to_string(file));
    // The text is the user's own, so it is not left behind, whatever the editor did.
    let removed = fs::remove_file(file);
    let mut edited = edited?;
    removed?;
    if edited.ends_with('\n') {
        edited.pop();
    }
    Ok(edited)
}

/// Runs the editor on `file` and waits for it, failing unless it ends well.
fn run_editor(
    editor: &str,
    file: &Path,
    terminal: BorrowedFd,
    open: &OpenProgram,
) -> io::Result<()> {
    let mut command = foreground::shell_command(&format!("{editor} \"$1\""));
    command.arg("sh").arg(file);
    let status = foreground::run(command, None, terminal, open)?;
    if let Some(failure) = foreground::shell_failure(status) {
        return Err(failure);
    }
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(match status.code() {
            Some(code) => format!("the editor ended with status {code}"),
            None => "the editor was stopped".to_owned(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd;
    use std::path::PathBuf;

    use nix::pty::openpty;

    use super::*;

    /// A folder of the test's own, so tests that run at once do not share files.
    fn scratch_folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("halter-editor-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn edit_in(name: &str, editor: &str, text: &str) -> (io::Result<String>, bool) {
        let folder = scratch_folder(name);
        let file = folder.join("message.md");
        let terminal = openpty(None, None).unwrap();

        let edited = edit(
            editor,
            text,
            &file,
            terminal.slave.as_fd(),
            &OpenProgram::default(),
        );

        let left_behind = file.exists();
        fs::remove_dir_all(&folder).unwrap();
        (edited, left_behind)
    }

    #[test]
    fn the_editor_gets_the_text_and_its_changes_come_back() {
        let editor = "test \"$(cat \"$1\")\" = 'fix the dates' && printf 'fix the dates\\nand the times\\n' >";

        let (edited, left_behind) = edit_in("changes", editor, "fix the dates");

        assert_eq!(edited.unwrap(), "fix the dates\nand the times");
        assert!(!left_behind);
    }

    #[test]
    fn only_the_last_line_end_is_taken_off() {
        let (edited, _) = edit_in("ends", "printf 'one\\n\\n' >", "");

        assert_eq!(edited.unwrap(), "one\n");
    }

    #[test]
    fn the_file_is_for_its_owner_only() {
        // The editor writes the file's permissions into the file, as ls shows them.
        let (edited, _) = edit_in(
            "mode",
            "ls -l \"$1\" | cut -c 1-10 > \"$1.mode\"; mv \"$1.mode\"",
            "",
        );

        assert_eq!(edited.unwrap(), "-rw-------");
    }

    #[test]
    fn an_editor_that_fails_is_a_failure_and_leaves_no_file() {
        let (edited, left_behind) = edit_in("fails", "exit 3; true", "draft");

        let error = edited.unwrap_err();
        assert_eq!(error.to_string(), "the editor ended with status 3");
        assert!(!left_behind);
    }

    #[test]
    fn an_editor_the_shell_cannot_find_is_a_failure() {
        let (edited, left_behind) =
            edit_in("missing", "halter-no-such-editor 2>/dev/null", "draft");

        assert_eq!(
            edited.unwrap_err().to_string(),
            "the shell found no such command"
        );
        assert!(!left_behind);
    }

    #[test]
    fn a_file_already_there_is_not_used() {
        let folder = scratch_folder("there");
        let file = folder.join("message.md");
        fs::write(&file, "someone else's").unwrap();
        let terminal = openpty(None, None).unwrap();

        let edited = edit(
            "true",
            "draft",
            &file,
            terminal.slave.as_fd(),
            &OpenProgram::default(),
        );

        let kept = fs::read_to_string(&file).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(edited.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(kept, "someone else's");
    }
}
