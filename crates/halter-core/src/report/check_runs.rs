//! The runs of the user's check, and whether they still say how the work stands.

use std::collections::BTreeSet;

use crate::command_walk::walk_command;
use crate::event::{Entry, Guard, Line, ToolStatus};
use crate::helper_run::HelperRole;
use crate::receipt::RewindKind;
use crate::tool_call::{Checked, check};
use crate::user_check::check_now;
use crate::wrapper_command::program_name;

/// Programs that run a project's own files by rules of their own, so nobody can tell from the
/// command which files those are.
const RUNNERS: [&str; 40] = [
    "ant",
    "bazel",
    "bun",
    "bundle",
    "cargo",
    "cmake",
    "composer",
    "ctest",
    "dart",
    "deno",
    "docker",
    "dotnet",
    "flutter",
    "go",
    "gradle",
    "gradlew",
    "hatch",
    "jest",
    "just",
    "make",
    "meson",
    "mix",
    "mvn",
    "mvnw",
    "ninja",
    "nox",
    "npm",
    "npx",
    "nx",
    "pnpm",
    "poetry",
    "pre-commit",
    "pytest",
    "rake",
    "sbt",
    "swift",
    "task",
    "tox",
    "uv",
    "yarn",
];

/// The user's check in a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedCheck {
    /// The command that is the check now, or none when it is off.
    pub command: Option<String>,
    /// Every run, oldest first.
    pub runs: Vec<ReportedRun>,
    /// Whether a file changed after the last run that ended, or none when no run did.
    pub since_last_run: Option<SinceLastRun>,
    /// The files that the command names and the session changed, so it may no longer check what the
    /// user meant it to.
    pub names_changed: Vec<String>,
    /// The programs in the command, such as `make`, that can run files that Halter doesn't know of.
    pub runners: Vec<String>,
}

/// One run of the check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedRun {
    /// The line that starts it.
    pub seq: u64,
    /// The command.
    pub command: String,
    /// How it ended, or none when nothing says so, as when Halter died with it.
    pub status: Option<ToolStatus>,
    /// The exit code, or none when it did not run to its end.
    pub exit_code: Option<i32>,
    /// How long it ran, or none when that isn't known.
    pub duration_ms: Option<u64>,
    /// What it ran on.
    pub at: CheckRunAt,
}

/// What a run of the check ran on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckRunAt {
    /// The project as it was before the model was first called.
    BeforeAnyWork,
    /// The project as it was when the user named the check in a session that had already worked.
    WhenSet,
    /// Work that the model called done. It failed and its output went back to the model.
    SentBack,
    /// Work that the model called done. Nothing went back to the model.
    FinishedWork,
}

/// Whether a file of the workspace changed after the last run of the check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SinceLastRun {
    /// None did, as far as the snapshots cover the workspace.
    NothingChanged,
    /// One did.
    Changed,
    /// Something ran that may have changed one, and no snapshot tells.
    NotKnown,
}

/// The check in the session of `lines`, or none when there never was one. `changed` are the files
/// that the session changed, by their paths in `workspace`.
pub(super) fn reported_check(
    lines: &[Line],
    changed: &[String],
    workspace: &str,
) -> Option<ReportedCheck> {
    let command = check_now(lines);
    let runs = runs(lines);
    if command.is_none() && runs.is_empty() {
        return None;
    }
    let (named, runners) = command.map_or_else(Default::default, |command| {
        files_and_runners(command, workspace)
    });
    let is_named = |file: &&String| named.iter().any(|name| name.names(file));
    Some(ReportedCheck {
        command: command.map(str::to_owned),
        runs,
        since_last_run: since_last_run(lines),
        names_changed: changed.iter().filter(is_named).cloned().collect(),
        runners,
    })
}

fn runs(lines: &[Line]) -> Vec<ReportedRun> {
    let mut runs: Vec<ReportedRun> = Vec::new();
    let mut has_worked = false;
    let mut has_replied = false;
    for line in lines {
        match &line.entry {
            Entry::PromptStarted { .. } => has_replied = false,
            Entry::TurnStarted { .. } => has_worked = true,
            Entry::AssistantMessage { .. } => has_replied = true,
            Entry::CheckStarted { command, .. } => {
                runs.push(ReportedRun {
                    seq: line.seq,
                    command: command.clone(),
                    status: None,
                    exit_code: None,
                    duration_ms: None,
                    at: if !has_worked {
                        CheckRunAt::BeforeAnyWork
                    } else if has_replied {
                        CheckRunAt::FinishedWork
                    } else {
                        CheckRunAt::WhenSet
                    },
                });
            }
            Entry::CheckFinished {
                status,
                exit_code,
                duration_ms,
                ..
            } => {
                if let Some(run) = runs.last_mut() {
                    run.status = Some(*status);
                    run.exit_code = *exit_code;
                    run.duration_ms = *duration_ms;
                }
            }
            Entry::GuardMessage {
                guard: guard @ (Guard::Check | Guard::CheckSet),
                ..
            } => {
                let run = runs.last_mut().filter(|run| run.status.is_some());
                if let Some(run) = run
                    && run.at != CheckRunAt::BeforeAnyWork
                {
                    run.at = if *guard == Guard::Check {
                        CheckRunAt::SentBack
                    } else {
                        CheckRunAt::WhenSet
                    };
                }
            }
            _ => {}
        }
    }
    runs
}

/// Whether a file changed after the last run of the check that ended in `lines`. A snapshot that is
/// the same as the one after that run says that whatever ran between them left no change.
fn since_last_run(lines: &[Line]) -> Option<SinceLastRun> {
    let ended = lines
        .iter()
        .rposition(|line| matches!(line.entry, Entry::CheckFinished { .. }))?;
    let Entry::CheckFinished {
        workspace_after, ..
    } = &lines[ended].entry
    else {
        return None;
    };
    let mut since = Since {
        checked: workspace_after.as_deref(),
        now: SinceLastRun::NothingChanged,
        has_unseen_edit: false,
        in_a_rewind: false,
        jobs: jobs_running_after(&lines[..=ended]),
    };
    let mut edit = None;
    for line in &lines[ended..] {
        match &line.entry {
            Entry::ToolCallStarted {
                name,
                input,
                workspace_before,
                cannot_write_workspace,
                ..
            } => {
                since.take_in(workspace_before.as_deref(), None);
                let is_edit = matches!(check(name, input), Checked::Edit { .. });
                edit = is_edit.then_some(workspace_before.as_deref());
                if !cannot_write_workspace {
                    since.something_runs();
                }
            }
            Entry::ToolCallFinished {
                status,
                workspace_after,
                ..
            } => {
                let after = workspace_after.as_deref();
                let edited = edit.take().filter(|_| *status == ToolStatus::Completed);
                // A snapshot leaves out what lies outside the workspace and what it ignores.
                since.has_unseen_edit |= edited.is_some_and(|before| before == after);
                since.take_in(after, None);
            }
            // Halter died with this run of the check, so no line says what it left.
            Entry::CheckStarted {
                workspace_before, ..
            }
            | Entry::HelperStarted {
                role: HelperRole::Inspector,
                workspace_before,
                ..
            } => {
                since.take_in(workspace_before.as_deref(), None);
                since.something_runs();
            }
            Entry::Inspected {
                workspace_after, ..
            } => since.take_in(workspace_after.as_deref(), None),
            Entry::JobStarted {
                job,
                workspace_before,
                ..
            } => {
                since.take_in(workspace_before.as_deref(), None);
                since.jobs.insert(*job);
            }
            Entry::JobEnded {
                job,
                workspace_after,
                ..
            } => {
                since.jobs.remove(job);
                since.something_runs();
                since.take_in(workspace_after.as_deref(), None);
            }
            Entry::RewindStarted {
                kind: RewindKind::Files | RewindKind::FilesAndConversation,
                workspace_before,
                ..
            } => {
                since.take_in(workspace_before.as_deref(), None);
                since.in_a_rewind = true;
            }
            Entry::Rewound {
                receipt,
                workspace_after,
                ..
            } => {
                since.in_a_rewind = false;
                let restored = !receipt.restored.is_empty();
                let otherwise = restored.then_some(SinceLastRun::Changed);
                since.take_in(workspace_after.as_deref(), otherwise);
            }
            _ => {}
        }
    }
    Some(since.now())
}

/// The numbers of the background jobs that started in `lines` and have no end there.
fn jobs_running_after(lines: &[Line]) -> BTreeSet<u32> {
    let mut running = BTreeSet::new();
    for line in lines {
        match line.entry {
            Entry::JobStarted { job, .. } => {
                running.insert(job);
            }
            Entry::JobEnded { job, .. } => {
                running.remove(&job);
            }
            _ => {}
        }
    }
    running
}

/// What is known so far of the workspace since the last run of the check.
struct Since<'a> {
    /// The snapshot after that run.
    checked: Option<&'a str>,
    now: SinceLastRun,
    /// Whether an edit changed a file that the snapshots don't cover.
    has_unseen_edit: bool,
    /// Whether a rewind of files began that has no end yet.
    in_a_rewind: bool,
    /// The background jobs that run, which can change a file at any time.
    jobs: BTreeSet<u32>,
}

impl Since<'_> {
    /// Goes by `snapshot`, or without one, or one to compare it with, by `otherwise` when that says
    /// something.
    fn take_in(&mut self, snapshot: Option<&str>, otherwise: Option<SinceLastRun>) {
        match (self.checked, snapshot) {
            (Some(checked), Some(snapshot)) if checked == snapshot => {
                self.now = SinceLastRun::NothingChanged;
            }
            (Some(_), Some(_)) => self.now = SinceLastRun::Changed,
            (None, _) | (_, None) => self.now = otherwise.unwrap_or(self.now),
        }
    }

    /// Something starts that can change files. Until a snapshot is taken nobody can tell whether it
    /// did.
    fn something_runs(&mut self) {
        if self.now == SinceLastRun::NothingChanged {
            self.now = SinceLastRun::NotKnown;
        }
    }

    fn now(&self) -> SinceLastRun {
        let may_change = self.in_a_rewind || !self.jobs.is_empty();
        match self.now {
            _ if self.has_unseen_edit => SinceLastRun::Changed,
            SinceLastRun::NothingChanged if may_change => SinceLastRun::NotKnown,
            now => now,
        }
    }
}

/// A word of the check's command that can be a file's path.
struct NamedFile {
    path: String,
    /// Whether the command changes its folder, so that the path can start in any.
    from_any_folder: bool,
}

impl NamedFile {
    /// Whether it names `file`, a path in the workspace.
    fn names(&self, file: &str) -> bool {
        let below = || {
            file.strip_suffix(&self.path)
                .is_some_and(|folder| folder.ends_with('/'))
        };
        self.path == file || (self.from_any_folder && below())
    }
}

/// `path` with no `.` or `..` in it that can be resolved. With `from_any_folder` those at its start
/// go too, since any folder may lie above it.
fn without_dots(path: &str, from_any_folder: bool) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "." => {}
            ".." if parts.last().is_some_and(|last| !matches!(*last, "" | "..")) => {
                parts.pop();
            }
            ".." if from_any_folder && parts.is_empty() => {}
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// The words of `command` that can name a file, and the programs in it that run files of their own
/// choice.
fn files_and_runners(command: &str, workspace: &str) -> (Vec<NamedFile>, Vec<String>) {
    let walk = walk_command(command);
    let mut runners: Vec<String> = Vec::new();
    let mut words: Vec<&String> = Vec::new();
    let mut from_any_folder = false;
    for call in &walk.calls {
        let wrapped = call.wrapped.iter().flatten();
        words.extend(wrapped.chain(&call.words).flatten());
        let mut started = call.words.iter().map(|word| word.as_deref().unwrap_or(""));
        let program = program_name(started.next().unwrap_or(""));
        let program = match started.next() {
            Some("-m") if program.starts_with("python") => started.next().unwrap_or(""),
            _ => program,
        };
        from_any_folder |= matches!(program, "cd" | "pushd");
        if RUNNERS.contains(&program) && !runners.iter().any(|runner| runner == program) {
            runners.push(program.to_owned());
        }
    }
    let files = words.into_iter().map(|word| {
        let inside = word
            .strip_prefix(workspace)
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or(word);
        NamedFile {
            path: without_dots(inside, from_any_folder),
            from_any_folder,
        }
    });
    (files.collect(), runners)
}
