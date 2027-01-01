//! Turns a step into one row: its mark, the start of its text, and how it ended at the right edge.

use halter_core::command_result::CommandVerdict;
use halter_core::event::ToolStatus;
use jiff::Timestamp;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::command_words::result_words;
use crate::ui::edit_diff::EditDiff;
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, duration, plain};
use crate::ui::part_title::line_counts;
use crate::ui::run_parts::ShownFailure;
use crate::ui::state::{StepEnd, seconds_between};
use crate::ui::step_lines::{CUT_OFF, Unended, cut, job_result, reason, took, verdict_mark};
use crate::ui::theme::{Theme, marks};

/// The columns kept free between a step's text and its result.
const GAP: usize = 2;

/// The columns that the words of a row keep beside its result, where they are that long.
const LEAST_WORDS_WIDTH: usize = 7;

/// The widest a command's reason for not ending on its own gets, so the command beside it
/// still shows.
const REASON_WIDTH: usize = 40;

/// From this many failed runs of a command in a row on, the last one says how many there were.
const MANY_FAILURES: usize = 3;

/// A command's row: the command and how it ended, or how long it has run. `failure` is what is known
/// of it when it failed and nothing since has settled that.
pub(crate) fn command_row(
    (mark, command): (&'static str, &str),
    started: Timestamp,
    end: Option<&StepEnd>,
    unended: Unended,
    failure: Option<&ShownFailure>,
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
        (Some(end), _) => match job_outcome((mark, command), end, failure, theme) {
            Some((mark, words, colour)) => vec![Span::styled(
                format!("{mark} {}", cut(&words, REASON_WIDTH)),
                Style::new().fg(colour),
            )],
            None => command_result(end, theme),
        },
    };
    if let Some(failure) = failure.filter(|failure| failure.times >= MANY_FAILURES) {
        let says_it_failed = result[0].content.ends_with("failed");
        let verb = if says_it_failed { "" } else { ", failed" };
        let words = format!("{verb} {} times", failure.times);
        result.insert(1, Span::styled(words, Style::new().fg(theme.red)));
    }
    let words = Span::styled(first_line(command), Style::new().fg(theme.text));
    step_row((mark, theme.teal), &words, result, width)
}

/// How the background job ended that the call `command` started or waited for, or none for another
/// command. The step that started a job that failed since then says so.
fn job_outcome(
    (mark, command): (&'static str, &str),
    end: &StepEnd,
    failure: Option<&ShownFailure>,
    theme: &Theme,
) -> Option<(&'static str, String, Color)> {
    let of_the_step = job_result(command, mark, end, theme)?;
    let failed = failure.map(|failure| match &failure.result {
        Some(result) => result_words(result),
        None => "failed".to_owned(),
    });
    Some(match failed {
        Some(words) => (marks::FAILED, words, theme.red),
        None => of_the_step,
    })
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

/// The result of a step that never ended.
fn cut_off(theme: &Theme) -> Span<'static> {
    Span::styled(
        format!("{} {CUT_OFF}", marks::FAILED),
        Style::new().fg(theme.red),
    )
}

/// How a command ended, shortly: finished or failed, and how long it ran.
fn command_result(end: &StepEnd, theme: &Theme) -> Vec<Span<'static>> {
    let (words, colour) = if let Some(result) = &end.result {
        let (mark, colour) = verdict_mark(result.verdict, theme);
        let words = match (result.verdict, result.tests) {
            // The exit code shows once the step is open.
            (CommandVerdict::Failed, None) => "failed".to_owned(),
            _ => cut(&result_words(result), REASON_WIDTH),
        };
        (format!("{mark} {words}").trim_start().to_owned(), colour)
    } else if end.passed {
        (format!("{} finished", marks::PASSED), theme.green)
    } else {
        let reason = reason(&end.output);
        // The time goes on in the same row, so a whole sentence loses its full stop.
        let reason = cut(reason.trim_end_matches('.'), REASON_WIDTH);
        (format!("{} {reason}", marks::FAILED), theme.red)
    };
    let took = took(end, &words);
    vec![
        Span::styled(words, Style::new().fg(colour)),
        Span::styled(took, Style::new().fg(theme.faint)),
    ]
}

/// The first line of a text, with the folded mark when more follows.
fn first_line(text: &str) -> String {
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
    use halter_core::command_result::CommandResult;
    use halter_core::event::ToolStatus;

    use super::*;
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
            result: (status == ToolStatus::Completed)
                .then_some(exit_code)
                .flatten()
                .map(|code| CommandResult::new("make", code, "")),
            passed: status == ToolStatus::Completed && exit_code == Some(0),
            picture: None,
            page: None,
        }
    }

    #[test]
    fn a_command_ends_at_the_right_margin_with_how_it_ended() {
        let line = command_row(
            (marks::COMMAND, "python3 -m pytest"),
            at("00"),
            Some(&ended(Some(1), ToolStatus::Completed)),
            Unended::Running(at("05")),
            None,
            60,
            &DARK,
        )
        .to_string();

        assert_eq!(line.trim_end(), line, "no space after the result");
        assert_eq!(line.chars().count(), 60 - MARGIN);
        assert!(line.starts_with("   $  python3 -m pytest "), "{line}");
        assert!(line.ends_with("✗ failed after 0.8s"), "{line}");
    }

    #[test]
    fn a_running_command_counts_its_seconds() {
        let line = command_row(
            (marks::COMMAND, "cargo test"),
            at("00"),
            None,
            Unended::Running(at("07")),
            None,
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
            None,
            60,
            &DARK,
        )
        .to_string();

        assert!(
            line.contains("x…  ✓ finished in 0.8s"),
            "two columns part them: {line}"
        );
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
            picture: None,
            page: None,
        };

        let line = command_row(
            (marks::COMMAND, "sleep 99"),
            at("00"),
            Some(&end),
            Unended::Running(at("40")),
            None,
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
    fn a_narrow_window_keeps_the_start_of_the_command_and_of_its_result() {
        let many = ShownFailure {
            times: 3,
            result: None,
        };
        let failed = ended(Some(1), ToolStatus::Completed);
        let mut stopped = ended(None, ToolStatus::Failed);
        stopped.output = "could not start the command at all".to_owned();
        for (end, failure, row) in [
            (&failed, None, "   $  cargo bui…  ✗ failed after 0.8s"),
            (
                &failed,
                Some(&many),
                "   $  cargo build    ✗ failed 3 times",
            ),
            (&stopped, None, "   $  cargo …  ✗ could not start the…"),
        ] {
            let line = command_row(
                (marks::COMMAND, "cargo build"),
                at("00"),
                Some(end),
                Unended::Running(at("05")),
                failure,
                40,
                &DARK,
            );
            assert_eq!(line.to_string(), row);
        }
    }

    #[test]
    fn a_long_reason_is_cut_so_the_command_still_shows() {
        let end = StepEnd {
            result: None,
            passed: false,
            status: ToolStatus::Failed,
            exit_code: None,
            duration_ms: None,
            output: format!(
                "could not start the command: {}",
                "no such file ".repeat(10)
            ),
            picture: None,
            page: None,
        };

        let line = command_row(
            (marks::COMMAND, "cargo test"),
            at("00"),
            Some(&end),
            Unended::Running(at("05")),
            None,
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
