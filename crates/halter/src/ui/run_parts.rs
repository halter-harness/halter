//! Keeps the parts of the work on each prompt that the screen shows, with what the record and the
//! snapshots say of each.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use halter_core::checkpoints::CheckpointFailure;
use halter_core::command_result::CommandResult;
use halter_core::event::{Entry, Line, ToolStatus};
use halter_core::parts::{PartFacts, PartSnapshots, part_facts, parts_by_checks};
use halter_core::rewind::part_changes::{ChangedFile, PartChanges};
use halter_core::steps::{Step, Steps};

use crate::ui::part_title::{Done, title_words};
use crate::ui::state::Item;
use crate::ui::theme::marks;

/// The parts of every prompt on the branch that the session is on.
#[derive(Debug, Default)]
pub(crate) struct RunParts {
    prompts: Vec<WorkOnPrompt>,
    /// How many lines of the branch have been read.
    read: usize,
    /// Whether the files of a part are being read.
    is_reading: bool,
}

/// The steps of one prompt and the parts they make.
#[derive(Debug)]
struct WorkOnPrompt {
    /// The `seq` of the line it starts with.
    prompt: u64,
    steps: Steps,
    parts: Vec<Part>,
}

/// One part of the work.
#[derive(Debug)]
struct Part {
    /// Its places among the steps.
    steps: Range<usize>,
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
    /// The items among them whose command failed, with nothing since that settles that.
    pub(crate) not_passed: BTreeMap<usize, ShownFailure>,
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

/// A failure that stays in sight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShownFailure {
    /// How many runs of the command have failed in a row.
    pub(crate) times: usize,
    /// How the command of a background job went, which its step does not hold.
    pub(crate) result: Option<CommandResult>,
}

impl RunParts {
    /// Reads the lines that `path`, the branch that the session is on, has gained since the last time.
    /// After a rewind it is another branch, which a new `RunParts` is to read.
    pub(crate) fn read_on(&mut self, path: &[&Line]) {
        for work in &mut self.prompts {
            work.steps.read_on(path);
        }
        for (at, line) in path.iter().enumerate().skip(self.read) {
            if let Entry::PromptStarted { .. } = line.entry {
                self.prompts.push(WorkOnPrompt {
                    prompt: line.seq,
                    steps: Steps::of_prompt(path, at),
                    parts: Vec::new(),
                });
            }
        }
        self.read = path.len();
        for work in &mut self.prompts {
            work.part_again();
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
            let parts = work.parts.iter_mut().rev();
            parts.map(|part| (steps[part.steps.start].seq, part))
        });
        let asks = parts.find_map(|(first_step, part)| {
            let snapshots = part.facts.snapshots.as_ref()?;
            if snapshots.is_empty() || part.asked.as_ref() == Some(snapshots) {
                return None;
            }
            part.asked = Some(snapshots.clone());
            Some(FilesOfPart {
                first_step,
                snapshots: snapshots.clone(),
            })
        });
        self.is_reading = asks.is_some();
        asks
    }

    /// Takes in what came of reading the files `of` a part, or none when nobody can tell. After a read
    /// that failed they are asked for again, a few times at most.
    pub(crate) fn files_read(
        &mut self,
        of: &FilesOfPart,
        read: Result<Option<PartChanges>, CheckpointFailure>,
    ) {
        self.is_reading = false;
        for work in &mut self.prompts {
            let steps = work.steps.all();
            let mut parts = work.parts.iter_mut();
            if let Some(part) = parts.find(|part| steps[part.steps.start].seq == of.first_step) {
                part.files_read(read);
                return;
            }
        }
    }

    /// The parts as the screen shows them among `items`, in their order. `item_of` finds the item that a
    /// line brought, and `works` is whether Halter works now.
    pub(crate) fn shown(
        &self,
        items: &[Item],
        item_of: impl Fn(u64) -> Option<usize>,
        works: bool,
    ) -> Vec<ShownPart> {
        let mut shown = Vec::new();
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
                shown.push(part.shown(steps, &places, range, items, is_live));
                start = last + 1;
            }
        }
        shown
    }
}

impl WorkOnPrompt {
    /// Parts the steps again and works out the facts of each part.
    fn part_again(&mut self) {
        let mut before = std::mem::take(&mut self.parts);
        let parts = parts_by_checks(self.steps.all()).into_iter().map(|steps| {
            let same = before.iter().position(|it| it.steps.start == steps.start);
            let (asked, failed_reads, files) = match same.map(|at| before.swap_remove(at)) {
                Some(part) => (part.asked, part.failed_reads, part.files),
                None => (None, 0, Files::NotRead),
            };
            Part {
                facts: part_facts(&self.steps, steps.clone()),
                steps,
                asked,
                failed_reads,
                files,
            }
        });
        self.parts = parts.collect();
    }
}

impl Part {
    fn files_read(&mut self, read: Result<Option<PartChanges>, CheckpointFailure>) {
        match read {
            Ok(changes) => {
                self.failed_reads = 0;
                self.files = changes.map_or(Files::NotKnown, Files::Read);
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
        let can_be_lost = steps.iter().any(Step::may_change_files);
        let files = match self.facts.snapshots {
            Some(_) => self.files.clone(),
            // A step that only looks at something has no snapshot to miss.
            None if can_be_lost => Files::NotKnown,
            None => Files::NotRead,
        };
        let own = places.iter().map(|&place| &items[place]);
        let (edited, edited_lines) = edits(own.clone());
        let (names, more, lines) = match &files {
            Files::Read(read) => {
                let hides_some = read.may_be_more || read.more > 0;
                let lines = counted(&read.files);
                let lines = match lines {
                    Some((added, removed)) if hides_some => {
                        Some(ShownChanges::AtLeast { added, removed })
                    }
                    Some((added, removed)) => Some(ShownChanges::Lines { added, removed }),
                    None => hides_some.then_some(ShownChanges::NotKnown),
                };
                (names_of(&read.files), read.more, lines)
            }
            Files::NotKnown if can_be_lost => (edited, 0, Some(ShownChanges::NotKnown)),
            Files::NotRead | Files::NotKnown => (edited, 0, edited_lines),
        };
        let not_passed: BTreeMap<_, _> = self
            .facts
            .not_passed
            .iter()
            .filter(|failure| !failure.fails_again)
            .filter_map(|failure| {
                let at = failure.step - self.steps.start;
                let place = places.get(at)?;
                let shown = ShownFailure {
                    times: failure.times,
                    result: steps[at].result,
                };
                Some((*place, shown))
            })
            .collect();
        let stays =
            |place: &usize| not_passed.contains_key(place) || stays_in_sight(&items[*place]);
        ShownPart {
            title: title_words(&Done {
                changed: names,
                more_changed: more,
                steps,
                items: own.collect(),
            }),
            standing: if is_live {
                Standing::Live
            } else if self.facts.not_passed.is_empty() {
                Standing::Over
            } else {
                Standing::NotPassed
            },
            changes: lines,
            tests: self.facts.last_test_run.and_then(|run| {
                let result = steps[run.step - self.steps.start].result?;
                result.tests.is_some().then_some(ShownTests {
                    result,
                    passed_later: run.passed_later,
                })
            }),
            steps: steps.len(),
            in_sight: range.clone().filter(stays).collect(),
            not_passed,
            items: range,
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

/// Whether `item` needs the user, or is what runs, so that it stays in sight in a closed part.
fn stays_in_sight(item: &Item) -> bool {
    match item {
        Item::Notice { .. } | Item::Message { .. } | Item::Rewound { .. } => true,
        Item::NotRun { status, .. } => *status == ToolStatus::RefusedByBoundary,
        Item::Command { end, .. } | Item::Edit { end, .. } => end
            .as_ref()
            .is_none_or(|end| end.status == ToolStatus::RefusedByBoundary),
        Item::Prompt { .. } | Item::Reply { .. } | Item::End { .. } => false,
    }
}

/// The names of the files that the edits among `items` changed, each once, with the lines of them all.
fn edits<'a>(items: impl Iterator<Item = &'a Item>) -> (Vec<String>, Option<ShownChanges>) {
    let mut names: Vec<String> = Vec::new();
    let mut lines = None;
    for item in items {
        if let Item::Edit {
            path,
            diff: Some(diff),
            ..
        } = item
        {
            if !names.contains(path) {
                names.push(path.clone());
            }
            let (added, removed) = lines.unwrap_or_default();
            lines = Some((added + diff.added, removed + diff.removed));
        }
    }
    let lines = lines.map(|(added, removed)| ShownChanges::Lines { added, removed });
    (names, lines)
}

/// The paths of `files`, the one that changed most first.
fn names_of(files: &[ChangedFile]) -> Vec<String> {
    let mut files: Vec<_> = files.iter().collect();
    let changed = |file: &ChangedFile| file.lines.map_or(0, |lines| lines.added + lines.removed);
    files.sort_by_key(|file| std::cmp::Reverse(changed(file)));
    files.into_iter().map(|file| file.path.clone()).collect()
}

/// The lines added to and removed from all `files` that have a count, or none when none has.
fn counted(files: &[ChangedFile]) -> Option<(usize, usize)> {
    let lines = files.iter().filter_map(|file| file.lines);
    lines
        .map(|lines| (lines.added, lines.removed))
        .reduce(|sum, lines| (sum.0 + lines.0, sum.1 + lines.1))
}

#[cfg(test)]
mod tests {
    use halter_core::rewind::part_changes::ChangedLines;
    use ratatui::text::Line as Row;
    use serde_json::json;

    use super::*;
    use crate::ui::item_lines::ItemLook;
    use crate::ui::layout::{Layout, Spacing, View};
    use crate::ui::sample::{
        call_finished, command_started, line, own_call_started, prompt_ended, prompt_started,
        reply, session_started, turn_started,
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
        let look = ItemLook {
            width: 100,
            layout: Layout {
                view: View::Summary,
                spacing: Spacing::Compact,
                picture_hint: None,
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
    fn a_failure_stays_in_sight_with_its_reason_until_the_command_passes() {
        let mut state = at_work();
        let error = "src/a.rs: reading\nerror: no such function\nwarning: stopped";
        for _ in 0..3 {
            run(&mut state, "cargo build", error, 101, None);
        }
        let standing = [
            "│ $ cargo build ✗ failed 3 times after 0.4s",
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
            state.part_read(&files, Err(CheckpointFailure::TimedOut));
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
                "◈ check make test ✗ failed after 2.0s",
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
                "◈ check make test ✓ finished in 2.0s",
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
            [
                "● Nothing is to be done.",
                "◈ check make test ✓ finished in 2.0s",
            ]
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
        state.part_read(&first, Ok(Some(changed(&files))));
        assert_eq!(rows(&state)[0], "◐ Changed b.py and a.py +5 −2 2 steps");

        let second = asked(&mut state).expect("the part has gained a step");
        assert_ne!(second, first);
        let files = [
            ("a.py", Some((1, 0))),
            ("logo.png", None),
            ("b.py", Some((4, 2))),
        ];
        state.part_read(&second, Ok(Some(changed(&files))));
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

        let newest = asked(&mut state).unwrap();
        state.part_read(&newest, Ok(Some(changed(&[("new.py", Some((3, 0)))]))));
        let oldest = asked(&mut state).unwrap();
        state.part_read(&oldest, Ok(Some(changed(&[("old.py", Some((1, 1)))]))));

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
        state.part_read(&first, Ok(Some(files)));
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
            state.part_read(&files, Ok(Some(read)));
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

        state.part_read(&files, Ok(None));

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
        state.part_read(&files, Ok(None));
        assert_eq!(
            rows(&state)[0],
            "▪ Ran python3 make.py changes not known 1 step"
        );

        // Nothing changed that a snapshot covers, and the folder holds what none covers.
        let part_of_it = PartChanges {
            may_be_more: true,
            ..PartChanges::default()
        };
        state.part_read(&files, Ok(Some(part_of_it)));
        assert_eq!(
            rows(&state)[0],
            "▪ Ran python3 make.py changes not known 1 step"
        );
        // Some files were counted and others were too many to compare.
        let first_of_many = PartChanges {
            more: 7,
            ..changed(&[("a.py", Some((1, 0)))])
        };
        state.part_read(&files, Ok(Some(first_of_many)));
        assert_eq!(
            rows(&state)[0],
            "▪ Changed a.py and 7 more at least +1 −0 1 step"
        );
        state.part_read(&files, Ok(Some(PartChanges::default())));
        assert_eq!(rows(&state)[0], "▪ Ran python3 make.py 1 step");

        let mut state = at_work();
        run(&mut state, "cat notes.txt", "a note", 0, None);
        end(&mut state);
        assert_eq!(rows(&state)[0], "▪ Read notes.txt 1 step");
    }
}
