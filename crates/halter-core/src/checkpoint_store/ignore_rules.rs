//! Asks git which paths the workspace's ignore rules name.

use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::iter::successors;
use std::os::unix::ffi::OsStrExt;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::thread;

use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// How many parts git writes for each path: the file with the rule, its line, the rule and the
/// path.
const PARTS: usize = 4;

/// Whether an ignore rule names each of `paths`, or a folder it lies in. One behind a link counts as
/// named, since git can't tell.
pub(crate) fn are_ignored(
    git: &WorkspaceGit,
    paths: &[WorkspacePath],
) -> Result<Vec<bool>, CheckpointFailure> {
    let is_link = |folder: WorkspacePath| {
        let found = git.workspace().join(folder.as_path()).symlink_metadata();
        found.is_ok_and(|found| found.is_symlink())
    };
    let is_behind_a_link =
        |path: &WorkspacePath| successors(path.folder(), WorkspacePath::folder).any(is_link);
    let can_tell: Vec<bool> = paths.iter().map(|path| !is_behind_a_link(path)).collect();
    let asked: Vec<WorkspacePath> = paths
        .iter()
        .zip(&can_tell)
        .filter(|(_, can_tell)| **can_tell)
        .map(|(path, _)| path.clone())
        .collect();
    let mut named = IgnoreRules::start(git)?.name(&asked)?.into_iter();
    let answers = can_tell.iter().map(|can_tell| {
        !can_tell
            || named
                .next()
                .expect("there is an answer for each path asked of")
    });
    Ok(answers.collect())
}

/// One git that answers for any number of paths, one batch after the other.
pub(crate) struct IgnoreRules {
    git: Child,
    paths: BufWriter<ChildStdin>,
    answers: BufReader<ChildStdout>,
}

impl IgnoreRules {
    pub(crate) fn start(git: &WorkspaceGit) -> Result<IgnoreRules, CheckpointFailure> {
        let mut git = git
            .listing_command()
            .and_then(|mut command| {
                command
                    .args(["check-ignore", "--no-index", "--stdin", "-z"])
                    // With both, git answers for each path, so nothing is waited for in vain.
                    .args(["--verbose", "--non-matching"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    // It warns of each ignore file it cannot read, and nobody reads that here.
                    .stderr(Stdio::null())
                    .spawn()
            })
            .map_err(|error| cannot_ask(&error))?;
        let piped = "git was started with its input and output on pipes";
        let paths = BufWriter::new(git.stdin.take().expect(piped));
        let answers = BufReader::new(git.stdout.take().expect(piped));
        Ok(IgnoreRules {
            git,
            paths,
            answers,
        })
    }

    /// Whether a rule names each of `paths`, or a folder it lies in. No path may lie behind a
    /// link, at which git gives up.
    pub(crate) fn name(&mut self, paths: &[WorkspacePath]) -> Result<Vec<bool>, CheckpointFailure> {
        let IgnoreRules {
            paths: input,
            answers,
            ..
        } = self;
        // Git answers while it reads, so both pipes are kept moving at once.
        let (sent, named) = thread::scope(|scope| {
            let sending = scope.spawn(|| send(input, paths));
            let named: io::Result<Vec<bool>> = paths.iter().map(|_| next_answer(answers)).collect();
            let sent = sending
                .join()
                .expect("sending returns its failure and never panics");
            (sent, named)
        });
        named
            .and_then(|named| sent.map(|()| named))
            .map_err(|error| cannot_ask(&error))
    }
}

impl Drop for IgnoreRules {
    fn drop(&mut self) {
        // Both fail only for a git that has ended already.
        let _ = self.git.kill();
        let _ = self.git.wait();
    }
}

fn send(input: &mut BufWriter<ChildStdin>, paths: &[WorkspacePath]) -> io::Result<()> {
    for path in paths {
        // The dot keeps a name that starts with a colon from being read as a pattern.
        input.write_all(b"./")?;
        input.write_all(path.as_path().as_os_str().as_bytes())?;
        input.write_all(b"\0")?;
    }
    input.flush()
}

/// Reads what git says of one path.
fn next_answer(answers: &mut BufReader<ChildStdout>) -> io::Result<bool> {
    let mut rule = Vec::new();
    for part in 0..PARTS {
        let mut bytes = Vec::new();
        answers.read_until(0, &mut bytes)?;
        if bytes.pop() != Some(0) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if part == 2 {
            rule = bytes;
        }
    }
    // The last rule that fits a path decides, and one that starts with `!` takes it back in.
    Ok(!rule.is_empty() && !rule.starts_with(b"!"))
}

fn cannot_ask(error: &io::Error) -> CheckpointFailure {
    failure(&format!("reading the ignore rules failed: {error}"))
}
