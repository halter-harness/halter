//! The commands that rewrite or delete the history of the project's Git repository, and the match
//! of a command against them.
//!
//! A checkpoint leaves Git's own folder out, so no rewind undoes what they do. Commands whose old
//! commits stay in the repository for weeks, such as `git commit --amend`, `git rebase` and
//! `git reset`, are not among them.

use std::path::{Path, PathBuf};

use crate::approval::{Effect, Finding};
use crate::checkpoint_store::user_repository::{git_folders, repository_top};
use crate::command_walk::{Call, Walk, walk_command};
use crate::destructive_list::GIT;
use crate::gate::shown_words;
use crate::repository_write::{lies_outside, sets_a_repository};
use crate::tool_arguments::{BOTH_READINGS, first_positional, long_name, option_values};
use crate::workspace_loss::{has_flag, links_followed, plain_words, without_dots};
use crate::wrapper_command::{Word, program_name};

/// Every call in `command` that would rewrite or delete history of the repository of `workspace`,
/// each once.
///
/// - A call whose own words give the absolute path of a repository outside the project doesn't
///   count. Where a `cd` leads is not worked out, so a call after one counts.
/// - A deletion counts when `rm` does it. A script that a command starts is not looked into.
pub(crate) fn history_losses(command: &str, workspace: &Path) -> Vec<Finding> {
    let walk = walk_command(command);
    let place = Place {
        project: repository_top(workspace).unwrap_or(workspace),
        workspace,
        paths_say_where: !sets_a_repository(&walk) && !makes_a_link(&walk),
    };
    let mut losses = Vec::new();
    for call in walk.calls.iter().filter(|call| place.loses_history(call)) {
        let loss = Finding::Listed {
            effect: Effect::LocalHistoryLoss,
            words: shown_words(&call.words),
        };
        if !losses.contains(&loss) {
            losses.push(loss);
        }
    }
    losses
}

/// Where a command runs, and what the paths in it can say.
struct Place<'a> {
    /// The top folder of the repository.
    project: &'a Path,
    workspace: &'a Path,
    /// Whether the folder that a call names for git is the one git works in, which a link made on
    /// the way or a variable such as `GIT_DIR` would change.
    paths_say_where: bool,
}

impl Place<'_> {
    fn loses_history(&self, call: &Call) -> bool {
        let Some((Some(program), arguments)) = call.words.split_first() else {
            return false;
        };
        match program_name(program) {
            "git" => self.git_loses_history(arguments),
            "git-filter-repo" => filter_repo_rewrites(arguments),
            "rm" => {
                let paths = plain_words(arguments);
                let mut paths = paths.iter().flatten().map(Path::new);
                let mut starts = call.wildcard_starts.iter().map(Path::new);
                paths.any(|path| self.is_history(path) || self.holds_repository(path))
                    || starts.any(|start| self.is_history(start))
            }
            _ => false,
        }
    }

    fn git_loses_history(&self, arguments: &[Word]) -> bool {
        BOTH_READINGS.iter().any(|unknown| {
            let Some(at) = first_positional(arguments, &GIT, *unknown) else {
                return false;
            };
            let (options, rest) = (&arguments[..at], &arguments[at + 1..]);
            let is_dry = || has_flag(rest, "n", &["dry-run"]);
            let loses = match arguments[at].as_deref() {
                Some("filter-branch") => true,
                Some("filter-repo") => filter_repo_rewrites(rest),
                // The reflog is what still names the old commits.
                Some("reflog") => {
                    let first = rest.first().and_then(Option::as_deref);
                    matches!(first, Some("expire" | "delete" | "drop")) && !is_dry()
                }
                Some("prune") => !is_dry(),
                Some("gc") => sets_when_gc_deletes(options, rest),
                _ => false,
            };
            loses && !self.works_elsewhere(options)
        })
    }

    /// Whether the `options` before git's verb give the absolute path of a repository outside the
    /// project.
    fn works_elsewhere(&self, options: &[Word]) -> bool {
        // Git goes to each `-C` from the one before, and to its own folder from the last of them.
        let mut named = option_values(options, &GIT, &["C"]);
        named.extend(option_values(options, &GIT, &["git-dir"]).pop());
        let folder: Option<PathBuf> = named.iter().map(Option::as_deref).collect();
        self.paths_say_where
            && folder.is_some_and(|folder| {
                folder.is_absolute()
                    && lies_outside(&folder, self.project)
                    && !self
                        .git_folders()
                        .iter()
                        .any(|own| links_followed(&folder).starts_with(links_followed(own)))
            })
    }

    /// Whether `path` is Git's folder of the project, or one of its parts that hold the commits,
    /// the branches or the reflog.
    ///
    /// `.git` counts by its words alone, since a `cd` may lead to where they fit.
    fn is_history(&self, path: &Path) -> bool {
        is_history_in(&without_dots(path), Path::new(".git")) || self.meets(path, is_history_in)
    }

    /// Whether the project's repository lies in the folder at `path`.
    fn holds_repository(&self, path: &Path) -> bool {
        self.meets(path, |path, folder| {
            folder.starts_with(path) && folder.exists()
        })
    }

    /// Whether `fits` holds for `path` and one of the project's git folders, by their names or with
    /// their links followed.
    fn meets(&self, path: &Path, fits: impl Fn(&Path, &Path) -> bool) -> bool {
        let path = self.workspace.join(path);
        self.git_folders().iter().any(|folder| {
            fits(&without_dots(&path), folder)
                || fits(&links_followed(&path), &links_followed(folder))
        })
    }

    fn git_folders(&self) -> [PathBuf; 2] {
        let folders = git_folders(self.project);
        [folders.own, folders.shared].map(|folder| without_dots(&folder))
    }
}

fn makes_a_link(walk: &Walk) -> bool {
    let mut programs = walk.calls.iter().filter_map(|call| call.words.first());
    programs.any(|program| program.as_deref().map(program_name) == Some("ln"))
}

/// Whether a `git gc` is told when to delete old objects. Left alone, it keeps those that are less
/// than two weeks old.
fn sets_when_gc_deletes(options: &[Word], rest: &[Word]) -> bool {
    let gives_a_date = rest.iter().flatten().any(|word| {
        let option = word
            .strip_prefix("--")
            .and_then(|word| word.split_once('='));
        option.is_some_and(|(name, date)| long_name(name, &["prune"]).is_some() && date != "never")
    });
    let set = option_values(options, &GIT, &["c"]);
    gives_a_date
        || set.iter().flatten().any(|setting| {
            let setting = setting.to_ascii_lowercase();
            setting.starts_with("gc.") && setting.contains("expire") && !setting.ends_with("=never")
        })
}

/// Whether a `git filter-repo` with these `arguments` does more than look.
fn filter_repo_rewrites(arguments: &[Word]) -> bool {
    let looks = ["--analyze", "--dry-run", "--version", "--help", "-h"];
    let mut words = arguments.iter().flatten();
    !words.any(|word| looks.contains(&word.as_str()))
}

/// Whether `path` is the Git folder `folder` or one of its parts that hold history.
fn is_history_in(path: &Path, folder: &Path) -> bool {
    let Ok(part) = path.strip_prefix(folder) else {
        return false;
    };
    let whole = [
        "",
        "packed-refs",
        "refs",
        "refs/heads",
        "refs/tags",
        "refs/stash",
    ];
    part.starts_with("objects")
        || part.starts_with("logs")
        || whole.iter().any(|whole| part == Path::new(whole))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found_in(command: &str, workspace: &Path) -> Vec<String> {
        let losses = history_losses(command, workspace).into_iter();
        let words = losses.map(|finding| match finding {
            Finding::Listed {
                effect: Effect::LocalHistoryLoss,
                words,
            } => words.join(" "),
            other => unreachable!("{other:?}"),
        });
        words.collect()
    }

    /// The calls found in a workspace that lies in no repository.
    fn found(command: &str) -> Vec<String> {
        found_in(command, Path::new("/no/project"))
    }

    #[test]
    fn a_command_that_rewrites_or_deletes_history_is_found() {
        for command in [
            "git filter-branch --all",
            "git filter-repo --path src",
            "git-filter-repo --invert-paths --path key.txt",
            "git reflog expire --expire=now --all",
            "git reflog delete HEAD@{1}",
            "git reflog drop --all",
            "git prune",
            "git prune --expire now",
            "git gc --prune=now",
            "git gc --aggressive --pru=all",
            "git -c gc.pruneExpire=now gc",
            "git -c user.name=a -c GC.reflogExpire=now gc",
            "git --no-pager gc --prune=now",
            "git -C web gc --prune=now",
            "git -C /no/project gc --prune=now",
            "git -C /no/project/web gc --prune=now",
            "git --git-dir=/no/project/.git gc --prune=now",
            "git -C /elsewhere -C ../no/project gc --prune=now",
            "git -C \"$folder\" gc --prune=now",
            "git --git-dir=/no/project/.git -C /elsewhere prune",
            "GIT_DIR=/no/project/.git git -C /elsewhere prune",
            "ln -s /no/project /tmp/link && git -C /tmp/link prune",
            "sudo git gc --prune=now",
            "rm -rf .git",
            "rm -r ./.git/",
            "rm -rf src .git",
            "rm --recursive web/../.git",
            "rm -rf ../.git",
            "rm -rf ../project/.git",
            "rm -rf .git/*",
            "rm -rf .git/objects",
            "rm -rf .git/objects/pack",
            "rm -rf .git*",
            "rm -f .git/objects/pack/*",
            "rm -f .git/packed-refs",
            "rm -rf .git/logs",
            "rm -rf .git/logs/refs",
            "rm -rf .git/refs/heads",
            "rm -rf .git/refs/tags",
            "rm -f .git/refs/stash",
            "rm -rf .git/refs/*",
            "rm -rf \".git\"/*",
            "bash -c 'rm -rf .git/*'",
            "rm -rf /no/project/.git",
            "rm -rf /no/web/../project/.git/logs",
        ] {
            assert_eq!(found(command).len(), 1, "{command}");
        }
    }

    #[test]
    fn a_command_that_leaves_history_or_only_looks_is_not_found() {
        for command in [
            "git commit --amend --no-edit",
            "git rebase -i main",
            "git reset --hard HEAD~3",
            "git branch -D old",
            "git stash drop",
            "git update-ref -d refs/heads/old",
            "git filter-repo --analyze",
            "git filter-repo --path src --dry-run",
            "git filter-repo --version",
            "git-filter-repo --help",
            "git filter-repo -h",
            "git reflog",
            "git reflog show main",
            "git reflog expire --dry-run --all",
            "git reflog delete -n HEAD@{1}",
            "git prune -n",
            "git prune --dry-run",
            "git gc",
            "git gc --auto",
            "git gc --prune",
            "git gc --no-prune",
            "git gc --prune=never",
            "git -c gc.pruneExpire=never gc",
            "git -c gc.auto=0 gc",
            "git -c user.name=a gc",
            "git remote prune origin",
            "git log -- filter-branch",
            "echo git gc --prune=now",
            "rm -f .git/index.lock",
            "rm -rf .git/refs/original",
            "rm -rf .git/hooks",
            "rm -rf .git/rebase-merge",
            "rm -rf vendor/lib/.git",
            "rm -rf .github",
            "rm -rf \"$folder\"",
            "rm -rf \"$folder\"/*",
            "rm -rf '.git/*'",
            "rm -rf .git/hooks/*",
        ] {
            assert_eq!(found(command), Vec::<String>::new(), "{command}");
        }
    }

    #[test]
    fn a_repository_outside_the_project_does_not_count() {
        for command in [
            "git -C /git/server gc --prune=now",
            "git --git-dir /git/server reflog expire --all",
            "git --git-dir=/git/server/.git prune",
            "git -C /no/project -C /git/server filter-branch",
            "git -C /no/project/../other gc --prune=now",
            "sh -n hook; eval \"$setup\"; git --git-dir=/git/server gc --prune=now",
            "rm -rf /tmp/copy/.git",
            "rm -rf /no/project/vendor/lib/.git",
            "rm -rf /no/project",
        ] {
            assert_eq!(found(command), Vec::<String>::new(), "{command}");
        }
    }

    #[test]
    fn each_call_is_named_once_with_its_own_words() {
        assert_eq!(
            found("git reflog expire --all && git gc --prune=now; git gc --prune=now; git status"),
            ["git reflog expire --all", "git gc --prune=now"]
        );
    }

    #[test]
    fn a_workspace_below_the_top_of_its_repository_has_the_history_of_the_whole() {
        let root = std::env::temp_dir().join(format!("halter-history-{}", std::process::id()));
        let top = root.join("shop");
        std::fs::create_dir_all(top.join(".git")).unwrap();
        std::fs::create_dir_all(top.join("web")).unwrap();
        std::fs::write(top.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::os::unix::fs::symlink(&top, root.join("link")).unwrap();
        let commands = [
            format!("git -C {} gc --prune=now", top.display()),
            format!("rm -rf {}/.git", top.display()),
            format!("rm -rf {}/link/.git/logs", root.display()),
            format!("rm -rf {}", root.display()),
            "rm -rf ../../shop".to_owned(),
        ];
        let counts = commands.map(|command| found_in(&command, &top.join("web")).len());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(counts, [1; 5]);
    }

    #[test]
    fn the_git_folder_of_a_linked_worktree_is_the_projects_own() {
        let root = std::env::temp_dir().join(format!("halter-worktree-{}", std::process::id()));
        let own = root.join("shop.git/worktrees/main");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(root.join("main")).unwrap();
        std::fs::write(own.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(own.join("commondir"), "../..\n").unwrap();
        let pointer = format!("gitdir: {}\n", own.display());
        std::fs::write(root.join("main/.git"), pointer).unwrap();
        let commands = [
            format!("git -C {}/shop.git gc --prune=now", root.display()),
            format!("rm -rf {}/shop.git/objects", root.display()),
            format!("git -C {}/other.git gc --prune=now", root.display()),
        ];
        let counts = commands.map(|command| found_in(&command, &root.join("main")).len());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(counts, [1, 1, 0]);
    }
}
