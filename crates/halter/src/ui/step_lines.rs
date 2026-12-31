//! Turns the steps on a prompt's rail into styled lines: commands, edits with their diffs,
//! notices and tool calls that never ran.

use halter_core::command_result::CommandVerdict;
use halter_core::receipt::{Receipt, RewindKind};
use jiff::Timestamp;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::command_words::result_words;
use crate::ui::edit_diff::{DiffRow, EditDiff, RowKind};
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, duration, pieces, plain, wrap};
use crate::ui::layout::{PictureHint, View};
use crate::ui::rewind_receipt::{self, Tense};
use crate::ui::state::{SentFile, StepEnd, seconds_between};
use crate::ui::theme::{Theme, marks};

/// The most rows of a diff shown before the rest is folded.
const DIFF_ROWS: usize = 30;

/// The narrowest a diff's line numbers are, so short files line up with the mock's layout.
const NUMBER_WIDTH: usize = 4;

/// Output lines shown while a command runs: its newest ones.
const LIVE_LINES: usize = 5;

/// What the screen knows of a command while it runs.
pub(crate) struct Run<'a> {
    /// The mark in front of it.
    pub(crate) mark: &'static str,
    /// When it started.
    pub(crate) started: Timestamp,
    /// Its newest output.
    pub(crate) live: &'a str,
    /// How it stands while it has no end.
    pub(crate) unended: Unended,
}

/// How a step with no end stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unended {
    /// It runs, and this is the time now, for its counter.
    Running(Timestamp),
    /// The session stopped before it ended, so nobody knows how it went.
    CutOff,
}

/// What a step that never ended shows for its result.
pub(crate) const CUT_OFF: &str = "cut off";

/// A shell command or tool call: a short heading and status, with the invocation and output
/// beneath them when opened.
pub(crate) fn command_lines(
    command: &str,
    run: &Run<'_>,
    end: Option<&StepEnd>,
    view: View,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let room = text_width(width);
    let label = command_label(command, room);
    let detail = match end {
        None => unfinished(run.unended, run.started, theme),
        Some(end) => command_result(command, run.mark, end, width, theme),
    };
    let mut lines = vec![step_heading(run.mark, &label, theme), detail];
    if view == View::Full {
        if command != label {
            lines.extend(detail_lines(command, width, theme));
        }
        if let Some(end) = end {
            lines.extend(detail_lines(
                command_output(&end.output, run.mark),
                width,
                theme,
            ));
        } else {
            lines.extend(
                newest_lines(run.live)
                    .iter()
                    .map(|text| live_row(text, width, theme)),
            );
        }
    }
    lines
}

/// A label from the recorded invocation, not a guess about what it did.
fn command_label(command: &str, room: usize) -> String {
    let command = command.trim();
    let first = command.lines().next().unwrap_or_default();
    let multiline = first.len() < command.len();
    let room = room.min(72);
    // There is no need to sanitize the whole question or script to draw a short heading.
    let bound = first
        .char_indices()
        .nth(room)
        .map_or(first.len(), |(at, _)| at);
    let mut words = plain(&first[..bound]);
    if multiline || bound < first.len() {
        words.push_str(marks::FOLDED);
    }
    cut(&words, room)
}

fn step_heading(mark: &'static str, label: &str, theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(mark, Style::new().fg(mark_colour(mark, theme))),
        Span::raw("  "),
        Span::styled(label.to_owned(), Style::new().add_modifier(Modifier::BOLD)),
    ])
}

fn unfinished(unended: Unended, started: Timestamp, theme: &Theme) -> Line<'static> {
    match unended {
        Unended::Running(now) => running_row(seconds_between(started, now), theme),
        Unended::CutOff => cut_off_row(theme),
    }
}

/// A file and the size of its edit, with the diff underneath when opened.
pub(crate) fn edit_lines(
    path: &str,
    diff: Option<&EditDiff>,
    end: Option<&StepEnd>,
    unended: Unended,
    view: View,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let label = cut_front(&plain(path), text_width(width));
    let status = match (end, diff) {
        (_, Some(diff)) => edit_counts(diff, theme),
        (Some(end), None) => command_result(path, marks::EDIT, end, width, theme),
        (None, None) => match unended {
            Unended::Running(_) => rail_spans(
                vec![Span::styled("editing", Style::new().fg(theme.teal))],
                theme,
            ),
            Unended::CutOff => cut_off_row(theme),
        },
    };
    let mut lines = vec![step_heading(marks::EDIT, &label, theme), status];
    if view == View::Full {
        if label != path {
            lines.extend(detail_lines(path, width, theme));
        }
        match (end, diff) {
            (_, Some(diff)) => lines.extend(diff_lines(diff, view, width, theme)),
            (Some(end), None) => lines.extend(detail_lines(&end.output, width, theme)),
            (None, None) => {}
        }
    }
    lines
}

fn edit_counts(diff: &EditDiff, theme: &Theme) -> Line<'static> {
    rail_spans(
        vec![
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
        theme,
    )
}

/// A tool call that never ran, with its exact inputs and reason when opened.
pub(crate) fn not_run_lines(
    name: &str,
    input: &str,
    reason: &str,
    view: View,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let label = cut(&plain(name), text_width(width));
    let detail = plain(reason.lines().next().unwrap_or("Not run"));
    let mut lines = vec![
        step_heading(marks::NOTICE, &label, theme),
        rail_spans(
            vec![Span::styled(
                cut(&detail, text_width(width)),
                Style::new().fg(theme.amber),
            )],
            theme,
        ),
    ];
    if view == View::Full {
        lines.extend(detail_lines(&format!("{name} {input}"), width, theme));
        if detail != reason || display_width(&detail) > text_width(width) {
            lines.extend(detail_lines(reason, width, theme));
        }
    }
    lines
}

/// A notice from Halter itself, wrapped like a reply.
pub(crate) fn notice_lines(text: &str, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let rows = wrap(&plain(text), text_width(width))
        .into_iter()
        .map(|words| vec![Span::styled(words, Style::new().fg(theme.text))])
        .collect();
    header(marks::NOTICE, rows, theme)
}

/// A message the user added while the prompt ran, as Halter read it.
pub(crate) fn message_lines(
    text: &str,
    files: &[SentFile],
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let words = wrap(&plain(text), text_width(width))
        .into_iter()
        .map(|words| vec![Span::styled(words, Style::new().fg(theme.text))]);
    let files = sent_rows(files, text_width(width))
        .into_iter()
        .map(|words| vec![Span::styled(words, Style::new().fg(theme.quiet))]);
    let rows = words.chain(files).collect();
    header(marks::MESSAGE, rows, theme)
}

/// A row for each of the `files` that came with a message, in `width` columns: its mark, its name and
/// what the model got of it.
pub(crate) fn sent_rows(files: &[SentFile], width: usize) -> Vec<String> {
    let names: Vec<String> = files.iter().map(|file| plain(&file.name)).collect();
    let longest = names.iter().map(|name| display_width(name)).max();
    let sent_width = files.iter().map(|file| file.sent.len()).max();
    let room = width
        .saturating_sub(sent_width.unwrap_or_default() + 6)
        // In a narrow window each gets about half.
        .max(width / 2)
        .max(1);
    let name_width = longest.unwrap_or_default().min(room);
    names
        .iter()
        .zip(files)
        .map(|(name, file)| {
            let name = cut_front(name, name_width);
            let gap = " ".repeat(name_width - display_width(&name) + 3);
            cut(
                &format!("{}  {name}{gap}{}", marks::PICTURE, file.sent),
                width,
            )
        })
        .collect()
}

/// What a rewind did: one line, and below it every part of its receipt in the full view.
pub(crate) fn rewound_lines(
    place: &str,
    kind: RewindKind,
    receipt: &Receipt,
    view: View,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let summary = rewind_receipt::summary(place, kind, receipt);
    let mut rows: Vec<_> = wrap(&plain(&summary), text_width(width))
        .into_iter()
        .map(|words| vec![Span::styled(words, Style::new().fg(theme.text))])
        .collect();
    if view == View::Full {
        let parts = rewind_receipt::rows(receipt, place, Tense::Past, text_width(width), theme);
        if !parts.is_empty() {
            rows.push(Vec::new());
            rows.extend(parts);
        }
    }
    header(marks::REWOUND, rows, theme)
}

/// How the picture of the step above is opened.
pub(crate) fn picture_hint_rows(
    hint: PictureHint,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let key = hint.key;
    let words = if hint.clicks {
        format!("Click it or press {key} to open it in your viewer")
    } else {
        format!("Press {key} to open it in your viewer")
    };
    wrap(&words, text_width(width))
        .into_iter()
        .map(|words| {
            rail_spans(
                vec![Span::styled(words, Style::new().fg(theme.faint))],
                theme,
            )
        })
        .collect()
}

/// The command's text, bold, wrapped to the space beside the rail.
fn header(mark: &'static str, rows: Vec<Vec<Span<'static>>>, theme: &Theme) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for (index, spans) in rows.into_iter().enumerate() {
        let side = if index == 0 {
            Span::styled(
                mark,
                Style::new()
                    .fg(mark_colour(mark, theme))
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(marks::RAIL, Style::new().fg(theme.rail))
        };
        let mut row = vec![Span::raw(" ".repeat(MARGIN)), side, Span::raw("  ")];
        row.extend(spans);
        lines.push(Line::from(row));
    }
    lines
}

/// The user's messages are amber, as their prompt is, and so are Halter's own notices, since
/// they ask for the user's attention. Its tools are teal.
fn mark_colour(mark: &str, theme: &Theme) -> ratatui::style::Color {
    if mark == marks::NOTICE || mark == marks::MESSAGE {
        theme.amber
    } else {
        theme.teal
    }
}

/// A row beside the rail, holding the spans given.
fn rail_spans(spans: Vec<Span<'static>>, theme: &Theme) -> Line<'static> {
    let mut row = vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::RAIL, Style::new().fg(theme.rail)),
        Span::raw("  "),
    ];
    row.extend(spans);
    Line::from(row)
}

/// What a terminal shows of a line of output: a carriage return starts the line again, as a progress
/// counter does.
pub(crate) fn as_printed_last(line: &str) -> &str {
    let whole = line.trim_end_matches('\r');
    whole.rsplit('\r').next().unwrap_or(whole)
}

/// The last few lines of a running command's output. A line still being written counts.
fn newest_lines(live: &str) -> Vec<String> {
    let lines: Vec<&str> = live
        .trim_end_matches('\n')
        .split('\n')
        .map(as_printed_last)
        .collect();
    if lines == [""] {
        return Vec::new();
    }
    let skip = lines.len().saturating_sub(LIVE_LINES);
    lines[skip..].iter().map(|line| plain(line)).collect()
}

/// A line of output beside the dashed rail of a step that still runs.
fn live_row(text: &str, width: usize, theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::RAIL_RUNNING, Style::new().fg(theme.teal)),
        Span::raw("  "),
        Span::styled(cut(text, text_width(width)), Style::new().fg(theme.quiet)),
    ])
}

/// The row under a step that still runs: a dashed rail and a counter of seconds.
fn running_row(seconds: u64, theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::RAIL_RUNNING, Style::new().fg(theme.teal)),
        Span::raw("  "),
        Span::styled("running", Style::new().fg(theme.teal)),
        Span::styled(
            format!(" for {}", duration(seconds)),
            Style::new().fg(theme.faint),
        ),
    ])
}

/// The row under a step that never ended, which nothing runs any more.
fn cut_off_row(theme: &Theme) -> Line<'static> {
    rail_spans(
        vec![Span::styled(
            format!("{} {CUT_OFF}", marks::FAILED),
            Style::new().fg(theme.red),
        )],
        theme,
    )
}

/// Shell and check results start with an exit summary already shown in the status row.
fn command_output<'a>(output: &'a str, mark: &str) -> &'a str {
    if matches!(mark, marks::COMMAND | marks::CHECK)
        && let Some((head, body)) = output.split_once('\n')
        && head.starts_with("exit code ")
    {
        return body;
    }
    output
}

/// Preserve the lines of the retained result and break long ones to fit the rail.
fn detail_lines(text: &str, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let text = plain(text);
    text.lines()
        .flat_map(|line| pieces(line, text_width(width)))
        .map(|line| {
            rail_spans(
                vec![Span::styled(line, Style::new().fg(theme.quiet))],
                theme,
            )
        })
        .collect()
}

fn left_out_row(count: usize, theme: &Theme) -> Line<'static> {
    let noun = if count == 1 { "line" } else { "lines" };
    rail_spans(
        vec![Span::styled(
            format!("{} {count} more {noun}", marks::FOLDED),
            Style::new().fg(theme.faint),
        )],
        theme,
    )
}

/// What the model got of the file that the call `command` looked at, from the first line of its
/// `output`, without the name of the file, which the call says already.
fn what_was_sent(command: &str, output: &str) -> String {
    let first = plain(output.lines().next().unwrap_or_default());
    let asked = command.split_once(' ').map(|(_, asked)| plain(asked));
    let sent = asked
        .and_then(|asked| first.strip_prefix(&asked)?.strip_prefix(": "))
        .unwrap_or(&first);
    sent.trim_end_matches('.').to_owned()
}

/// The outcome of a command, or what a successful background job call reported. A
/// completed wait does not say whether the job itself succeeded.
fn command_result(
    command: &str,
    tool: &str,
    end: &StepEnd,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let job_outcome = job_result(command, tool, end, theme);
    let job_call = job_outcome.is_some();
    let (mark, words, colour) = if let Some(outcome) = job_outcome {
        outcome
    } else if let Some(result) = &end.result {
        let (mark, colour) = verdict_mark(result.verdict, theme);
        (mark, result_words(result), colour)
    } else if end.passed && tool == marks::PICTURE {
        let sent = what_was_sent(command, &end.output);
        (marks::PASSED, sent, theme.green)
    } else if end.passed {
        (marks::PASSED, "finished".to_owned(), theme.green)
    } else {
        (marks::FAILED, reason(&end.output), theme.red)
    };
    let words = if mark.is_empty() {
        words
    } else {
        format!("{mark} {words}")
    };
    let room = text_width(width);
    let elapsed = if job_call {
        String::new()
    } else {
        took(end, &words)
    };
    let elapsed = if display_width(&words) + display_width(&elapsed) <= room {
        elapsed
    } else {
        String::new()
    };
    rail_spans(
        vec![
            Span::styled(cut(&words, room), Style::new().fg(colour)),
            Span::styled(elapsed, Style::new().fg(theme.faint)),
        ],
        theme,
    )
}

/// The mark in front of how a command went, and its colour. Only what is known to have worked has
/// the green one.
pub(crate) fn verdict_mark(
    verdict: CommandVerdict,
    theme: &Theme,
) -> (&'static str, ratatui::style::Color) {
    match verdict {
        CommandVerdict::Passed => (marks::PASSED, theme.green),
        CommandVerdict::Failed => (marks::FAILED, theme.red),
        CommandVerdict::Ended => ("", theme.quiet),
        CommandVerdict::NotKnown => ("", theme.amber),
    }
}

/// The number and the exit code of the job that `output` tells of, when it says that the job ended
/// with one.
pub(crate) fn ended_job(output: &str) -> Option<(u32, i32)> {
    let state = plain(output.lines().next()?);
    let (number, ending) = job_ending(&state)?;
    Some((number, exit_code_in(ending?)?))
}

/// The exit code in the words on how a job ended.
fn exit_code_in(ending: &str) -> Option<i32> {
    let ended = ending.strip_prefix("ended")?;
    let (_, code) = ended.rsplit_once(" with exit code ")?;
    code.trim_end_matches('.').parse().ok()
}

/// A job result starts with Halter's job state line before any process output. Use the
/// child's exit code when the line has one; a successful wait alone is not a pass.
pub(crate) fn job_result(
    command: &str,
    tool: &str,
    end: &StepEnd,
    theme: &Theme,
) -> Option<(&'static str, String, ratatui::style::Color)> {
    if tool != marks::TOOL
        || !end.passed
        || !["Start job:", "Wait for job ", "Stop job "]
            .iter()
            .any(|prefix| command.starts_with(prefix))
    {
        return None;
    }
    let mut lines = end.output.lines();
    let state = plain(lines.next().unwrap_or_default());
    let details = job_ending(&state);
    let name = match details {
        Some((number, _)) if command.starts_with("Start job:") => format!("job {number}"),
        _ => "job".to_owned(),
    };
    let ending = details
        .and_then(|(_, ending)| ending)
        .map(|ending| ending.trim_end_matches('.'));
    let code = end.exit_code.or_else(|| exit_code_in(ending?));
    if let Some(code) = code.filter(|code| *code != 0) {
        return Some((
            marks::FAILED,
            format!("{name} exited with code {code}"),
            theme.red,
        ));
    }
    let Some(ending) = ending else {
        return Some(("", format!("{name} status unclear"), theme.amber));
    };
    if let Some(signal) = ending.strip_prefix("was ended by signal ") {
        return Some((
            marks::FAILED,
            format!(
                "{name} ended by {}",
                signal.split_whitespace().next().unwrap_or("a signal")
            ),
            theme.red,
        ));
    }
    if ending.starts_with("was cut off") {
        return Some((marks::FAILED, format!("{name} was cut off"), theme.red));
    }
    if ending.starts_with("could not start:")
        || ending.starts_with("was stopped") && ending.contains(" because ")
    {
        return Some((marks::FAILED, format!("{name} {ending}"), theme.red));
    }
    if ending.starts_with("was stopped") {
        return Some(("", format!("{name} {ending}"), theme.amber));
    }
    if let Some(wait) = wait_result(command, lines.next(), theme) {
        return Some(wait);
    }
    if let Some(result) = &end.result {
        let (mark, colour) = verdict_mark(result.verdict, theme);
        // Without it a count would read as the number of the job.
        let colon = if result.tests.is_some() { ":" } else { "" };
        let words = format!("{name}{colon} {}", result_words(result));
        return Some((mark, words, colour));
    }
    Some(("", format!("{name} {ending}"), theme.quiet))
}

/// Halter writes the state after a bounded command name. Without a unique boundary, the state
/// is unknown: both the command name and a failure's file path can contain state-like text.
fn job_ending(state: &str) -> Option<(u32, Option<&str>)> {
    let (number, named) = state.strip_prefix("Job ")?.split_once(" (")?;
    let number = number.parse().ok()?;
    let mut endings = named.match_indices(") ").filter_map(|(at, separator)| {
        let ending = &named[at + separator.len()..];
        [
            "ended",
            "was ended by signal ",
            "was stopped",
            "was cut off",
            "could not start:",
            "is running,",
        ]
        .iter()
        .any(|prefix| ending.starts_with(prefix))
        .then_some(ending)
    });
    let ending = endings.next().filter(|_| endings.next().is_none());
    Some((number, ending))
}

/// A wait for text can miss it even when the command exits zero. The second line of a job
/// result says whether the text appeared; only match the note about the exact requested text.
fn wait_result(
    command: &str,
    note: Option<&str>,
    theme: &Theme,
) -> Option<(&'static str, String, ratatui::style::Color)> {
    let target = command.strip_prefix("Wait for job ")?;
    if note == Some("The user sent a message, so this returned early.") {
        return Some(("", "wait ended early".to_owned(), theme.amber));
    }
    let (_, expected) = target.split_once(" to print ")?;
    let outcome = note.and_then(|note| note.strip_prefix(expected));
    Some(match outcome {
        Some(" appeared.") => (
            marks::PASSED,
            "expected output appeared".to_owned(),
            theme.green,
        ),
        Some(
            " did not appear."
            | " did not appear again. It is in output from before the last result.",
        ) => (
            marks::FAILED,
            "expected output missing".to_owned(),
            theme.red,
        ),
        _ => ("", "output not confirmed".to_owned(), theme.quiet),
    })
}

/// Why a command did not exit on its own, from the first line of its `output`, with a time
/// written as the rest of the screen writes one: `12s` for `12 s`. When an MCP server answered with
/// an error, the first line only says so and the ones below it give the reason.
pub(crate) fn reason(output: &str) -> String {
    let line = plain(output.lines().next().unwrap_or_default());
    if line.starts_with("The MCP server ") && line.ends_with(" answered:") {
        return "failed".to_owned();
    }
    let mut reason = String::with_capacity(line.len());
    let mut after_number = false;
    for (index, word) in line.split(' ').enumerate() {
        if index > 0 && !(after_number && word == "s") {
            reason.push(' ');
        }
        reason.push_str(word);
        after_number = word.parse::<f64>().is_ok();
    }
    reason
}

/// How long a step took, to follow the `words` on how it ended: ` in 0.8s` for one that
/// went well and ` after 0.8s` for one that did not. Nothing when that is not known or the words
/// say it themselves, as those of a time limit do. After a whole sentence it is one too.
pub(crate) fn took(end: &StepEnd, words: &str) -> String {
    let verdict = end.result.map(|result| result.verdict);
    let went_well = end.passed || verdict == Some(CommandVerdict::Ended);
    match end.duration_ms.map(run_time) {
        Some(time) if went_well => format!(" in {time}"),
        Some(time) if words.ends_with('.') => format!(" It took {time}."),
        Some(time) if !words.contains(" after ") => format!(" after {time}"),
        Some(_) | None => String::new(),
    }
}

/// A step's run time: tenths of a second under ten seconds, whole seconds and minutes above.
pub(crate) fn run_time(milliseconds: u64) -> String {
    if milliseconds < 10_000 {
        // Exact for any value under ten seconds, so the cast loses nothing.
        #[expect(clippy::cast_precision_loss, reason = "the value is under 10,000")]
        let seconds = milliseconds as f64 / 1000.0;
        format!("{seconds:.1}s")
    } else {
        duration(milliseconds / 1000)
    }
}

/// The diff's rows beside the rail, folded after the first thirty unless the view is full.
pub(crate) fn diff_lines(
    diff: &EditDiff,
    view: View,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let biggest = diff
        .rows
        .iter()
        .filter_map(|row| row.number)
        .max()
        .unwrap_or(0);
    let number_width = biggest.to_string().len().max(NUMBER_WIDTH);
    let shown = match view {
        View::Full => diff.rows.len(),
        View::Folded | View::Outline => DIFF_ROWS,
    };
    let mut lines: Vec<Line<'static>> = diff
        .rows
        .iter()
        .take(shown)
        .flat_map(|row| diff_rows(row, number_width, view, width, theme))
        .collect();
    if diff.rows.len() > shown {
        lines.push(left_out_row(diff.rows.len() - shown, theme));
    }
    lines
}

/// One line of a diff: its line number, a sign and the text, on a fill for a change. The full
/// view breaks a long line across rows, and the others cut it.
fn diff_rows(
    row: &DiffRow,
    number_width: usize,
    view: View,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let (sign, sign_colour, fill) = match row.kind {
        RowKind::Same => (" ", theme.faint, None),
        RowKind::Removed => (marks::REMOVED, theme.red, Some(theme.removed_fill)),
        RowKind::Added => (marks::ADDED, theme.green, Some(theme.added_fill)),
        RowKind::Gap => {
            let gap = format!("{:>number_width$}", marks::GAP);
            return vec![rail_spans(
                vec![Span::styled(gap, Style::new().fg(theme.faint))],
                theme,
            )];
        }
    };
    let base = fill.map_or_else(Style::new, |fill| Style::new().bg(fill));
    let number = row.number.map_or_else(
        || " ".repeat(number_width),
        |number| format!("{number:>number_width$}"),
    );
    let lead = format!("{number} {sign} ");
    let room = text_width(width).saturating_sub(display_width(&lead));
    let texts = match view {
        View::Full => pieces(&plain(&row.text), room.max(1)),
        View::Folded | View::Outline => vec![cut(&plain(&row.text), room)],
    };
    texts
        .into_iter()
        .enumerate()
        .map(|(index, text)| {
            // A line broken across rows has its number and sign on the first row only.
            let (number, sign) = if index == 0 {
                (number.clone(), sign)
            } else {
                (" ".repeat(number_width), " ")
            };
            let mut spans = vec![
                Span::styled(format!("{number} "), base.fg(theme.faint)),
                Span::styled(format!("{sign} "), base.fg(sign_colour)),
                Span::styled(text.clone(), base.fg(theme.text)),
            ];
            if fill.is_some() {
                // The fill runs to the right margin, so a change reads as a band.
                spans.push(Span::styled(
                    " ".repeat(room.saturating_sub(display_width(&text))),
                    base,
                ));
            }
            rail_spans(spans, theme)
        })
        .collect()
}

/// The columns beside the rail, up to the right margin.
fn text_width(width: usize) -> usize {
    width.saturating_sub(TEXT_START + MARGIN).max(1)
}

/// A line cut to `width` columns, ending in the folded mark when it was too long.
pub(crate) fn cut(text: &str, width: usize) -> String {
    if display_width(text) <= width {
        return text.to_owned();
    }
    let mut kept = String::new();
    for character in text.chars() {
        let mut next = kept.clone();
        next.push(character);
        if display_width(&next) + 1 > width {
            break;
        }
        kept = next;
    }
    kept.push_str(marks::FOLDED);
    kept
}

/// A path cut to its last `width` columns, starting with the folded mark when it was too long. Its end
/// says most.
pub(crate) fn cut_front(path: &str, width: usize) -> String {
    if display_width(path) <= width {
        return path.to_owned();
    }
    let ends = path.char_indices().map(|(at, _)| &path[at..]);
    let mut ends = ends.filter(|end| display_width(end) < width);
    format!("{}{}", marks::FOLDED, ends.next().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use halter_core::command_result::CommandResult;
    use halter_core::event::ToolStatus;
    use ratatui::style::Color;

    use super::*;
    use crate::ui::theme::DARK;

    fn lines(count: usize) -> Vec<String> {
        (1..=count).map(|number| format!("line {number}")).collect()
    }

    #[test]
    fn the_full_view_shows_every_line_of_output_and_the_whole_diff() {
        let output = format!("exit code 2\n{}", lines(40).join("\n"));
        let at: Timestamp = "2027-01-10T09:00:00Z".parse().unwrap();
        let run = Run {
            mark: marks::COMMAND,
            started: at,
            live: "",
            unended: Unended::Running(at),
        };
        let end = ended(ToolStatus::Completed, Some(2), &output);

        let rows = shown_rows(&command_lines(
            "make",
            &run,
            Some(&end),
            View::Full,
            100,
            &crate::ui::theme::DARK,
        ));

        assert_eq!(rows.len(), 42, "the command, 40 lines and the result");
        assert_eq!(rows[2], "   │  line 1");
        assert!(rows.iter().all(|row| !row.contains("more line")));
        let rows: Vec<DiffRow> = (1..=40)
            .map(|number| DiffRow {
                kind: RowKind::Added,
                number: Some(number),
                text: format!("line {number}"),
            })
            .collect();
        let diff = EditDiff {
            added: 40,
            removed: 0,
            rows,
        };
        let folded = diff_lines(&diff, View::Folded, 100, &crate::ui::theme::DARK);
        let full = diff_lines(&diff, View::Full, 100, &crate::ui::theme::DARK);
        assert_eq!(folded.len(), 31, "30 rows and the note of the rest");
        assert_eq!(folded.last().unwrap().to_string(), "   │  … 10 more lines");
        assert_eq!(full.len(), 40);
    }

    #[test]
    fn the_full_view_wraps_long_output_and_folded_hides_it() {
        let long = "e".repeat(200);
        let at: Timestamp = "2027-01-10T09:00:00Z".parse().unwrap();
        let run = Run {
            mark: marks::COMMAND,
            started: at,
            live: "",
            unended: Unended::Running(at),
        };
        let end = ended(
            ToolStatus::Completed,
            Some(1),
            &format!("exit code 1\n{long}"),
        );
        let shown = |view: View| {
            shown_rows(&command_lines(
                "make",
                &run,
                Some(&end),
                view,
                100,
                &crate::ui::theme::DARK,
            ))
        };

        let full = shown(View::Full);
        let folded = shown(View::Folded);

        // 200 columns beside the rail, which has 91 in a window of 100: three rows.
        assert_eq!(full.len(), 5, "{full:#?}");
        assert_eq!(full[2..].concat().matches('e').count(), 200);
        assert_eq!(folded, full[..2]);
        let diff = EditDiff {
            added: 1,
            removed: 0,
            rows: vec![DiffRow {
                kind: RowKind::Added,
                number: Some(7),
                text: long.clone(),
            }],
        };
        let rows: Vec<String> = diff_lines(&diff, View::Full, 100, &crate::ui::theme::DARK)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(rows.len(), 3, "{rows:#?}");
        assert!(rows[0].starts_with("   │     7 + e"), "{rows:#?}");
        assert!(rows[1].starts_with("   │         e"), "{rows:#?}");
    }

    #[test]
    fn a_shell_script_keeps_its_label_while_opening_its_source_and_live_output() {
        let run = Run {
            mark: marks::COMMAND,
            started: Timestamp::UNIX_EPOCH,
            live: "running checks",
            unended: Unended::Running(Timestamp::UNIX_EPOCH),
        };
        let command = "python3 - <<'PY'\nprint('running checks')\nPY";
        let drawn = |view| shown_rows(&command_lines(command, &run, None, view, 80, &DARK));
        let folded = drawn(View::Folded);
        let full = drawn(View::Full);
        assert_eq!(folded, ["   $  python3 - <<'PY'…", "   ┆  running for 0s"]);
        assert_eq!(folded, full[..2]);
        assert!(
            full.iter()
                .any(|row| row.ends_with("print('running checks')"))
        );
        assert!(full.last().unwrap().ends_with("running checks"));
    }

    #[test]
    fn a_shell_exit_summary_is_not_repeated_and_other_tools_keep_their_first_line() {
        assert_eq!(
            command_output("exit code 0\nF.\nok", marks::COMMAND),
            "F.\nok"
        );
        assert_eq!(
            command_output("exit code 0\n(no output)", marks::COMMAND),
            "(no output)"
        );
        assert_eq!(
            command_output("exit code 0\n(no output) \n", marks::COMMAND),
            "(no output) \n"
        );
        assert_eq!(
            command_output("The first line\nThe second", marks::TOOL),
            "The first line\nThe second"
        );
    }

    #[test]
    fn run_times_read_in_tenths_under_ten_seconds() {
        assert_eq!(run_time(800), "0.8s");
        assert_eq!(run_time(9_950), "9.9s");
        assert_eq!(run_time(10_000), "10s");
        assert_eq!(run_time(185_000), "3m 5s");
    }

    #[test]
    fn a_long_line_is_cut_with_a_mark_inside_its_width() {
        assert_eq!(cut("abcdef", 6), "abcdef");
        assert_eq!(cut("abcdefg", 6), "abcde…");
        assert_eq!(cut("一二三四", 6), "一二…");
    }

    fn shown_rows(lines: &[Line<'static>]) -> Vec<String> {
        lines.iter().map(ToString::to_string).collect()
    }

    fn ended(status: ToolStatus, exit_code: Option<i32>, output: &str) -> StepEnd {
        StepEnd {
            status,
            exit_code,
            duration_ms: Some(800),
            output: output.to_owned(),
            result: (status == ToolStatus::Completed)
                .then_some(exit_code)
                .flatten()
                .map(|code| CommandResult::new("make", code, "")),
            passed: status == ToolStatus::Completed && exit_code == Some(0),
            picture: None,
        }
    }

    #[test]
    fn a_look_at_a_file_ends_with_what_was_sent_of_it() {
        for (command, output, shown) in [
            (
                "view scan.pdf, page 3",
                "scan.pdf, page 3: sent at 952x1232.",
                "sent at 952x1232 in 0.8s",
            ),
            (
                "view a: b.pdf",
                "a: b.pdf: PDF, 2 pages.\nIts text is below.",
                "PDF, 2 pages in 0.8s",
            ),
            (
                "view a.png",
                "The file is read.",
                "The file is read in 0.8s",
            ),
        ] {
            let mut end = ended(ToolStatus::Completed, None, output);
            end.passed = true;
            let run = Run {
                mark: marks::PICTURE,
                started: Timestamp::UNIX_EPOCH,
                live: "",
                unended: Unended::CutOff,
            };
            let lines = command_lines(command, &run, Some(&end), View::Folded, 80, &DARK);
            let last = lines.last().expect("a line on how it ended").to_string();
            assert!(
                last.ends_with(&format!("{} {shown}", marks::PASSED)),
                "{last}"
            );
        }
    }

    #[test]
    fn a_reason_loses_only_the_space_between_a_number_and_its_seconds() {
        let not_started = "the command could not start: 3 folders are missing";
        assert_eq!(reason(not_started), not_started);
        assert_eq!(
            reason("stopped after 12 s and so on"),
            "stopped after 12s and so on"
        );
        assert_eq!(reason("what s is"), "what s is");
        assert_eq!(reason("The MCP server wiki answered:\nno"), "failed");
        for no_lead_in in ["The MCP server wiki is gone.", "Nobody answered:"] {
            assert_eq!(reason(no_lead_in), no_lead_in);
        }
        let ended = "It ended. Its last words are \"Traceback:";
        assert_eq!(reason(&format!("{ended}\nKeyError\".")), ended);
    }

    #[test]
    fn failed_calls_keep_their_status_visible_and_their_full_reason_when_opened() {
        let run = Run {
            mark: marks::TOOL,
            started: Timestamp::UNIX_EPOCH,
            live: "",
            unended: Unended::CutOff,
        };
        let why = "wiki did not answer in time.\nThe call may have been done.";
        let end = ended(ToolStatus::TimedOut, None, why);
        let brief = shown_rows(&command_lines(
            "wiki find {}",
            &run,
            Some(&end),
            View::Folded,
            40,
            &DARK,
        ));
        let full = shown_rows(&command_lines(
            "wiki find {}",
            &run,
            Some(&end),
            View::Full,
            40,
            &DARK,
        ));
        assert_eq!(
            brief,
            ["   ◇  wiki find {}", "   │  ✗ wiki did not answer in time."]
        );
        assert!(
            full.last()
                .unwrap()
                .ends_with("The call may have been done.")
        );
    }

    #[test]
    fn a_completed_wait_reports_the_childs_exit_not_the_waits_success() {
        let command = "Wait for job 17";
        let mut end = ended(
            ToolStatus::Completed,
            None,
            "Job 17 (scripts/check.sh) ended after 19s with exit code 101.\ntest results",
        );
        end.passed = true;
        let view = |view| {
            shown_rows(&command_lines(
                command,
                &Run {
                    mark: marks::TOOL,
                    started: Timestamp::UNIX_EPOCH,
                    live: "",
                    unended: Unended::CutOff,
                },
                Some(&end),
                view,
                40,
                &DARK,
            ))
        };
        assert_eq!(
            view(View::Folded),
            ["   ◇  Wait for job 17", "   │  ✗ job exited with code 101"]
        );
        assert!(view(View::Full).last().unwrap().ends_with("test results"));
    }

    #[test]
    fn zero_exit_does_not_turn_a_missing_or_unconfirmed_wait_green() {
        let command = "Wait for job 2 to print \"ready\"";
        for (note, mark, words, colour) in [
            (
                "\"ready\" did not appear.",
                marks::FAILED,
                "expected output missing",
                DARK.red,
            ),
            (
                "\"ready\" did not appear again. It is in output from before the last result.",
                marks::FAILED,
                "expected output missing",
                DARK.red,
            ),
            (
                "\"ready\" appeared.",
                marks::PASSED,
                "expected output appeared",
                DARK.green,
            ),
            (
                "The user sent a message, so this returned early.",
                "",
                "wait ended early",
                DARK.amber,
            ),
            (
                "Output so far, all of it in a file:\n\"ready\" appeared.",
                "",
                "output not confirmed",
                DARK.quiet,
            ),
        ] {
            let end = ended(
                ToolStatus::Completed,
                Some(0),
                &format!("Job 2 (make) ended with exit code 0.\n{note}"),
            );
            assert_eq!(
                job_result(command, marks::TOOL, &end, &DARK),
                Some((mark, words.to_owned(), colour))
            );
        }
    }

    #[test]
    fn a_state_like_path_cannot_make_a_failed_job_look_successful() {
        let mut end = ended(
            ToolStatus::Completed,
            None,
            "Job 2 (make) was stopped because report (draft) is running, notes.txt is a new file now.\n\"ready\" appeared.",
        );
        end.passed = true;
        assert_eq!(
            job_result(
                "Wait for job 2 to print \"ready\"",
                marks::TOOL,
                &end,
                &DARK
            ),
            Some(("", "job status unclear".to_owned(), DARK.amber))
        );
    }

    #[test]
    fn a_text_wait_reports_the_cutoff_even_when_there_is_no_output_note() {
        let mut end = ended(
            ToolStatus::Completed,
            None,
            "Job 17 (make) was cut off when Halter stopped.",
        );
        end.passed = true;
        assert_eq!(
            job_result(
                "Wait for job 17 to print \"ready\"",
                marks::TOOL,
                &end,
                &DARK
            ),
            Some((marks::FAILED, "job was cut off".to_owned(), DARK.red))
        );
    }

    #[test]
    fn a_signal_is_visible_after_a_long_job_name_even_in_outline() {
        let at = Timestamp::UNIX_EPOCH;
        let long = "a".repeat(80);
        let mut end = ended(
            ToolStatus::Completed,
            None,
            &format!("Job 17 ({long}) was ended by signal SIGKILL after 9s."),
        );
        end.passed = true;
        let run = Run {
            mark: marks::TOOL,
            started: at,
            live: "",
            unended: Unended::CutOff,
        };
        let folded = command_lines("Wait for job 17", &run, Some(&end), View::Folded, 40, &DARK);
        let outline = crate::ui::outline_lines::command_line(
            marks::TOOL,
            "Wait for job 17",
            at,
            Some(&end),
            Unended::CutOff,
            40,
            &DARK,
        );
        for row in [&folded[1], &outline] {
            assert!(row.spans.iter().any(|span| span.style.fg == Some(DARK.red) && span.content.contains("SIGKILL")), "{row}");
        }
    }

    #[test]
    fn a_started_job_still_names_its_job_number() {
        let mut end = ended(
            ToolStatus::Completed,
            None,
            "Job 17 (make) is running, 2s so far.",
        );
        end.passed = true;
        assert_eq!(
            job_result("Start job: make", marks::TOOL, &end, &DARK),
            Some(("", "job 17 is running, 2s so far".to_owned(), DARK.quiet))
        );
    }

    #[test]
    fn opened_output_keeps_a_literal_no_output_line_and_the_blank_line_after_it() {
        let run = Run {
            mark: marks::COMMAND,
            started: Timestamp::UNIX_EPOCH,
            live: "",
            unended: Unended::CutOff,
        };
        let end = ended(
            ToolStatus::Completed,
            Some(0),
            "exit code 0\n(no output)\n\n",
        );
        let open = shown_rows(&command_lines(
            "make",
            &run,
            Some(&end),
            View::Full,
            40,
            &DARK,
        ));
        assert_eq!(&open[2..], ["   │  (no output)", "   │  "]);
    }

    #[test]
    fn a_running_command_shows_its_newest_five_lines_and_a_line_still_being_written() {
        assert_eq!(newest_lines(""), Vec::<String>::new());
        assert_eq!(newest_lines("a\nb\n"), ["a", "b"]);
        let seven = format!("{}\npart", lines(6).join("\n"));
        assert_eq!(
            newest_lines(&seven),
            ["line 3", "line 4", "line 5", "line 6", "part"]
        );
        assert_eq!(newest_lines("  1%\r  5%\r 20%"), [" 20%"]);
        assert_eq!(newest_lines("a\r\nb\r\n"), ["a", "b"]);
    }

    #[test]
    fn a_long_name_of_a_sent_file_leaves_room_for_what_was_sent() {
        let file = SentFile {
            name: format!("{}/a.png", "deep/".repeat(30)),
            sent: "sent at 1385x866".to_owned(),
            picture: None,
        };

        let rows = sent_rows(&[file], 100);

        assert_eq!(display_width(&rows[0]), 100);
        assert!(rows[0].ends_with("/a.png   sent at 1385x866"), "{rows:?}");
    }

    /// The row on how `command` went and the colour of its words, in the steps and in the outline.
    fn shown_result(command: &str, exit_code: i32, output: &str) -> [(String, Color); 2] {
        let mut end = ended(ToolStatus::Completed, Some(exit_code), output);
        let result = CommandResult::new(command, exit_code, output);
        end.result = Some(result);
        end.passed = result.verdict == CommandVerdict::Passed;
        let at: Timestamp = "2027-01-10T09:00:00Z".parse().unwrap();
        let (mark, unended) = (marks::COMMAND, Unended::Running(at));
        let run = Run {
            mark,
            started: at,
            live: "",
            unended,
        };
        let step = command_lines(command, &run, Some(&end), View::Folded, 100, &DARK).remove(1);
        let outline = crate::ui::outline_lines::command_line(
            mark,
            command,
            at,
            Some(&end),
            unended,
            120,
            &DARK,
        );
        let step_words = step.spans[3..].iter().map(|span| span.content.as_ref());
        let outline_words = outline.spans[5..].iter().map(|span| span.content.as_ref());
        [
            (step_words.collect(), step.spans[3].style.fg.unwrap()),
            (outline_words.collect(), outline.spans[5].style.fg.unwrap()),
        ]
    }

    #[test]
    fn only_a_command_that_is_known_to_have_worked_has_the_green_mark() {
        let failed = "1 failed, 5 passed in 0.06s";
        for (command, exit_code, output, words, colour) in [
            (
                "pytest | tail",
                0,
                failed,
                "✗ 1 failed, 5 passed, exit code 0 after",
                DARK.red,
            ),
            ("pytest", 1, failed, "✗ 1 failed, 5 passed after", DARK.red),
            (
                "pytest | tail",
                0,
                "6 passed in 0.06s",
                "✓ 6 passed in",
                DARK.green,
            ),
            ("make", 0, "", "✓ finished in", DARK.green),
            ("make | tail", 0, "", "result not known after", DARK.amber),
            ("rg dates | head", 0, "", "finished in", DARK.quiet),
        ] {
            let shown = (format!("{words} 0.8s"), colour);
            assert_eq!(
                shown_result(command, exit_code, output),
                [shown.clone(), shown]
            );
        }
        let [step, outline] = shown_result("make", 2, "");
        assert_eq!(
            step,
            ("✗ failed with exit code 2 after 0.8s".to_owned(), DARK.red)
        );
        assert_eq!(outline, ("✗ failed after 0.8s".to_owned(), DARK.red));
    }
}
