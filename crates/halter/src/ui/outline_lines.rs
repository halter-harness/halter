//! Turns a step into the one line the outline view shows for it: its mark, the start of its
//! text, and how it ended at the right edge.

use halter_core::command_result::CommandVerdict;
use jiff::Timestamp;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::command_words::result_words;
use crate::ui::edit_diff::EditDiff;
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, duration, plain};
use crate::ui::reply_text::unmarked;
use crate::ui::state::{StepEnd, seconds_between};
use crate::ui::step_lines::{CUT_OFF, Unended, cut, job_result, reason, took, verdict_mark};
use crate::ui::theme::{Theme, marks};

/// The columns kept free between a step's text and its result.
const GAP: usize = 2;

/// The widest a command's reason for not ending on its own gets, so the command beside it
/// still shows.
const REASON_WIDTH: usize = 40;

/// A reply's line: its first line without its marks, cut where it goes on.
pub(crate) fn reply_line(text: &str, width: usize, theme: &Theme) -> Line<'static> {
    step_line(
        marks::REPLY,
        theme.teal,
        &unmarked(&first_line(text), theme),
        Vec::new(),
        width,
        theme,
    )
}

/// A command's line: the command and how it ended, or how long it has run.
pub(crate) fn command_line(
    mark: &'static str,
    command: &str,
    started: Timestamp,
    end: Option<&StepEnd>,
    unended: Unended,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let result = match (end, unended) {
        (None, Unended::Running(now)) => vec![
            Span::styled("running", Style::new().fg(theme.teal)),
            Span::styled(
                format!(" for {}", duration(seconds_between(started, now))),
                Style::new().fg(theme.faint),
            ),
        ],
        (None, Unended::CutOff) => vec![cut_off(theme)],
        (Some(end), _) => match job_result(command, mark, end, theme) {
            Some((mark, words, colour)) => {
                let words = cut(
                    &words,
                    width
                        .saturating_sub(TEXT_START + MARGIN + 3)
                        .min(REASON_WIDTH),
                );
                vec![Span::styled(
                    format!("{mark} {words}"),
                    Style::new().fg(colour),
                )]
            }
            None => command_result(end, theme),
        },
    };
    step_line(mark, theme.teal, &first_line(command), result, width, theme)
}

/// An edit's line: the path and the lines added and removed, or that it failed.
pub(crate) fn edit_line(
    path: &str,
    diff: Option<&EditDiff>,
    end: Option<&StepEnd>,
    unended: Unended,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let result = match (end, diff) {
        (None, _) => vec![match unended {
            Unended::Running(_) => Span::styled("running", Style::new().fg(theme.teal)),
            Unended::CutOff => cut_off(theme),
        }],
        (Some(_), Some(diff)) => vec![
            Span::styled(
                format!("{}{}", marks::ADDED, diff.added),
                Style::new().fg(theme.green),
            ),
            Span::raw(" "),
            Span::styled(
                format!("{}{}", marks::REMOVED, diff.removed),
                Style::new().fg(theme.red),
            ),
        ],
        (Some(_), None) => vec![Span::styled(
            format!("{} failed", marks::FAILED),
            Style::new().fg(theme.red),
        )],
    };
    step_line(marks::EDIT, theme.teal, &plain(path), result, width, theme)
}

/// The line of a notice, a message or a call that never ran: its mark and first line.
pub(crate) fn note_line(
    mark: &'static str,
    text: &str,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    step_line(
        mark,
        theme.amber,
        &first_line(text),
        Vec::new(),
        width,
        theme,
    )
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
            // The exit code is left to the other views.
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

/// One step on one line: the mark, the words cut to fit, and the result at the right edge.
/// The result goes first when the window is too narrow for both.
fn step_line(
    mark: &'static str,
    mark_colour: ratatui::style::Color,
    words: &str,
    result: Vec<Span<'static>>,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let result_width: usize = result.iter().map(Span::width).sum();
    let room = width.saturating_sub(TEXT_START + MARGIN);
    let words_room = if result.is_empty() {
        room
    } else {
        room.saturating_sub(result_width + GAP)
    };
    let mut spans = vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(
            mark,
            Style::new().fg(mark_colour).add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
    ];
    if words_room > 0 {
        let words = cut(words, words_room);
        let gap = room.saturating_sub(display_width(&words) + result_width);
        spans.push(Span::styled(words, Style::new().fg(theme.text)));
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
        }
    }

    #[test]
    fn a_command_ends_at_the_right_margin_with_how_it_ended() {
        let line = command_line(
            marks::COMMAND,
            "python3 -m pytest",
            at("00"),
            Some(&ended(Some(1), ToolStatus::Completed)),
            Unended::Running(at("05")),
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
        let line = command_line(
            marks::COMMAND,
            "cargo test",
            at("00"),
            None,
            Unended::Running(at("07")),
            60,
            &DARK,
        )
        .to_string();

        assert!(line.ends_with("running for 7s"), "{line}");
    }

    #[test]
    fn a_long_command_is_cut_and_its_result_kept() {
        let long = "x".repeat(200);

        let line = command_line(
            marks::COMMAND,
            &long,
            at("00"),
            Some(&ended(Some(0), ToolStatus::Completed)),
            Unended::Running(at("05")),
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
        };

        let line = command_line(
            marks::COMMAND,
            "sleep 99",
            at("00"),
            Some(&end),
            Unended::Running(at("40")),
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

        let counted = edit_line(
            "src/dates.py",
            Some(&diff),
            Some(&done),
            Unended::CutOff,
            60,
            &DARK,
        )
        .to_string();
        let failed = edit_line(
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
    fn a_reply_of_several_lines_shows_its_first_and_that_more_follows() {
        let line = reply_line("Fixed.\nAll 6 tests pass.", 60, &DARK).to_string();

        assert_eq!(line.trim_end(), "   ●  Fixed.…");
    }

    #[test]
    fn a_replys_line_leaves_out_the_marks_that_format_it() {
        for (reply, shown) in [
            ("## **Fixed** `a.rs`", "Fixed a.rs"),
            ("*Done*<br>all\nx", "Done all…"),
        ] {
            let line = reply_line(reply, 60, &DARK).to_string();
            assert_eq!(line.trim_end(), format!("   ●  {shown}"));
        }
    }

    #[test]
    fn a_window_too_narrow_for_both_keeps_only_the_result() {
        let line = command_line(
            marks::COMMAND,
            "make",
            at("00"),
            Some(&ended(Some(0), ToolStatus::Completed)),
            Unended::Running(at("05")),
            20,
            &DARK,
        )
        .to_string();

        assert_eq!(line, "   $  ✓ finished in 0.8s");
    }

    #[test]
    fn notices_and_messages_show_their_mark_and_first_line() {
        let notice = note_line(marks::NOTICE, "Cleared 4 old results\nmore", 60, &DARK);
        let message = note_line(marks::MESSAGE, "also run the linter", 60, &DARK);

        assert_eq!(
            notice.to_string().trim_end(),
            "   !  Cleared 4 old results…"
        );
        assert_eq!(message.to_string().trim_end(), "   ↳  also run the linter");
        assert_eq!(notice.spans[1].style.fg, Some(DARK.amber));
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
        };

        let line = command_line(
            marks::COMMAND,
            "cargo test",
            at("00"),
            Some(&end),
            Unended::Running(at("05")),
            100,
            &DARK,
        )
        .to_string();

        assert!(line.starts_with("   $  cargo test"), "{line}");
        assert!(line.chars().count() <= 100 - MARGIN, "{line}");
    }
}
