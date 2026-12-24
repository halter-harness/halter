//! The short list of commands that delete or overwrite files of the workspace for good, and the
//! match of a command against it.
//!
//! A checkpoint can undo what they do to the files it holds, so they matter only for the others.

use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use crate::approval::{Effect, Finding};
use crate::checkpoint_store::not_known::NotKnown;
use crate::command_walk::{Walk, walk_command};
use crate::destructive_list::GIT;
use crate::gate::shown_words;
use crate::shell_invocation::{CallInput, ShellScript, shell_script};
use crate::tool_arguments::{
    BOTH_READINGS, ValueOptions, first_positional, long_name, option_values, positionals,
};
use crate::workspace_path::WorkspacePath;
use crate::wrapper_command::{Word, program_name};

/// A call that would delete or overwrite files of the workspace for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkspaceLoss {
    /// What a question says of it.
    pub(crate) finding: Finding,
    /// The files and folders it names, or none when they can't be told from its words.
    names: Option<Vec<PathBuf>>,
}

impl WorkspaceLoss {
    /// Whether some of the files it would lose may lie where nobody has looked yet, so that the
    /// checkpoint which says so can't bring them back.
    pub(crate) fn may_reach(&self, not_known: &NotKnown, workspace: &Path) -> bool {
        let Some(names) = &self.names else {
            return !not_known.is_empty();
        };
        let is_missing = |name: &PathBuf| {
            let found = name.symlink_metadata();
            found.is_err_and(|error| error.kind() == ErrorKind::NotFound)
        };
        let mut names = names.iter();
        names.any(|name| {
            // Nothing is moved there first, so all that it can hold by then the command made.
            if is_missing(name) {
                return false;
            }
            [without_dots(name), own_place(name), links_followed(name)]
                .iter()
                .any(|name| holds_unknown(name, not_known, workspace))
        })
    }
}

/// Whether the file or folder at the absolute path `name` is not known, or holds something that is
/// not.
fn holds_unknown(name: &Path, not_known: &NotKnown, workspace: &Path) -> bool {
    if workspace.starts_with(name) {
        return !not_known.is_empty();
    }
    let below = name.strip_prefix(workspace).ok();
    let Some(path) = below.and_then(|below| WorkspacePath::new(below.as_os_str().as_bytes()))
    else {
        return false;
    };
    let mut places = not_known.places().iter();
    not_known.holds(&path) || places.any(|place| place.as_path().starts_with(path.as_path()))
}

/// What a question says of `losses`, each once.
pub(crate) fn findings_of<'a>(losses: impl IntoIterator<Item = &'a WorkspaceLoss>) -> Vec<Finding> {
    let mut findings = Vec::new();
    for loss in losses {
        if !findings.contains(&loss.finding) {
            findings.push(loss.finding.clone());
        }
    }
    findings
}

/// Every call in `command` that would delete or overwrite files of `workspace` for good. An answer
/// to a question that named only one of them would let the others run unseen.
///
/// A call whose folders are all written out and lie elsewhere does not count. A folder the gate
/// can't read, or a relative one, may lie in the workspace, so it counts.
pub(crate) fn workspace_losses(command: &str, workspace: &Path) -> Vec<WorkspaceLoss> {
    let walk = walk_command(command);
    let are_names_kept = keeps_names(&walk);
    let folder = stays_in_its_folder(&walk).then_some(workspace);
    let mut losses = Vec::new();
    for call in &walk.calls {
        if !loses_files(&call.words, workspace) {
            continue;
        }
        let names = are_names_kept.then(|| named_files(&call.words, folder));
        let loss = WorkspaceLoss {
            finding: Finding::Listed {
                effect: Effect::WorkspaceLoss,
                words: shown_words(&call.words),
            },
            names: names.flatten(),
        };
        if !losses.contains(&loss) {
            losses.push(loss);
        }
    }
    losses
}

/// Whether each path in a command still names the same files when a later part of the command gets
/// to it, in whatever order the parts run.
///
/// A part that can't be read may do anything. So may a wrapper that starts its command elsewhere,
/// as `env -C` and `chroot` do. What a program like `make` moves by itself is not looked for, as
/// what it deletes by itself is not either.
pub(crate) fn keeps_names(walk: &Walk) -> bool {
    let moves_or_links = |word: &str| {
        let mut parts = word.split(|part: char| part.is_whitespace() || ";&|()".contains(part));
        parts.any(|part| matches!(program_name(part), "mv" | "ln" | "rsync" | "rename"))
    };
    let stays = |stage: &Vec<Word>| {
        let wrapper = stage.first().and_then(Option::as_deref);
        wrapper.is_some_and(|wrapper| {
            matches!(program_name(wrapper), "time" | "nice" | "nohup" | "timeout")
        })
    };
    walk.unreadable.is_empty()
        && walk.calls.iter().all(|call| {
            // In any word, for `git mv` and for the `mv` that `xargs` or a shell is handed.
            matches!(call.words.first(), Some(Some(_)))
                && call.wrapped.iter().all(stays)
                && !call.words.iter().flatten().any(|word| moves_or_links(word))
        })
}

/// Whether every relative path in a command is one in the folder it starts in, as far as the
/// programs it names tell.
fn stays_in_its_folder(walk: &Walk) -> bool {
    walk.calls.iter().all(|call| {
        let program = call.words.first().and_then(Option::as_deref);
        !program.is_some_and(|program| matches!(program_name(program), "cd" | "pushd" | "popd"))
    })
}

/// The absolute paths of the files and folders that the `words` of a call which loses files name.
/// The call runs in `folder`, or in one that is not known. None when the words don't tell them all.
fn named_files(words: &[Word], folder: Option<&Path>) -> Option<Vec<PathBuf>> {
    let (program, arguments) = words.split_first()?;
    let names = match program_name(program.as_deref()?) {
        "rm" | "shred" => plain_words(arguments),
        "find" => {
            // With `-follow` it goes through links to other folders.
            let stays_there = arguments.iter().flatten().all(|word| {
                let mut leaving = ["-exec", "-ok", "-follow"].iter();
                !leaving.any(|option| word.starts_with(option))
            });
            let starts = find_starts(arguments);
            if !stays_there || arguments.contains(&None) || starts.is_empty() {
                return None;
            }
            starts
        }
        _ => return None,
    };
    let absolute = |name: &Word| {
        let name = name.as_deref()?;
        if name.starts_with('/') {
            return Some(PathBuf::from(name));
        }
        // Bash puts a home folder in the place of the sign.
        (!name.starts_with('~')).then_some(folder?.join(name))
    };
    names.iter().map(absolute).collect()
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
    if !may_reach(&find_starts(arguments), workspace) {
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

/// The files and folders in which a `find` with these `arguments` looks.
fn find_starts(arguments: &[Word]) -> Vec<Word> {
    let is_start = |word: &&Word| {
        let text = word.as_deref();
        text.is_none_or(|text| !text.starts_with(['-', '(', '!']))
    };
    arguments.iter().take_while(is_start).cloned().collect()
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

/// Where the entry at an absolute path lies: with the links above it followed, but not the entry
/// itself when it is one.
fn own_place(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) => links_followed(folder).join(name),
        _ => links_followed(path),
    }
}

/// An absolute path with the links on it followed, as far as it exists.
pub(crate) fn links_followed(path: &Path) -> PathBuf {
    let found = path
        .ancestors()
        .find_map(|there| Some((there.canonicalize().ok()?, path.strip_prefix(there).ok()?)));
    found.map_or_else(
        || path.to_owned(),
        |(there, rest)| without_dots(&there.join(rest)),
    )
}

/// An absolute path with its `.` and `..` parts worked out from the words alone.
pub(crate) fn without_dots(path: &Path) -> PathBuf {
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

    fn found(command: &str) -> Vec<String> {
        let losses = findings_of(&workspace_losses(command, Path::new("/home/dev/shop")));
        let words = losses.into_iter().map(|finding| match finding {
            Finding::Listed {
                effect: Effect::WorkspaceLoss,
                words,
            } => words.join(" "),
            other => unreachable!("{other:?}"),
        });
        words.collect()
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
            assert!(!found(command).is_empty(), "{command}");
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
            assert_eq!(found(command), [""; 0], "{command}");
        }
    }

    #[test]
    fn every_call_that_loses_files_is_named_once_with_its_words() {
        assert_eq!(
            found("make && rm -rf dist \"$x\"; rm -rf src; ls; rm -rf src"),
            ["rm -rf dist …", "rm -rf src"]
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
        let finds = |command: &str| !workspace_losses(command, &workspace).is_empty();

        assert!(finds("git checkout src/dates.py"));
        assert!(finds("git checkout --theirs src/dates.py"));
        assert!(!finds("git checkout src/fix"));
        assert!(finds(&format!("rm -rf {}/src", link.display())));
        assert!(finds(&format!("rm -rf {}/new/../src", link.display())));
        assert!(!finds(&format!("rm -rf {}/other", folder.display())));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// Whether `command` may lose something in `places`, except for the paths `known` there.
    fn reaches(command: &str, workspace: &Path, places: &[&str], known: &[&str]) -> bool {
        let paths = |names: &[&str]| -> Vec<_> {
            let paths = names.iter().map(|name| WorkspacePath::new(*name).unwrap());
            paths.collect()
        };
        let not_known = NotKnown::new(&paths(places), &paths(known));
        let losses = workspace_losses(command, workspace);
        assert!(!losses.is_empty(), "{command}");
        losses
            .iter()
            .any(|loss| loss.may_reach(&not_known, workspace))
    }

    /// A workspace with the folders `src/lib` and `build`, and the file `src/a`.
    fn workspace(test: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("halter-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        for name in ["shop/src/lib", "shop/build"] {
            std::fs::create_dir_all(folder.join(name)).unwrap();
        }
        std::fs::write(folder.join("shop/src/a"), "").unwrap();
        folder.join("shop").canonicalize().unwrap()
    }

    #[test]
    fn a_loss_of_files_that_are_not_known_is_told_from_one_of_known_files() {
        let workspace = workspace("reach");
        let whole = workspace.display();
        for (command, places, may_reach) in [
            ("rm -rf build", &["src"][..], false),
            ("rm -rf build", &["build"], true),
            ("rm -rf src/lib", &["src"], true),
            ("rm -rf ./src/../src", &["src/lib/deep"], true),
            ("rm -rf src-old src/a", &["src/lib"], false),
            ("rm -rf build src", &["src/lib"], true),
            ("shred src/a", &["src/a"], true),
            ("find build -name '*.o' -delete", &["src"], false),
            ("find src build -delete", &["build"], true),
            // What these lose can't be told from their words.
            ("find build -exec rm -rf src {} +", &["src"], true),
            ("find -name x -delete", &["src"], true),
            ("git reset --hard", &["src"], true),
            ("ls build | xargs rm -rf", &["src"], true),
            ("rm -rf build \"$other\"", &["src"], true),
            ("rm -rf ~/build", &["src"], true),
            ("cd web && rm -rf build", &["src"], true),
            ("sudo -D src rm -rf build", &["src"], true),
            ("eval \"$change\"; rm -rf build", &["src"], true),
            ("\"$program\"; rm -rf build", &["src"], true),
            ("env -C src bash -c 'rm -rf build'", &["src"], true),
            ("find build -follow -delete", &["src"], true),
            ("find build -name \"$name\" -delete", &["src"], true),
            // Files that are not known can lie under another name by then.
            ("mv src old && rm -rf old", &["src"], true),
            ("mv src/a build && rm -rf build", &["src"], true),
            ("git mv src/a build && rm -rf build", &["src"], true),
            (
                "ln -s ../src build/link && rm -rf build/link/",
                &["src"],
                true,
            ),
            (
                "ls src | xargs -I{} sh -c 'cd src;mv {} ../build'; rm -rf build",
                &["src"],
                true,
            ),
            ("make && nice -n 5 rm -rf build", &["src"], false),
            // Nothing is left to lose.
            ("git reset --hard", &[], false),
            ("rm -rf \"$folder\"", &[], false),
            ("rm -rf .", &[], false),
        ] {
            assert_eq!(
                reaches(command, &workspace, places, &[]),
                may_reach,
                "{command} with {places:?} not known"
            );
        }
        for command in [
            "rm -rf .".to_owned(),
            format!("rm -rf {whole}"),
            format!("rm -rf {whole}/.."),
            format!("cd web; rm -rf {whole}/src"),
        ] {
            assert!(reaches(&command, &workspace, &["src"], &[]), "{command}");
        }
        let elsewhere = format!("cd web; rm -rf {whole}/build");
        assert!(!reaches(&elsewhere, &workspace, &["src"], &[]));
        // The one file that was looked at early is saved, and the rest of its folder is not.
        assert!(!reaches("shred src/a", &workspace, &["src"], &["src/a"]));
        assert!(reaches("rm -rf src", &workspace, &["src"], &["src/a"]));
        std::fs::remove_dir_all(workspace.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_missing_file_is_lost_only_when_the_command_can_have_put_one_there() {
        let workspace = workspace("missing");
        let reaches = |command| reaches(command, &workspace, &["src"], &[]);
        assert!(!reaches("rm -rf src/gone && make"));
        assert!(!reaches("make; rm -rf src/gone"));
        assert!(reaches("mv src/a src/gone && rm -rf src/gone"));
        assert!(reaches("trap 'rm -rf src/gone' EXIT; mv src/a src/gone"));
        assert!(reaches(
            "clean() { rm -rf src/gone; }; mv src/a src/gone; clean"
        ));
        std::fs::remove_dir_all(workspace.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_loss_through_a_link_is_followed_to_what_is_lost() {
        let workspace = workspace("linked");
        std::os::unix::fs::symlink("src", workspace.join("link")).unwrap();
        let reaches = |command, place| reaches(command, &workspace, &[place], &[]);
        assert!(reaches("rm -rf link/lib", "src"));
        assert!(reaches("shred link", "link"));
        assert!(!reaches("rm -rf link/lib", "build"));
        std::os::unix::fs::symlink("/usr", workspace.join("src/usr")).unwrap();
        assert!(reaches("rm -rf link/usr", "src"));
        std::fs::remove_dir_all(workspace.parent().unwrap()).unwrap();
    }
}
