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
/// The file is made new, readable by its owner only, and removed afterwards whatever happened.
/// The one line end that editors add at the end is taken off. An editor that ends with a
/// failure still gives back what it saved: vi ends with status 1 after any error met while
/// editing, and its way to give up, `:cq`, saves nothing anyway. The caller gives the terminal
/// back first and takes it again afterwards. Fails, and the caller keeps the text it had, when
/// the file is already there or cannot be written or read, or when the shell cannot find or
/// run the editor.
pub(crate) fn edit(
    editor: &str,
    text: &str,
    file: &Path,
    terminal: BorrowedFd,
    open: &OpenProgram,
) -> io::Result<String> {
    // A file made new cannot be one that someone else put there, or a link to elsewhere.
    let mut created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?;
    let edited = created
        .write_all(text.as_bytes())
        .and_then(|()| run_editor(editor, file, terminal, open))
        .and_then(|()| fs::read_to_string(file));
    // The text is the user's own, so it is not left behind, whatever happened to it.
    let removed = fs::remove_file(file);
    let mut edited = edited?;
    removed?;
    if edited.ends_with('\n') {
        edited.pop();
    }
    Ok(edited)
}

/// Editors that open a file at a line given as `+LINE` before its name.
const TAKE_A_LINE: [&str; 11] = [
    "vi",
    "vim",
    "nvim",
    "view",
    "nano",
    "pico",
    "emacs",
    "emacsclient",
    "micro",
    "kak",
    "joe",
];

/// Whether the command `editor` runs one that can open a file at a line.
pub(crate) fn takes_a_line(editor: &str) -> bool {
    let program = editor.split_whitespace().next().unwrap_or_default();
    let name = program.rsplit('/').next().unwrap_or_default();
    TAKE_A_LINE.contains(&name)
}

/// Opens `file` itself in `editor`, run through the shell with the file's path after it, and
/// waits until it closes. It opens at `line` where the editor can. `open` lets another thread
/// end the editor. The caller gives the terminal back first and takes it again afterwards.
/// Fails when the shell cannot find or run the editor.
pub(crate) fn open_file(
    editor: &str,
    file: &Path,
    line: Option<usize>,
    terminal: BorrowedFd,
    open: &OpenProgram,
) -> io::Result<()> {
    run_editor(&at_line(editor, line), file, terminal, open)
}

/// The command that opens a file with `editor`, at `line` where the editor can.
fn at_line(editor: &str, line: Option<usize>) -> String {
    match line {
        Some(line) if takes_a_line(editor) => format!("{editor} +{line}"),
        _ => editor.to_owned(),
    }
}

/// Runs the editor on `file` and waits for it, failing only when the shell could not find or
/// run it.
fn run_editor(
    editor: &str,
    file: &Path,
    terminal: BorrowedFd,
    open: &OpenProgram,
) -> io::Result<()> {
    let mut command = foreground::shell_command(&format!("{editor} \"$1\""));
    command.arg("sh").arg(file);
    let status = foreground::run(command, None, terminal, open)?;
    foreground::shell_failure(status).map_or(Ok(()), Err)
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
    fn an_editor_that_ends_with_a_failure_still_gives_back_what_it_saved() {
        let (edited, left_behind) =
            edit_in("fails", "printf 'kept' > \"$1\"; exit 1; true", "draft");

        assert_eq!(edited.unwrap(), "kept");
        assert!(!left_behind);
    }

    #[test]
    fn an_editor_that_suspends_itself_is_woken_and_finishes() {
        // As an editor's suspend key does, the whole group stops, the shell included.
        let (edited, _) = edit_in(
            "stops",
            "kill -STOP 0; printf 'back' > \"$1\"; true",
            "draft",
        );

        assert_eq!(edited.unwrap(), "back");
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

    #[test]
    fn a_line_is_given_only_to_an_editor_that_takes_one() {
        for (editor, line, command) in [
            ("vi", Some(12), "vi +12"),
            ("/usr/bin/nvim -R", Some(3), "/usr/bin/nvim -R +3"),
            ("vi", None, "vi"),
            ("code --wait", Some(12), "code --wait"),
            ("/opt/vi/my-editor", Some(12), "/opt/vi/my-editor"),
        ] {
            assert_eq!(at_line(editor, line), command);
        }
    }

    #[test]
    fn a_file_is_opened_where_it_is_and_stays() {
        let folder = scratch_folder("own-file");
        let file = folder.join("policy.toml");
        fs::write(&file, "before").unwrap();
        let terminal = openpty(None, None).unwrap();

        let opened = open_file(
            "test \"$(cat \"$1\")\" = before && printf after >",
            &file,
            Some(2),
            terminal.slave.as_fd(),
            &OpenProgram::default(),
        );

        let left = fs::read_to_string(&file).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        opened.unwrap();
        assert_eq!(left, "after");
    }
}
