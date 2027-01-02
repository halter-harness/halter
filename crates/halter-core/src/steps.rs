//! The steps of a prompt, each with what the record says of how it went.

use std::collections::{BTreeMap, HashMap};

use crate::bare_command::bare_command;
use crate::check_command::as_run;
use crate::checkpoint_store::difference::SnapshotPair;
use crate::command_label::command_label;
use crate::command_result::{CommandResult, CommandVerdict, only_found_nothing};
use crate::command_walk::walk_command;
use crate::event::{Entry, Line, ToolStatus};
use crate::job_ending::JobEnding;
use crate::job_result::job_output;
use crate::looked_at::{LookedAt, looked_at};
use crate::page_store::PAGES_VARIABLE;
use crate::run_outside::command_outside;
use crate::tool_call::{Checked, check};
use crate::work_check::{WorkCheck, WorkChecks, work_checks, work_checks_with_pipefail};
use crate::wrapper_command::program_name;

/// One step of the work on a prompt: a tool call, or a run of the user's check. A command that runs in
/// the background is the step that starts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The line it begins with: the one that starts it, or the one with its result when it never
    /// started.
    pub seq: u64,
    /// The line with its result, or none while it runs. A command in the background can go on after
    /// that.
    pub ended: Option<u64>,
    /// The command it ran, as it was given, or none when it ran none.
    pub command: Option<String>,
    /// How that went, or none when it did not run to its end.
    pub result: Option<CommandResult>,
    /// What its command looks at, or none when it can do more than show something.
    pub looked_at: Option<LookedAt>,
    pub(crate) kind: StepKind,
    pub(crate) outcome: Outcome,
    /// The path that it gave the edit tool, while that runs and once it wrote the file.
    pub(crate) edited: Option<String>,
    pub(crate) around: Around,
    /// Whether `git stash` had put work away while it ran, so that it says nothing of the work.
    pub(crate) work_was_away: bool,
    /// Whether it was stopped part way, so that nobody knows how far it came.
    pub(crate) was_cut_off: bool,
    /// Whether its command or the path of its edit names the folder for pages.
    names_the_pages: bool,
    /// The line with the end of its command when that ran in the background.
    pub(crate) job_ended: Option<u64>,
}

/// What a step does for the work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepKind {
    /// It tries out what was done so far with these programs. The user's check can have none that is
    /// known.
    Checks(WorkChecks),
    /// It waits for a background job or stops one.
    AboutAJob,
    /// It can only write one file with the edit tool.
    Edits,
    /// Anything else.
    Works,
}

/// What a step's command proves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// It worked, or it only showed something.
    Passed,
    /// It failed or ran out of time.
    Failed,
    /// Nothing: there is no command, it was stopped, it still runs or a pipe hid how it went.
    NotKnown,
}

/// The snapshots of the workspace around a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Around {
    /// There are none, since it can't change the workspace.
    NotNeeded,
    /// It still runs, and this one was taken before it, if any was.
    Before(Option<String>),
    /// Both were taken.
    Both(SnapshotPair),
    /// One of them is missing, so nobody can tell what the step changed.
    Missing,
}

/// The steps of one prompt, read from the lines of the branch that the session is on, as they grow.
///
/// They are the same whether the lines are read at once or one by one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steps {
    done: Vec<Step>,
    workspace: String,
    /// How many lines have been read.
    read: usize,
    /// Whether a later prompt has begun.
    is_over: bool,
    /// The calls that run, by their ids, each with the place of its step.
    open: HashMap<String, usize>,
    /// The background jobs of this prompt, by their numbers.
    jobs: BTreeMap<u32, Job>,
    /// The place of the run of the user's check that has not ended, and whether it has `pipefail`.
    open_check: Option<(usize, bool)>,
    /// Whether `git stash` has put the work away and not brought it back.
    work_is_away: bool,
}

/// A background job.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Job {
    /// The place of the step that started it.
    step: usize,
    /// The exit code that it ended with, once it has.
    exit_code: Option<i32>,
}

impl Steps {
    /// The steps of the prompt whose first line is the one at `prompt_started` in `path`, which is the
    /// [`active_path`](crate::active_path::active_path) of the record so far.
    #[must_use]
    pub fn of_prompt(path: &[&Line], prompt_started: usize) -> Steps {
        let workspace = path.first().map_or("", |line| match &line.entry {
            Entry::SessionStarted(manifest) => manifest.workspace.as_str(),
            _ => "",
        });
        let mut steps = Steps {
            done: Vec::new(),
            workspace: workspace.to_owned(),
            read: prompt_started + 1,
            is_over: false,
            open: HashMap::new(),
            jobs: BTreeMap::new(),
            open_check: None,
            work_is_away: false,
        };
        steps.read_on(path);
        steps
    }

    /// Reads the lines that `path` has gained since it was last read. Those of a later prompt add no
    /// step, and only the end of a background job of this one still changes something. After a rewind
    /// the path is another one, and its steps are to be read anew.
    pub fn read_on(&mut self, path: &[&Line]) {
        while let Some(line) = path.get(self.read) {
            self.read += 1;
            self.take(line, &path[..self.read]);
        }
    }

    /// The steps, in the order they began.
    #[must_use]
    pub fn all(&self) -> &[Step] {
        &self.done
    }

    /// The command of `step` as short as a person still knows it by, or none when it ran none.
    #[must_use]
    pub fn label_of(&self, step: &Step) -> Option<String> {
        let command = step.command.as_deref()?;
        Some(command_label(command, &self.workspace))
    }

    /// The folder that the commands run in, or an empty text when the record does not name it.
    pub(crate) fn workspace(&self) -> &str {
        &self.workspace
    }

    /// What `step` ran, by which another run of the same command is known.
    pub(crate) fn ran<'a>(&self, step: &'a Step) -> Option<&'a str> {
        let command = step.command.as_deref()?;
        Some(bare_command(command, &self.workspace))
    }

    /// Whether `step` only put the work away with `git stash` or brought it back, which changes files and
    /// leaves the work as it was.
    pub(crate) fn only_moved_the_work(&self, step: &Step) -> bool {
        let moves = |command: &String| !stashes(command, &self.workspace).is_empty();
        step.work_was_away && step.command.as_ref().is_some_and(moves)
    }

    fn take(&mut self, line: &Line, so_far: &[&Line]) {
        if let Entry::ToolCallFinished { output, .. } = &line.entry {
            self.read_what_a_job_printed(output, so_far);
        }
        match &line.entry {
            Entry::PromptStarted { .. } => self.is_over = true,
            Entry::JobEnded { job, ending, .. } => self.job_ended(*job, ending, line.seq, so_far),
            _ if self.is_over => {}
            Entry::ToolCallStarted {
                call_id,
                name,
                input,
                workspace_before,
                cannot_write_workspace,
                ..
            } => {
                let called = called(line.seq, name, input, &self.workspace);
                let puts_away = called.command.as_deref();
                let puts_away = puts_away.is_some_and(|it| puts_work_away(it, &self.workspace));
                self.open.insert(call_id.clone(), self.done.len());
                self.done.push(Step {
                    work_was_away: self.work_is_away || puts_away,
                    around: if *cannot_write_workspace {
                        Around::NotNeeded
                    } else {
                        Around::Before(workspace_before.clone())
                    },
                    ..called
                });
            }
            Entry::ToolCallFinished {
                call_id,
                status,
                exit_code,
                output,
                workspace_after,
                closed_late,
                ..
            } => {
                let at = self.open.remove(call_id).unwrap_or_else(|| {
                    self.done.push(Step::new(line.seq, StepKind::Works));
                    self.done.len() - 1
                });
                let starts_a_job = self.jobs.values().any(|job| job.step == at);
                let step = &mut self.done[at];
                step.ended = Some(line.seq);
                // What a later process found can be the doing of anyone meanwhile.
                let after = workspace_after.as_deref().filter(|_| !closed_late);
                step.around.end(after);
                step.ended_with(*status);
                // The end of a job is a line of its own.
                if !starts_a_job {
                    step.command_ended(*status, *exit_code, output);
                    self.note_the_stash(at, output);
                }
            }
            Entry::CheckStarted {
                command,
                pipefail,
                workspace_before,
            } => {
                self.open_check = Some((self.done.len(), *pipefail));
                let bare = bare_command(command, &self.workspace);
                let checks = if *pipefail {
                    work_checks_with_pipefail(bare)
                } else {
                    work_checks(bare)
                };
                let around = Around::Before(workspace_before.clone());
                self.check_started(line.seq, command, checks, around);
            }
            Entry::CheckFinished {
                status,
                exit_code,
                output,
                workspace_after,
                ..
            } => {
                if let Some((at, pipefail)) = self.open_check.take() {
                    let step = &mut self.done[at];
                    step.ended = Some(line.seq);
                    step.around.end(workspace_after.as_deref());
                    step.check_ended(*status, *exit_code, output, pipefail);
                }
            }
            // Halter died while the check ran, and nothing else ends that run.
            Entry::SessionResumed { .. } => {
                if let Some((at, _)) = self.open_check.take() {
                    self.done[at].ended = Some(line.seq);
                    self.done[at].around.end(None);
                }
            }
            Entry::JobStarted {
                job,
                call_id,
                command,
                ..
            } => {
                if let Some(&at) = self.open.get(call_id) {
                    self.job_started(*job, at, command);
                }
            }
            _ => {}
        }
    }

    /// Notes that the user's check `command`, which holds `checks`, started in the line `seq`.
    fn check_started(&mut self, seq: u64, command: &str, checks: WorkChecks, around: Around) {
        self.done.push(Step {
            command: Some(command.to_owned()),
            around,
            work_was_away: self.work_is_away || puts_work_away(command, &self.workspace),
            ..Step::new(seq, StepKind::Checks(checks))
        });
    }

    /// Notes that the step at `at` started the job with the number `job`, which runs `command`.
    fn job_started(&mut self, job: u32, at: usize, command: &str) {
        let started = Job {
            step: at,
            exit_code: None,
        };
        self.jobs.insert(job, started);
        let step = &mut self.done[at];
        step.kind = kind_of(bare_command(command, &self.workspace));
        step.command = Some(command.to_owned());
        step.work_was_away |= puts_work_away(command, &self.workspace);
    }

    /// Notes how the job with the number `job` ended in the line `seq`, when a step of this prompt
    /// started it.
    fn job_ended(&mut self, job: u32, ending: &JobEnding, seq: u64, so_far: &[&Line]) {
        let Some(ended) = self.jobs.get_mut(&job) else {
            return;
        };
        let step = &mut self.done[ended.step];
        step.job_ended = Some(seq);
        if let JobEnding::Exited {
            exit_code: Some(exit_code),
            ..
        } = ending
        {
            ended.exit_code = Some(*exit_code);
            step.job_exited(*exit_code, job_output(so_far.iter().copied(), job));
        } else {
            step.outcome = without_an_exit_code(ending);
        }
    }

    /// Judges a job that has ended again when `output`, the newest result in `so_far`, shows more of
    /// what it printed. The call that waits for a job ends after the job does.
    fn read_what_a_job_printed(&mut self, output: &str, so_far: &[&Line]) {
        let number = output.strip_prefix("Job ").and_then(|rest| {
            let (number, _) = rest.split_once(" (")?;
            number.parse::<u32>().ok()
        });
        let Some((number, job)) = number.and_then(|number| self.jobs.get_key_value(&number)) else {
            return;
        };
        if let Some(exit_code) = job.exit_code {
            self.done[job.step].job_exited(exit_code, job_output(so_far.iter().copied(), *number));
        }
    }

    /// Notes where the work is after the step at `at`, which printed `output`.
    fn note_the_stash(&mut self, at: usize, output: &str) {
        let step = &mut self.done[at];
        let moves = step.command.as_deref();
        let moves = moves.map_or_default(|command| stashes(command, &self.workspace));
        let Some(&puts_away) = moves.last() else {
            return;
        };
        let says = |start: &str| output.lines().any(|line| line.starts_with(start));
        let ended_well = step.result.is_some_and(|result| result.exit_code == 0);
        // What stands after it in the command can have failed, so git's own words count too.
        if says("Saved working directory") || (ended_well && !says("No local changes to save")) {
            self.work_is_away = puts_away;
        } else if !puts_away && says("Dropped ") {
            self.work_is_away = false;
        } else if puts_away {
            step.work_was_away = self.work_is_away;
        }
    }
}

/// The step that the line `seq` starts with a call of the tool `name`.
fn called(seq: u64, name: &str, input: &serde_json::Value, workspace: &str) -> Step {
    if let Some(command) = command_outside(name, input) {
        return of_command(seq, &command, workspace);
    }
    match check(name, input) {
        Checked::Shell { command, .. } => of_command(seq, &command, workspace),
        Checked::Edit { edit, .. } => Step {
            names_the_pages: edit.path.contains(PAGES_VARIABLE),
            edited: Some(edit.path),
            ..Step::new(seq, StepKind::Edits)
        },
        Checked::Job { .. } => Step::new(seq, StepKind::AboutAJob),
        Checked::Other { .. } | Checked::Rejected(_) => Step::new(seq, StepKind::Works),
    }
}

/// The step that the line `seq` starts with a run of `command`.
fn of_command(seq: u64, command: &str, workspace: &str) -> Step {
    let bare = bare_command(command, workspace);
    Step {
        looked_at: looked_at(bare, workspace),
        names_the_pages: command.contains(PAGES_VARIABLE),
        command: Some(command.to_owned()),
        ..Step::new(seq, kind_of(bare))
    }
}

fn kind_of(command: &str) -> StepKind {
    let checks = work_checks(command);
    if checks.all.is_empty() {
        StepKind::Works
    } else {
        StepKind::Checks(checks)
    }
}

fn puts_work_away(command: &str, workspace: &str) -> bool {
    stashes(command, workspace).contains(&true)
}

/// Each time `command` puts work away with `git stash`, as true, or leaves none of it away, as false.
/// What it does with `git -C` in another folder than `workspace` does not count.
fn stashes(command: &str, workspace: &str) -> Vec<bool> {
    if !command.contains("stash") {
        return Vec::new();
    }
    let calls = walk_command(command).calls;
    let stashes = calls.iter().filter_map(|call| {
        let mut words = call.words.iter().map(|word| word.as_deref().unwrap_or(""));
        if words.next().map(program_name) != Some("git") {
            return None;
        }
        let mut verb = words.next()?;
        while verb.starts_with('-') {
            let value = ["-C", "-c"].contains(&verb).then(|| words.next());
            if verb == "-C" && ![Some("."), Some(workspace)].contains(&value?) {
                return None;
            }
            verb = words.next()?;
        }
        if verb != "stash" {
            return None;
        }
        match words.next() {
            Some("apply" | "branch" | "clear" | "pop") => Some(false),
            // An older entry is not the work that was put away last.
            Some("drop") => words
                .all(|word| word.starts_with('-') || ["0", "stash@{0}"].contains(&word))
                .then_some(false),
            Some("create" | "list" | "show" | "store") => None,
            Some(_) | None => Some(true),
        }
    });
    stashes.collect()
}

impl Step {
    fn new(seq: u64, kind: StepKind) -> Step {
        Step {
            seq,
            ended: None,
            command: None,
            result: None,
            looked_at: None,
            kind,
            outcome: Outcome::NotKnown,
            edited: None,
            around: Around::NotNeeded,
            work_was_away: false,
            was_cut_off: false,
            names_the_pages: false,
            job_ended: None,
        }
    }

    /// Whether its command has done nothing but show or search what the project holds, without a failure,
    /// as far as its words and the snapshots around it tell. A search that found nothing counts.
    #[must_use]
    pub fn only_looked(&self) -> bool {
        let looked_at = self.looked_at.as_ref();
        self.ended.is_some()
            && self.outcome == Outcome::Passed
            && !self.changed_a_file()
            && looked_at.is_some_and(|looked_at| !looked_at.is_elsewhere && !looked_at.may_do_more)
    }

    /// Whether its command works on the project, as far as its words tell: it does not only look at
    /// something, and tries nothing out. Of the edits only those count that were cut off, since the
    /// others say themselves what they changed.
    #[must_use]
    pub fn may_change_files(&self) -> bool {
        match self.kind {
            StepKind::Edits => self.was_cut_off,
            StepKind::Works => self.command.is_some() && self.looked_at.is_none(),
            StepKind::Checks(_) | StepKind::AboutAJob => false,
        }
    }

    /// Whether it changed a file, or was cut off and nobody can tell. What checks leave behind does not
    /// count.
    pub(crate) fn changed_a_file(&self) -> bool {
        let made_its_edit = self.ended.is_some() && self.edited.is_some();
        match (&self.kind, &self.around) {
            (StepKind::Edits | StepKind::Works, Around::Both(around)) => {
                made_its_edit || around.before != around.after
            }
            (StepKind::Edits | StepKind::Works, Around::Missing) => {
                made_its_edit || (self.was_cut_off && self.looked_at.is_none())
            }
            (StepKind::Edits | StepKind::Works, Around::NotNeeded | Around::Before(_)) => {
                made_its_edit
            }
            (StepKind::Checks(_) | StepKind::AboutAJob, _) => false,
        }
    }

    /// Whether it wrote a page or what goes into one, and nothing in the project as far as anyone can tell.
    pub(crate) fn only_made_a_page(&self) -> bool {
        let changed_the_project = match &self.around {
            Around::Both(around) => around.before != around.after,
            Around::Missing | Around::NotNeeded | Around::Before(_) => false,
        };
        self.names_the_pages
            && match self.kind {
                StepKind::Edits => true,
                StepKind::Works => !changed_the_project,
                StepKind::Checks(_) | StepKind::AboutAJob => false,
            }
    }

    /// Whether it is a search that found nothing, which ends with the exit code of a failure.
    pub(crate) fn found_nothing(&self) -> bool {
        let verdict = self.result.map(|result| result.verdict);
        self.outcome == Outcome::Passed && verdict == Some(CommandVerdict::Failed)
    }

    /// The programs in it that try out the work.
    pub(crate) fn checks(&self) -> &[WorkCheck] {
        match &self.kind {
            StepKind::Checks(checks) => &checks.all,
            StepKind::AboutAJob | StepKind::Edits | StepKind::Works => &[],
        }
    }

    /// Whether its command failed since one of its checks did, and not something else in it.
    pub(crate) fn a_check_failed(&self) -> bool {
        let others_decide = match &self.kind {
            StepKind::Checks(checks) => checks.others_decide,
            StepKind::AboutAJob | StepKind::Edits | StepKind::Works => return false,
        };
        // Where the tests decide, what stands before them worked, and what stands after them did not
        // run.
        let tests_decide = || {
            let mut checks = self.checks().iter();
            self.result.is_some_and(|result| {
                result.tests.is_some_and(|tests| tests.is_failure())
                    && (result.exit_code == 0 || checks.any(|it| it.is_test_program && it.decides))
            })
        };
        self.outcome == Outcome::Failed && (!others_decide || tests_decide())
    }

    /// Whether its command proves that `check`, one of its own, passed.
    pub(crate) fn proves(&self, check: &WorkCheck) -> bool {
        // The counts of two test programs do not say whose they are.
        let is_counted = || {
            let test_programs = self.checks().iter().filter(|check| check.is_test_program);
            check.is_test_program && self.passed_tests() && test_programs.count() == 1
        };
        self.outcome == Outcome::Passed && (check.decides || is_counted())
    }

    /// Whether it tells how tests went: it runs a test program, or it printed how many tests passed or
    /// failed.
    pub(crate) fn is_test_run(&self) -> bool {
        self.checks().iter().any(|check| check.is_test_program)
            || self.result.is_some_and(|result| result.tests.is_some())
    }

    /// Whether how its command went was known before the line `seq`.
    pub(crate) fn has_ended_before(&self, seq: u64) -> bool {
        let has_ended = self.result.is_some() || self.outcome == Outcome::Failed;
        has_ended && self.job_ended.or(self.ended).is_some_and(|end| end < seq)
    }

    /// Whether it proves that tests passed.
    pub(crate) fn passed_tests(&self) -> bool {
        self.outcome == Outcome::Passed && self.result.is_some_and(|result| result.tests.is_some())
    }

    /// Notes whether its call came to its end.
    fn ended_with(&mut self, status: ToolStatus) {
        self.was_cut_off = matches!(status, ToolStatus::Cancelled | ToolStatus::Unknown);
        if status != ToolStatus::Completed {
            self.edited = None;
        }
    }

    /// Notes how the step's command went, if it has one.
    fn command_ended(&mut self, status: ToolStatus, exit_code: Option<i32>, output: &str) {
        self.check_ended(status, exit_code, output, false);
        self.result_of_a_search(output);
    }

    /// Notes how the user's check went. A search in it that finds nothing fails it, as the user
    /// asked for what it looks for. `pipefail` says whether its command ran with that.
    fn check_ended(
        &mut self,
        status: ToolStatus,
        exit_code: Option<i32>,
        output: &str,
        pipefail: bool,
    ) {
        let Some(command) = &self.command else {
            return;
        };
        self.outcome = match status {
            ToolStatus::Completed => {
                let ran = as_run(command, pipefail);
                let result = |exit_code| CommandResult::new(&ran, exit_code, output);
                self.result = exit_code.map(result);
                // Without an exit code a signal ended it.
                self.result.map_or(Outcome::Failed, proven)
            }
            ToolStatus::Failed | ToolStatus::TimedOut => Outcome::Failed,
            ToolStatus::Cancelled
            | ToolStatus::NotRun
            | ToolStatus::Rejected
            | ToolStatus::Unknown
            | ToolStatus::RefusedByBoundary => Outcome::NotKnown,
        };
    }

    /// Notes that the background job that the step started ended with `exit_code`. `output` is its
    /// command with what is known to be printed.
    fn job_exited(&mut self, exit_code: i32, output: Option<(&str, String)>) {
        if let Some((command, printed)) = output {
            let result = CommandResult::new(command, exit_code, &printed);
            self.result = Some(result);
            self.outcome = proven(result);
            self.result_of_a_search(&printed);
        }
    }

    /// Counts a search that found nothing as one that worked.
    fn result_of_a_search(&mut self, output: &str) {
        let (Some(command), Some(result)) = (&self.command, self.result) else {
            return;
        };
        if only_found_nothing(command, result.exit_code, output) {
            self.outcome = Outcome::Passed;
        }
    }
}

/// What a job proves that ended without an exit code.
fn without_an_exit_code(ending: &JobEnding) -> Outcome {
    match ending {
        JobEnding::Exited {
            signal: Some(_), ..
        }
        | JobEnding::DiskLimit
        | JobEnding::ClosedFileOpened { .. }
        | JobEnding::PausedJobMoved { .. }
        | JobEnding::FailedToStart { .. } => Outcome::Failed,
        JobEnding::Exited { signal: None, .. }
        | JobEnding::StoppedByModel
        | JobEnding::StoppedByUser
        | JobEnding::SessionClosed
        | JobEnding::Rewound
        | JobEnding::CutOff => Outcome::NotKnown,
    }
}

fn proven(result: CommandResult) -> Outcome {
    match result.verdict {
        CommandVerdict::Passed | CommandVerdict::Ended => Outcome::Passed,
        CommandVerdict::Failed => Outcome::Failed,
        CommandVerdict::NotKnown => Outcome::NotKnown,
    }
}

impl Around {
    /// Notes that the step ended, with the snapshot `after` it, if one was taken.
    fn end(&mut self, after: Option<&str>) {
        if let Around::Before(before) = self {
            let pair = before.take().zip(after);
            *self = pair.map_or(Around::Missing, |(before, after)| {
                Around::Both(SnapshotPair {
                    before,
                    after: after.to_owned(),
                })
            });
        }
    }
}
