//! The short list of commands that delete or overwrite files of the workspace for good, and the
//! match of a command against it.
//!
//! A checkpoint can undo what they do, so they matter only when none can be taken.

use std::path::{Component, Path, PathBuf};

use crate::approval::{Effect, Finding};
use crate::command_walk::walk_command;
use crate::destructive_list::GIT;
use crate::gate::shown_words;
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
        "xargs" | "parallel" => handed_on(arguments)
            .is_some_and(|command| loses_files(&with_unknown_target(command), workspace)),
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
        || arguments.split(runs).skip(1).any(|command| {
            handed_on(command)
                .is_some_and(|command| loses_files(&with_unknown_target(command), workspace))
        })
}

/// The part of `words` that starts at a program on the list.
fn handed_on(words: &[Word]) -> Option<&[Word]> {
    let on_the_list = |word: &Word| {
        word.as_deref()
            .is_some_and(|word| matches!(program_name(word), "rm" | "shred" | "git"))
    };
    words.iter().position(on_the_list).map(|at| &words[at..])
}

/// `command` with one more word that the gate can't read.
fn with_unknown_target(command: &[Word]) -> Vec<Word> {
    command.iter().cloned().chain([None]).collect()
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
            Some("checkout") => has_flag(rest, "f", &["force"]) || names_paths(rest),
            Some("switch") => has_flag(rest, "f", &["force", "discard-changes"]),
            Some("restore") => {
                has_flag(rest, "W", &["worktree"]) || !has_flag(rest, "S", &["staged"])
            }
            _ => false,
        }
    })
}

/// Whether the words after `git checkout` name files to overwrite, and not a branch alone.
fn names_paths(arguments: &[Word]) -> bool {
    let split = arguments
        .iter()
        .position(|word| word.as_deref() == Some("--"));
    if let Some(at) = split {
        return at + 1 < arguments.len();
    }
    let makes_a_branch = has_flag(arguments, "bBt", &["orphan", "track"]);
    let words = plain_words(arguments);
    let first = words.first().and_then(Option::as_deref);
    let is_a_path = first.is_some_and(|word| word == "." || word.starts_with("./"));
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
            let folder = without_dots(Path::new(folder));
            folder.starts_with(workspace) || workspace.starts_with(&folder)
        })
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
            "git ls-files | xargs rm -rf",
            "ls | xargs -n 1 git checkout --",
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
            "ls | xargs rm",
            "git reset",
            "git reset --soft HEAD~1",
            "git -C /tmp/copy reset --hard",
            "git clean -n",
            "git clean -nfd",
            "git checkout main",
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
}
