//! Turns the steps on a prompt's rail into styled lines: commands, edits with their diffs,
//! notices and tool calls that never ran.

use halter_core::event::ToolStatus;
use halter_core::receipt::{Receipt, RewindKind};
use jiff::Timestamp;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::ui::edit_diff::{DiffRow, EditDiff, RowKind};
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, duration, pieces, plain, wrap};
use crate::ui::layout::{PictureHint, View};
use crate::ui::rewind_receipt::{self, Tense};
use crate::ui::state::{SentFile, StepEnd, seconds_between};
use crate::ui::theme::{Theme, marks};

/// Output lines kept from the start of a command that passed.
const HEAD_LINES: usize = 2;

/// Output lines kept from the end of a command that passed.
const TAIL_LINES: usize = 5;

/// Output lines kept from the end of a command that failed, where its error usually is.
const FAILED_TAIL_LINES: usize = 10;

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

/// A shell command or a call to another tool: its text, then its newest output and how long it
/// has run, or its output and how it ended. The full view shows all of the output, and the others fold it.
pub(crate) fn command_lines(
    command: &str,
    run: &Run<'_>,
    end: Option<&StepEnd>,
    view: View,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let mut lines = header(run.mark, command_spans(command, width), theme);
    match end {
        None => {
            for text in newest_lines(run.live) {
                lines.push(live_row(&text, width, theme));
            }
            lines.push(match run.unended {
                Unended::Running(now) => running_row(seconds_between(run.started, now), theme),
                Unended::CutOff => cut_off_row(theme),
            });
        }
        Some(end) => {
            let body = command_output(&end.output);
            match view {
                // Every line, and every long line whole, broken across rows.
                View::Full => {
                    for line in &body {
                        for piece in pieces(line, text_width(width)) {
                            lines.push(output_row(Folded::Shown(&piece), width, theme));
                        }
                    }
                }
                View::Folded | View::Outline => {
                    for row in folded(&body, !end.passed) {
                        lines.push(output_row(row, width, theme));
                    }
                }
            }
            let finished = if run.mark == marks::PICTURE {
                what_was_sent(command, &end.output)
            } else {
                "finished".to_owned()
            };
            lines.extend(command_result(end, finished, width, theme));
        }
    }
    lines
}

/// A file edit: the path, the lines added and removed, and the diff, or why it failed. The
/// full view shows the whole diff, and the others fold a long one.
pub(crate) fn edit_lines(
    path: &str,
    diff: Option<&EditDiff>,
    end: Option<&StepEnd>,
    unended: Unended,
    view: View,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let mut title = vec![Span::styled(
        cut(&plain(path), text_width(width)),
        Style::new().add_modifier(Modifier::BOLD),
    )];
    if let Some(diff) = diff {
        title.push(Span::raw("  "));
        title.push(Span::styled(
            format!("{}{}", marks::ADDED, diff.added),
            Style::new().fg(theme.green),
        ));
        title.push(Span::raw(" "));
        title.push(Span::styled(
            format!("{}{}", marks::REMOVED, diff.removed),
            Style::new().fg(theme.red),
        ));
    }
    let mut lines = header(marks::EDIT, vec![title], theme);
    match (end, diff) {
        (None, _) => lines.push(match unended {
            Unended::Running(_) => running_row(0, theme),
            Unended::CutOff => cut_off_row(theme),
        }),
        (Some(_), Some(diff)) => lines.extend(diff_lines(diff, view, width, theme)),
        (Some(end), None) => {
            let failure = plain(&end.output);
            let mut words = wrap(&failure, text_width(width).saturating_sub(2)).into_iter();
            let first = words.next().unwrap_or_default();
            lines.push(rail_spans(
                vec![
                    Span::styled(format!("{} ", marks::FAILED), Style::new().fg(theme.red)),
                    Span::styled(first, Style::new().fg(theme.quiet)),
                ],
                theme,
            ));
            for rest in words {
                lines.push(rail_spans(
                    vec![Span::styled(
                        format!("  {rest}"),
                        Style::new().fg(theme.quiet),
                    )],
                    theme,
                ));
            }
        }
    }
    lines
}

/// A tool call that never ran: the tool and input the model wrote, and why.
pub(crate) fn not_run_lines(
    name: &str,
    input: &str,
    reason: &str,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let call = cut(&plain(&format!("{name} {input}")), text_width(width));
    let mut lines = header(
        marks::NOTICE,
        vec![vec![Span::styled(call, Style::new().fg(theme.text))]],
        theme,
    );
    for words in wrap(&plain(reason), text_width(width)) {
        lines.push(rail_spans(
            vec![Span::styled(words, Style::new().fg(theme.faint))],
            theme,
        ));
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
fn command_spans(command: &str, width: usize) -> Vec<Vec<Span<'static>>> {
    wrap(&plain(command), text_width(width))
        .into_iter()
        .map(|words| {
            vec![Span::styled(
                words,
                Style::new().add_modifier(Modifier::BOLD),
            )]
        })
        .collect()
}

/// Rows with the step's mark beside the first and the rail beside the rest.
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

/// What a command printed, without the first line, which says how it ended and is shown as
/// the result instead.
fn command_output(output: &str) -> Vec<String> {
    let body: Vec<String> = plain(output).lines().skip(1).map(str::to_owned).collect();
    if body == ["(no output)"] {
        return Vec::new();
    }
    body
}

/// One row of a folded output: a line, or a note of how many lines are left out there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folded<'a> {
    Shown(&'a str),
    LeftOut(usize),
}

/// The output's first and last lines for a command that passed, or its last lines for one
/// that failed, with a note where lines are left out.
fn folded(lines: &[String], failed: bool) -> Vec<Folded<'_>> {
    let (head, tail) = if failed {
        (0, FAILED_TAIL_LINES)
    } else {
        (HEAD_LINES, TAIL_LINES)
    };
    if lines.len() <= head + tail {
        return lines.iter().map(|line| Folded::Shown(line)).collect();
    }
    let mut rows: Vec<Folded<'_>> = lines[..head]
        .iter()
        .map(|line| Folded::Shown(line))
        .collect();
    rows.push(Folded::LeftOut(lines.len() - head - tail));
    rows.extend(
        lines[lines.len() - tail..]
            .iter()
            .map(|line| Folded::Shown(line)),
    );
    rows
}

fn output_row(row: Folded<'_>, width: usize, theme: &Theme) -> Line<'static> {
    match row {
        Folded::Shown(text) => rail_spans(
            vec![Span::styled(
                cut(text, text_width(width)),
                Style::new().fg(theme.quiet),
            )],
            theme,
        ),
        Folded::LeftOut(count) => left_out_row(count, theme),
    }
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

/// How a command ended: in the words of `finished` when it went well, or failed with its exit code, or
/// the first line of its output when it did not exit on its own, and how long it ran. A long reason
/// goes on in the next rows.
fn command_result(
    end: &StepEnd,
    finished: String,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let (mark, words, colour) = match (end.status, end.exit_code) {
        _ if end.passed => (marks::PASSED, finished, theme.green),
        (ToolStatus::Completed, Some(code)) => (
            marks::FAILED,
            format!("failed with exit code {code}"),
            theme.red,
        ),
        _ => (marks::FAILED, reason(&end.output), theme.red),
    };
    let took = took(end, &words);
    let room = text_width(width).saturating_sub(2);
    let mut rows = wrap(&words, room);
    let last = rows.last().map_or(0, |row| display_width(row));
    let took_fits = last + display_width(&took) <= room;
    if !took_fits {
        rows.push(String::new());
    }
    let count = rows.len();
    let mut lines = Vec::with_capacity(count);
    for (index, row) in rows.into_iter().enumerate() {
        let side = if index == 0 { mark } else { " " };
        let mut spans = vec![Span::styled(
            format!("{side} {row}"),
            Style::new().fg(colour),
        )];
        if index + 1 == count {
            let took = if took_fits { &took } else { took.trim_start() };
            spans.push(Span::styled(took.to_owned(), Style::new().fg(theme.faint)));
        }
        lines.push(rail_spans(spans, theme));
    }
    lines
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
/// passed and ` after 0.8s` for one that did not. Nothing when that is not known or the words
/// say it themselves, as those of a time limit do. After a whole sentence it is one too.
pub(crate) fn took(end: &StepEnd, words: &str) -> String {
    match end.duration_ms.map(run_time) {
        Some(time) if end.passed => format!(" in {time}"),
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
        assert_eq!(rows[1], "   │  line 1");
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
    fn the_full_view_breaks_a_long_line_across_rows_and_the_folded_view_cuts_it() {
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
        assert_eq!(full[1..4].concat().matches('e').count(), 200);
        assert_eq!(folded.len(), 3, "{folded:#?}");
        assert!(folded[1].ends_with(marks::FOLDED));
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
    fn a_passed_command_keeps_its_first_two_and_last_five_lines() {
        let output = lines(20);
        assert_eq!(
            folded(&output, false),
            [
                Folded::Shown("line 1"),
                Folded::Shown("line 2"),
                Folded::LeftOut(13),
                Folded::Shown("line 16"),
                Folded::Shown("line 17"),
                Folded::Shown("line 18"),
                Folded::Shown("line 19"),
                Folded::Shown("line 20"),
            ]
        );
        assert_eq!(folded(&lines(7), false).len(), 7);
        assert_eq!(folded(&lines(8), false)[2], Folded::LeftOut(1));
    }

    #[test]
    fn a_failed_command_keeps_its_last_ten_lines() {
        let output = lines(12);
        let rows = folded(&output, true);
        assert_eq!(rows[0], Folded::LeftOut(2));
        assert_eq!(rows[1], Folded::Shown("line 3"));
        assert_eq!(rows.len(), 11);
        assert_eq!(folded(&lines(10), true).len(), 10);
    }

    #[test]
    fn the_first_output_line_is_the_result_and_no_output_is_nothing() {
        assert_eq!(command_output("exit code 0\nF.\nok"), ["F.", "ok"]);
        assert_eq!(
            command_output("exit code 0\n(no output)"),
            Vec::<String>::new()
        );
        assert_eq!(
            command_output("the command could not start: no bash"),
            Vec::<String>::new()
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
    fn a_long_reason_goes_on_in_the_next_rows_with_the_time_after_it() {
        let run = Run {
            mark: marks::TOOL,
            started: Timestamp::UNIX_EPOCH,
            live: "",
            unended: Unended::CutOff,
        };
        let rows = |output: &str| {
            let end = ended(ToolStatus::TimedOut, None, output);
            shown_rows(&command_lines(
                "wiki find {}",
                &run,
                Some(&end),
                View::Folded,
                40,
                &crate::ui::theme::DARK,
            ))
        };
        assert_eq!(
            rows("wiki did not answer in time. The call may have been done."),
            [
                "   ◇  wiki find {}",
                "   │  ✗ wiki did not answer in time.",
                "   │    The call may have been done.",
                "   │    It took 0.8s.",
            ]
        );
        assert_eq!(
            rows("wiki is gone.").last().unwrap(),
            "   │  ✗ wiki is gone. It took 0.8s."
        );
    }

    #[test]
    fn a_command_that_exits_with_0_keeps_its_first_lines_and_one_that_does_not_drops_them() {
        let output = format!("exit code 0\n{}", lines(20).join("\n"));
        let at: Timestamp = "2027-01-10T09:00:00Z".parse().unwrap();
        let rows = |end: &StepEnd| {
            let run = Run {
                mark: marks::COMMAND,
                started: at,
                live: "",
                unended: Unended::Running(at),
            };
            shown_rows(&command_lines(
                "make",
                &run,
                Some(end),
                View::Folded,
                100,
                &crate::ui::theme::DARK,
            ))
        };

        let passed = rows(&ended(ToolStatus::Completed, Some(0), &output));
        assert_eq!(passed[1], "   │  line 1");
        assert_eq!(passed.last().unwrap(), "   │  ✓ finished in 0.8s");

        let failed = rows(&ended(ToolStatus::Completed, Some(2), &output));
        assert_eq!(failed[1], "   │  … 10 more lines");
        assert_eq!(
            failed.last().unwrap(),
            "   │  ✗ failed with exit code 2 after 0.8s"
        );

        let timed_out = rows(&ended(
            ToolStatus::TimedOut,
            None,
            "timed out after 30 s and was stopped\nslow",
        ));
        assert_eq!(timed_out[1], "   │  slow");
        assert_eq!(
            timed_out.last().unwrap(),
            "   │  ✗ timed out after 30s and was stopped"
        );

        let out_of_time = rows(&ended(
            ToolStatus::TimedOut,
            None,
            "stopped after 0.5 s because the prompt's time ran out\n(no output)",
        ));
        assert_eq!(
            out_of_time.last().unwrap(),
            "   │  ✗ stopped after 0.5s because the prompt's time ran out"
        );

        let killed = rows(&ended(
            ToolStatus::Completed,
            None,
            "stopped by signal SIGKILL",
        ));
        assert_eq!(
            killed.last().unwrap(),
            "   │  ✗ stopped by signal SIGKILL after 0.8s"
        );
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
}
