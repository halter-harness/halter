//! Finds the git commands that would change the project's own repository, for a session that has to
//! leave it as it is.

use std::path::{Path, PathBuf};

use crate::approval::UnreadableReason;
use crate::checkpoint_store::user_repository::{git_folders, repository_top};
use crate::command_walk::{Walk, walk_command};
use crate::destructive_list::{GIT, GIT_READING_VERBS};
use crate::gate::shown_words;
use crate::tool_arguments::{
    UnknownOption, ValueOptions, first_positional, option_values, positionals,
};
use crate::workspace_loss::{keeps_names, links_followed, without_dots};
use crate::wrapper_command::{Word, program_name};

/// More verbs that only read, whatever words follow them.
const MORE_READING_VERBS: [&str; 6] = [
    "grep",
    "ls-remote",
    "check-ignore",
    "diff-tree",
    "version",
    "help",
];

/// The options of `git clone` that take the next word.
pub(crate) const CLONE: ValueOptions = ValueOptions {
    short: "bojcu",
    long: &[
        "branch",
        "origin",
        "jobs",
        "config",
        "upload-pack",
        "depth",
        "reference",
        "reference-if-able",
        "separate-git-dir",
        "template",
        "filter",
        "shallow-since",
        "shallow-exclude",
        "server-option",
        "revision",
        "bundle-uri",
        "ref-format",
    ],
    single_dash_long: false,
};

/// The options of `git init` that take the next word.
const INIT: ValueOptions = ValueOptions {
    short: "b",
    long: &[
        "initial-branch",
        "template",
        "separate-git-dir",
        "object-format",
        "ref-format",
    ],
    single_dash_long: false,
};

/// The verbs that change only the repository they work in. A `push` or an alias can change another.
const LOCAL_VERBS: [&str; 24] = [
    "add",
    "am",
    "apply",
    "branch",
    "checkout",
    "cherry-pick",
    "clean",
    "clone",
    "commit",
    "config",
    "fetch",
    "gc",
    "init",
    "merge",
    "pull",
    "rebase",
    "remote",
    "reset",
    "restore",
    "revert",
    "rm",
    "stash",
    "switch",
    "tag",
];

/// The first git call in `command` that could change the repository of `workspace`, as its words, or
/// none.
///
/// - A call counts unless it only reads, or its own words give the absolute path of a repository
///   outside the project. Where a `cd` leads is not worked out: it can fail, or end with a subshell.
/// - A verb that is not known counts, and so does `push`, since a clone's origin is the project.
/// - A command counts when it has a part that Halter can't read and names git.
/// - A git that another program starts, such as a script, is not seen.
pub(crate) fn repository_write(command: &str, workspace: &Path) -> Option<String> {
    let project = repository_top(workspace).unwrap_or(workspace);
    let walk = walk_command(command);
    let says_where = keeps_names(&walk) && !sets_a_repository(&walk);
    let mut is_hidden = walk
        .unreadable
        .iter()
        .any(|reason| *reason != UnreadableReason::WordNotLiteral);
    for call in &walk.calls {
        let Some((Some(program), arguments)) = call.words.split_first() else {
            is_hidden = true;
            continue;
        };
        if program_name(program) == "git" && changes(arguments, says_where, project) {
            return Some(shown_words(&call.words).join(" "));
        }
    }
    (is_hidden && names_git(command)).then(|| "git …".to_owned())
}

/// Whether a word of `command` is git's name, with or without a path before it.
fn names_git(command: &str) -> bool {
    let is_in_a_name = |character: char| character.is_alphanumeric() || "._-".contains(character);
    command
        .split(|character| !is_in_a_name(character))
        .any(|word| word == "git")
}

/// Whether a command sets one of the variables by which git finds a repository or its parts.
pub(crate) fn sets_a_repository(walk: &Walk) -> bool {
    let of_calls = walk.calls.iter().flat_map(|call| &call.assignments);
    of_calls.chain(&walk.set_variables).any(|(name, _)| {
        let is_a_person = ["GIT_AUTHOR_", "GIT_COMMITTER_"]
            .iter()
            .any(|start| name.starts_with(start));
        name.starts_with("GIT_") && !is_a_person
    })
}

/// Whether git with these `arguments` could change the repository of `project`. A path in them
/// counts only when it `says_where` git will work.
fn changes(arguments: &[Word], says_where: bool, project: &Path) -> bool {
    let Some(at) = first_positional(arguments, &GIT, UnknownOption::Flag) else {
        // `git --version` and the like.
        return false;
    };
    let Some(verb) = arguments[at].as_deref() else {
        return true;
    };
    let (options, rest) = (&arguments[..at], &arguments[at + 1..]);
    if only_reads(verb, rest) {
        return false;
    }
    let names_its_parts = !option_values(options, &GIT, &["git-dir", "work-tree"]).is_empty();
    let is_local = LOCAL_VERBS.contains(&verb) && !writes_elsewhere(verb, &flags_in(rest));
    if !says_where || names_its_parts || !is_local {
        return true;
    }
    let mut named = option_values(options, &GIT, &["C"]);
    match verb {
        "clone" => named.extend(
            positionals(rest, &CLONE, UnknownOption::Flag)
                .into_iter()
                .nth(1),
        ),
        "init" => named.extend(positionals(rest, &INIT, UnknownOption::Flag)),
        _ => {}
    }
    let folder: Option<PathBuf> = named.iter().map(Option::as_deref).collect();
    !folder.is_some_and(|folder| folder.is_absolute() && lies_outside(&folder, project))
}

/// Whether git with these `arguments` changes nothing in its repository.
pub(crate) fn git_only_reads(arguments: &[Word]) -> bool {
    first_positional(arguments, &GIT, UnknownOption::Flag).is_none_or(|at| {
        let verb = arguments[at].as_deref();
        verb.is_some_and(|verb| only_reads(verb, &arguments[at + 1..]))
    })
}

/// Whether the git command `verb` with the words `rest` after it changes nothing in its repository.
///
/// A word that makes a command read counts only where git looks for it: `git stash -m list` stashes.
fn only_reads(verb: &str, rest: &[Word]) -> bool {
    let flags = flags_in(rest);
    // Git takes the start of a long option for the whole of it.
    let writes_a_file =
        |flag: &&str| flag.starts_with("--o") && "--output".starts_with(name_of(flag));
    if flags.iter().any(writes_a_file) {
        return false;
    }
    let has = |wanted: &[&str]| flags.iter().any(|flag| wanted.contains(&name_of(flag)));
    // None when there is no word, and an empty one when it can't be read.
    let first = rest.first().map(|word| word.as_deref().unwrap_or(""));
    match verb {
        "reflog" => rest
            .iter()
            .all(|word| !matches!(word.as_deref(), None | Some("expire" | "delete" | "drop"))),
        "stash" => matches!(first, Some("list" | "show")),
        "worktree" => first == Some("list"),
        "remote" => matches!(first, None | Some("show" | "get-url")) || flags.len() == rest.len(),
        "config" => {
            let before_the_name = rest.iter().take_while(|word| is_flag(word)).flatten();
            matches!(first, Some("get" | "list"))
                || before_the_name.into_iter().any(|flag| {
                    let reading = ["--get", "--get-all", "--get-regexp", "--list", "-l"];
                    reading.contains(&flag.as_str())
                })
        }
        "branch" | "tag" => {
            let lists = [
                "-l",
                "--list",
                "--contains",
                "--no-contains",
                "--merged",
                "--no-merged",
                "--points-at",
                "--show-current",
            ];
            let shows = [
                "-a",
                "-r",
                "-v",
                "-vv",
                "-n",
                "--all",
                "--remotes",
                "--sort",
                "--format",
            ];
            let all_read = flags.iter().all(|flag| {
                let name = name_of(flag);
                lists.contains(&name) || shows.contains(&name)
            });
            all_read && (flags.len() == rest.len() || has(&lists))
        }
        _ => GIT_READING_VERBS.contains(&verb) || MORE_READING_VERBS.contains(&verb),
    }
}

fn is_flag(word: &Word) -> bool {
    word.as_deref().is_some_and(|word| word.starts_with('-'))
}

fn flags_in(words: &[Word]) -> Vec<&str> {
    let flags = words.iter().filter(|word| is_flag(word)).flatten();
    flags.map(String::as_str).collect()
}

/// A flag without the value behind its `=`.
fn name_of(flag: &str) -> &str {
    flag.split('=').next().unwrap_or(flag)
}

/// Whether one of the `flags` of `verb` can name a repository or a file for git to write besides
/// the repository it works in.
fn writes_elsewhere(verb: &str, flags: &[&str]) -> bool {
    match verb {
        "config" => !flags.iter().all(|flag| {
            let own = [
                "--local",
                "--add",
                "--unset",
                "--unset-all",
                "--replace-all",
            ];
            own.contains(flag)
        }),
        "init" | "clone" => flags.iter().any(|flag| flag.starts_with("--se")),
        _ => false,
    }
}

/// Whether `folder` is neither the project nor in it, by its name and with its links followed, and
/// is no other working copy of the project's repository.
pub(crate) fn lies_outside(folder: &Path, project: &Path) -> bool {
    let is_outside = [without_dots(folder), links_followed(folder)]
        .iter()
        .all(|folder| !folder.starts_with(project));
    let shared = |top: &Path| links_followed(&git_folders(top).shared);
    is_outside && repository_top(folder).is_none_or(|top| shared(top) != shared(project))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words that count as a write when `command` runs in a workspace that lies in no
    /// repository.
    fn write_in(command: &str) -> Option<String> {
        repository_write(command, Path::new("/no/project"))
    }

    #[test]
    fn a_git_command_that_only_reads_is_let_through() {
        let reading = [
            "git status && git diff HEAD~1 | head",
            "git -C /no/project log --oneline",
            "git -c grep.lineNumber=true grep a",
            "git --no-pager show HEAD:a.rs",
            "git --version",
            "git reflog",
            "git stash list",
            "git worktree list",
            "git remote -v",
            "git remote show origin",
            "git config --get user.name",
            "git config list",
            "git config --global --get user.name",
            "git remote --verbose",
            "git log --oneline -p",
            "git branch",
            "git branch -a --sort=committerdate",
            "git branch --contains HEAD",
            "git tag -l 'v1*'",
            "git ls-remote",
            "grep commit notes.txt",
        ];
        for command in reading {
            assert_eq!(write_in(command), None, "{command}");
        }
    }

    #[test]
    fn a_git_command_that_could_write_is_named() {
        let writing = [
            ("make && git commit -am Fix", "git commit -am Fix"),
            ("git add .", "git add ."),
            ("git stash", "git stash"),
            ("git stash pop", "git stash pop"),
            ("git reflog expire --all", "git reflog expire --all"),
            ("git reflog \"$verb\"", "git reflog …"),
            ("git worktree add /tmp/w", "git worktree add /tmp/w"),
            ("git remote add a b", "git remote add a b"),
            ("git remote -v add a b", "git remote -v add a b"),
            ("git stash -m list", "git stash -m list"),
            ("git config a.b c --get", "git config a.b c --get"),
            (
                "git diff --output=.git/index",
                "git diff --output=.git/index",
            ),
            ("git log --outp .git/HEAD", "git log --outp .git/HEAD"),
            ("git config user.name a", "git config user.name a"),
            ("git branch other", "git branch other"),
            ("git branch -D other", "git branch -D other"),
            ("git tag -l -d v1", "git tag -l -d v1"),
            ("git my-alias", "git my-alias"),
            ("git $verb", "git …"),
            ("/usr/bin/git fetch", "/usr/bin/git fetch"),
            ("bash -c 'git reset HEAD'", "git reset HEAD"),
        ];
        for (command, words) in writing {
            assert_eq!(write_in(command).as_deref(), Some(words), "{command}");
        }
    }

    #[test]
    fn a_write_is_let_through_only_where_its_own_words_say_that_it_is_outside_the_project() {
        let outside = [
            "git -C /tmp/try commit -m 'Try (again)'",
            "git -C /tmp -C try commit",
            "cd /no/project && git -C /tmp/try add . && git -C /tmp/try commit -m Try",
            "GIT_AUTHOR_NAME=a GIT_COMMITTER_NAME=a git -C /tmp/try commit",
            "git clone . /tmp/try",
            "git clone -b main --depth 1 . /tmp/try",
            "git -C /tmp clone /no/project try",
            "git init -b main /tmp/try",
            "git -C /tmp/try config --local user.name a",
        ];
        for command in outside {
            assert_eq!(write_in(command), None, "{command}");
        }
        let maybe_inside = [
            "git -C /no/project/sub commit",
            "git -C /tmp/../no/project commit",
            "git -C \"$folder\" commit",
            "git -C /tmp -C \"$folder\" commit",
            "git -C ../try commit",
            "cd /tmp/try && git commit",
            "cd /tmp/try; git -C . commit",
            "git --git-dir=/no/project/.git -C /tmp commit",
            "GIT_DIR=/no/project/.git git -C /tmp commit",
            "env GIT_DIR=/no/project/.git git -C /tmp commit",
            "export GIT_DIR=/no/project/.git; git -C /tmp commit",
            "ln -s /no/project /tmp/app && git -C /tmp/app commit",
            "git -C /tmp/try push origin main",
            "git -C /tmp/try -c alias.p=push p",
            "git -C /tmp/try config --file /no/project/.git/config a.b c",
            "git -C /tmp/try config -f/no/project/.git/config a.b c",
            "git init --separate-git-dir=/no/project/.git /tmp/try",
            "git clone -b main /srv/other",
            "git clone /srv/other other",
            "git init",
        ];
        for command in maybe_inside {
            assert!(write_in(command).is_some(), "{command}");
        }
    }

    #[test]
    fn a_command_with_a_part_that_can_not_be_read_counts_when_it_names_git() {
        let unread = [
            "g=git; $g commit -am x",
            "eval \"git $verb\"",
            "echo 'git commit' | sh",
            "g=/usr/bin/git; \"$g\" stash",
        ];
        for command in unread {
            assert_eq!(write_in(command).as_deref(), Some("git …"), "{command}");
        }
        for command in [
            "sh check.sh",
            "cat .gitignore | sh",
            "\"$tool\" run",
            "git log $range",
        ] {
            assert_eq!(write_in(command), None, "{command}");
        }
    }

    #[test]
    fn a_link_into_the_project_and_what_shares_its_repository_count_as_the_project() {
        let root = std::env::temp_dir().join(format!("halter-writes-{}", std::process::id()));
        let project = root.join("project");
        std::fs::create_dir_all(project.join(".git")).unwrap();
        std::fs::create_dir_all(project.join("part")).unwrap();
        std::fs::write(project.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let root = root.canonicalize().unwrap();
        std::os::unix::fs::symlink(root.join("project"), root.join("link")).unwrap();
        // As `git worktree add` leaves them.
        let of_the_copy = project.join(".git/worktrees/copy");
        std::fs::create_dir_all(&of_the_copy).unwrap();
        std::fs::create_dir_all(root.join("copy")).unwrap();
        std::fs::write(of_the_copy.join("HEAD"), "ref: refs/heads/copy\n").unwrap();
        std::fs::write(of_the_copy.join("commondir"), "../..\n").unwrap();
        let pointer = format!(
            "gitdir: {}\n",
            root.join("project/.git/worktrees/copy").display()
        );
        std::fs::write(root.join("copy/.git"), pointer).unwrap();
        let write_at = |folder: &str| {
            let command = format!("git -C {} commit", root.join(folder).display());
            repository_write(&command, &root.join("project/part")).is_some()
        };
        let found = ["project", "link", "copy", "elsewhere"].map(write_at);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, [true, true, true, false]);
    }
}
