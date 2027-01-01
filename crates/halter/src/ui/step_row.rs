//! Turns a step into one row: its mark, the start of its text, and how it ended at the right edge.

use halter_core::event::ToolStatus;
use jiff::Timestamp;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::command_words::{fewest_words, result_words};
use crate::ui::edit_diff::EditDiff;
use crate::ui::item_lines::{INSET, MARGIN, TEXT_START, display_width, duration, plain};
use crate::ui::part_title::{WIDE_FROM, line_counts};
use crate::ui::run_parts::{FailureNow, FilesOfCommand, ShownFailure};
use crate::ui::state::{StepEnd, seconds_between};
use crate::ui::step_lines::{CUT_OFF, Unended, cut, job_result, outcome, took};
use crate::ui::theme::{Theme, marks};

/// The columns kept free between a step's text and its result.
pub(crate) const GAP: usize = 2;

/// The columns that the words of a row keep beside its result, where they are that long.
const LEAST_WORDS_WIDTH: usize = 7;

/// The widest a command's reason for not ending on its own gets, so the command beside it
/// still shows.
const REASON_WIDTH: usize = 40;

/// From this many failed runs of a command in a row on, the last one says how many there were.
const MANY_FAILURES: usize = 3;

/// How wide the time of a step gets, so that the times stand under each other.
pub(crate) const TIME_WIDTH: usize = 5;

/// What is known of a command besides what its own step says.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct KnownOfCommand<'a> {
    /// What came of it since, when it failed.
    pub(crate) failure: Option<&'a ShownFailure>,
    /// The files that it changed, if it changed any.
    pub(crate) changed: Option<&'a FilesOfCommand>,
}

/// A command's row: its label, the files that it changed and how it ended, or how long it has run.
pub(crate) fn command_row(
    (mark, label): (&'static str, &str),
    started: Timestamp,
    end: Option<&StepEnd>,
    unended: Unended,
    known: KnownOfCommand<'_>,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let mut result = match (end, unended) {
        (None, Unended::Running(now)) => vec![
            Span::styled("running", Style::new().fg(theme.teal)),
            Span::styled(
                format!(" for {}", duration(seconds_between(started, now))),
                Style::new().fg(theme.faint),
            ),
        ],
        (None, Unended::CutOff) => vec![cut_off(theme)],
        (Some(end), _) => command_result((mark, label), end, known.failure, width, theme),
    };
    let words = Span::styled(first_line(label), Style::new().fg(theme.text));
    if let (Some(FilesOfCommand::Read(changed)), Some(_)) = (known.changed, end) {
        let room = changed_room(&words.content, &result, width);
        let mut says = changed.words(theme).into_iter();
        if let Some(mut says) = says.find(|says| spans_width(says) <= room) {
            says.push(Span::raw(" ".repeat(GAP)));
            result.splice(0..0, says);
        }
    }
    step_row((mark, theme.teal), &words, result, width)
}

/// The columns for the files that a command changed, between its `words` and its `result`. The words
/// keep half of the row if they are that long.
fn changed_room(words: &str, result: &[Span], width: usize) -> usize {
    let least = width.saturating_sub(TEXT_START + MARGIN) / 2;
    result_room(words, least, width).saturating_sub(spans_width(result) + GAP)
}

/// How a command ended, what its failure came to since and how long it ran, each in words of its own, so
/// that a narrow row can leave out the last ones.
fn command_result(
    (mark, label): (&'static str, &str),
    end: &StepEnd,
    failure: Option<&ShownFailure>,
    width: usize,
    theme: &Theme,
) -> Vec<Span<'static>> {
    let job = job_outcome((mark, label), end, failure, theme);
    let is_job = job.is_some();
    let Some((words, colour)) = job.or_else(|| outcome(label, mark, end, theme)) else {
        let time = took(end, "").map(|time| format!("{time:>TIME_WIDTH$}"));
        let (words, colour) = match time {
            Some(time) => (time, theme.faint),
            None => ("finished".to_owned(), theme.quiet),
        };
        return vec![Span::styled(words, Style::new().fg(colour))];
    };
    let (words, since, colour) = match failure {
        Some(failure) => with_what_came_of_it(words, failure, colour, theme),
        None => (words, None, colour),
    };
    let words = cut(&words, REASON_WIDTH);
    let has_time = !is_job && width >= WIDE_FROM - INSET;
    let time = took(end, &words).filter(|_| has_time);
    let time = time.map(|time| format!("  {time:>TIME_WIDTH$}"));
    let words = [Some(words), since].into_iter().flatten();
    let words = words.map(|words| Span::styled(words, Style::new().fg(colour)));
    let time = time.map(|time| Span::styled(time, Style::new().fg(theme.faint)));
    words.chain(time).collect()
}

/// The `words` in their `colour` on a command that failed, and what to add on what came of it.
fn with_what_came_of_it(
    words: String,
    failure: &ShownFailure,
    colour: Color,
    theme: &Theme,
) -> (String, Option<String>, Color) {
    let since = match failure.now {
        FailureNow::Stands { times } if times < MANY_FAILURES => None,
        FailureNow::Stands { times } if words.ends_with("failed") => {
            Some(format!(" {times} times"))
        }
        FailureNow::Stands { times } => Some(format!(", failed {times} times")),
        FailureNow::PassedLater => Some(", passed later".to_owned()),
        FailureNow::Settled => None,
    };
    if !failure.is_settled() {
        return (words, since, colour);
    }
    let fewest = failure.result.as_ref().map(fewest_words);
    let fewest = fewest.map(|fewest| format!("{} {fewest}", marks::FAILED));
    (fewest.unwrap_or(words), since, theme.faint)
}

/// How the background job ended that the call `label` started or waited for, or none for another
/// command. The step that started a job that failed since then says so.
fn job_outcome(
    (mark, label): (&'static str, &str),
    end: &StepEnd,
    failure: Option<&ShownFailure>,
    theme: &Theme,
) -> Option<(String, Color)> {
    let (sign, words, colour) = job_result(label, mark, end, theme)?;
    let (sign, words, colour) = match failure.map(|failure| &failure.result) {
        Some(Some(result)) => (marks::FAILED, result_words(result), theme.red),
        Some(None) => (marks::FAILED, "failed".to_owned(), theme.red),
        None => (sign, words, colour),
    };
    Some((format!("{sign} {words}").trim_start().to_owned(), colour))
}

/// An edit's row: the path and the lines added and removed, or that it failed or was refused.
pub(crate) fn edit_row(
    path: &str,
    diff: Option<&EditDiff>,
    end: Option<&StepEnd>,
    unended: Unended,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let result = match (end, diff) {
        (None, _) => vec![match unended {
            Unended::Running(_) => Span::styled("editing", Style::new().fg(theme.teal)),
            Unended::CutOff => cut_off(theme),
        }],
        (Some(_), Some(diff)) => line_counts(diff.added, diff.removed, theme),
        (Some(end), None) => {
            let is_refused = end.status == ToolStatus::RefusedByBoundary;
            let word = if is_refused { "refused" } else { "failed" };
            vec![Span::styled(
                format!("{} {word}", marks::FAILED),
                Style::new().fg(theme.red),
            )]
        }
    };
    let words = Span::styled(first_line(path), Style::new().fg(theme.text));
    step_row((marks::EDIT, theme.teal), &words, result, width)
}

/// The row of a call of the tool `name` that never ran, which ended with `status`.
pub(crate) fn not_run_row(
    (name, input): (&str, &str),
    status: ToolStatus,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let (result, colour) = if status == ToolStatus::RefusedByBoundary {
        (format!("{} refused", marks::FAILED), theme.red)
    } else {
        ("not run".to_owned(), theme.amber)
    };
    let words = first_line(&asked_words(name, input));
    let words = Span::styled(words, Style::new().fg(theme.text));
    let result = vec![Span::styled(result, Style::new().fg(colour))];
    step_row((marks::NOTICE, theme.amber), &words, result, width)
}

/// What a call of the tool `name` asked for with `input`: the command itself for the shell, and the name
/// before the input for another tool.
pub(crate) fn asked_words(name: &str, input: &str) -> String {
    let input_of_shell = (name == "shell").then(|| serde_json::from_str::<Value>(input));
    let command = input_of_shell.and_then(Result::ok);
    match command.as_ref().map(|input| &input["command"]) {
        Some(Value::String(command)) => command.clone(),
        _ => format!("{name} {input}"),
    }
}

/// The same with all that it asked for, so a call of the shell that gave more than its command shows its
/// whole input.
pub(crate) fn asked_in_full(name: &str, input: &str) -> String {
    let fields = serde_json::from_str::<serde_json::Map<String, Value>>(input);
    if fields.is_ok_and(|fields| fields.len() > 1) {
        return format!("{name} {input}");
    }
    asked_words(name, input)
}

/// The result of a step that never ended.
fn cut_off(theme: &Theme) -> Span<'static> {
    Span::styled(
        format!("{} {CUT_OFF}", marks::FAILED),
        Style::new().fg(theme.red),
    )
}

/// The first line of a text, with the folded mark when more follows.
pub(crate) fn first_line(text: &str) -> String {
    let text = plain(text.trim());
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default().to_owned();
    if lines.next().is_some() {
        format!("{first}{}", marks::FOLDED)
    } else {
        first
    }
}

/// The columns that `spans` take.
pub(crate) fn spans_width(spans: &[Span]) -> usize {
    spans.iter().map(Span::width).sum()
}

/// The columns that the result beside `words` gets in a window `width` columns wide, where the words keep
/// `least` columns if they are that long.
pub(crate) fn result_room(words: &str, least: usize, width: usize) -> usize {
    let kept = display_width(words).min(least);
    width.saturating_sub(TEXT_START + MARGIN + GAP + kept)
}

/// `result` without its last words where it is wider than `room`, and cut when its first ones still are.
fn cut_result(mut result: Vec<Span<'static>>, room: usize) -> Vec<Span<'static>> {
    while result.len() > 1 && spans_width(&result) > room {
        result.pop();
    }
    if let [only] = result.as_mut_slice() {
        only.content = cut(&only.content, room).into();
    }
    result
}

/// One row: its mark, the words cut to fit, and the result at the right edge. When the window is too
/// narrow for both, the words give way down to their first ones, and then the result does.
pub(crate) fn step_row(
    (mark, colour): (&'static str, Color),
    words: &Span<'static>,
    result: Vec<Span<'static>>,
    width: usize,
) -> Line<'static> {
    let result = cut_result(
        result,
        result_room(&words.content, LEAST_WORDS_WIDTH, width),
    );
    let result_width = spans_width(&result);
    let room = width.saturating_sub(TEXT_START + MARGIN);
    let words_room = if result.is_empty() {
        room
    } else {
        room.saturating_sub(result_width + GAP)
    };
    let mut spans = vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(mark, Style::new().fg(colour).add_modifier(Modifier::BOLD)),
        Span::raw("  "),
    ];
    if words_room > 0 {
        let cut_to_fit = cut(&words.content, words_room);
        let gap = room.saturating_sub(display_width(&cut_to_fit) + result_width);
        spans.push(Span::styled(cut_to_fit, words.style));
        spans.push(Span::raw(" ".repeat(gap)));
    }
    spans.extend(result);
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use halter_core::command_result::CommandResult;
    use halter_core::event::ToolStatus;

    use super::*;
    use crate::ui::sample::changed_files;
    use crate::ui::theme::DARK;

    fn at(time: &str) -> Timestamp {
        format!("2027-01-10T09:00:{time}Z").parse().unwrap()
    }

    fn ended(exit_code: Option<i32>, status: ToolStatus) -> StepEnd {
        StepEnd {
            status,
            exit_code,
            duration_ms: Some(800),
            output: format!("exit code {}\nF.", exit_code.unwrap_or_default()),
            bytes_left_out: 0,
            result: (status == ToolStatus::Completed)
                .then_some(exit_code)
                .flatten()
                .map(|code| CommandResult::new("make", code, "")),
            passed: status == ToolStatus::Completed && exit_code == Some(0),
            picture: None,
            page: None,
            outside_source: None,
        }
    }

    #[test]
    fn a_command_ends_at_the_right_margin_with_how_it_ended() {
        let line = command_row(
            (marks::COMMAND, "python3 -m pytest"),
            at("00"),
            Some(&ended(Some(1), ToolStatus::Completed)),
            Unended::Running(at("05")),
            KnownOfCommand::default(),
            60,
            &DARK,
        )
        .to_string();

        assert_eq!(line.trim_end(), line, "no space after the result");
        assert_eq!(line.chars().count(), 60 - MARGIN);
        assert!(line.starts_with("   $  python3 -m pytest "), "{line}");
        assert!(line.ends_with("✗ exit code 1   0.8s"), "{line}");
    }

    #[test]
    fn a_running_command_counts_its_seconds() {
        let line = command_row(
            (marks::COMMAND, "cargo test"),
            at("00"),
            None,
            Unended::Running(at("07")),
            KnownOfCommand::default(),
            60,
            &DARK,
        )
        .to_string();

        assert!(line.ends_with("running for 7s"), "{line}");
    }

    #[test]
    fn a_long_command_is_cut_and_its_result_kept() {
        let long = "x".repeat(200);

        let line = command_row(
            (marks::COMMAND, &long),
            at("00"),
            Some(&ended(Some(0), ToolStatus::Completed)),
            Unended::Running(at("05")),
            KnownOfCommand::default(),
            60,
            &DARK,
        )
        .to_string();

        assert!(line.contains("x…   0.8s"), "two columns part them: {line}");
        assert_eq!(line.chars().count(), 60 - MARGIN);
    }

    #[test]
    fn a_command_that_did_not_exit_says_why() {
        let end = StepEnd {
            result: None,
            passed: false,
            status: ToolStatus::TimedOut,
            exit_code: None,
            duration_ms: Some(30_020),
            output: "timed out after 30 s and was stopped\nslow".to_owned(),
            bytes_left_out: 0,
            picture: None,
            page: None,
            outside_source: None,
        };

        let line = command_row(
            (marks::COMMAND, "sleep 99"),
            at("00"),
            Some(&end),
            Unended::Running(at("40")),
            KnownOfCommand::default(),
            60,
            &DARK,
        )
        .to_string();

        assert!(
            line.ends_with("✗ timed out after 30s and was stopped"),
            "{line}"
        );
    }

    #[test]
    fn an_edit_shows_its_counts_or_that_it_failed() {
        let diff = EditDiff {
            added: 14,
            removed: 2,
            rows: Vec::new(),
        };
        let done = ended(Some(0), ToolStatus::Completed);

        let counted = edit_row(
            "src/dates.py",
            Some(&diff),
            Some(&done),
            Unended::CutOff,
            60,
            &DARK,
        )
        .to_string();
        let failed = edit_row(
            "src/dates.py",
            None,
            Some(&done),
            Unended::CutOff,
            60,
            &DARK,
        )
        .to_string();

        assert!(counted.ends_with("+14 −2"), "{counted}");
        assert!(failed.ends_with("✗ failed"), "{failed}");
    }

    #[test]
    fn a_command_names_the_files_it_changed_where_there_is_room() {
        let files = changed_files(&[("tests/test_dates.py", Some("a\n"), Some("a\nb\n"))]);
        let files = FilesOfCommand::Read(Arc::new(files));
        let passed = ended(Some(0), ToolStatus::Completed);
        let failed = ended(Some(1), ToolStatus::Completed);
        let script = "python3 script, 9 lines";
        let long = "sed -i s/a/b/ tests/test_dates.py && python3 -m pytest -q tests/test_dates.py";
        for (command, end, width, shown) in [
            (
                script,
                &passed,
                90,
                "  changed tests/test_dates.py +1 −0   0.8s",
            ),
            (
                script,
                &passed,
                74,
                "  changed tests/test_dates.py +1 −0   0.8s",
            ),
            (script, &passed, 73, "  changed test_dates.py +1 −0   0.8s"),
            (script, &passed, 50, "lines      +1 −0   0.8s"),
            (script, &passed, 37, "…  +1 −0   0.8s"),
            (script, &passed, 30, "…   0.8s"),
            (
                script,
                &failed,
                90,
                "  changed tests/test_dates.py +1 −0  ✗ exit code 1   0.8s",
            ),
            (long, &passed, 90, "…  changed test_dates.py +1 −0   0.8s"),
        ] {
            let known = KnownOfCommand {
                failure: None,
                changed: Some(&files),
            };
            let called = (marks::COMMAND, command);
            let over = Unended::CutOff;
            let line = command_row(called, at("00"), Some(end), over, known, width, &DARK);
            let line = line.to_string();
            assert!(line.ends_with(shown), "{width}: {line}");
            assert_eq!(line.chars().count(), width - MARGIN, "{line}");
        }
    }

    #[test]
    fn a_narrow_window_keeps_the_start_of_the_command_and_of_its_result() {
        let many = ShownFailure {
            result: None,
            now: FailureNow::Stands { times: 3 },
        };
        let failed = ended(Some(1), ToolStatus::Completed);
        let mut stopped = ended(None, ToolStatus::Failed);
        stopped.output = "could not start the command at all".to_owned();
        for (end, failure, row) in [
            (&failed, None, "   $  cargo build       ✗ exit code 1"),
            (
                &failed,
                Some(&many),
                "   $  cargo build       ✗ exit code 1",
            ),
            (&stopped, None, "   $  cargo …  ✗ could not start the…"),
        ] {
            let line = command_row(
                (marks::COMMAND, "cargo build"),
                at("00"),
                Some(end),
                Unended::Running(at("05")),
                KnownOfCommand {
                    failure,
                    ..KnownOfCommand::default()
                },
                40,
                &DARK,
            );
            assert_eq!(line.to_string(), row);
        }
    }

    /// What the row of `command` says at its end, from the third column after the command on, and whether
    /// that is red.
    fn said(command: &str, end: &StepEnd, failure: Option<&ShownFailure>) -> (String, bool) {
        let called = (marks::COMMAND, command);
        let over = Unended::CutOff;
        let known = KnownOfCommand {
            failure,
            ..KnownOfCommand::default()
        };
        let row = command_row(called, at("00"), Some(end), over, known, 100, &DARK);
        let words = row.spans[5..].iter().map(|span| span.content.as_ref());
        let is_red = row.spans[5].style.fg == Some(DARK.red);
        (words.collect(), is_red)
    }

    #[test]
    fn a_failure_says_how_often_it_came_or_that_the_command_passed_later() {
        let output = "exit code 1\n2 failed, 5 passed in 0.1s";
        let tests = CommandResult::new("pytest", 1, output);
        let mut tested = ended(Some(1), ToolStatus::Completed);
        tested.result = Some(tests);
        let mut unbuilt = ended(Some(1), ToolStatus::Completed);
        let output = "exit code 1\nFAIL\texample.com/dates [build failed]\nFAIL";
        unbuilt.result = Some(CommandResult::new("go test ./...", 1, output));
        let build = ended(Some(1), ToolStatus::Completed);
        for (end, now, words, is_red) in [
            (
                &tested,
                FailureNow::Stands { times: 2 },
                "✗ 2 failed, 5 passed   0.8s",
                true,
            ),
            (
                &tested,
                FailureNow::Stands { times: 3 },
                "✗ 2 failed, 5 passed, failed 3 times   0.8s",
                true,
            ),
            (
                &unbuilt,
                FailureNow::Stands { times: 3 },
                "✗ test run failed 3 times   0.8s",
                true,
            ),
            (
                &tested,
                FailureNow::PassedLater,
                "✗ 2 failed, passed later   0.8s",
                false,
            ),
            (&build, FailureNow::Settled, "✗ exit code 1   0.8s", false),
        ] {
            let result = end.result;
            let failure = ShownFailure { result, now };
            let shown = said("pytest", end, Some(&failure));
            assert_eq!(shown, (words.to_owned(), is_red));
        }
    }

    #[test]
    fn a_step_that_worked_shows_only_its_time_or_that_it_finished() {
        let mut end = ended(Some(0), ToolStatus::Completed);
        assert_eq!(said("make", &end, None).0, " 0.8s");
        end.duration_ms = None;
        assert_eq!(said("make", &end, None).0, "finished");
    }

    #[test]
    fn a_long_reason_is_cut_so_the_command_still_shows() {
        let end = StepEnd {
            result: None,
            passed: false,
            status: ToolStatus::Failed,
            exit_code: None,
            duration_ms: None,
            bytes_left_out: 0,
            output: format!(
                "could not start the command: {}",
                "no such file ".repeat(10)
            ),
            picture: None,
            page: None,
            outside_source: None,
        };

        let line = command_row(
            (marks::COMMAND, "cargo test"),
            at("00"),
            Some(&end),
            Unended::Running(at("05")),
            KnownOfCommand::default(),
            100,
            &DARK,
        )
        .to_string();

        assert!(line.starts_with("   $  cargo test"), "{line}");
        assert!(line.chars().count() <= 100 - MARGIN, "{line}");
    }

    #[test]
    fn the_last_words_of_a_result_stay_when_they_just_fit() {
        let result = || vec![Span::raw("✗ failed"), Span::raw("  0.8s")];
        assert_eq!(cut_result(result(), 14).len(), 2);
        assert_eq!(cut_result(result(), 13).len(), 1);
    }
}
