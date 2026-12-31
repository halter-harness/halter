//! The short list of commands that delete the user's whole home folder or wipe a whole disk, which the
//! mode bypass refuses.
//!
//! It works on the words of a command. So it stops a slip, and a command written to get past it does.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::command_walk::{Call, Walk, walk_command};
use crate::gate::shown_words;
use crate::workspace_loss::{has_flag, own_place, plain_words, without_dots};
use crate::wrapper_command::{Word, program_name};

/// How the names of disks begin in `/dev`, on Linux and on macOS.
const DISK_NAMES: [&str; 11] = [
    "sd", "hd", "vd", "xvd", "nvme", "mmcblk", "md", "dm-", "mapper/", "disk", "rdisk",
];

/// The verbs of `diskutil` that empty a disk or a volume, in small letters.
const DISKUTIL_WIPES: [&str; 8] = [
    "erasedisk",
    "erasevolume",
    "eraseall",
    "partitiondisk",
    "reformat",
    "secureerase",
    "zerodisk",
    "randomdisk",
];

/// The words of the first call in `command` that would delete the folder `home`, or one that holds it,
/// or would wipe a disk. The command starts in `workspace`.
///
/// A path that is built when the command runs is not known here, but for `$HOME`.
pub(crate) fn disk_wipe(command: &str, workspace: &Path, home: Option<&Path>) -> Option<String> {
    let mut walk = walk_command(command);
    if !sets_home(&walk) {
        walk = walk_command(&with_home_as_a_tilde(command));
    }
    let mut place = Place {
        home,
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

fn sets_home(walk: &Walk) -> bool {
    let for_one_call = walk.calls.iter().flat_map(|call| &call.assignments);
    let mut set = walk.set_variables.iter().chain(for_one_call);
    set.any(|(name, _)| name == "HOME")
}

/// `command` with the sign that bash reads as the home folder in the place of its variable, whose value
/// the walk does not read.
fn with_home_as_a_tilde(command: &str) -> String {
    let mut written = String::new();
    let mut rest = command.split("$HOME");
    written.push_str(rest.next().unwrap_or_default());
    for after in rest {
        let goes_on = |next: char| next.is_ascii_alphanumeric() || next == '_';
        let is_longer = after.starts_with(goes_on);
        written.push_str(if is_longer { "$HOME" } else { "~" });
        written.push_str(after);
    }
    written.replace("${HOME}", "~")
}

/// Where a call runs.
struct Place<'a> {
    home: Option<&'a Path>,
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
            "find" => self.find_deletes_home(arguments),
            "dd" => arguments
                .iter()
                .flatten()
                .any(|word| word.strip_prefix("of=").is_some_and(is_a_disk)),
            "wipefs" => has_flag(arguments, "a", &["all"]) && names_a_disk(),
            "blkdiscard" | "shred" => names_a_disk(),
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
        let mut names = names.iter().flatten();
        // In `~/*` and `~/.*` what stands before the wildcard is the folder.
        let mut wildcards = call
            .wildcard_starts
            .iter()
            .map(|start| start.strip_suffix('.').unwrap_or(start))
            .filter(|start| start.is_empty() || start.ends_with('/'));
        names.any(|name| self.holds_home(name)) || wildcards.any(|start| self.holds_home(start))
    }

    /// Whether `find` with these `arguments` deletes the home folder whole. One that picks the files by a
    /// test does not.
    fn find_deletes_home(&self, arguments: &[Word]) -> bool {
        let arguments = &arguments[options_before_starts(arguments)..];
        let is_start = |word: &&Word| word.as_deref().is_some_and(|word| !word.starts_with('-'));
        let starts = arguments.iter().take_while(is_start).count();
        let (starts, rest) = arguments.split_at(starts);
        let rest: Vec<&str> = rest.iter().flatten().map(String::as_str).collect();
        let deletes = match rest.iter().position(|word| *word == "-exec") {
            Some(at) => rest
                .get(at + 1)
                .is_some_and(|word| program_name(word) == "rm"),
            None => rest.contains(&"-delete"),
        };
        let picks = rest
            .iter()
            .take_while(|word| **word != "-exec")
            .any(|word| {
                let takes_all = ["-delete", "-depth", "-mindepth", "-xdev", "-mount"];
                word.starts_with('-') && !takes_all.contains(word)
            });
        // With no folder named, it starts where it runs.
        let here = [Some(".".to_owned())];
        let starts = if starts.is_empty() { &here } else { starts };
        deletes && !picks && starts.iter().flatten().any(|start| self.holds_home(start))
    }

    /// Whether the path `name` is the home folder or holds it.
    fn holds_home(&self, name: &str) -> bool {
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
            "HOME=/tmp/made-up rm -rf $HOME",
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
