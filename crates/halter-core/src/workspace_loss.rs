//! The short list of commands that delete or overwrite files of the workspace for good, and the
//! match of a command against it.
//!
//! A checkpoint can undo what they do, so they matter only when none can be taken.

use std::path::{Component, Path, PathBuf};

use crate::approval::{Effect, Finding};
use crate::command_walk::walk_command;
use crate::destructive_list::GIT;
use crate::gate::shown_words;
use crate::session::Shown;
use crate::shell_invocation::{CallInput, ShellScript, shell_script};
use crate::tool_arguments::{
    BOTH_READINGS, ValueOptions, first_positional, long_name, option_values, positionals,
};
use crate::wrapper_command::{Word, program_name};

/// The first call in `command` that would delete or overwrite files of `workspace` for good.
///
/// A call whose folders are all written out and lie elsewhere does not count. A folder the gate
/// can't read, or a relative one, may lie in the workspace, so it counts.
pub(crate) fn workspace_loss(command: &str, workspace: &Path) -> Option<Finding> {
    let walk = walk_command(command);
    let lossy = walk
        .calls
        .iter()
        .find(|call| loses_files(&call.words, workspace))?;
    Some(Finding::Listed {
        effect: Effect::WorkspaceLoss,
        words: shown_words(&lossy.words),
    })
}

/// Whether the question behind an answer said that files of the workspace would be lost.
pub(crate) fn tells_of_loss(shown: &Shown) -> bool {
    shown.findings.iter().any(|finding| {
        matches!(
            finding,
            Finding::Listed {
                effect: Effect::WorkspaceLoss,
                ..
            }
        )
    })
}

fn loses_files(words: &[Word], workspace: &Path) -> bool {
    let Some((Some(program), arguments)) = words.split_first() else {
        return false;
    };
    match program_name(program) {
        "rm" => {
            has_flag(arguments, "rR", &["recursive"])
                && may_reach(&plain_words(arguments), workspace)
        }
        "shred" => may_reach(&plain_words(arguments), workspace),
        "git" => git_loses_files(arguments, workspace),
        "find" => find_loses_files(arguments, workspace),
        // What they work on arrives on their input, so it can't be told from the words.
        "xargs" | "parallel" => hands_files_to_a_loss(arguments, workspace),
        _ => false,
    }
}

/// `find` that deletes what it finds, or hands it to a command that does.
fn find_loses_files(arguments: &[Word], workspace: &Path) -> bool {
    let is_start = |word: &&Word| {
        let text = word.as_deref();
        text.is_none_or(|text| !text.starts_with(['-', '(', '!']))
    };
    let starts: Vec<Word> = arguments.iter().take_while(is_start).cloned().collect();
    if !may_reach(&starts, workspace) {
        return false;
    }
    let runs = |word: &Word| {
        matches!(
            word.as_deref(),
            Some("-exec" | "-execdir" | "-ok" | "-okdir")
        )
    };
    let deletes = arguments
        .iter()
        .any(|word| word.as_deref() == Some("-delete"));
    deletes
        || arguments
            .split(runs)
            .skip(1)
            .any(|command| hands_files_to_a_loss(command, workspace))
}

/// Whether `words`, the words of a tool that runs another program on many files, name a program
/// that loses them, itself or through a shell.
fn hands_files_to_a_loss(words: &[Word], workspace: &Path) -> bool {
    let starts = |word: &Word| {
        word.as_deref().is_some_and(|word| {
            matches!(program_name(word), "rm" | "shred" | "git") || shell_in(word)
        })
    };
    let Some(at) = words.iter().position(starts) else {
        return false;
    };
    let command = &words[at..];
    if let Some(script) = shell_script(command, &CallInput::Inherited) {
        return match script {
            ShellScript::Written(text) => walk_command(&text)
                .calls
                .iter()
                .any(|call| loses_files_in_bulk(&call.words, workspace)),
            ShellScript::Built | ShellScript::None => false,
        };
    }
    // The files come after the words written out, and there can be many.
    let command: Vec<Word> = command.iter().cloned().chain([None, None]).collect();
    loses_files_in_bulk(&command, workspace)
}

/// Whether `word` starts a shell.
fn shell_in(word: &str) -> bool {
    shell_script(&[Some(word.to_owned())], &CallInput::Inherited).is_some()
}

/// The same as [`loses_files`] for a command that is run on file after file, where an `rm` of
/// single files deletes as much as `rm -r` does.
fn loses_files_in_bulk(words: &[Word], workspace: &Path) -> bool {
    match words.split_first() {
        Some((Some(program), arguments)) if program_name(program) == "rm" => {
            may_reach(&plain_words(arguments), workspace)
        }
        _ => loses_files(words, workspace),
    }
}

/// A `git` command that throws away changes in the working tree.
fn git_loses_files(arguments: &[Word], workspace: &Path) -> bool {
    let folders = option_values(arguments, &GIT, &["C", "work-tree"]);
    if !folders.is_empty() && !may_reach(&folders, workspace) {
        return false;
    }
    BOTH_READINGS.iter().any(|unknown| {
        let Some(at) = first_positional(arguments, &GIT, *unknown) else {
            return false;
        };
        let rest = &arguments[at + 1..];
        match arguments[at].as_deref() {
            Some("reset") => has_flag(rest, "", &["hard"]),
            Some("clean") => has_flag(rest, "f", &["force"]) && !has_flag(rest, "n", &["dry-run"]),
            Some("checkout") => has_flag(rest, "f", &["force"]) || names_paths(rest, workspace),
            Some("switch") => has_flag(rest, "f", &["force", "discard-changes"]),
            Some("restore") => {
                has_flag(rest, "W", &["worktree"]) || !has_flag(rest, "S", &["staged"])
            }
            // Without `-f`, git refuses to delete a file whose changes are not committed.
            Some("rm") => {
                has_flag(rest, "f", &["force"]) && !has_flag(rest, "n", &["cached", "dry-run"])
            }
            _ => false,
        }
    })
}

/// Whether the words after `git checkout` name files to overwrite, and not a branch alone. A
/// single word is a file when `workspace` holds one by that name.
fn names_paths(arguments: &[Word], workspace: &Path) -> bool {
    let split = arguments
        .iter()
        .position(|word| word.as_deref() == Some("--"));
    if let Some(at) = split {
        return at + 1 < arguments.len();
    }
    let makes_a_branch = has_flag(arguments, "bBt", &["orphan", "track"]);
    let words = plain_words(arguments);
    let first = words.first().and_then(Option::as_deref);
    let is_a_path = first.is_some_and(|word| {
        word == "." || word.starts_with("./") || workspace.join(word).symlink_metadata().is_ok()
    });
    !makes_a_branch && (words.len() > 1 || is_a_path)
}

/// Whether an option in `arguments`, before any `--`, is one of the letters `short`, alone or in
/// a cluster, or one of the names `long`.
fn has_flag(arguments: &[Word], short: &str, long: &[&str]) -> bool {
    arguments
        .iter()
        .take_while(|word| word.as_deref() != Some("--"))
        .flatten()
        .any(|word| match word.strip_prefix("--") {
            Some(name) => long_name(name.split('=').next().unwrap_or(name), long).is_some(),
            None => word
                .strip_prefix('-')
                .is_some_and(|letters| letters.contains(|letter| short.contains(letter))),
        })
}

/// The words of `arguments` that are no options, for a program whose options take no word after
/// them.
fn plain_words(arguments: &[Word]) -> Vec<Word> {
    const NO_VALUES: ValueOptions = ValueOptions {
        short: "",
        long: &[],
        single_dash_long: false,
    };
    positionals(arguments, &NO_VALUES, BOTH_READINGS[0])
}

/// Whether one of `folders` may be the workspace, lie in it or hold it. No folder at all means
/// the one the command runs in, which may.
fn may_reach(folders: &[Word], workspace: &Path) -> bool {
    folders.is_empty()
        || folders.iter().any(|folder| {
            let Some(folder) = folder.as_deref().filter(|folder| folder.starts_with('/')) else {
                return true;
            };
            let folder = Path::new(folder);
            [without_dots(folder), links_followed(folder)]
                .iter()
                .any(|folder| folder.starts_with(workspace) || workspace.starts_with(folder))
        })
}

/// An absolute path with the links on it followed, as far as it exists.
fn links_followed(path: &Path) -> PathBuf {
    let found = path
        .ancestors()
        .find_map(|there| Some((there.canonicalize().ok()?, path.strip_prefix(there).ok()?)));
    found.map_or_else(
        || path.to_owned(),
        |(there, rest)| without_dots(&there.join(rest)),
    )
}

/// An absolute path with its `.` and `..` parts worked out from the words alone.
fn without_dots(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                plain.pop();
            }
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) | Component::Normal(_) => plain.push(part),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(command: &str) -> Option<Vec<String>> {
        workspace_loss(command, Path::new("/home/dev/shop")).map(|finding| match finding {
            Finding::Listed {
                effect: Effect::WorkspaceLoss,
                words,
            } => words,
            other => unreachable!("{other:?}"),
        })
    }

    #[test]
    fn a_command_that_deletes_or_overwrites_files_of_the_workspace_is_found() {
        for command in [
            "rm -rf src",
            "rm -r .",
            "rm -fR -- src",
            "rm --recursive src",
            "/bin/rm -rf src",
            "sudo rm -rf src",
            "cd web && rm -rf dist",
            "rm -rf /home/dev/shop/src",
            "rm -rf /home/dev",
            "rm -rf /tmp/x/../../home/dev/shop",
            "rm -rf /tmp/x \"$folder\"",
            "bash -c 'rm -rf src'",
            "shred -u notes.txt",
            "find . -name '*.py' -delete",
            "find -name '*.py' -delete",
            "find src -type d -exec rm -rf {} +",
            "find . -name '*.log' -exec echo {} \\; -exec rm -r {} \\;",
            "find . -type f -exec rm -f {} +",
            "find . -name build -exec sh -c 'rm -rf \"$1\"' _ {} \\;",
            "find . -type f -exec sh -c 'rm -f \"$1\"' _ {} \\;",
            "git ls-files | xargs rm -rf",
            "git ls-files | xargs rm -f",
            "ls | xargs -I{} bash -c 'rm -rf {}'",
            "eval \"rm -rf src\"",
            "eval rm -rf src",
            "ls | xargs -n 1 git checkout --",
            "git diff --name-only | xargs git checkout",
            "git rm -rf src",
            "git rm --force src/dates.py",
            "git reset --hard",
            "git reset HEAD~1 --hard",
            "git -C web reset --hard",
            "git clean -fd",
            "git clean -d --force",
            "git checkout -- src/dates.py",
            "git checkout HEAD src/dates.py",
            "git checkout .",
            "git checkout ./src",
            "git checkout -f main",
            "git switch --discard-changes main",
            "git restore src/dates.py",
            "git restore --staged --worktree src/dates.py",
        ] {
            assert!(found(command).is_some(), "{command}");
        }
    }

    #[test]
    fn a_command_that_keeps_the_workspaces_files_is_not() {
        for command in [
            "rm notes.txt",
            "rm -f notes.txt",
            "rm -rf /tmp/build /var/tmp/x",
            "rm -rf /home/dev/shop-old",
            "rm -rf /home/dev/shop/../other",
            "echo rm -rf src",
            "shred /tmp/key",
            "find . -name '*.py'",
            "find /tmp/x -delete",
            "find . -exec grep -r x {} +",
            "find . -name rm -print",
            "ls | xargs echo",
            "find . -exec sh -c 'echo \"$1\"' _ {} \\;",
            "eval echo rm -rf src",
            "git rm src/dates.py",
            "git rm -r --cached -f src",
            "git rm -f --dry-run src/dates.py",
            "git reset",
            "git reset --soft HEAD~1",
            "git -C /tmp/copy reset --hard",
            "git clean -n",
            "git clean -nfd",
            "git checkout main",
            "git checkout --",
            "git checkout -b fix origin/main",
            "git switch main",
            "git restore --staged src/dates.py",
            "git status",
            "ls -r",
        ] {
            assert_eq!(found(command), None, "{command}");
        }
    }

    #[test]
    fn the_finding_names_the_words_of_the_call_that_loses_files() {
        assert_eq!(
            found("make && rm -rf dist \"$x\""),
            Some(["rm", "-rf", "dist", "…"].map(str::to_owned).to_vec())
        );
    }

    #[test]
    fn a_path_is_told_from_a_branch_and_followed_through_links_on_the_disk() {
        let folder = std::env::temp_dir().join(format!("halter-loss-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("shop/src")).unwrap();
        std::os::unix::fs::symlink(folder.join("shop"), folder.join("link")).unwrap();
        std::fs::write(folder.join("shop/src/dates.py"), "").unwrap();
        let workspace = folder.join("shop").canonicalize().unwrap();
        let link = folder.join("link");
        let finds = |command: &str| workspace_loss(command, &workspace).is_some();

        assert!(finds("git checkout src/dates.py"));
        assert!(finds("git checkout --theirs src/dates.py"));
        assert!(!finds("git checkout src/fix"));
        assert!(finds(&format!("rm -rf {}/src", link.display())));
        assert!(finds(&format!("rm -rf {}/new/../src", link.display())));
        assert!(!finds(&format!("rm -rf {}/other", folder.display())));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
