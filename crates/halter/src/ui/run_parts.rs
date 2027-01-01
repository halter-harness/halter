//! Keeps the parts of the work on each prompt that the screen shows, with what the record and the
//! snapshots say of each.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use halter_core::attached_files::own_words;
use halter_core::checkpoints::CheckpointFailure;
use halter_core::command_result::CommandResult;
use halter_core::event::{Entry, Line, ToolStatus};
use halter_core::last_command::{LastCommand, last_command};
use halter_core::part_titles::{TitledPart, parts_by_titles};
use halter_core::parts::{
    PartFacts, PartSnapshots, changed_by_command, part_facts, parts_by_checks,
};
use halter_core::rewind::checkbox_file::{
    CheckboxFile, ItemAtTheEnd, ItemsAtTheEnd, NamedFiles, TestsAtTick, Tick, named_files,
    tests_at_tick,
};
use halter_core::rewind::part_changes::{ChangedFile, PartChanges};
use halter_core::steps::{Step, Steps};

use crate::ui::end_block::{
    ResultCommand, ResultFile, ResultItem, ResultItems, ResultLast, ResultList, ResultTick,
    WorkResult,
};
use crate::ui::part_title::{Done, one_row, title_words};
use crate::ui::read_rows::{ShownReads, reads_among};
use crate::ui::settings::StepTitles;
use crate::ui::state::Item;
use crate::ui::step_files::StepFiles;
use crate::ui::theme::marks;

/// The parts of every prompt on the branch that the session is on.
#[derive(Debug, Default)]
pub(crate) struct RunParts {
    prompts: Vec<WorkOnPrompt>,
    /// How many lines of the branch have been read.
    read: usize,
    /// Whether the files of a part, a step or a prompt are being read.
    is_reading: bool,
    /// What is known of the files that commands changed, by the `seq` of their steps.
    changed: BTreeMap<u64, ChangedByStep>,
}

/// What is known of the files that one command changed.
#[derive(Debug)]
enum ChangedByStep {
    /// So many reads of them have failed. After a few they are not read again.
    NotRead { failed: usize },
    /// These, or none when it changed none or nobody can tell.
    Read(Option<Arc<StepFiles>>),
}

/// The steps of one prompt and the parts they make.
#[derive(Debug)]
struct WorkOnPrompt {
    /// The `seq` of the line it starts with.
    prompt: u64,
    /// What the user asked.
    message: String,
    steps: Steps,
    parts: Vec<Part>,
    /// Whether the prompt has ended.
    is_over: bool,
    /// All of its steps as one part, once it has ended.
    whole: Option<Part>,
    list: List,
}

/// What is known of the file with checkboxes that the message of a prompt names.
#[derive(Debug)]
enum List {
    /// So many reads of it have failed.
    NotRead { failed: usize },
    /// This, or none when it names none or nobody can tell.
    Read(Option<CheckboxFile>),
}

/// What the screen shows of the work on all prompts.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ShownWork {
    /// The parts, in the order of their items.
    pub(crate) parts: Vec<ShownPart>,
    /// What came of the work on each prompt that has ended, by the item that says so.
    pub(crate) results: BTreeMap<usize, WorkResult>,
    /// The files that commands changed, by the items of these.
    pub(crate) changed: BTreeMap<usize, FilesOfCommand>,
}

/// The files that one command changed, as far as the screen knows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FilesOfCommand {
    /// It changed some, which are not read yet.
    NotReadYet,
    /// It changed some, which could not be read.
    NotRead,
    /// These.
    Read(Arc<StepFiles>),
}

/// One part of the work.
#[derive(Debug)]
struct Part {
    /// Its places among the steps.
    steps: Range<usize>,
    /// The title that the model wrote, or none when Halter is to name it.
    title: Option<String>,
    facts: PartFacts,
    /// What the files that it changed were last asked for with.
    asked: Option<PartSnapshots>,
    /// How many reads of them have failed in a row.
    failed_reads: usize,
    files: Files,
}

/// How many times the files of a part are read before they count as not known. The store can be slow on
/// a busy machine.
const MOST_READS: usize = 3;

/// What is known of the files that a part changed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Files {
    /// Nobody has looked yet.
    NotRead,
    /// Nobody can tell.
    NotKnown,
    /// These, as the last look at them found.
    Read(PartChanges),
}

/// Which files are to be read: those that the part changed which starts with the line `first_step`,
/// as far as `snapshots` tell.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FilesOfPart {
    first_step: u64,
    /// The snapshots to compare.
    pub(crate) snapshots: PartSnapshots,
}

/// Which files are to be read: those that the command of the step changed which starts with the line
/// `step`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FilesOfStep {
    step: u64,
    /// The snapshots to compare.
    pub(crate) snapshots: PartSnapshots,
}

/// Where to look for the checkboxes of the prompt that starts with the line `prompt`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ListOfPrompt {
    prompt: u64,
    /// The files that can have them.
    pub(crate) files: NamedFiles,
}

/// A part as the screen shows it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShownPart {
    /// Its items: the steps, and what was said before and between them.
    pub(crate) items: Range<usize>,
    /// What it did, in a few words.
    pub(crate) title: String,
    /// How it stands.
    pub(crate) standing: Standing,
    /// The lines that it changed, or none when it changed none that can be counted.
    pub(crate) changes: Option<ShownChanges>,
    /// How its last run of the tests went, or none when none printed a count.
    pub(crate) tests: Option<ShownTests>,
    /// How many steps it has.
    pub(crate) steps: usize,
    /// The items that stay in sight when it is closed.
    pub(crate) in_sight: BTreeSet<usize>,
    /// The rows that commands share which only looked at the project.
    pub(crate) reads: Vec<ShownReads>,
    /// The items whose command failed.
    pub(crate) failures: BTreeMap<usize, ShownFailure>,
}

/// How a part stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// Halter works on it.
    Live,
    /// It is over.
    Over,
    /// It is over, and something in it failed that has not passed.
    NotPassed,
}

/// The lines that a part changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShownChanges {
    /// So many were added and removed.
    Lines { added: usize, removed: usize },
    /// So many and more, since not every file was compared.
    AtLeast { added: usize, removed: usize },
    /// Nobody can tell, since a snapshot is missing.
    NotKnown,
}

/// The last run of the tests in a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShownTests {
    pub(crate) result: CommandResult,
    /// Whether it failed and the same command passed later.
    pub(crate) passed_later: bool,
}

/// What is known of a command that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShownFailure {
    /// How it went. That of a background job is not in the step which started it.
    pub(crate) result: Option<CommandResult>,
    /// What came of it.
    pub(crate) now: FailureNow,
}

/// What came of a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailureNow {
    /// Nothing since has settled it, and the command has failed so many times in a row.
    Stands { times: usize },
    /// The same command passed later.
    PassedLater,
    /// Another command since then shows that it is mended.
    Settled,
}

impl ShownFailure {
    /// Whether something since then shows that what failed works.
    pub(crate) fn is_settled(&self) -> bool {
        match self.now {
            FailureNow::Stands { .. } => false,
            FailureNow::PassedLater | FailureNow::Settled => true,
        }
    }
}

impl RunParts {
    /// Reads the lines that `path`, the branch that the session is on, has gained since the last time,
    /// and parts the work with the titles that `titles` says. After a rewind it is another branch, which
    /// a new `RunParts` is to read.
    pub(crate) fn read_on(&mut self, path: &[&Line], titles: StepTitles) {
        for work in &mut self.prompts {
            work.steps.read_on(path);
        }
        for (at, line) in path.iter().enumerate().skip(self.read) {
            if let Entry::PromptStarted { text, .. } = &line.entry {
                self.prompts.push(WorkOnPrompt {
                    prompt: line.seq,
                    message: own_words(text).to_owned(),
                    steps: Steps::of_prompt(path, at),
                    parts: Vec::new(),
                    is_over: false,
                    whole: None,
                    list: List::NotRead { failed: 0 },
                });
            }
            if let (Entry::PromptEnded { .. }, Some(work)) = (&line.entry, self.prompts.last_mut())
            {
                work.is_over = true;
            }
        }
        self.read = path.len();
        for work in &mut self.prompts {
            work.part_again(path, titles);
        }
    }

    /// The next part whose files are to be read, the newest first, or none while others are being read
    /// and once all are known. The answer goes to `files_read`.
    pub(crate) fn files_to_read(&mut self) -> Option<FilesOfPart> {
        if self.is_reading {
            return None;
        }
        let works = self.prompts.iter_mut().rev();
        let mut parts = works.flat_map(|work| {
            let steps = work.steps.all();
            let parts = work.whole.iter_mut().chain(work.parts.iter_mut().rev());
            parts.map(|part| (steps[part.steps.start].seq, part))
        });
        let asks = parts.find_map(|(first_step, part)| {
            let snapshots = part.facts.snapshots.as_ref()?;
            if snapshots.is_empty() || part.asked.as_ref() == Some(snapshots) {
                return None;
            }
            Some(FilesOfPart {
                first_step,
                snapshots: snapshots.clone(),
            })
        })?;
        // The only part of a prompt and all of its steps ask for the same.
        for part in self.starting_with(asks.first_step) {
            if part.facts.snapshots.as_ref() == Some(&asks.snapshots) {
                part.asked = Some(asks.snapshots.clone());
            }
        }
        self.is_reading = true;
        Some(asks)
    }

    /// Takes in what came of reading the files `of` a part, or none when nobody can tell. After a read
    /// that failed they are asked for again, a few times at most.
    pub(crate) fn files_read(
        &mut self,
        of: &FilesOfPart,
        read: &Result<Option<PartChanges>, CheckpointFailure>,
    ) {
        self.is_reading = false;
        for part in self.starting_with(of.first_step) {
            if part.asked.as_ref() == Some(&of.snapshots) {
                part.files_read(read);
            }
        }
    }

    /// The next command whose files are to be read among those that `shows` says are in sight, the newest
    /// first, or none while others are being read and once all are known. The answer goes to
    /// `step_read`.
    pub(crate) fn step_to_read(&mut self, shows: impl Fn(u64) -> bool) -> Option<FilesOfStep> {
        if self.is_reading {
            return None;
        }
        let asks = self.prompts.iter().rev().find_map(|work| {
            let steps = work.steps.all();
            (0..steps.len()).rev().find_map(|at| {
                let step = steps[at].seq;
                let is_done = match self.changed.get(&step) {
                    Some(ChangedByStep::Read(_)) => true,
                    Some(ChangedByStep::NotRead { failed }) => *failed >= MOST_READS,
                    None => false,
                };
                if is_done || !shows(step) {
                    return None;
                }
                let snapshots = changed_by_command(&work.steps, at)?;
                Some(FilesOfStep { step, snapshots })
            })
        })?;
        self.is_reading = true;
        Some(asks)
    }

    /// Takes in what came of reading the files `of` a step. After a read that failed they are asked for
    /// again, a few times at most.
    pub(crate) fn step_read(
        &mut self,
        of: &FilesOfStep,
        read: Result<Option<StepFiles>, CheckpointFailure>,
    ) {
        self.is_reading = false;
        let failed = match self.changed.get(&of.step) {
            Some(ChangedByStep::NotRead { failed }) => failed + 1,
            Some(ChangedByStep::Read(_)) | None => 1,
        };
        let known = match read {
            Ok(files) => ChangedByStep::Read(files.map(Arc::new)),
            Err(_) => ChangedByStep::NotRead { failed },
        };
        self.changed.insert(of.step, known);
    }

    /// The files that the command of the step at `at` in `steps` changed, with the `seq` of that step.
    fn files_of_step(&self, steps: &Steps, at: usize) -> Option<(u64, FilesOfCommand)> {
        let step = steps.all()[at].seq;
        let files = match self.changed.get(&step) {
            Some(ChangedByStep::Read(files)) => FilesOfCommand::Read(Arc::clone(files.as_ref()?)),
            Some(ChangedByStep::NotRead { failed }) if *failed >= MOST_READS => {
                FilesOfCommand::NotRead
            }
            Some(ChangedByStep::NotRead { .. }) => FilesOfCommand::NotReadYet,
            None => changed_by_command(steps, at).map(|_| FilesOfCommand::NotReadYet)?,
        };
        Some((step, files))
    }

    /// The next prompt whose file with checkboxes is to be read, once its work is over, the newest first.
    /// None while others are being read and once all are known. The answer goes to `list_read`.
    pub(crate) fn list_to_read(&mut self) -> Option<ListOfPrompt> {
        if self.is_reading {
            return None;
        }
        let asks = self.prompts.iter_mut().rev().find_map(|work| {
            if !work.is_over || matches!(work.list, List::Read(_)) {
                return None;
            }
            let Some(files) = named_files(&work.message, &work.steps) else {
                work.list = List::Read(None);
                return None;
            };
            Some(ListOfPrompt {
                prompt: work.prompt,
                files,
            })
        })?;
        self.is_reading = true;
        Some(asks)
    }

    /// Takes in what came of reading the file with the checkboxes `of` a prompt. After a read that failed
    /// it is asked for again, a few times at most, and then nothing is said of it.
    pub(crate) fn list_read(
        &mut self,
        of: &ListOfPrompt,
        read: Result<Option<CheckboxFile>, CheckpointFailure>,
    ) {
        self.is_reading = false;
        let Some(work) = self
            .prompts
            .iter_mut()
            .find(|work| work.prompt == of.prompt)
        else {
            return;
        };
        let failed = match work.list {
            List::NotRead { failed } => failed + 1,
            List::Read(_) => 1,
        };
        work.list = match read {
            Ok(list) => List::Read(list),
            Err(_) if failed < MOST_READS => List::NotRead { failed },
            Err(_) => List::Read(None),
        };
    }

    /// The parts whose first step starts with the line `first_step`: one of the parts of a prompt, and
    /// all of its steps when that is the first one.
    fn starting_with(&mut self, first_step: u64) -> impl Iterator<Item = &mut Part> {
        self.prompts.iter_mut().flat_map(move |work| {
            let steps = work.steps.all();
            let parts = work.whole.iter_mut().chain(&mut work.parts);
            parts.filter(move |part| steps[part.steps.start].seq == first_step)
        })
    }

    /// The work as the screen shows it among `items`. `item_of` finds the item that a line brought, and
    /// `works` is whether Halter works now.
    pub(crate) fn shown(
        &self,
        items: &[Item],
        item_of: impl Fn(u64) -> Option<usize>,
        works: bool,
    ) -> ShownWork {
        let steps = self.prompts.iter().flat_map(|work| {
            let steps = 0..work.steps.all().len();
            steps.filter_map(|at| self.files_of_step(&work.steps, at))
        });
        let changed = steps.filter_map(|(step, files)| Some((item_of(step)?, files)));
        let mut shown = ShownWork {
            changed: changed.collect(),
            ..ShownWork::default()
        };
        for work in &self.prompts {
            let Some(prompt) = item_of(work.prompt) else {
                continue;
            };
            let mut start = prompt + 1;
            for (number, part) in work.parts.iter().enumerate() {
                let steps = &work.steps.all()[part.steps.clone()];
                let mut places: Vec<_> =
                    steps.iter().filter_map(|step| item_of(step.seq)).collect();
                // Some of its steps can have run side by side.
                let last = places.iter().copied().max().filter(|last| *last >= start);
                let Some(mut last) = last.filter(|_| places.len() == steps.len()) else {
                    continue;
                };
                let is_last = number + 1 == work.parts.len();
                let before_the_answer;
                let mut part = part;
                if let Some(answer) = answer_before_checks(items, start, &places)
                    && is_last
                {
                    places.retain(|place| *place < answer);
                    let Some(newest) = places.iter().copied().max() else {
                        continue;
                    };
                    last = newest;
                    before_the_answer = part.up_to(places.len(), &work.steps);
                    part = &before_the_answer;
                }
                let steps = &steps[..places.len()];
                let has_ended = || {
                    items[last..]
                        .iter()
                        .any(|it| matches!(it, Item::End { .. }))
                };
                let is_live = works && is_last && !has_ended();
                let range = start..last + 1;
                shown
                    .parts
                    .push(part.shown(steps, &places, range, items, is_live));
                start = last + 1;
            }
            let of_the_prompt = items[prompt + 1..].iter();
            let end = of_the_prompt
                .take_while(|item| !matches!(item, Item::Prompt { .. }))
                .position(|item| matches!(item, Item::End { .. }));
            let result = work.whole.as_ref().and_then(|whole| {
                let steps = work.steps.all().iter();
                let places: Vec<_> = steps.filter_map(|step| item_of(step.seq)).collect();
                // The runs of the check after the answer are in sight right above.
                let told = places.iter().take_while(|place| **place < start).count();
                let items = places.iter().map(|&place| &items[place]);
                let list = match &work.list {
                    List::Read(list) => list.as_ref(),
                    List::NotRead { .. } => None,
                };
                whole.result(&work.steps, items, told, list)
            });
            shown
                .results
                .extend(end.map(|end| prompt + 1 + end).zip(result));
        }
        shown
    }
}

impl WorkOnPrompt {
    /// Parts the steps again and works out the facts of each part.
    fn part_again(&mut self, path: &[&Line], titles: StepTitles) {
        let untitled = |steps| TitledPart { steps, title: None };
        let all = 0..self.steps.all().len();
        let whole = (self.is_over && !all.is_empty()).then(|| untitled(all));
        let mut before = self.whole.take().into_iter().collect();
        self.whole = whole.map(|all| Part::again(&self.steps, all, &mut before));
        let mut before = std::mem::take(&mut self.parts);
        let parts = match titles {
            StepTitles::Descriptive => parts_by_titles(path, &self.steps),
            StepTitles::FileNames => {
                let parts = parts_by_checks(self.steps.all()).into_iter();
                parts.map(untitled).collect()
            }
        };
        let parts = parts.into_iter();
        let parts = parts.map(|part| Part::again(&self.steps, part, &mut before));
        self.parts = parts.collect();
        if let Some(whole) = &mut self.whole {
            whole.take_over(&self.parts);
        }
    }
}

impl Part {
    /// The part with the steps `part` of `all`. What is known of its files comes from the one of `before`
    /// that starts with the same step, which is taken out.
    fn again(all: &Steps, part: TitledPart, before: &mut Vec<Part>) -> Part {
        let first = part.steps.start;
        let same = before.iter().position(|it| it.steps.start == first);
        let same = same.map(|at| before.swap_remove(at));
        // A new title can give its last steps to the part after it, with what they changed.
        let same = same.filter(|before| before.steps.end <= part.steps.end);
        let (asked, failed_reads, files) = match same {
            Some(part) => (part.asked, part.failed_reads, part.files),
            None => (None, 0, Files::NotRead),
        };
        Part {
            facts: part_facts(all, part.steps.clone()),
            steps: part.steps,
            title: part.title,
            asked,
            failed_reads,
            files,
        }
    }

    /// Takes what is known of its files from the one of `parts` that was asked for with the same snapshots,
    /// as the only part of a prompt was.
    fn take_over(&mut self, parts: &[Part]) {
        let snapshots = self.facts.snapshots.as_ref();
        let is_same = |part: &&Part| part.asked.is_some() && part.asked.as_ref() == snapshots;
        if let Some(part) = parts.iter().find(is_same) {
            self.asked.clone_from(&part.asked);
            self.failed_reads = part.failed_reads;
            self.files = part.files.clone();
        }
    }

    fn files_read(&mut self, read: &Result<Option<PartChanges>, CheckpointFailure>) {
        match read {
            Ok(changes) => {
                self.failed_reads = 0;
                self.files = changes.clone().map_or(Files::NotKnown, Files::Read);
            }
            Err(_) if self.failed_reads + 1 < MOST_READS => {
                self.failed_reads += 1;
                self.asked = None;
            }
            // The title says that the changes are not known, whatever is wrong with the store.
            Err(_) => {
                self.failed_reads = 0;
                self.files = Files::NotKnown;
            }
        }
    }

    /// The part with only the first `count` of its steps, which are among `all`.
    fn up_to(&self, count: usize, all: &Steps) -> Part {
        let steps = self.steps.start..self.steps.start + count;
        Part {
            facts: part_facts(all, steps.clone()),
            steps,
            title: self.title.clone(),
            asked: None,
            failed_reads: 0,
            files: self.files.clone(),
        }
    }

    /// The part with its `steps`, whose items are at `places`, as `range` of `items` shows it.
    fn shown(
        &self,
        steps: &[Step],
        places: &[usize],
        range: Range<usize>,
        items: &[Item],
        is_live: bool,
    ) -> ShownPart {
        let own = places.iter().map(|&place| &items[place]);
        let changes = self.changes(steps, own.clone());
        let failures = self.failures(steps, places);
        let stands = |place: &usize| {
            let failure = failures.get(place);
            failure.is_some_and(|failure| !failure.is_settled())
        };
        let stays = |place: &usize| stands(place) || stays_in_sight(&items[*place]);
        let halters_own = || {
            title_words(&Done {
                changed: changes.files.iter().map(|file| file.path.clone()).collect(),
                more_changed: changes.more,
                steps,
                items: own.collect(),
            })
        };
        ShownPart {
            title: self.title.as_deref().map_or_else(halters_own, one_row),
            standing: if is_live {
                Standing::Live
            } else if self.facts.not_passed.is_empty() {
                Standing::Over
            } else {
                Standing::NotPassed
            },
            changes: changes.lines(),
            tests: self.facts.last_test_run.and_then(|run| {
                let result = steps[run.step - self.steps.start].result?;
                result.tests.is_some().then_some(ShownTests {
                    result,
                    passed_later: run.passed_later,
                })
            }),
            steps: steps.len(),
            in_sight: range.clone().filter(stays).collect(),
            reads: reads_among(steps, places, items),
            failures,
            items: range,
        }
    }

    /// The commands among its `steps` that failed, by the `places` of their items. One that failed
    /// again later is left out, since the later one tells how it stands.
    fn failures(&self, steps: &[Step], places: &[usize]) -> BTreeMap<usize, ShownFailure> {
        let stand = self.facts.not_passed.iter();
        let stand = stand.filter(|failure| !failure.fails_again);
        let stand = stand.map(|failure| {
            let times = failure.times;
            (failure.step, FailureNow::Stands { times })
        });
        let settled = self.facts.settled.iter().map(|failure| {
            let now = if failure.passed_later {
                FailureNow::PassedLater
            } else {
                FailureNow::Settled
            };
            (failure.step, now)
        });
        let of_the_part = |(step, now): (usize, FailureNow)| {
            let at = step - self.steps.start;
            let result = steps.get(at)?.result;
            Some((*places.get(at)?, ShownFailure { result, now }))
        };
        stand.chain(settled).filter_map(of_the_part).collect()
    }

    /// What is known of the files that the part with its `steps` and their `items` changed.
    fn changes<'a>(&self, steps: &[Step], items: impl Iterator<Item = &'a Item>) -> KnownChanges {
        // A step that only looks at something has no snapshot to miss.
        let can_be_lost = steps.iter().any(Step::may_change_files);
        match (&self.facts.snapshots, &self.files) {
            (Some(_), Files::Read(read)) => KnownChanges {
                files: most_changed_first(&read.files),
                more: read.more,
                may_be_more: read.may_be_more,
            },
            (snapshots, files) => KnownChanges {
                files: edited_files(items),
                more: 0,
                may_be_more: can_be_lost && (snapshots.is_none() || *files == Files::NotKnown),
            },
        }
    }

    /// Whether the snapshots show that one of its `steps` changed files and nobody has looked at which.
    fn waits_for_its_files(&self, steps: &[Step]) -> bool {
        let snapshots = self.facts.snapshots.as_ref();
        self.files == Files::NotRead
            && snapshots.is_some_and(|snapshots| !snapshots.is_empty())
            && steps.iter().any(Step::may_change_files)
    }

    /// What came of the whole work on a prompt, which is this part with all of its `steps` and their
    /// `items`, or none when it changed nothing and nothing failed. It tells of the commands of the
    /// first `told` steps, and of the checkboxes in `list` when the prompt has one.
    fn result<'a>(
        &self,
        steps: &Steps,
        items: impl Iterator<Item = &'a Item>,
        told: usize,
        list: Option<&CheckboxFile>,
    ) -> Option<WorkResult> {
        let all = steps.all();
        let mut changes = self.changes(all, items);
        changes.may_be_more |= self.waits_for_its_files(all);
        let has_changed = !changes.files.is_empty() || changes.more > 0 || changes.may_be_more;
        let nothing = BTreeSet::new();
        let only_list = list.map_or(&nothing, |list| &list.only_changed_by);
        let final_command = last_command(steps, only_list).filter(|_| has_changed);
        let command = |at: usize| ResultCommand {
            command: steps.label_of(&all[at]).unwrap_or_default(),
            result: all[at].result,
        };
        let not_passed = self.facts.not_passed.iter();
        let not_passed: Vec<_> = not_passed
            .filter(|failure| !failure.fails_again && failure.step < told)
            .filter(|failure| final_command != Some(LastCommand::Ran(failure.step)))
            .map(|failure| command(failure.step))
            .collect();
        let list = list.map(|list| shown_list(list, steps));
        // What changed only in files that the project ignores is not counted as a change.
        let has_news = list.as_ref().is_some_and(ResultList::has_news);
        (has_changed || has_news || !not_passed.is_empty()).then(|| WorkResult {
            changed: changes.files,
            more_changed: changes.more,
            may_be_more: changes.may_be_more,
            list,
            not_passed,
            last_command: final_command.and_then(|last| match last {
                LastCommand::Ran(at) => (at < told).then(|| ResultLast::Ran(command(at))),
                LastCommand::NoneAfterTheChange => Some(ResultLast::NoneAfterTheChange),
            }),
        })
    }
}

/// What became of the checkboxes in `list`, with the tests that `steps` ran before each tick.
fn shown_list(list: &CheckboxFile, steps: &Steps) -> ResultList {
    let shown = |item: &ItemAtTheEnd| ResultItem {
        text: item.text.clone(),
        tick: match item.tick {
            Tick::Open => ResultTick::Open,
            Tick::FromBefore => ResultTick::FromBefore,
            Tick::SetOutside => ResultTick::SetOutside,
            Tick::SetBy(step) => match tests_at_tick(steps, step, &list.only_changed_by) {
                TestsAtTick::Ran(tests) => ResultTick::SetAfterTests {
                    step,
                    result: steps.all()[tests].result,
                },
                TestsAtTick::NoneAfterTheChange => ResultTick::SetWithoutTests { step },
            },
        },
    };
    let items = match &list.items {
        ItemsAtTheEnd::Read(items) => ResultItems::Read(items.iter().map(shown).collect()),
        ItemsAtTheEnd::Gone => ResultItems::Gone,
        ItemsAtTheEnd::NotReadable => ResultItems::NotReadable,
    };
    ResultList {
        path: list.path.clone(),
        items,
        fewer: list.fewer,
    }
}

/// What is known of the files that some steps changed.
struct KnownChanges {
    /// The files, the one that changed most first.
    files: Vec<ResultFile>,
    /// How many more there are.
    more: u64,
    /// Whether others can have changed too.
    may_be_more: bool,
}

impl KnownChanges {
    /// The lines that changed, or none when no file did that has a count.
    fn lines(&self) -> Option<ShownChanges> {
        let lines = self.files.iter().filter_map(|file| file.lines);
        let sum = lines.reduce(|sum, lines| (sum.0 + lines.0, sum.1 + lines.1));
        let is_part_of_it = self.may_be_more || self.more > 0;
        match sum {
            Some((added, removed)) if is_part_of_it => {
                Some(ShownChanges::AtLeast { added, removed })
            }
            Some((added, removed)) => Some(ShownChanges::Lines { added, removed }),
            None => is_part_of_it.then_some(ShownChanges::NotKnown),
        }
    }
}

/// The last reply among `items` from `start` on, where the steps at `places` that came after it are only
/// runs of the user's check. It is the answer, which is not to be closed away for a check of it.
fn answer_before_checks(items: &[Item], start: usize, places: &[usize]) -> Option<usize> {
    let last = places.iter().copied().max()?;
    let is_reply = |place: &usize| matches!(items[*place], Item::Reply { .. });
    let answer = (start..last).rfind(is_reply)?;
    let is_check =
        |place: &usize| matches!(items[*place], Item::Command { mark, .. } if mark == marks::CHECK);
    let mut after = places.iter().filter(|place| **place > answer);
    after.all(is_check).then_some(answer)
}

/// Whether `item` needs the user, is made for them to look at, or is what runs, so that it stays in
/// sight in a closed part.
fn stays_in_sight(item: &Item) -> bool {
    match item {
        Item::Notice { .. } | Item::Message { .. } | Item::Rewound { .. } => true,
        Item::NotRun { status, .. } => *status == ToolStatus::RefusedByBoundary,
        Item::Command { end, .. } | Item::Edit { end, .. } => end
            .as_ref()
            .is_none_or(|end| end.page.is_some() || end.status == ToolStatus::RefusedByBoundary),
        Item::Prompt { .. } | Item::Reply { .. } | Item::End { .. } => false,
    }
}

/// The files that the edits among `items` changed, each once with the lines of all its edits.
fn edited_files<'a>(items: impl Iterator<Item = &'a Item>) -> Vec<ResultFile> {
    let mut files: Vec<ResultFile> = Vec::new();
    for item in items {
        let Item::Edit {
            path,
            diff: Some(diff),
            ..
        } = item
        else {
            continue;
        };
        let (mut added, mut removed) = (diff.added, diff.removed);
        let before = files.iter().position(|file| file.path == *path);
        if let Some((more_added, more_removed)) = before.and_then(|at| files[at].lines) {
            added += more_added;
            removed += more_removed;
        }
        let file = ResultFile {
            path: path.clone(),
            lines: Some((added, removed)),
        };
        match before {
            Some(at) => files[at] = file,
            None => files.push(file),
        }
    }
    files
}

fn most_changed_first(files: &[ChangedFile]) -> Vec<ResultFile> {
    let files = files.iter().map(|file| ResultFile {
        path: file.path.clone(),
        lines: file.lines.map(|lines| (lines.added, lines.removed)),
    });
    let mut files: Vec<_> = files.collect();
    files.sort_by_key(|file| std::cmp::Reverse(file.lines.map_or(0, |lines| lines.0 + lines.1)));
    files
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use halter_core::attached_files::{Attached, with_attached};
    use halter_core::rewind::part_changes::ChangedLines;
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    use ratatui::text::Line as Row;
    use serde_json::json;

    use super::*;
    use crate::ui::item_lines::ItemLook;
    use crate::ui::layout::{Heading, Layout, Spacing, View};
    use crate::ui::sample::{
        call_finished, changed_files, command_started, edit_started, line, own_call_started,
        prompt_ended, prompt_started, reply, session_started, session_started_in, turn_started,
    };
    use crate::ui::state::{Action, State};
    use crate::ui::theme::DARK;

    /// A session with one prompt so far.
    fn at_work() -> State {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "mend the dates"));
        state
    }

    fn next_line(state: &State) -> u64 {
        state.lines().len() as u64
    }

    /// Has the session run `command`, with a snapshot before and after it when these are named.
    fn run(
        state: &mut State,
        command: &str,
        output: &str,
        code: i32,
        snapshots: Option<[&str; 2]>,
    ) {
        let seq = next_line(state);
        let id = format!("call-{seq}");
        let (before, after) = match snapshots {
            Some([before, after]) => (json!(before), json!(after)),
            None => (json!(null), json!(null)),
        };
        let started = json!({
            "call_id": id, "name": "shell", "input": {"command": command},
            "before_sha256": null, "after_sha256": null, "workspace_before": before
        });
        state.take_event(line(seq, "00:01.000", "tool_call_started", started));
        let finished = json!({
            "call_id": id, "status": "completed", "output": format!("exit code {code}\n{output}"),
            "exit_code": code, "duration_ms": 400, "bytes_left_out": 0, "workspace_after": after
        });
        state.take_event(line(seq + 1, "00:02.000", "tool_call_finished", finished));
    }

    fn end(state: &mut State) {
        state.take_event(prompt_ended(next_line(state), "00:30.000"));
    }

    /// The rows of the conversation below the prompt, without the empty ones and the space in them.
    fn rows(state: &State) -> Vec<String> {
        rows_in(View::Summary, state)
    }

    /// The same rows in this `view`.
    fn rows_in(view: View, state: &State) -> Vec<String> {
        let look = ItemLook {
            width: 100,
            layout: Layout {
                view,
                spacing: Spacing::Compact,
                picture_hint: None,
                page_key: None,
            },
            theme: DARK,
        };
        let now = "2027-01-10T09:00:03Z".parse().unwrap();
        let lines = state.items.printed_lines(state.activity, now, &look);
        let words = |row: &Row<'_>| {
            let row = row.to_string();
            row.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        lines.iter().skip(1).map(words).collect()
    }

    fn asked(state: &mut State) -> Option<FilesOfPart> {
        match state.due() {
            Some(Action::ReadPart(files)) => Some(files),
            None => None,
            other => panic!("{other:?}"),
        }
    }

    fn changed(files: &[(&str, Option<(usize, usize)>)]) -> PartChanges {
        let files = files.iter().map(|(path, lines)| ChangedFile {
            path: (*path).to_owned(),
            lines: lines.map(|(added, removed)| ChangedLines { added, removed }),
        });
        PartChanges {
            files: files.collect(),
            ..PartChanges::default()
        }
    }

    #[test]
    fn what_needs_the_user_stays_in_sight_in_a_closed_part_and_the_rest_does_not() {
        let mut state = at_work();
        let took = Some(400);
        state.take_event(reply(2, "00:01.000", "I look first.", 0));
        run(&mut state, "cat notes.txt", "a note", 0, None);
        for event in [
            line(
                5,
                "00:03.000",
                "model_call_stopped",
                json!({"turn": 1, "attempt": 1, "usage": null, "cost_usd": null}),
            ),
            call_finished(6, "00:04.000", "no", "refused", "Not allowed.", None, None),
            call_finished(
                7,
                "00:04.000",
                "odd",
                "rejected",
                "No such tool.",
                None,
                None,
            ),
            own_call_started(8, "00:05.000", "edit", ("edit", &json!({"path": "a.py"}))),
            call_finished(9, "00:05.000", "edit", "refused", "Outside.", None, took),
            own_call_started(10, "00:05.000", "bad", ("edit", &json!({"path": "b.py"}))),
            call_finished(
                11,
                "00:05.000",
                "bad",
                "failed",
                "No such text.",
                None,
                took,
            ),
            line(
                12,
                "00:06.000",
                "user_message",
                json!({"prompt": 1, "text": "use ruff"}),
            ),
            turn_started(13, "00:07.000"),
            reply(14, "00:08.000", "", 0),
            command_started(15, "00:01.000", "last", "make"),
        ] {
            state.take_event(event);
        }

        let shown = rows(&state);

        let has = |words: &str| shown.iter().any(|row| row.contains(words));
        for words in [
            "The model call",
            "refused",
            "Not allowed.",
            "a.py ✗ refused",
            "Outside.",
            "use ruff",
        ] {
            assert!(has(words), "{words}: {shown:#?}");
        }
        assert_eq!(shown.last().unwrap(), "│ $ make running for 2s");
        for words in ["I look first.", "cat notes.txt", "No such tool.", "b.py"] {
            assert!(!has(words), "{words}: {shown:#?}");
        }
    }

    #[test]
    fn a_page_stays_in_sight_in_a_closed_part() {
        let mut state = at_work();
        let input = json!({"path": "report.md"});
        let page = json!({
            "page": "report-1a2b3c4d", "version": 1, "title": "December report", "opening": "opened"
        });
        let finished = json!({
            "call_id": "page", "status": "completed", "output": "It is open.", "exit_code": null,
            "duration_ms": 40, "bytes_left_out": 0, "page": page
        });
        state.take_event(own_call_started(2, "00:01.000", "page", ("show", &input)));
        state.take_event(line(3, "00:01.000", "tool_call_finished", finished));
        run(&mut state, "cat notes.txt", "a note", 0, None);
        end(&mut state);

        let shown = rows(&state);

        let has = |words: &str| shown.iter().any(|row| row.contains(words));
        assert!(has("December report document, version 1"), "{shown:#?}");
        assert!(has("Opened in your browser."), "{shown:#?}");
        assert!(!has("It is open."), "{shown:#?}");
        assert!(!has("cat notes.txt"), "{shown:#?}");
    }

    #[test]
    fn a_failure_stays_in_sight_with_its_reason_until_the_command_passes() {
        let mut state = at_work();
        let error = "src/a.rs: reading\nerror: no such function\nwarning: stopped";
        for _ in 0..3 {
            run(&mut state, "cargo build", error, 101, None);
        }
        let standing = [
            "│ $ cargo build ✗ exit code 101, failed 3 times 0.4s",
            "│ error: no such function",
        ];
        assert_eq!(
            rows(&state)[..3],
            ["◐ Ran cargo build 3 steps", standing[0], standing[1]]
        );

        run(&mut state, "cargo build", "", 0, None);
        end(&mut state);
        assert_eq!(rows(&state)[0], "▪ Ran cargo build 4 steps");
        assert!(
            rows(&state)[1].starts_with("╰─ Done."),
            "{:?}",
            rows(&state)
        );
    }

    #[test]
    fn a_command_is_named_by_what_it_runs_and_its_failure_by_what_came_of_it() {
        let mut state = State::new();
        state.take_event(session_started_in(Path::new("/work/dates")));
        state.take_event(prompt_started(1, "00:00.000", "mend the dates"));
        let in_the_project = |command: &str| format!("cd /work/dates && {command}");
        run(&mut state, &in_the_project("make docs"), "", 2, None);
        run(&mut state, &in_the_project("cargo build"), "", 101, None);
        run(&mut state, "cargo build 2>&1 | cat", "", 0, None);
        run(&mut state, "cargo build", "", 0, None);
        run(&mut state, &in_the_project("ruff check"), "", 1, None);
        end(&mut state);

        let shown = rows_in(View::Steps, &state);
        let has = |row: &str| shown.iter().any(|shown| shown == row);
        for row in [
            "✗ Ran make docs and 2 more changes not known 5 steps",
            "│ $ cargo build ✗ exit code 101, passed later 0.4s",
            "│ $ cargo build result not known 0.4s",
            "│ $ cargo build 0.4s",
            "│ $ ruff check ✗ exit code 1 0.4s",
            "│ Not passed make docs ✗ exit code 2",
        ] {
            assert!(has(row), "{row}: {shown:#?}");
        }
    }

    #[test]
    fn files_that_could_not_be_read_are_asked_for_again_a_few_times() {
        let mut state = at_work();
        run(&mut state, "python3 make.py", "", 0, Some(["s1", "s2"]));
        end(&mut state);

        for failed_before in 0..3 {
            assert_eq!(
                rows(&state)[0],
                "▪ Ran python3 make.py 1 step",
                "{failed_before} reads have failed"
            );
            let files = asked(&mut state).expect("the files are asked for again");
            state.part_read(&files, &Err(CheckpointFailure::TimedOut));
        }

        assert_eq!(asked(&mut state), None, "three reads are enough");
        let not_known = "▪ Ran python3 make.py changes not known 1 step";
        assert_eq!(rows(&state)[0], not_known);
    }

    /// Runs the user's check, which prints `output` and ends with the exit code `code`.
    fn check(state: &mut State, code: i32, output: &str) {
        let seq = next_line(state);
        let started = json!({"command": "make test"});
        state.take_event(line(seq, "00:20.000", "check_started", started));
        let finished = json!({
            "status": "completed", "output": format!("exit code {code}\n{output}"),
            "exit_code": code, "duration_ms": 2000, "bytes_left_out": 0
        });
        state.take_event(line(seq + 1, "00:22.000", "check_finished", finished));
    }

    #[test]
    fn the_answer_stays_in_sight_when_the_check_runs_after_it() {
        let mut state = at_work();
        run(&mut state, "python3 make.py", "", 0, None);
        run(&mut state, "pytest", "31 passed in 0.1s", 0, None);
        state.take_event(reply(6, "00:10.000", "The dates are right now.", 0));
        check(&mut state, 2, "one test failed");
        assert_eq!(
            rows(&state)[..4],
            [
                "◐ Ran python3 make.py and 1 more changes not known 31 passed 2 steps",
                "● The dates are right now.",
                "◈ check make test ✗ exit code 2 2.0s",
                "│ one test failed",
            ]
        );

        // The model goes on, so that was not the answer.
        run(&mut state, "cat notes.txt", "a note", 0, None);
        state.take_event(reply(11, "00:24.000", "Now they are.", 0));
        check(&mut state, 0, "");
        end(&mut state);
        assert_eq!(
            rows(&state)[..4],
            [
                "▪ Ran python3 make.py and 2 more changes not known 31 passed 3 steps",
                "▪ Read notes.txt 1 step",
                "● Now they are.",
                "◈ check make test 2.0s",
            ]
        );
    }

    #[test]
    fn an_answer_with_no_step_before_the_check_has_no_title() {
        let mut state = at_work();
        state.take_event(reply(2, "00:10.000", "Nothing is to be done.", 0));
        check(&mut state, 0, "");
        assert_eq!(
            rows(&state)[..2],
            ["● Nothing is to be done.", "◈ check make test 2.0s",]
        );
    }

    #[test]
    fn a_part_that_ends_with_a_failure_has_the_red_mark() {
        let mut state = at_work();
        run(&mut state, "cargo build", "error: no", 101, None);
        assert!(rows(&state)[0].starts_with('◐'));
        end(&mut state);
        assert!(rows(&state)[0].starts_with('✗'));
    }

    #[test]
    fn a_reply_goes_into_the_part_once_another_step_follows_it() {
        let mut state = at_work();
        run(&mut state, "cat notes.txt", "a note", 0, None);
        state.take_event(reply(4, "00:03.000", "Now the other one.", 0));
        assert_eq!(rows(&state)[1], "● Now the other one.");

        run(&mut state, "cat other.txt", "a note", 0, None);
        state.take_event(turn_started(7, "00:03.000"));
        assert_eq!(
            rows(&state),
            [
                "◐ Read notes.txt and other.txt 2 steps",
                "┆ waiting for the model, 0s"
            ]
        );
    }

    #[test]
    fn the_snapshots_tell_what_a_part_changed_and_its_title_names_what_changed_most() {
        let mut state = at_work();
        run(&mut state, "python3 make.py", "", 0, Some(["s1", "s2"]));
        let first = asked(&mut state).expect("the files are to be read");
        assert_eq!(asked(&mut state), None, "one answer is waited for");
        run(&mut state, "python3 more.py", "", 0, Some(["s3", "s4"]));
        assert_eq!(asked(&mut state), None, "one answer is waited for");
        assert_eq!(rows(&state)[0], "◐ Ran python3 make.py and 1 more 2 steps");

        let files = [("a.py", Some((1, 0))), ("b.py", Some((4, 2)))];
        state.part_read(&first, &Ok(Some(changed(&files))));
        assert_eq!(rows(&state)[0], "◐ Changed b.py and a.py +5 −2 2 steps");

        let second = asked(&mut state).expect("the part has gained a step");
        assert_ne!(second, first);
        let files = [
            ("a.py", Some((1, 0))),
            ("logo.png", None),
            ("b.py", Some((4, 2))),
        ];
        state.part_read(&second, &Ok(Some(changed(&files))));
        assert_eq!(rows(&state)[0], "◐ Changed b.py and 2 more +5 −2 2 steps");
        assert_eq!(asked(&mut state), None, "nothing has changed since");
    }

    #[test]
    fn the_files_of_the_newest_part_are_read_first_and_every_part_gets_its_own() {
        let mut state = at_work();
        run(&mut state, "python3 make.py", "", 0, Some(["s1", "s2"]));
        run(
            &mut state,
            "pytest",
            "1 passed in 0.1s",
            0,
            Some(["s2", "s2"]),
        );
        run(&mut state, "python3 more.py", "", 0, Some(["s3", "s4"]));
        end(&mut state);

        let whole = asked(&mut state).unwrap();
        let all = [("new.py", Some((3, 0))), ("old.py", Some((1, 1)))];
        state.part_read(&whole, &Ok(Some(changed(&all))));
        let newest = asked(&mut state).unwrap();
        state.part_read(&newest, &Ok(Some(changed(&[("new.py", Some((3, 0)))]))));
        let oldest = asked(&mut state).unwrap();
        state.part_read(&oldest, &Ok(Some(changed(&[("old.py", Some((1, 1)))]))));

        assert_eq!(
            rows(&state)[..2],
            [
                "▪ Changed old.py +1 −1 1 passed 2 steps",
                "▪ Changed new.py +3 −0 1 step",
            ]
        );
        assert_eq!(asked(&mut state), None);
    }

    #[test]
    fn what_is_known_of_a_part_stays_with_it_when_the_record_grows() {
        let mut state = at_work();
        run(&mut state, "python3 make.py", "", 0, Some(["s1", "s2"]));
        run(
            &mut state,
            "pytest",
            "1 passed in 0.1s",
            0,
            Some(["s2", "s2"]),
        );
        let first = asked(&mut state).unwrap();
        let files = changed(&[("made.py", Some((3, 0)))]);
        state.part_read(&first, &Ok(Some(files)));
        run(&mut state, "python3 more.py", "", 0, Some(["s3", "s4"]));
        run(&mut state, "python3 last.py", "", 0, Some(["s4", "s5"]));

        assert_eq!(
            rows(&state)[..2],
            [
                "▪ Changed made.py +3 −0 1 passed 2 steps",
                "◐ Ran python3 more.py and 1 more 2 steps",
            ]
        );
        end(&mut state);
        assert_eq!(rows(&state)[0], "▪ Changed made.py +3 −0 1 passed 2 steps");
    }

    #[test]
    fn a_title_names_first_the_file_with_the_most_lines_added_and_removed() {
        for (other, title) in [((6, 0), "a.py and b.py"), ((9, 0), "b.py and a.py")] {
            let mut state = at_work();
            run(&mut state, "python3 make.py", "", 0, Some(["s1", "s2"]));
            let files = asked(&mut state).unwrap();
            let read = changed(&[("a.py", Some((4, 4))), ("b.py", Some(other))]);
            state.part_read(&files, &Ok(Some(read)));
            let row = rows(&state).remove(0);
            assert!(row.contains(&format!("Changed {title} ")), "{row}");
        }
    }

    #[test]
    fn an_edit_is_counted_by_its_diff_when_the_store_has_lost_its_snapshots() {
        let mut state = at_work();
        let input = json!({"path": "dates.py", "old_text": "31", "new_text": "30"});
        let started = json!({
            "call_id": "e", "name": "edit", "input": input,
            "before_sha256": "a", "after_sha256": "b", "workspace_before": "s1"
        });
        state.take_event(line(2, "00:01.000", "tool_call_started", started));
        let finished = json!({
            "call_id": "e", "status": "completed", "output": "edited", "exit_code": null,
            "duration_ms": 3, "bytes_left_out": 0, "workspace_after": "s2"
        });
        state.take_event(line(3, "00:02.000", "tool_call_finished", finished));
        let files = asked(&mut state).unwrap();

        state.part_read(&files, &Ok(None));

        assert_eq!(rows(&state)[0], "◐ Changed dates.py +1 −1 1 step");
    }

    #[test]
    fn changes_are_not_known_without_snapshots_or_when_the_store_has_lost_them() {
        let mut state = at_work();
        run(&mut state, "python3 make.py", "", 0, None);
        assert_eq!(asked(&mut state), None);
        end(&mut state);
        assert_eq!(
            rows(&state)[0],
            "▪ Ran python3 make.py changes not known 1 step"
        );

        let mut state = at_work();
        run(&mut state, "python3 make.py", "", 0, Some(["s1", "s2"]));
        end(&mut state);
        let files = asked(&mut state).unwrap();
        assert_eq!(rows(&state)[0], "▪ Ran python3 make.py 1 step");
        state.part_read(&files, &Ok(None));
        assert_eq!(
            rows(&state)[0],
            "▪ Ran python3 make.py changes not known 1 step"
        );

        // Nothing changed that a snapshot covers, and the folder holds what none covers.
        let part_of_it = PartChanges {
            may_be_more: true,
            ..PartChanges::default()
        };
        state.part_read(&files, &Ok(Some(part_of_it)));
        assert_eq!(
            rows(&state)[0],
            "▪ Ran python3 make.py changes not known 1 step"
        );
        // Some files were counted and others were too many to compare.
        let first_of_many = PartChanges {
            more: 7,
            ..changed(&[("a.py", Some((1, 0)))])
        };
        state.part_read(&files, &Ok(Some(first_of_many)));
        assert_eq!(
            rows(&state)[0],
            "▪ Changed a.py and 7 more at least +1 −0 1 step"
        );
        state.part_read(&files, &Ok(Some(PartChanges::default())));
        assert_eq!(rows(&state)[0], "▪ Ran python3 make.py 1 step");

        let mut state = at_work();
        run(&mut state, "cat notes.txt", "a note", 0, None);
        end(&mut state);
        assert_eq!(rows(&state)[0], "▪ Read notes.txt 1 step");
    }
    /// The rows between the last title or reply and the line that says the prompt is over.
    fn end_rows(state: &State) -> Vec<String> {
        let rows = rows(state).into_iter();
        let rows = rows.filter_map(|row| row.strip_prefix("│ ").map(str::to_owned));
        rows.collect()
    }

    #[test]
    fn the_end_of_a_prompt_with_one_part_tells_what_is_known_of_that_part() {
        let mut state = at_work();
        run(&mut state, "python3 make.py", "", 0, Some(["s1", "s2"]));
        run(&mut state, "make docs", "no rule", 2, Some(["s2", "s2"]));
        let files = asked(&mut state).unwrap();
        let read = changed(&[("a.py", Some((1, 0))), ("b.py", Some((9, 2)))]);
        state.part_read(&files, &Ok(Some(read)));
        end(&mut state);

        assert_eq!(asked(&mut state), None, "its only part is all of it");
        assert_eq!(rows(&state)[0], "✗ Changed b.py and a.py +10 −2 2 steps");
        assert_eq!(
            end_rows(&state)[2..],
            [
                "Changed b.py +9 −2",
                "a.py +1 −0",
                "Last command make docs ✗ exit code 2",
            ]
        );
    }

    /// The prompt whose list is asked for, once its files are known.
    fn asked_of_list(state: &mut State) -> Option<ListOfPrompt> {
        loop {
            match state.due() {
                Some(Action::ReadPart(files)) => {
                    state.part_read(&files, &Ok(Some(changed(&[("a.py", Some((1, 0)))]))));
                }
                Some(Action::ReadList(list)) => return Some(list),
                None => return None,
                other => panic!("{other:?}"),
            }
        }
    }

    /// A session asked to work through a list, whose tests passed before its last step ticked an item.
    fn worked_through_a_list() -> State {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "work through todo.md"));
        run(&mut state, "python3 make.py", "", 0, Some(["s1", "s2"]));
        run(
            &mut state,
            "pytest",
            "3 passed in 1s",
            0,
            Some(["s2", "s2"]),
        );
        run(&mut state, "./tick.sh", "", 0, Some(["s2", "s3"]));
        state
    }

    fn list_of(ticks: &[(&str, Tick)]) -> CheckboxFile {
        let items = ticks.iter().map(|(text, tick)| ItemAtTheEnd {
            text: (*text).to_owned(),
            tick: *tick,
        });
        CheckboxFile {
            path: "todo.md".to_owned(),
            items: ItemsAtTheEnd::Read(items.collect()),
            fewer: 0,
            only_changed_by: BTreeSet::from([2]),
        }
    }

    #[test]
    fn a_list_that_the_prompt_names_is_read_once_the_work_is_over_and_shown_at_its_end() {
        let mut state = worked_through_a_list();
        assert_eq!(asked_of_list(&mut state), None, "the work goes on");
        end(&mut state);
        let of = asked_of_list(&mut state).unwrap();
        assert_eq!(asked_of_list(&mut state), None, "one at a time");
        assert_eq!(
            end_rows(&state).last().unwrap(),
            "Last command None ran after the last change."
        );

        let list = list_of(&[
            ("Write", Tick::SetBy(2)),
            ("Make", Tick::SetBy(0)),
            ("Read", Tick::FromBefore),
            ("Wait", Tick::SetOutside),
            ("Ship", Tick::Open),
        ]);
        state.list_read(&of, Ok(Some(list)));

        assert_eq!(
            end_rows(&state),
            [
                "Changed a.py +1 −0",
                "todo.md [x] Write when ticked: 3 passed",
                "[x] Make no test run after the last change",
                "[x] Read ticked before this prompt",
                "[x] Wait ticked outside the steps",
                "[ ] Ship open",
                "Last command pytest 3 passed",
            ]
        );
        assert_eq!(asked_of_list(&mut state), None, "it is known");
    }

    #[test]
    fn a_list_shows_at_the_end_when_the_work_changed_only_that_and_the_project_ignores_it() {
        for (list, shows) in [
            (
                list_of(&[("Write", Tick::SetBy(0)), ("Ship", Tick::Open)]),
                true,
            ),
            (
                list_of(&[("Write", Tick::FromBefore), ("Ship", Tick::Open)]),
                false,
            ),
            (
                CheckboxFile {
                    fewer: 1,
                    ..list_of(&[("Ship", Tick::Open)])
                },
                true,
            ),
            (
                CheckboxFile {
                    items: ItemsAtTheEnd::Gone,
                    ..list_of(&[])
                },
                true,
            ),
        ] {
            let mut state = State::new();
            state.take_event(session_started());
            state.take_event(prompt_started(1, "00:00.000", "tick off todo.md"));
            run(&mut state, "./tick.sh", "", 0, Some(["s1", "s2"]));
            end(&mut state);
            loop {
                match state.due() {
                    Some(Action::ReadPart(files)) => {
                        state.part_read(&files, &Ok(Some(PartChanges::default())));
                    }
                    Some(Action::ReadList(of)) => state.list_read(&of, Ok(Some(list.clone()))),
                    None => break,
                    other => panic!("{other:?}"),
                }
            }
            let rows = end_rows(&state).join("\n");
            assert_eq!(rows.contains("todo.md"), shows, "{list:?}\n{rows}");
        }
    }

    #[test]
    fn a_file_that_only_an_attachment_names_is_no_list_of_the_work() {
        let attached = Attached {
            name: "guide.pdf".to_owned(),
            uri: "file:///home/mia/guide.pdf".to_owned(),
            text: Some("Work through todo.md first.".to_owned()),
        };
        let message = with_attached("fix the dates", &[attached]);
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", &message));
        run(&mut state, "./tick.sh", "", 0, Some(["s1", "s2"]));
        end(&mut state);
        assert_eq!(asked_of_list(&mut state), None);
    }

    #[test]
    fn a_failed_read_of_a_list_is_tried_again_a_few_times() {
        let mut state = worked_through_a_list();
        end(&mut state);
        for _ in 0..MOST_READS {
            let of = asked_of_list(&mut state).unwrap();
            state.list_read(&of, Err(CheckpointFailure::TimedOut));
        }
        assert_eq!(asked_of_list(&mut state), None);
        assert!(!end_rows(&state).join("").contains("todo.md"));
    }

    #[test]
    fn the_files_of_the_whole_work_show_in_the_frame_after_they_were_read() {
        let mut state = at_work();
        for snapshots in [["s1", "s2"], ["s2", "s3"]] {
            run(&mut state, "python3 make.py", "", 0, Some(snapshots));
            let none = [snapshots[1]; 2];
            run(&mut state, "pytest", "2 passed in 0.1s", 0, Some(none));
        }
        while let Some(part) = asked(&mut state) {
            state.part_read(&part, &Ok(Some(PartChanges::default())));
        }
        end(&mut state);
        let look = ItemLook {
            width: 100,
            layout: Layout {
                view: View::Summary,
                spacing: Spacing::Compact,
                picture_hint: None,
                page_key: None,
            },
            theme: DARK,
        };
        let now = "2027-01-10T09:00:03Z".parse().unwrap();
        let frame = |state: &mut State| {
            let sight = state.conversation_in_sight(20, now, &look);
            let rows = sight.lines.iter().map(ToString::to_string);
            rows.collect::<String>()
        };
        assert!(frame(&mut state).contains("not known"));

        let whole = asked(&mut state).unwrap();
        state.part_read(&whole, &Ok(Some(changed(&[("made.py", Some((1, 0)))]))));

        let shown = frame(&mut state);
        assert!(
            shown.contains("made.py") && shown.contains("+1 −0"),
            "{shown}"
        );
    }

    #[test]
    fn the_end_says_that_files_are_not_known_until_the_store_has_been_read() {
        let mut state = at_work();
        run(&mut state, "python3 make.py", "", 0, Some(["s1", "s2"]));
        run(
            &mut state,
            "pytest",
            "2 passed in 0.1s",
            0,
            Some(["s2", "s2"]),
        );
        let first = asked(&mut state).unwrap();
        state.part_read(&first, &Ok(Some(changed(&[("a.py", Some((1, 0)))]))));
        run(&mut state, "python3 more.py", "", 0, Some(["s2", "s3"]));
        end(&mut state);
        let none_ran = "Last command None ran after the last change.";
        assert_eq!(end_rows(&state), ["Changed not known", none_ran]);

        let whole = asked(&mut state).expect("the prompt is over");
        assert_eq!(end_rows(&state), ["Changed not known", none_ran]);
        let files = [("a.py", Some((1, 0))), ("b.py", Some((9, 2)))];
        state.part_read(&whole, &Ok(Some(changed(&files))));
        let changed = ["Changed b.py +9 −2", "a.py +1 −0"];
        assert_eq!(end_rows(&state), [changed[0], changed[1], none_ran]);
    }

    #[test]
    fn a_failure_shows_at_the_end_though_nothing_changed_and_a_run_that_looked_has_no_end_block() {
        let mut state = at_work();
        run(&mut state, "cargo build", "no", 101, None);
        run(&mut state, "cargo build", "no", 101, None);
        end(&mut state);
        assert_eq!(
            end_rows(&state)[2..],
            ["Not passed cargo build ✗ exit code 101"]
        );

        let mut state = at_work();
        run(&mut state, "cat notes.txt", "a note", 0, None);
        end(&mut state);
        assert_eq!(end_rows(&state), [""; 0]);
    }

    #[test]
    fn a_check_after_the_answer_is_not_told_again_at_the_end() {
        let mut state = at_work();
        run(&mut state, "python3 make.py", "", 0, None);
        state.take_event(reply(4, "00:10.000", "It is made.", 0));
        check(&mut state, 2, "one test failed");
        end(&mut state);
        assert_eq!(end_rows(&state), ["one test failed", "Changed not known"]);
    }

    #[test]
    fn edits_of_one_file_count_together() {
        let mut state = at_work();
        for (id, old, new) in [("one", "a\n", "b\n"), ("two", "c\n", "d\ne\n")] {
            let seq = next_line(&state);
            let input = json!({"path": "src/a.py", "old_text": old, "new_text": new});
            state.take_event(edit_started(seq, "00:01.000", id, &input, (Some("0"), "1")));
            let edited = "Edited src/a.py.";
            let ended = (seq + 1, "00:01.000", id, "completed", edited);
            state.take_event(call_finished(
                ended.0, ended.1, ended.2, ended.3, ended.4, None, None,
            ));
        }
        end(&mut state);
        assert_eq!(
            end_rows(&state),
            [
                "Changed src/a.py +3 −2",
                "Last command None ran after the last change.",
            ]
        );
    }

    /// The line about a call for a title that was told of every step so far. A part begins with the step
    /// whose line is `from`.
    fn title_written(state: &mut State, from: Option<u64>, title: &str) {
        let mut written = json!({
            "model": "example-model-1", "through_seq": next_line(state) - 2, "title": title,
            "so_far": "It was the month.", "usage": null, "cost_usd": null, "failure": null
        });
        if let Some(from) = from {
            written["new_part_from"] = json!(from);
        }
        let seq = next_line(state);
        state.take_event(line(seq, "00:09.000", "part_titled", written));
    }

    #[test]
    fn a_part_that_loses_its_changes_to_the_next_one_shows_none_of_them() {
        let mut state = at_work();
        run(&mut state, "cat dates.py", "a", 0, Some(["s1", "s1"]));
        title_written(&mut state, Some(2), "Look for the month");
        let changes = next_line(&state);
        run(&mut state, "python3 mend.py", "", 0, Some(["s1", "s2"]));
        let files = asked(&mut state).unwrap();
        state.part_read(&files, &Ok(Some(changed(&[("dates.py", Some((4, 1)))]))));
        assert_eq!(rows(&state), ["◐ Look for the month +4 −1 2 steps"]);

        title_written(&mut state, Some(changes), "Correct the month");
        let files = asked(&mut state).unwrap();
        state.part_read(&files, &Ok(Some(changed(&[("dates.py", Some((4, 1)))]))));
        assert_eq!(
            rows(&state),
            [
                "▪ Look for the month 1 step",
                "◐ Correct the month +4 −1 1 step"
            ]
        );
    }

    #[test]
    fn a_part_has_the_title_that_the_model_wrote_and_halters_own_until_then() {
        let mut state = at_work();
        run(&mut state, "make dates", "", 0, None);
        run(&mut state, "make months", "", 0, None);
        assert_eq!(
            rows(&state),
            ["◐ Ran make dates and 1 more changes not known 2 steps"]
        );

        title_written(&mut state, Some(2), "Correct the month");
        assert_eq!(
            rows(&state),
            ["◐ Correct the month changes not known 2 steps"]
        );
        run(&mut state, "make years", "", 0, None);
        assert_eq!(
            rows(&state),
            ["◐ Correct the month changes not known 3 steps"]
        );

        title_written(&mut state, Some(7), "Correct the year");
        end(&mut state);
        assert_eq!(
            rows(&state)[..2],
            [
                "▪ Correct the month changes not known 2 steps",
                "▪ Correct the year changes not known 1 step"
            ]
        );
    }

    /// What a window of 100 columns and so many `rows` shows of the conversation.
    fn window(state: &mut State, rows: usize) -> Vec<String> {
        let now = "2027-01-10T09:00:03Z".parse().unwrap();
        let look = ItemLook {
            width: 100,
            layout: Layout {
                page_key: None,
                view: state.view,
                spacing: Spacing::Compact,
                picture_hint: None,
            },
            theme: DARK,
        };
        let sight = state.conversation_in_sight(rows, now, &look);
        sight.lines.iter().map(ToString::to_string).collect()
    }

    /// The step whose files are asked for once a tall window shows the conversation and those of its
    /// part are known.
    fn asked_of_step(state: &mut State) -> Option<FilesOfStep> {
        window(state, 100);
        asked_of_step_in_sight(state)
    }

    /// The step whose files are asked for, with the window as it is.
    fn asked_of_step_in_sight(state: &mut State) -> Option<FilesOfStep> {
        loop {
            match state.due() {
                Some(Action::ReadPart(files)) => state.part_read(&files, &Ok(None)),
                Some(Action::ReadStep(files)) => return Some(files),
                None => return None,
                other => panic!("{other:?}"),
            }
        }
    }

    const SCRIPT: &str = "python3 - <<'EOF'\nopen('dates.py', 'w').write('b')\nEOF";

    #[test]
    fn a_script_in_sight_is_asked_for_the_files_that_it_changed_and_names_them() {
        let mut state = at_work();
        run(&mut state, SCRIPT, "", 0, Some(["s1", "s2"]));
        run(&mut state, "make", "", 0, Some(["s2", "s2"]));
        run(&mut state, "ls && make", "", 0, None);
        end(&mut state);
        assert_eq!(asked_of_step(&mut state), None, "the part is closed");

        state.items.turn(Heading::Part(1), View::Summary);
        let of = asked_of_step(&mut state).unwrap();
        assert_eq!(asked_of_step(&mut state), None, "one at a time");
        let files = changed_files(&[("dates.py", Some("a\n"), Some("b\n"))]);
        state.step_read(&of, Ok(Some(files)));

        assert_eq!(
            rows(&state)[1],
            "│ $ python3 script, 3 lines changed dates.py +1 −1 0.4s"
        );
        assert_eq!(asked_of_step(&mut state), None, "every step is known");
        state.items.turn(Heading::Step(1), View::Summary);
        let open = rows(&state);
        assert_eq!(open[5..9], ["│", "│ dates.py", "│ 1 − a", "│ 1 + b"]);
    }

    #[test]
    fn the_newest_script_is_read_first_and_a_failed_read_is_tried_again_a_few_times() {
        let mut state = at_work();
        state.view = View::Steps;
        run(&mut state, SCRIPT, "", 0, Some(["s1", "s2"]));
        run(&mut state, SCRIPT, "", 0, Some(["s3", "s4"]));
        for _ in 0..MOST_READS {
            let of = asked_of_step(&mut state).unwrap();
            assert_eq!(of.step, 4, "the newest one");
            state.step_read(&of, Err(CheckpointFailure::TimedOut));
        }
        let of = asked_of_step(&mut state).unwrap();
        assert_eq!(of.step, 2, "the one before it");
        state.step_read(&of, Ok(None));
        assert_eq!(asked_of_step(&mut state), None);
        assert!(!rows_in(View::Steps, &state).join("").contains("changed "));
    }

    #[test]
    fn what_a_command_changed_shows_in_the_frame_after_it_was_read() {
        let mut state = at_work();
        state.view = View::Steps;
        run(&mut state, SCRIPT, "", 0, Some(["s1", "s2"]));
        let of = asked_of_step(&mut state).unwrap();
        assert!(!window(&mut state, 20).concat().contains("changed dates.py"));

        let files = changed_files(&[("dates.py", None, Some("b\n"))]);
        state.step_read(&of, Ok(Some(files)));

        let shown = window(&mut state, 20).concat();
        assert!(shown.contains("changed dates.py +1 −0"), "{shown}");
    }

    #[test]
    fn only_commands_in_or_near_the_window_are_asked_for_their_files() {
        let mut state = at_work();
        state.view = View::Steps;
        for _ in 0..40 {
            run(&mut state, SCRIPT, "", 0, Some(["s1", "s2"]));
        }
        let all_asked = |state: &mut State| {
            let mut asked = Vec::new();
            window(state, 5);
            while let Some(of) = asked_of_step_in_sight(state) {
                asked.push(of.step);
                state.step_read(&of, Ok(None));
            }
            asked
        };
        let newest: Vec<u64> = (0..10).map(|back| 80 - 2 * back).collect();
        assert_eq!(all_asked(&mut state), newest);

        for _ in 0..2 {
            state.take_key(KeyEvent::from(KeyCode::PageUp));
        }
        let next = all_asked(&mut state);
        assert_eq!(next.first(), Some(&60), "{next:?}");
        assert!(next.len() < 10, "{next:?}");

        // At the top, a page below the window is near it too.
        for _ in 0..40 {
            state.take_key(KeyEvent::from(KeyCode::PageUp));
            window(&mut state, 5);
        }
        let first = all_asked(&mut state);
        assert_eq!(first.first(), Some(&16), "{first:?}");
    }

    #[test]
    fn a_window_that_follows_the_newest_row_still_does_after_a_read() {
        let mut state = at_work();
        state.view = View::Steps;
        for _ in 0..20 {
            run(&mut state, SCRIPT, "", 0, Some(["s1", "s2"]));
        }
        window(&mut state, 5);
        let of = asked_of_step_in_sight(&mut state).unwrap();

        // Both come before the next frame.
        state.step_read(&of, Ok(None));
        run(&mut state, "make", "", 0, None);

        let shown = window(&mut state, 5).concat();
        assert!(shown.contains("$ make"), "{shown}");
    }

    #[test]
    fn a_diff_read_above_the_window_leaves_the_text_a_reader_scrolled_to_in_place() {
        let mut state = at_work();
        state.view = View::Full;
        run(&mut state, SCRIPT, "", 0, Some(["s1", "s2"]));
        for _ in 0..20 {
            run(&mut state, "make", "", 0, None);
        }
        window(&mut state, 8);
        for _ in 0..40 {
            if state.top_line() <= 8 {
                break;
            }
            state.take_key(KeyEvent::from(KeyCode::PageUp));
            window(&mut state, 8);
        }
        assert!(state.top_line() > 4, "the script is above the window");
        let before = window(&mut state, 8);
        let of = asked_of_step_in_sight(&mut state).unwrap();

        let files = changed_files(&[("dates.py", None, Some("a\nb\nc\n"))]);
        state.step_read(&of, Ok(Some(files)));

        assert_eq!(window(&mut state, 8), before);
    }

    #[test]
    fn an_open_command_says_when_the_files_it_changed_are_not_read_or_could_not_be() {
        let mut state = at_work();
        run(&mut state, SCRIPT, "", 0, Some(["s1", "s2"]));
        run(&mut state, "make", "", 0, None);
        let full = |state: &State| rows_in(View::Full, state).join("\n");
        let not_yet = "The files it changed are not read yet.";
        assert_eq!(full(&state).matches(not_yet).count(), 1);

        state.view = View::Full;
        for _ in 0..MOST_READS {
            let of = asked_of_step(&mut state).unwrap();
            assert!(full(&state).contains(not_yet));
            state.step_read(&of, Err(CheckpointFailure::TimedOut));
        }
        assert!(!full(&state).contains(not_yet));
        assert!(full(&state).contains("The files it changed could not be read."));
    }
}
