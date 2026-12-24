//! Checks the faults an inspector reports against its own record: whether the task says what they
//! break, and whether the command that shows them ran and printed what they quote.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::ToInspect;
use crate::added_tool::{AddedTool, OwnTool, ToolRunner};
use crate::attached_files::own_words;
use crate::digest::in_workspace;
use crate::event::{Line, ToolStatus};
use crate::inspection::{Broken, DroppedFault, Fault, NotShown};
use crate::model::Block;
use crate::past_calls::{PastCall, past_calls};
use crate::project_instructions::ProjectInstructions;
use crate::test_file::is_test_file;
use crate::tool::ToolSpec;
use crate::tool_call::{Checked, check};
use crate::tool_word::ToolWord;

/// The name of the tool that reports a fault.
pub(crate) const REPORT: &str = "report_finding";

/// The fewest characters the quoted words of the task may have, so that a quote such as `the` backs
/// no fault. Spaces and marks don't count.
const FEWEST_CHARACTERS: usize = 5;

/// The marks of Markdown, which a quote may leave out or add.
const MARKDOWN_MARKS: [char; 8] = ['*', '_', '`', '#', '>', '~', '|', '\\'];

/// The tool with which the inspector of `work` reports a fault.
pub(crate) fn report_tool(work: Arc<ToInspect>) -> AddedTool {
    let text = |description: &str| json!({"type": "string", "description": description});
    let mut input_schema = json!({
        "type": "object",
        "properties": {
            "problem": text("What is wrong, in one or two sentences."),
            "task_words": text(
                "The words of the user or of the project's instructions that the work breaks, \
                 copied exactly. Leave this out only when you give a test_file."
            ),
            "test_file": text(
                "The path of one of the project's own tests that fails and that was there before \
                 the work."
            ),
            "command": text("The command that shows it, as you ran it."),
            "printed": text(
                "What that command printed that shows it, copied exactly from its result. The line \
                 with its exit code counts too."
            )
        },
        "required": ["problem", "command", "printed"],
        "additionalProperties": false
    });
    input_schema.sort_all_objects();
    AddedTool {
        spec: ToolSpec {
            name: REPORT.to_owned(),
            description: "Report one fault of the work. Halter checks that the task says what the \
                 work breaks, and that your command ran and printed what you quote."
                .to_owned(),
            input_schema,
        },
        server: None,
        own: Some(OwnTool::ReportFinding),
        word: ToolWord::Read,
        writes_workspace: false,
        limit: Duration::from_secs(10),
        runner: ToolRunner::Report(work),
    }
}

/// What the call that reports the fault in `input` answers with, by the record `lines` of the
/// inspection so far. An error when the fault does not count.
pub(crate) fn answer_to_a_report(
    input: &Value,
    lines: &[Line],
    work: &ToInspect,
) -> Result<String, String> {
    let fault = fault_in(input, work)?;
    let path: Vec<&Line> = lines.iter().collect();
    let commands = commands_on(&path);
    match shown(fault, &path, &commands, work) {
        Ok(_) => Ok("The fault is noted.".to_owned()),
        Err(dropped) => Err(why_not(dropped.because).to_owned()),
    }
}

/// The faults that the inspection with the record `lines` reported: those it showed, and those that
/// don't count. A fault reported twice is there once.
pub(crate) fn faults_in(lines: &[Line], work: &ToInspect) -> (Vec<Fault>, Vec<DroppedFault>) {
    let path: Vec<&Line> = lines.iter().collect();
    let calls = past_calls(&path);
    let commands = commands_on(&path);
    let (mut kept, mut dropped) = (Vec::new(), Vec::new());
    for (ended, call) in &calls {
        let Some(input) = report_input(call) else {
            continue;
        };
        let Ok(fault) = fault_in(input, work) else {
            continue;
        };
        // A command that ran only after the report didn't show it.
        let before = commands.partition_point(|command| command.ended < *ended);
        match shown(fault, &path, &commands[..before], work) {
            Ok(fault) if !kept.contains(&fault) => kept.push(fault),
            Err(fault) if !dropped.contains(&fault) => dropped.push(fault),
            Ok(_) | Err(_) => {}
        }
    }
    (kept, dropped)
}

/// The input of `call` when it reported a fault.
fn report_input<'a>(call: &PastCall<'a>) -> Option<&'a Value> {
    match call.block {
        Block::ToolCall { name, input, .. } if name == REPORT && call.started => Some(input),
        _ => None,
    }
}

/// The fault that a report with `input` is about, or what the input lacks. One that names both the
/// words of the task and a test rests on the test when the task does not say those words.
fn fault_in(input: &Value, work: &ToInspect) -> Result<Fault, String> {
    let given = |name: &str| {
        let text = input.get(name).and_then(Value::as_str).map(str::trim);
        text.filter(|text| !text.is_empty()).map(str::to_owned)
    };
    let needed = |name: &str| {
        given(name).ok_or_else(|| format!("Nothing is noted: the report has no `{name}`."))
    };
    let broken = match (given("task_words"), given("test_file")) {
        (Some(words), None) => Broken::Words(words),
        (Some(words), Some(_)) if work.says(&words) => Broken::Words(words),
        (_, Some(file)) => Broken::TestFile(file),
        (None, None) => {
            return Err(
                "Nothing is noted: the report has neither `task_words` nor a `test_file`."
                    .to_owned(),
            );
        }
    };
    Ok(Fault {
        broken,
        problem: needed("problem")?,
        command: needed("command")?,
        printed: needed("printed")?,
    })
}

/// A command that ran in an inspection.
struct Ran<'a> {
    /// The number of the line that holds its result.
    ended: u64,
    command: String,
    output: &'a str,
    exit_code: Option<i32>,
}

impl Ran<'_> {
    /// Whether it shows with `printed` that the test `file` fails: it names the file, and it failed
    /// or printed so. The end of a pipe such as `pytest | tail` hides that a test failed, so the exit
    /// code alone would not do.
    fn shows_failing(&self, file: &str, printed: &str) -> bool {
        let file = file.split("::").next().unwrap_or(file);
        let name = Path::new(file).file_stem().unwrap_or_default();
        let name = name.to_string_lossy();
        let printed = printed.to_lowercase();
        (self.command.contains(&*name) || self.output.contains(&*name))
            && (self.exit_code != Some(0)
                || ["fail", "error"].iter().any(|word| printed.contains(word)))
    }
}

/// The commands on `path` that ran, in the order they ended.
fn commands_on<'a>(path: &[&'a Line]) -> Vec<Ran<'a>> {
    let calls = past_calls(path);
    let ran = calls.iter().filter(|(_, call)| did_run(call.status));
    ran.filter_map(|(ended, call)| {
        let Block::ToolCall { name, input, .. } = call.block else {
            return None;
        };
        match check(name, input) {
            Checked::Shell { command, .. } => Some(Ran {
                ended: *ended,
                command,
                output: call.output,
                exit_code: call.exit_code,
            }),
            _ => None,
        }
    })
    .collect()
}

/// Whether a command that ended as `status` ran, so that its output is its own.
fn did_run(status: ToolStatus) -> bool {
    match status {
        ToolStatus::Completed | ToolStatus::TimedOut => true,
        ToolStatus::Failed
        | ToolStatus::Cancelled
        | ToolStatus::NotRun
        | ToolStatus::Rejected
        | ToolStatus::Unknown
        | ToolStatus::RefusedByBoundary => false,
    }
}

/// The `fault` with its command as it ran, or the fault as it was reported and why it does not count.
fn shown(
    mut fault: Fault,
    path: &[&Line],
    commands: &[Ran<'_>],
    work: &ToInspect,
) -> Result<Fault, DroppedFault> {
    let because = match &fault.broken {
        Broken::Words(words) if !work.says(words) => Some(NotShown::WordsNotInTask),
        Broken::TestFile(file) if !work.had_test(&in_workspace(path, file)) => {
            Some(NotShown::TestNotThereBefore)
        }
        Broken::Words(_) | Broken::TestFile(_) => None,
    };
    if let Some(because) = because {
        return Err(DroppedFault { because, fault });
    }
    // The model may leave out a part such as `cd` into the project.
    let reported = spaced_once(&fault.command);
    let mut ran = commands
        .iter()
        .filter(|ran| spaced_once(&ran.command).contains(&reported))
        .peekable();
    if ran.peek().is_none() {
        let because = NotShown::CommandNotRun;
        return Err(DroppedFault { because, fault });
    }
    let printed = spaced_once(&fault.printed);
    match ran.find(|ran| spaced_once(ran.output).contains(&printed)) {
        Some(ran)
            if matches!(&fault.broken, Broken::TestFile(file)
                if !is_test_file(file) || !ran.shows_failing(file, &printed)) =>
        {
            let because = NotShown::TestNotFailing;
            Err(DroppedFault { because, fault })
        }
        Some(ran) => {
            fault.command.clone_from(&ran.command);
            Ok(fault)
        }
        None => Err(DroppedFault {
            because: NotShown::OutputNotPrinted,
            fault,
        }),
    }
}

impl ToInspect {
    /// Whether `words` stand in what the user wrote or in the project's instructions. Case, spacing
    /// and Markdown marks don't count. A file that came with a message or a skill can hold anybody's
    /// words, so what they say backs no fault.
    fn says(&self, words: &str) -> bool {
        let words = folded(words);
        let instructions = match &self.project_instructions {
            Some(ProjectInstructions::Read { text, .. }) => Some(text),
            Some(ProjectInstructions::NotUsed { .. }) | None => None,
        };
        words.chars().count() >= FEWEST_CHARACTERS
            && self
                .messages
                .iter()
                .map(|message| own_words(message))
                .chain(instructions.map(String::as_str))
                .any(|text| folded(text).contains(&words))
    }

    /// Whether the project had the test `file` before the work. A name behind `::`, which picks one
    /// test of the file, does not count.
    fn had_test(&self, file: &str) -> bool {
        let file = file.split("::").next().unwrap_or(file);
        self.files_before.contains(file)
    }
}

/// `text` in lower case with no spaces and no marks, and with every quotation mark of one kind.
fn folded(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_whitespace() && !MARKDOWN_MARKS.contains(character))
        .map(|character| match character {
            '“' | '”' => '"',
            '‘' | '’' => '\'',
            other => other,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// `text` with one space in place of every run of spaces and line breaks.
fn spaced_once(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Why a fault does not count, for the inspector, with what would make it count.
fn why_not(because: NotShown) -> &'static str {
    match because {
        NotShown::WordsNotInTask => {
            "Not noted: these words are neither in the user's messages nor in the project's \
             instructions. If the user asked for this, report it again with the words copied \
             exactly. If not, it is no fault."
        }
        NotShown::TestNotThereBefore => {
            "Not noted: the project had no such file before the work. A test that came with the \
             work, or one of yours, needs the user's words that it stands for."
        }
        NotShown::TestNotFailing => {
            "Not noted: nothing shows that a test in this file fails. Run it, then report the fault \
             with the command and the lines that say that it failed."
        }
        NotShown::CommandNotRun => {
            "Not noted: you ran no such command. Run it, then report the fault with the command \
             and what it printed."
        }
        NotShown::OutputNotPrinted => {
            "Not noted: the command's result does not hold what you quote. Report it again with \
             one part of the result copied exactly, with nothing left out in the middle."
        }
    }
}
