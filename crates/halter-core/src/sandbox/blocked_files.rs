//! The line a result gains when a command's own error names a file that the sandbox closes, so the
//! model knows what stopped the command and what it may do instead.

use std::path::{Path, PathBuf};

use crate::command_walk::{Call, walk_command};
use crate::sandbox::file_rules::{ClosedPath, FileRules};
use crate::workspace_loss::without_dots;

/// The line for a file outside the folders that commands write. `{path}` is filled in. An error
/// doesn't say whether the program was reading or writing, so the line doesn't either.
pub(crate) const BLOCKED_OUTSIDE_LINE: &str = "Halter's sandbox stops every write to {path}, \
    which lies outside the folders that commands can write in this session. To save something \
    there, write it in the project first. Then copy it with the copy_out tool if you have it, or \
    tell the user where it is.";

/// The line for a file in the workspace that commands can't change. `{path}` is filled in.
pub(crate) const BLOCKED_READ_ONLY_LINE: &str = "Halter's sandbox stops every write to {path}, \
    which is read-only for commands in this session.";

/// The line for a file that commands can neither read nor write. `{path}` is filled in.
pub(crate) const BLOCKED_HIDDEN_LINE: &str = "Halter's sandbox closes {path} to commands, so \
    this error says nothing about whether it is there.";

/// The line for a failed command whose error reads like the sandbox's and names no file for sure.
pub(crate) const MAYBE_BLOCKED_LINE: &str = "Halter's sandbox may be the cause of this error. It \
    limits where commands can write and which ports, hosts and processes they reach.";

/// How many files one result names. More say nothing new about what the command may do.
const MOST_NAMED: usize = 3;

/// How the system words the sandbox's refusal of a write, in lower case: Seatbelt's and that of a
/// read-only mount.
const REFUSED_WORDS: [&str; 2] = ["operation not permitted", "read-only file system"];

/// What a hidden file can give besides. bubblewrap puts an empty folder or an unreadable device in
/// its place. Both have many ordinary causes, so they count for no other file.
const HIDDEN_WORDS: [&str; 2] = ["permission denied", "no such file or directory"];

/// Where devices and what the system tells of processes lie, which are no files to write elsewhere.
const NOT_FILES: [&str; 2] = ["/dev", "/proc"];

/// What a command's own errors say of the sandbox.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct BlockedFiles {
    /// The lines to add to its result.
    pub(crate) lines: Vec<String>,
    /// The files these lines name that lie outside the folders commands write.
    pub(crate) outside: Vec<PathBuf>,
}

/// What to add to a result whose command printed the whole lines `output` under `rules`, which is
/// nothing when no error in them is one of the sandbox's. `failed` says whether the command failed.
///
/// The files come from what the command printed, so a command can have any closed file named here,
/// and nothing may be opened because of these lines alone. A file that a command may write is never
/// named, and neither is one whose name has no clear end in its line. A refusal that names no other
/// file counts as one that the sandbox may be the cause of. A name that begins with `../` counts from
/// `folder`, the one that the command stayed in, and names no file when that is not known.
pub(crate) fn blocked_files(
    output: &str,
    failed: bool,
    folder: Option<&Path>,
    rules: &FileRules,
) -> BlockedFiles {
    let mut named: Vec<(PathBuf, ClosedPath)> = Vec::new();
    let mut is_refused = false;
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        let find = |words: &[&str]| {
            let found = words
                .iter()
                .find_map(|words| Some((lower.find(words)?, words.len())));
            found.map(|(at, length)| at..at + length)
        };
        let refused = find(&REFUSED_WORDS);
        is_refused |= refused.is_some();
        let counts = |path: &Path, closed: ClosedPath| {
            closed == ClosedPath::Hidden
                || refused.is_some() && !NOT_FILES.iter().any(|folder| path.starts_with(folder))
        };
        let Some(words) = refused.clone().or_else(|| find(&HIDDEN_WORDS)) else {
            continue;
        };
        let file = path_in(&line[..words.start], &line[words.end..]).map(Path::new);
        let file = file.and_then(|path| {
            if path.is_absolute() {
                return Some(path.to_owned());
            }
            Some(without_dots(&folder?.join(path)))
        });
        if let Some(path) = file
            && let Some(closed) = rules.closes(&path)
            && counts(&path, closed)
            && !named.iter().any(|(known, _)| *known == path)
        {
            named.push((path, closed));
            if named.len() == MOST_NAMED {
                break;
            }
        }
    }
    if named.is_empty() && is_refused && failed {
        return BlockedFiles {
            lines: vec![MAYBE_BLOCKED_LINE.to_owned()],
            outside: Vec::new(),
        };
    }
    let lines = named.iter().map(blocked_line).collect();
    let outside = named
        .into_iter()
        .filter(|(_, closed)| *closed == ClosedPath::Outside)
        .map(|(path, _)| path);
    BlockedFiles {
        lines,
        outside: outside.collect(),
    }
}

fn blocked_line((path, closed): &(PathBuf, ClosedPath)) -> String {
    let line = match closed {
        ClosedPath::Hidden => BLOCKED_HIDDEN_LINE,
        ClosedPath::ReadOnly => BLOCKED_READ_ONLY_LINE,
        ClosedPath::Outside => BLOCKED_OUTSIDE_LINE,
    };
    line.replace("{path}", &path.display().to_string())
}

/// Whether nothing in `command` goes to another folder, as far as its words tell.
pub(crate) fn stays_in_its_folder(command: &str) -> bool {
    let walk = walk_command(command);
    let goes = |call: &Call| {
        let program = call.words.first().and_then(Option::as_deref);
        matches!(program, Some("cd" | "pushd" | "popd"))
    };
    walk.unreadable.is_empty() && !walk.calls.iter().any(goes)
}

/// The path, whole or from `../` on, that an error is about, from the text `before` and `after` the system's own
/// words, or none when neither names one with a clear end. A program names the file just before
/// those words or at the end of the line, and of two files the one it was making comes last.
fn path_in<'a>(before: &'a str, after: &'a str) -> Option<&'a str> {
    let path = path_before(before).or_else(|| path_after(after));
    // One that could move the cursor or start a line of its own would not read as a name.
    path.filter(|path| !path.contains(char::is_control))
}

/// The last path in `text`, when it is quoted or ends the text and holds no space.
fn path_after(text: &str) -> Option<&str> {
    let (at, quote) = last_start(text)?;
    let path = &text[at..];
    match quote {
        Some(quote) => path.find(quote).map(|end| &path[..end]),
        None => (!path.contains(char::is_whitespace)).then_some(path),
    }
}

/// The last path in `text`, when it is quoted or runs up to the `: ` or ` (` that `text` ends with.
/// One with a space in it has to come after a `: `, since its other words may be the program's.
fn path_before(text: &str) -> Option<&str> {
    let (at, quote) = last_start(text)?;
    let path = &text[at..];
    if let Some(quote) = quote {
        return path.find(quote).map(|end| &path[..end]);
    }
    let path = [": ", " ("].iter().find_map(|end| path.strip_suffix(end))?;
    let is_one_name =
        !path.contains(char::is_whitespace) || text[..at].ends_with(": ") && !path.contains(": ");
    is_one_name.then_some(path)
}

/// Where the last path in `text` that is whole or begins with `../` starts, and the quote that ends it when one stands before it.
fn last_start(text: &str) -> Option<(usize, Option<char>)> {
    text.match_indices('/')
        .rev()
        .map(|(at, _)| text[..at].strip_suffix("..").map_or(at, str::len))
        .find_map(|at| match text[..at].chars().next_back() {
            None => Some((at, None)),
            Some(quote @ ('\'' | '"' | '`')) => Some((at, Some(quote))),
            Some('‘') => Some((at, Some('’'))),
            Some('“') => Some((at, Some('”'))),
            Some(space) if space.is_whitespace() => Some((at, None)),
            Some(_) => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::file_rules::WorkspaceAccess;

    fn rules() -> FileRules {
        FileRules {
            pages: None,
            workspace: PathBuf::from("/no-such/work/shop"),
            workspace_access: WorkspaceAccess::Writable,
            temp: PathBuf::from("/no-such/temp"),
            writable: vec![PathBuf::from("/no-such/cache")],
            readable: Vec::new(),
            protected: vec![PathBuf::from("/no-such/work/shop/.git/config")],
            hidden: vec![PathBuf::from("/no-such/sam/.ssh")],
        }
    }

    fn outside(path: &str) -> String {
        BLOCKED_OUTSIDE_LINE.replace("{path}", path)
    }

    fn lines(output: &str) -> Vec<String> {
        blocked_files(output, true, None, &rules()).lines
    }

    #[test]
    fn the_file_is_found_in_the_errors_of_common_programs() {
        for (error, path) in [
            (
                "PermissionError: [Errno 1] Operation not permitted: '/no-such/sam/a b.pdf'",
                "/no-such/sam/a b.pdf",
            ),
            (
                "touch: /no-such/sam/a b.pdf: Operation not permitted",
                "/no-such/sam/a b.pdf",
            ),
            (
                "touch: cannot touch ‘/no-such/sam/a b’: Read-only file system",
                "/no-such/sam/a b",
            ),
            (
                "touch: /no-such/sam/report (1).pdf: Operation not permitted",
                "/no-such/sam/report (1).pdf",
            ),
            (
                "/bin/sh: 1: cannot create /no-such/sam/x: Read-only file system",
                "/no-such/sam/x",
            ),
            (
                "EROFS: read-only file system, copyfile '/etc/hosts' -> '/no-such/sam/x'",
                "/no-such/sam/x",
            ),
            ("/no-such/sam/x: Operation not permitted", "/no-such/sam/x"),
            (
                "open /no-such/sam/x: read-only file system, see /no-such/README",
                "/no-such/sam/x",
            ),
            (
                "zsh: operation not permitted: /no-such/sam/x",
                "/no-such/sam/x",
            ),
            (
                "bash: line 1: /no-such/sam/x: Read-only file system",
                "/no-such/sam/x",
            ),
            (
                "Error: EROFS: read-only file system, open '/no-such/sam/x'",
                "/no-such/sam/x",
            ),
            (
                "open /no-such/sam/x: operation not permitted",
                "/no-such/sam/x",
            ),
            (
                "java.io.FileNotFoundException: /no-such/sam/x (Read-only file system)",
                "/no-such/sam/x",
            ),
            (
                "Operation not permitted @ rb_sysopen - /no-such/sam/x",
                "/no-such/sam/x",
            ),
            (
                "mv: rename /no-such/work/shop/x to /no-such/sam/x: Operation not permitted",
                "/no-such/sam/x",
            ),
        ] {
            assert_eq!(lines(error), [outside(path)], "{error}");
        }
    }

    #[test]
    fn only_a_file_outside_the_writable_folders_leads_to_a_folder_to_ask_about() {
        let error = "touch: /no-such/sam/x: Operation not permitted
touch: /no-such/work/shop/.git/config: Operation not permitted";
        let blocked = blocked_files(error, true, None, &rules());
        assert_eq!(blocked.outside, [Path::new("/no-such/sam/x")]);
        assert_eq!(blocked.lines.len(), 2);
    }

    #[test]
    fn a_file_a_command_may_write_is_not_named() {
        for path in [
            "/no-such/work/shop/x",
            "/no-such/temp/x",
            "/no-such/cache/x",
        ] {
            let error = format!("chown: {path}: Operation not permitted");
            assert_eq!(lines(&error), [MAYBE_BLOCKED_LINE], "{error}");
        }
    }

    #[test]
    fn a_name_with_a_control_character_in_it_is_not_repeated() {
        assert_eq!(
            lines("touch: '/no-such/sam/a\u{1b}[2Kb': Operation not permitted"),
            [MAYBE_BLOCKED_LINE]
        );
    }

    #[test]
    fn a_device_is_not_named() {
        assert_eq!(
            lines("bash: /dev/tty: Operation not permitted"),
            [MAYBE_BLOCKED_LINE]
        );
    }

    #[test]
    fn an_ordinary_error_counts_only_for_a_hidden_file() {
        let mut rules = rules();
        rules.hidden = vec![std::env::current_dir().unwrap()];
        let hidden = rules.hidden[0].join("id").display().to_string();
        for words in ["Permission denied", "No such file or directory"] {
            for path in ["/no-such/sam/x", "/no-such/work/shop/.git/config"] {
                assert_eq!(lines(&format!("cat: {path}: {words}")), [""; 0]);
            }
            assert_eq!(
                blocked_files(&format!("cat: {hidden}: {words}"), true, None, &rules).lines,
                [BLOCKED_HIDDEN_LINE.replace("{path}", &hidden)]
            );
        }
    }

    #[test]
    fn a_protected_file_is_read_only() {
        assert_eq!(
            lines("rm: /no-such/work/shop/.git/config: Operation not permitted"),
            [BLOCKED_READ_ONLY_LINE.replace("{path}", "/no-such/work/shop/.git/config")]
        );
    }

    #[test]
    fn a_file_whose_name_has_no_clear_end_is_not_named() {
        for error in [
            "mv: rename /no-such/sam/x to ./x: Operation not permitted",
            "/no-such/bin/tool failed to open out.txt: Read-only file system",
            "Failed to write /no-such/sam/x because Operation not permitted",
            "/bin/sh: 1: cannot create out: Read-only file system",
            "EROFS: read-only file system, open '/no-such/sam/a-name-that-was-cut",
            "zsh: operation not permitted: /no-such/sam/a b",
            "error: could not lock config file .git/config: Read-only file system",
        ] {
            assert_eq!(lines(error), [MAYBE_BLOCKED_LINE], "{error}");
        }
    }

    #[test]
    fn a_line_without_an_error_names_nothing() {
        assert_eq!(lines("copied /no-such/sam/x"), [""; 0]);
    }

    #[test]
    fn each_file_is_named_once_and_only_the_first_three_are() {
        let error = |name: &str| format!("rm: /no-such/sam/{name}: Operation not permitted");
        let output = ["a", "a", "b", "c", "d"].map(error).join("\n");
        assert_eq!(
            lines(&output),
            ["a", "b", "c"].map(|name| outside(&format!("/no-such/sam/{name}")))
        );
    }

    #[test]
    fn an_error_with_no_file_in_it_may_be_the_sandboxs_when_the_command_failed() {
        let error = "Caused by: Read-only file system (os error 30)";
        assert_eq!(lines(error), [MAYBE_BLOCKED_LINE]);
        assert_eq!(blocked_files(error, false, None, &rules()).lines, [""; 0]);
        assert_eq!(lines("make: Permission denied"), [""; 0]);
        let named = format!("{error}\nrm: /no-such/sam/x: Operation not permitted");
        assert_eq!(lines(&named), [outside("/no-such/sam/x")]);
    }

    #[test]
    fn a_name_from_the_folder_above_counts_only_when_the_folder_is_known() {
        let rules = rules();
        for (error, path) in [
            (
                "bash: line 1: ../other/x.txt: Read-only file system",
                "/no-such/work/other/x.txt",
            ),
            (
                "cp: cannot create regular file '../../sam/a b': Read-only file system",
                "/no-such/sam/a b",
            ),
        ] {
            let named = blocked_files(error, true, Some(&rules.workspace), &rules);
            assert_eq!(named.outside, [PathBuf::from(path)], "{error}");
            let unknown = blocked_files(error, true, None, &rules);
            assert_eq!(unknown.lines, [MAYBE_BLOCKED_LINE], "{error}");
        }
        let inside = "touch: src/../../other/x: Read-only file system";
        let named = blocked_files(inside, true, Some(&rules.workspace), &rules);
        assert_eq!(named.lines, [MAYBE_BLOCKED_LINE]);
    }

    #[test]
    fn a_command_that_goes_elsewhere_or_can_not_be_read_stays_nowhere() {
        assert!(stays_in_its_folder("make && echo x > ../other/x.txt"));
        for command in ["cd src && make", "(pushd src; make)", "eval \"$BUILD\""] {
            assert!(!stays_in_its_folder(command), "{command}");
        }
    }
}
