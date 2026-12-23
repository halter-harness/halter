//! Starts git on the store with an environment and settings of Halter's own.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use command_fds::CommandFdExt;

use crate::checkpoint_store::StoreError;

/// The settings every git command runs with. They reach git through its environment, which it
/// puts above every settings file.
///
/// The first group keeps git from running a program or changing bytes because some file asks
/// for it. The second keeps the names in the store the ones on disk: with the two protections
/// on, git leaves out a name that another system reads as `.git`, and reports success. The
/// index stays in the one form Halter reads. The last group has a snapshot flushed to disk in
/// one batch before the command ends, and leaves packing to Halter.
const SETTINGS: [(&str, &str); 21] = [
    ("core.hooksPath", "/dev/null"),
    ("core.fsmonitor", "false"),
    ("core.attributesFile", "/dev/null"),
    ("core.autocrlf", "false"),
    ("core.safecrlf", "false"),
    ("core.fileMode", "true"),
    ("core.symlinks", "true"),
    ("core.quotePath", "false"),
    ("core.precomposeUnicode", "false"),
    ("core.protectNTFS", "false"),
    ("core.protectHFS", "false"),
    ("core.sparseCheckout", "false"),
    ("core.untrackedCache", "false"),
    ("core.splitIndex", "false"),
    ("index.version", "2"),
    ("core.logAllRefUpdates", "false"),
    ("core.fsync", "all"),
    ("core.fsyncMethod", "batch"),
    ("gc.auto", "0"),
    ("gc.packRefs", "false"),
    ("maintenance.auto", "false"),
];

/// The git program, ready to run on one store.
#[derive(Debug)]
pub struct StoreGit {
    program: PathBuf,
    store: PathBuf,
    lock: Option<File>,
}

impl StoreGit {
    /// The git at `program`, for the store in the folder `store`. Both are absolute paths.
    ///
    /// `lock` is the file of the store's lock. Every git started here gets a copy, so the store
    /// stays locked while one of them runs, even when Halter has died.
    pub fn new(program: PathBuf, store: PathBuf, lock: File) -> StoreGit {
        StoreGit {
            program,
            store,
            lock: Some(lock),
        }
    }

    /// A git that only reads the store, which needs no lock: what is in the store never changes,
    /// and a reader that finds a snapshot gone says so.
    pub(crate) fn reading(program: PathBuf, store: PathBuf) -> StoreGit {
        StoreGit {
            program,
            store,
            lock: None,
        }
    }

    /// The store's folder.
    pub fn store(&self) -> &Path {
        &self.store
    }

    /// A git command that works on the store alone.
    ///
    /// It starts with an empty environment plus a fixed list, so nothing in Halter's own
    /// environment, and no settings file of the user, the system or the workspace, changes what
    /// it does. Fails when the lock's file cannot be copied for it.
    pub fn command(&self) -> io::Result<Command> {
        self.command_with_settings(&[])
    }

    /// As [`StoreGit::command`], with `more` settings beside the fixed ones.
    pub(crate) fn command_with_settings(&self, more: &[(&str, &OsStr)]) -> io::Result<Command> {
        let mut command = Command::new(&self.program);
        if let Some(lock) = &self.lock {
            command.preserved_fds(vec![lock.try_clone()?.into()]);
        }
        command
            .env_clear()
            .env("GIT_DIR", &self.store)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            // On a Mac this also shuts out the settings that come with the developer tools.
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            // Halter cleans up after a killed git by the names these formats use.
            .env("GIT_DEFAULT_REF_FORMAT", "files")
            .env("GIT_DEFAULT_HASH", "sha1")
            // Git's messages are read for the reason a command failed.
            .env("LC_ALL", "C")
            .current_dir(&self.store);
        let fixed = SETTINGS.map(|(name, value)| (name, OsStr::new(value)));
        let settings = fixed.iter().chain(more);
        for (number, (name, value)) in settings.clone().enumerate() {
            command
                .env(format!("GIT_CONFIG_KEY_{number}"), name)
                .env(format!("GIT_CONFIG_VALUE_{number}"), value);
        }
        command.env("GIT_CONFIG_COUNT", settings.count().to_string());
        Ok(command)
    }
}

/// Why a git that did not succeed failed: how it ended, and what it said, if anything. One that was
/// killed says nothing of that, and what it printed before can be harmless.
pub(crate) fn why_it_failed(ended: &Output) -> String {
    let said = String::from_utf8_lossy(&ended.stderr);
    match said.trim() {
        "" => format!("git ended with {}", ended.status),
        said => format!("git ended with {}: {said}", ended.status),
    }
}

/// Runs `command`, which carries out `job`, and returns what it printed. Fails with git's own
/// message when it cannot start or does not succeed.
pub(crate) fn output_of(job: &str, command: io::Result<Command>) -> Result<Vec<u8>, StoreError> {
    let failed = |reason: String| StoreError::Failed {
        problem: format!("{job} failed: {reason}"),
    };
    let ended = command
        .and_then(|mut command| command.output())
        .map_err(|error| failed(format!("git cannot start: {error}")))?;
    if ended.status.success() {
        return Ok(ended.stdout);
    }
    Err(failed(why_it_failed(&ended)))
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    use super::*;

    #[test]
    fn a_killed_git_is_told_from_one_that_gave_a_reason() {
        let ended = |status, said: &str| Output {
            status: ExitStatus::from_raw(status),
            stdout: Vec::new(),
            stderr: said.into(),
        };
        let killed = why_it_failed(&ended(9, "\n"));
        assert!(killed.starts_with("git ended with signal: 9"), "{killed}");
        assert!(!killed.ends_with(": "), "{killed}");
        let warned = why_it_failed(&ended(9, "Ignoring path .git/x\n"));
        assert_eq!(warned, format!("{killed}: Ignoring path .git/x"));
        let refused = why_it_failed(&ended(128 << 8, "fatal: no\n"));
        assert_eq!(refused, "git ended with exit status: 128: fatal: no");
    }
}
