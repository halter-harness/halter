//! Tells whether what is staged in the user's repository changed, from the index file alone.

use std::fs;
use std::path::Path;

use crate::checkpoint_store::user_repository::{git_folders, repository_top};
use crate::sha256::sha256_hex;

/// How long the head of the index is: its mark, its version and how many entries it has.
const HEAD_BYTES: usize = 12;

/// Where an entry holds the file's mode, behind its times and its place on the disk.
const MODE_AT: usize = 24;

/// Where an entry holds the id of the file's contents, behind its owner and its size.
const ID_AT: usize = 40;

/// How long the id is. It is longer in the few repositories that use SHA-256.
const ID_BYTES: usize = 20;

/// Where an entry's name starts, unless two more bytes of flags come first.
const NAME_AT: usize = 62;

/// The bit of an entry's flags that says that two more bytes follow.
const HAS_MORE_FLAGS: u8 = 0x40;

/// The bits of an entry's flags that say which side of a conflict it is.
const STAGE_BITS: u8 = 0x30;

/// A hash that changes with what is staged in the repository around `workspace`, or none when there
/// is no index.
///
/// Git writes the index anew when it only learns a file's time, as `git status` does, and that
/// leaves the hash as it was. In a form of the index that Halter does not read it changes it.
pub(crate) fn staged_files(workspace: &Path) -> Option<String> {
    let file = git_folders(repository_top(workspace)?).own.join("index");
    // Checked first, so a named pipe put there is never opened, which would wait for a writer.
    if !fs::metadata(&file).ok()?.is_file() {
        return None;
    }
    let index = fs::read(file).ok()?;
    Some(sha256_hex(&entries_in(&index).unwrap_or(index)))
}

/// The mode, the id, the side and the name of each entry of `index`, or none for a form that is not
/// read here.
fn entries_in(index: &[u8]) -> Option<Vec<u8>> {
    let head = index.get(..HEAD_BYTES)?;
    let count = u32::from_be_bytes(head[8..].try_into().ok()?);
    // Version 4 shortens each name by the one before it.
    if !matches!(head[..8], [b'D', b'I', b'R', b'C', 0, 0, 0, 2 | 3]) {
        return None;
    }
    let mut entries = Vec::new();
    let mut rest = &index[HEAD_BYTES..];
    for _ in 0..count {
        let flags = *rest.get(ID_AT + ID_BYTES)?;
        let name_at = NAME_AT + if flags & HAS_MORE_FLAGS == 0 { 0 } else { 2 };
        let name = rest.get(name_at..)?.split(|byte| *byte == 0).next()?;
        entries.extend(&rest[MODE_AT..MODE_AT + 4]);
        entries.extend(&rest[ID_AT..ID_AT + ID_BYTES]);
        entries.push(flags & STAGE_BITS);
        entries.extend(name);
        entries.push(0);
        // One to eight zeros end an entry, up to a multiple of eight.
        rest = rest.get((name_at + name.len()) / 8 * 8 + 8..)?;
    }
    Some(entries)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;

    use super::*;

    struct Repository(PathBuf);

    impl Repository {
        fn new(name: &str) -> Repository {
            let name = format!("halter-staged-{name}-{}", std::process::id());
            let repository = Repository(std::env::temp_dir().join(name));
            fs::create_dir_all(repository.0.join("src")).unwrap();
            repository.git(&["init", "-q"]);
            for name in ["a", "src/of eight", "src/other"] {
                repository.write(name, name);
            }
            repository.git(&["add", "."]);
            repository
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.0.join(name), text).unwrap();
        }

        /// Git with `arguments`, and with nothing of the settings of whoever runs the tests.
        fn command(&self, arguments: &[&str]) -> Command {
            let mut command = Command::new("git");
            command
                .args(arguments)
                .current_dir(&self.0)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null");
            command
        }

        fn git(&self, arguments: &[&str]) -> String {
            let ran = self.command(arguments).output().unwrap();
            assert!(ran.status.success(), "{ran:?}");
            String::from_utf8(ran.stdout).unwrap()
        }

        /// The bytes of the index, and what is staged by them.
        fn index(&self) -> (Vec<u8>, Option<String>) {
            let index = fs::read(self.0.join(".git/index")).unwrap();
            (index, staged_files(&self.0))
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    /// The entries that `git ls-files --stage` printed as `lines`.
    fn listed(lines: &str) -> Vec<u8> {
        let mut entries = Vec::new();
        for line in lines.lines() {
            let (facts, name) = line.split_once('\t').unwrap();
            let facts: Vec<&str> = facts.split(' ').collect();
            entries.extend(u32::from_str_radix(facts[0], 8).unwrap().to_be_bytes());
            let byte = |at| u8::from_str_radix(&facts[1][at..at + 2], 16).unwrap();
            entries.extend((0..2 * ID_BYTES).step_by(2).map(byte));
            entries.push(facts[2].parse::<u8>().unwrap() << 4);
            entries.extend(name.as_bytes());
            entries.push(0);
        }
        entries
    }

    #[test]
    fn the_entries_are_those_that_git_lists() {
        let repository = Repository::new("entries");
        // Every length of name up to a multiple of eight, and one that needs the longer flags.
        for length in 2..12 {
            repository.write(&"n".repeat(length), &length.to_string());
        }
        repository.git(&["add", "."]);
        repository.write("new", "new");
        repository.git(&["add", "--intent-to-add", "new"]);
        // One side of a conflict.
        let id = repository.git(&["hash-object", "a"]);
        let side = format!("100755 {} 2\tboth", id.trim());
        fs::write(repository.0.join("side"), side).unwrap();
        let from = fs::File::open(repository.0.join("side")).unwrap();
        let mut command = repository.command(&["update-index", "--index-info"]);
        let ran = command.stdin(from).status();
        assert!(ran.unwrap().success());

        let (index, _) = repository.index();
        let lines = repository.git(&["ls-files", "--stage"]);
        assert!(lines.contains(" 2\tboth"), "{lines}");
        assert_eq!(entries_in(&index).unwrap(), listed(&lines));
    }

    #[test]
    fn what_is_staged_changes_with_a_name_a_text_and_a_mode() {
        let repository = Repository::new("changes");
        let changes: [&[&str]; 5] = [
            &["rm", "-q", "--cached", "src/other"],
            &["add", "src/other"],
            &["update-index", "--chmod=+x", "a"],
            // It needs the longer flags, which version 3 has.
            &["add", "--intent-to-add", "new"],
            &["add", "a"],
        ];
        repository.write("new", "new");
        let (_, mut before) = repository.index();
        assert!(before.is_some());
        for change in changes {
            repository.write("a", "another text");
            repository.git(change);
            let (index, now) = repository.index();
            assert!(entries_in(&index).is_some(), "{change:?}");
            assert_ne!(now, before, "{change:?}");
            before = now;
        }
    }

    #[test]
    fn a_file_whose_time_git_learns_anew_changes_nothing() {
        let repository = Repository::new("time");
        let (index, staged) = repository.index();
        let long_ago = fs::File::open(repository.0.join("a")).unwrap();
        long_ago
            .set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        repository.git(&["update-index", "--refresh"]);
        let (index_now, staged_now) = repository.index();
        assert_ne!(index, index_now);
        assert_eq!(staged, staged_now);
    }

    #[test]
    fn an_index_in_another_form_is_compared_as_a_whole() {
        let repository = Repository::new("form");
        repository.git(&["update-index", "--index-version", "4"]);
        let (index, staged) = repository.index();
        assert_eq!(entries_in(&index), None);
        assert_eq!(staged, Some(sha256_hex(&index)));
        assert_eq!(entries_in(&index[..5]), None);
    }
}
