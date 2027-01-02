//! The short list of commands that delete the user's whole home folder or wipe a whole disk, which the
//! mode bypass refuses.
//!
//! It works on the words of a command. So it stops a slip, and a command written to get past it does.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::command_walk::{Call, walk_command};
use crate::gate::shown_words;
use crate::shell_invocation::{CallInput, ShellScript, shell_script};
use crate::workspace_loss::{has_flag, own_place, plain_words, without_dots};
use crate::wrapper_command::{Word, program_name};

/// How the names of disks begin in `/dev`, on Linux and on macOS.
const DISK_NAMES: [&str; 11] = [
    "sd", "hd", "vd", "xvd", "nvme", "mmcblk", "md", "dm-", "mapper/", "disk", "rdisk",
];

/// The verbs of `diskutil` that empty a disk or a volume, in small letters.
const DISKUTIL_WIPES: [&str; 10] = [
    "erasedisk",
    "erasevolume",
    "eraseall",
    "partitiondisk",
    "reformat",
    "secureerase",
    "zerodisk",
    "randomdisk",
    "deletecontainer",
    "deletevolume",
];

/// The tests, options and actions of `find` that leave nothing out, or only what lies deeper than the
/// folder whose whole content goes anyway. `-type` is one, since all files are as good as everything.
const TAKES_ALL: [&str; 24] = [
    "-d",
    "-daystart",
    "-delete",
    "-depth",
    "-follow",
    "-fls",
    "-fprint",
    "-fprint0",
    "-fprintf",
    "-ignore_readdir_race",
    "-ls",
    "-maxdepth",
    "-mindepth",
    "-mount",
    "-noleaf",
    "-nowarn",
    "-print",
    "-print0",
    "-printf",
    "-regextype",
    "-type",
    "-warn",
    "-x",
    "-xdev",
];

/// The words of the first call in `command` that would delete the folder `home`, or one that holds it,
/// or would wipe a disk. The command starts in `workspace`.
///
/// A path that is built when the command runs is not known here, but for one from `$HOME`.
pub(crate) fn disk_wipe(command: &str, workspace: &Path, home: Option<&Path>) -> Option<String> {
    let walk = walk_command(&with_home_as_a_tilde(command));
    if let Some(disk) = walk.written_to.iter().find(|file| is_a_disk(file)) {
        return Some(format!("> {disk}"));
    }
    let sets_home = walk.set_variables.iter().any(|(name, _)| name == "HOME");
    let mut place = Place {
        home,
        sets_home,
        other_homes: Vec::new(),
        folders: BTreeMap::from([(Vec::new(), Some(workspace.to_owned()))]),
        shells: Vec::new(),
    };
    walk.calls.iter().find_map(|call| {
        place.enter(&call.shells);
        let wipes = place.wipes(call);
        place.follow(call);
        wipes.then(|| shown_words(&call.words).join(" "))
    })
}

/// `command` with the sign that bash reads as the home folder in the place of its variable, whose value
/// the walk does not read.
fn with_home_as_a_tilde(command: &str) -> String {
    let mut written = String::new();
    let mut rest = command.split("${HOME");
    written.push_str(&with_plain_home_as_a_tilde(rest.next().unwrap_or_default()));
    for after in rest {
        let inside = after.split_once('}').and_then(|(change, after)| {
            let sign = match change {
                // All of what lies around it goes with its parent folder too.
                "%/*" => "~/..",
                "" | "%/" | "%%/" => "~",
                // What stands for a missing value, which it is not.
                _ if change.starts_with(['?', '-', '=']) => "~",
                _ if [":?", ":-", ":="]
                    .iter()
                    .any(|sign| change.starts_with(sign)) =>
                {
                    "~"
                }
                _ => return None,
            };
            Some((sign, after))
        });
        let (sign, after) = inside.unwrap_or(("${HOME", after));
        written.push_str(sign);
        written.push_str(&with_plain_home_as_a_tilde(after));
    }
    written
}

/// As `with_home_as_a_tilde`, for the variable without brackets.
fn with_plain_home_as_a_tilde(command: &str) -> String {
    let mut written = String::new();
    let mut rest = command.split("$HOME");
    written.push_str(rest.next().unwrap_or_default());
    for after in rest {
        let goes_on = |next: char| next.is_ascii_alphanumeric() || next == '_';
        let is_longer = after.starts_with(goes_on);
        written.push_str(if is_longer { "$HOME" } else { "~" });
        written.push_str(after);
    }
    written
}

/// Where a call runs.
struct Place<'a> {
    home: Option<&'a Path>,
    /// Whether the command sets another home folder somewhere, for the rest of its run.
    sets_home: bool,
    /// The shells that have another home folder, and with them those inside.
    other_homes: Vec<Vec<usize>>,
    /// The folder that each shell of the command is in, or none when it is not known, by
    /// [`Call::shells`].
    folders: BTreeMap<Vec<usize>, Option<PathBuf>>,
    shells: Vec<usize>,
}

impl Place<'_> {
    /// Goes into `shells`, which begin in the folder of the one around them.
    fn enter(&mut self, shells: &[usize]) {
        let around = (0..=shells.len())
            .rev()
            .find_map(|count| self.folders.get(&shells[..count]));
        let folder = around.cloned().flatten();
        self.folders.insert(shells.to_owned(), folder);
        shells.clone_into(&mut self.shells);
    }

    fn folder(&self) -> Option<&PathBuf> {
        self.folders.get(&self.shells)?.as_ref()
    }

    /// Goes to the folder that `call` changes to, for the calls after it.
    fn follow(&mut self, call: &Call) {
        let Some((Some(program), arguments)) = call.words.split_first() else {
            return;
        };
        let folder = match program.as_str() {
            "export" | "declare" | "typeset" if self.sets_home => {
                // The name stands before a value that is built at run time too, but then no word is known.
                let is_home =
                    |word: &Word| word.as_deref().is_none_or(|word| word.starts_with("HOME="));
                if arguments.iter().any(is_home) {
                    self.other_homes.push(self.shells.clone());
                }
                return;
            }
            "cd" | "pushd" => match plain_words(arguments).first() {
                Some(Some(folder)) => self.path(folder),
                Some(None) => None,
                None => self.home.map(Path::to_owned),
            },
            "popd" => None,
            _ => return,
        };
        self.folders.insert(self.shells.clone(), folder);
    }

    fn wipes(&self, call: &Call) -> bool {
        let Some((Some(program), arguments)) = call.words.split_first() else {
            return false;
        };
        let names_a_disk = || arguments.iter().flatten().any(|word| is_a_disk(word));
        match program_name(program) {
            "rm" => has_flag(arguments, "rR", &["recursive"]) && self.names_home(call, arguments),
            "find" => self.find_deletes_home(call, arguments),
            "cp" => plain_words(arguments)
                .last()
                .is_some_and(|last| last.as_deref().is_some_and(is_a_disk)),
            "sgdisk" => has_flag(arguments, "Zo", &["zap-all", "clear"]) && names_a_disk(),
            "parted" => {
                let mut words = arguments.iter().flatten();
                words.any(|word| matches!(word.as_str(), "mklabel" | "mktable")) && names_a_disk()
            }
            "dd" => arguments
                .iter()
                .flatten()
                .any(|word| word.strip_prefix("of=").is_some_and(is_a_disk)),
            "wipefs" => has_flag(arguments, "a", &["all"]) && names_a_disk(),
            "blkdiscard" | "mke2fs" | "shred" | "tee" => names_a_disk(),
            "diskutil" => arguments
                .iter()
                .flatten()
                .any(|word| DISKUTIL_WIPES.contains(&word.to_ascii_lowercase().as_str())),
            name if name.starts_with("mkfs") || name.starts_with("newfs") => names_a_disk(),
            _ => false,
        }
    }

    /// Whether the `arguments` of `call` name the home folder, or all that lies in it.
    fn names_home(&self, call: &Call, arguments: &[Word]) -> bool {
        let names = plain_words(arguments);
        names.iter().flatten().any(|name| self.holds_home(name)) || self.all_in_home(call)
    }

    /// Whether a word of `call` stands for all that lies in the home folder, as `~/*` and `~/.*` do.
    fn all_in_home(&self, call: &Call) -> bool {
        // What stands before the wildcard is the folder.
        let starts = call.wildcard_starts.iter();
        let starts = starts.map(|start| start.strip_suffix('.').unwrap_or(start));
        let mut folders = starts.filter(|start| start.is_empty() || start.ends_with('/'));
        folders.any(|folder| self.holds_home(folder))
    }

    /// Whether `find` in `call`, with these `arguments`, deletes the home folder whole. One that picks the
    /// files by a test does not.
    fn find_deletes_home(&self, call: &Call, arguments: &[Word]) -> bool {
        let arguments = &arguments[options_before_starts(arguments)..];
        let is_start = |word: &&Word| {
            let text = word.as_deref();
            text.is_none_or(|text| !text.starts_with(['-', '(', '!']))
        };
        let starts = arguments.iter().take_while(is_start).count();
        let (starts, rest) = arguments.split_at(starts);
        let mut deletes = false;
        let mut picks = false;
        let mut parts = rest.iter();
        while let Some(word) = parts.next() {
            match word.as_deref() {
                Some("-exec" | "-execdir" | "-ok" | "-okdir") => {
                    let is_over = |word: &&Word| matches!(word.as_deref(), Some(";" | "+"));
                    let command = parts.by_ref().take_while(|word| !is_over(word));
                    let command: Vec<Word> = command.cloned().collect();
                    deletes |= runs_rm(&command);
                }
                Some("-delete") => deletes = true,
                Some(word) if word.starts_with('-') => picks |= !TAKES_ALL.contains(&word),
                _ => {}
            }
        }
        // With no folder named, it starts where it runs.
        let here = [Some(".".to_owned())];
        let starts = if starts.is_empty() { &here } else { starts };
        let starts_at_home = starts.iter().flatten().any(|start| self.holds_home(start));
        deletes && !picks && (starts_at_home || self.all_in_home(call))
    }

    /// Whether the path `name` is the home folder or holds it.
    fn holds_home(&self, name: &str) -> bool {
        let is_another = || {
            self.other_homes
                .iter()
                .any(|at| self.shells.starts_with(at))
        };
        if (name == "~" || name.starts_with("~/")) && is_another() {
            return false;
        }
        let (Some(home), Some(path)) = (self.home, self.path(name)) else {
            // Without a home folder that Halter knows, only the sign for it tells.
            return !name.is_empty() && matches!(name.trim_end_matches('/'), "~" | "");
        };
        let homes = [without_dots(home), own_place(home)];
        [without_dots(&path), own_place(&path)]
            .iter()
            .any(|path| homes.iter().any(|home| home.starts_with(path)))
    }

    /// The absolute path that `name` stands for, or none when that is not known.
    fn path(&self, name: &str) -> Option<PathBuf> {
        if name == "~" {
            return self.home.map(Path::to_owned);
        }
        if let Some(inside) = name.strip_prefix("~/") {
            return Some(self.home?.join(inside));
        }
        if name.starts_with('/') {
            return Some(PathBuf::from(name));
        }
        Some(self.folder()?.join(name))
    }
}

/// Whether the words of `command`, which `find` runs on what it finds, run `rm`, in a shell or not.
fn runs_rm(command: &[Word]) -> bool {
    let named = |word: &Word| {
        word.as_deref()
            .is_some_and(|word| program_name(word) == "rm")
    };
    let Some(script) = shell_script(command, &CallInput::Inherited) else {
        return command.iter().any(named);
    };
    let ShellScript::Written(script) = script else {
        return false;
    };
    let calls = walk_command(&script).calls;
    calls
        .iter()
        .any(|call| call.words.first().is_some_and(named))
}

/// How many of the `arguments` of `find` are options that stand before the folders it starts in, such as
/// `-H`.
fn options_before_starts(arguments: &[Word]) -> usize {
    let mut count = 0;
    while let Some(Some(word)) = arguments.get(count) {
        count += match word.strip_prefix('-') {
            Some("D") => 2,
            Some(letters) if letters.starts_with('O') => 1,
            // The other letters are options of the one on macOS.
            Some(letters) if letters.chars().all(|letter| "HLPEXdsx".contains(letter)) => 1,
            _ => break,
        };
    }
    count.min(arguments.len())
}

/// Whether `word` names a disk or a part of one.
fn is_a_disk(word: &str) -> bool {
    word.strip_prefix("/dev/")
        .is_some_and(|name| DISK_NAMES.iter().any(|disk| name.starts_with(disk)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wiped(command: &str) -> Option<String> {
        let home = Path::new("/no-such/home/sam");
        disk_wipe(command, &home.join("code/shop"), Some(home))
    }

    #[test]
    fn the_home_folder_or_one_that_holds_it_is_not_deleted_whole() {
        for command in [
            "rm -rf ~",
            "rm -rf ~/",
            "rm -r -f ~/*",
            "rm -rf ~/.*",
            "rm -rf $HOME",
            "rm -rf \"$HOME\"",
            "rm -rf \"${HOME}/\"",
            "rm -rf $HOME/*",
            "rm -rf /no-such/home/sam",
            "rm -rf /no-such/home",
            "rm -rf /no-such/home/*",
            "rm -rf /",
            "rm -rf / --no-preserve-root",
            "rm -rf /*",
            "sudo rm --recursive --force /",
            "rm -rf build ~",
            "rm -rf ../..",
            "rm -rf ~/code/../",
            "cd ~ && rm -rf *",
            "cd && rm -rf ./*",
            "cd /no-such/home; rm -rf sam",
            "bash -c 'rm -rf ~'",
            "find ~ -delete",
            "find $HOME -mindepth 1 -delete",
            "find ~ -exec rm -rf {} +",
            "find -H ~ -delete",
            "find -L -O3 -D stat ~ -delete",
            "find -xd ~ -delete",
            "cd ~ && find -delete",
            "cd ..; (cd shop && make); rm -rf ..",
            "cd ..; cd shop | cat; rm -rf ..",
            "cd ..; echo $(cd shop && pwd); rm -rf ..",
            "cd ..; bash -c 'cd shop'; rm -rf ..",
            "cd ..; cd shop & rm -rf ..",
            "cd ..; cat <(cd shop && ls); rm -rf ..",
            "(cd ../.. && rm -rf ../sam)",
            "(cd ~ && git -c alias.x='!rm -rf *' x)",
            "HOME=/tmp/made-up rm -rf $HOME",
            "HOME=/tmp/made-up npm ci; rm -rf $HOME",
            "rm -rf $HOME; export HOME=/tmp/made-up",
            "(export HOME=/tmp/made-up; make); rm -rf $HOME",
            "export MADE_UP=\"$(pwd)\"; rm -rf $HOME",
            "rm -rf \"${HOME:?}\"/*",
            "rm -rf \"${HOME?}\"/*",
            "rm -rf ${HOME-/tmp/made-up}",
            "rm -rf \"${HOME:-/tmp/made-up}\"",
            "rm -rf ${HOME%/}",
            "rm -rf ${HOME%/*}",
            "find ~/* -delete",
            "find ~ -mindepth 1 -maxdepth 1 -exec rm -rf {} +",
            "find ~ -depth -print -delete",
            "find ~ -type f -delete",
            "find ~ -execdir rm -rf {} +",
            "find ~ -okdir rm -rf {} \\;",
            "find ~ -exec echo {} \\; -exec rm -rf {} \\;",
            "find ~ -exec sh -c 'rm -rf \"$1\"' sh {} \\;",
        ] {
            assert!(wiped(command).is_some(), "{command}");
        }
    }

    #[test]
    fn a_part_of_the_home_folder_can_be_deleted() {
        for command in [
            "rm -rf node_modules",
            "rm -rf *",
            "rm -rf ./*",
            "rm -rf ~/code/shop/build",
            "rm -rf ~/D*",
            "rm -rf $HOMEBREW_CACHE",
            "rm -rf \"$BUILD\"",
            "rm -rf $HOME/.cache/shop",
            "export HOME=/tmp/made-up; rm -rf $HOME",
            "export HOME=\"$(mktemp -d)\" && make && rm -rf \"$HOME\"",
            "export HOME=/tmp/made-up; (rm -rf ~)",
            "rm -rf ${HOME:+build}",
            "rm -rf ${HOME#/}x",
            "rm ~/*",
            "ls ~",
            "cd /tmp/made-up && rm -rf *",
            "cd \"$THERE\" && rm -rf *",
            "(cd ~ && ls); rm -rf *",
            "(cd ~ && ls); (rm -rf *)",
            "pushd ~ && ls; popd; rm -rf *",
            "find -delete",
            "find -H build -delete",
            "find -D",
            "find ~ -name '*.pyc' -delete",
            "find ~ -type f -name core -exec rm {} +",
            "find ~ -maxdepth 1",
            "find build -delete",
            "find ~ -exec grep -l rm-this {} +",
            "find ~/code/shop/* -delete",
        ] {
            assert_eq!(wiped(command), None, "{command}");
        }
    }

    #[test]
    fn a_disk_is_not_wiped_and_a_file_can_be_written_as_one() {
        for command in [
            "mkfs.ext4 /dev/sda1",
            "mkfs -t ext4 /dev/nvme0n1",
            "newfs_apfs /dev/disk4",
            "dd if=/dev/zero of=/dev/rdisk2 bs=1m",
            "wipefs -a /dev/sdb",
            "wipefs --all /dev/sdb",
            "blkdiscard /dev/vda",
            "shred -n 1 /dev/mapper/data",
            "diskutil eraseDisk APFS Empty disk4",
            "sudo diskutil zeroDisk /dev/disk4",
            "diskutil apfs deleteContainer disk4",
            "cat /dev/zero > /dev/sda",
            "cat /dev/zero &> /dev/sda",
            "echo made-up | tee /dev/sdb",
            "cp disk.img /dev/disk4",
            "mke2fs /dev/sdb1",
            "sgdisk --zap-all /dev/sda",
            "parted -s /dev/sda mklabel gpt",
        ] {
            assert!(wiped(command).is_some(), "{command}");
        }
        for command in [
            "mkfs.ext4 disk.img",
            "lsblk /dev/sda1",
            "dd if=/dev/sda of=copy.img",
            "dd if=input of=/dev/null",
            "wipefs /dev/sdb",
            "shred notes.txt",
            "diskutil list",
            "make > /dev/null 2> log.txt",
            "head -c 512 < /dev/sda",
            "cp /dev/sda copy.img",
            "parted /dev/sda print",
            "parted disk.img mklabel gpt",
            "sgdisk --print /dev/sda",
            "sgdisk --zap-all disk.img",
        ] {
            assert_eq!(wiped(command), None, "{command}");
        }
    }

    #[test]
    fn the_call_is_named_and_an_unknown_home_folder_still_has_its_sign() {
        assert_eq!(
            wiped("make && rm -rf ~/code/.. && ls").as_deref(),
            Some("rm -rf ~/code/..")
        );
        let unknown = |command| disk_wipe(command, Path::new("/no-such/shop"), None);
        assert_eq!(unknown("rm -rf $HOME").as_deref(), Some("rm -rf ~"));
        assert_eq!(unknown("rm -rf /").as_deref(), Some("rm -rf /"));
        assert_eq!(unknown("rm -rf ~/build"), None);
    }

    #[test]
    fn a_link_to_the_home_folder_is_followed_only_where_the_command_follows_it() {
        let root = std::env::temp_dir().join(format!("halter-wipe-{}", std::process::id()));
        let home = root.join("homes/sam");
        std::fs::create_dir_all(&home).unwrap();
        std::os::unix::fs::symlink(root.join("homes"), root.join("link")).unwrap();
        let wiped = |command: String| disk_wipe(&command, &root, Some(&home));
        let through_the_link = wiped(format!("rm -rf {}/link/sam", root.display()));
        let the_link_alone = wiped(format!("rm -rf {}/link", root.display()));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(through_the_link.is_some());
        assert_eq!(the_link_alone, None);
    }
}
