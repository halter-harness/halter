//! Turns the steps on a prompt's rail into styled lines: commands, edits with their diffs,
//! notices and tool calls that never ran.

use halter_core::command_result::{CommandResult, CommandVerdict};
use halter_core::receipt::{Receipt, RewindKind};
use halter_core::shown_page::{PageKind, PageOpening, ShownPage};
use jiff::Timestamp;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::command_words::{failure_words, result_words};
use crate::skill_page::in_one_row;
use crate::ui::comment_rows::{Writer, prompt_rows};
use crate::ui::edit_diff::{DiffRow, EditDiff, RowKind};
use crate::ui::item_lines::{
    MARGIN, TEXT_START, display_width, duration, pieces, plain, rail_row, wrap,
};
use crate::ui::layout::{Detail, PictureHint};
use crate::ui::rewind_receipt::{self, Tense};
use crate::ui::state::{SentFile, StepEnd};
use crate::ui::step_row::{result_room, step_row};
use crate::ui::theme::{Theme, marks};

/// The narrowest a diff's line numbers are, so short files line up with the mock's layout.
const NUMBER_WIDTH: usize = 4;

/// Output lines shown while a command runs: its newest ones.
const LIVE_LINES: usize = 5;

/// What the screen knows of a command while it runs.
pub(crate) struct Run<'a> {
    /// The mark in front of it.
    pub(crate) mark: &'static str,
    /// Its newest output.
    pub(crate) live: &'a str,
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

/// What stands below the `row` of a command or a tool call that is open: the exact command where the row
/// does not show all of it, and then its output.
pub(crate) fn command_lines(
    row: &Line<'_>,
    command: &str,
    run: &Run<'_>,
    end: Option<&StepEnd>,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let printed = match end {
        Some(end) => {
            let output = command_output(&end.output, run.mark);
            detail_lines(output, theme.quiet, width, theme)
        }
        None => live_rows(run.live, LIVE_LINES, width, theme),
    };
    let mut lines = asked_lines(row, command, width, theme);
    add_below(&mut lines, printed, theme);
    lines
}

/// The whole of what a step was `asked` to do, or nothing when its `row` shows that.
fn asked_lines(row: &Line<'_>, asked: &str, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let asked = asked.trim();
    if row.to_string().contains(&plain(asked)) {
        return Vec::new();
    }
    detail_lines(asked, theme.text, width, theme)
}

/// Adds `more` to `lines`, with an empty row between them.
pub(crate) fn add_below(lines: &mut Vec<Line<'static>>, more: Vec<Line<'static>>, theme: &Theme) {
    if !lines.is_empty() && !more.is_empty() {
        lines.push(rail_row(theme));
    }
    lines.extend(more);
}

/// The last `most` lines that a running command printed so far, beside a dashed rail.
pub(crate) fn live_rows(
    live: &str,
    most: usize,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let newest = newest_lines(live, most);
    let rows = newest.iter().map(|text| live_row(text, width, theme));
    rows.collect()
}

/// A step that showed the user `page`: its title, which version it is at the right edge, and where it
/// is open. An app that came after text from `outside` says so, since that text can have had a hand in
/// it. An open one has the call and its result beneath them, as `told` has the two. The `key` opens
/// the page, when it is the newest.
pub(crate) fn page_lines(
    (page, outside): (&ShownPage, Option<&str>),
    told: (&str, &str),
    (detail, key): (Detail, Option<&str>),
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let room = text_width(width);
    let title = in_one_row(&page.title);
    let fits = |version: &String| display_width(version) <= result_room(&title, usize::MAX, width);
    let version = Some(page_version(page)).filter(fits);
    let version = version.unwrap_or_else(|| format!("version {}", page.version));
    let heading = step_row(
        (marks::PAGE, theme.amber),
        &Span::styled(title, Style::new().fg(theme.text)),
        vec![Span::styled(version, Style::new().fg(theme.faint))],
        width,
    );
    let state = match page.kind {
        PageKind::Document => page_state(page.opening, key),
        PageKind::App => app_state(page.opening, key),
    };
    let warning = outside.map(|source| {
        format!(
            "This session has read {}. Text from outside can steer the model, and an app can send \
             what is on it to another computer. /pages shows its file.",
            in_one_row(source)
        )
    });
    let mut lines = vec![heading];
    let warning = warning.map(|words| (words, theme.amber));
    for (words, colour) in std::iter::once((state, theme.quiet)).chain(warning) {
        lines.extend(wrap(&words, room).into_iter().map(|row| {
            let row = Span::styled(row, Style::new().fg(colour));
            rail_spans(vec![row], theme)
        }));
    }
    if detail == Detail::Open {
        lines.extend(detail_lines(told.0, theme.quiet, width, theme));
        lines.extend(detail_lines(told.1, theme.quiet, width, theme));
    }
    lines
}

/// Where a page is open, and what its `key` does.
fn page_state(opening: PageOpening, key: Option<&str>) -> String {
    let (state, on_key) = match opening {
        PageOpening::Opened => ("Opened in your browser.", "opens it again."),
        PageOpening::Changed => (
            "It went to the page open in your browser.",
            "opens it again.",
        ),
        PageOpening::OnKey => ("It didn't open by itself.", "opens it in your browser."),
        PageOpening::Failed => ("Your browser didn't open it.", "tries again."),
        // Only an app waits for a click.
        PageOpening::OnClick => ("A newer version waits in your browser.", "opens it."),
        PageOpening::NoBrowser => return NO_BROWSER.to_owned(),
    };
    match (opening, key) {
        (PageOpening::OnKey | PageOpening::Failed, None) => format!("{state} /pages opens it."),
        (_, None) => state.to_owned(),
        (PageOpening::OnKey, Some(key)) => format!("{key} {on_key}"),
        (_, Some(key)) => format!("{state} {key} {on_key}"),
    }
}

const NO_BROWSER: &str = "Halter can't open a browser here. /pages has an address for yours.";

const CLICK: &str = "Your browser had an older version open. A click there gets this one.";

/// How the user opens an app, which never opens by itself.
fn app_state(opening: PageOpening, key: Option<&str>) -> String {
    match opening {
        PageOpening::NoBrowser => NO_BROWSER.to_owned(),
        PageOpening::OnClick => key.map_or_else(
            || CLICK.to_owned(),
            |key| format!("{CLICK} {key} opens it too."),
        ),
        PageOpening::OnKey | PageOpening::Opened | PageOpening::Changed | PageOpening::Failed => {
            key.map_or_else(
                || "An app waits for you. /pages opens it.".to_owned(),
                |key| format!("An app waits for you. Press {key} to open it."),
            )
        }
    }
}

/// Which version of what kind `page` is.
pub(crate) fn page_version(page: &ShownPage) -> String {
    let kind = match page.kind {
        PageKind::Document => "document",
        PageKind::App => "app",
    };
    format!("{kind}, version {}", page.version)
}

/// What stands below the `row` of an edit that is open: its diff, or why it failed.
pub(crate) fn edit_lines(
    row: &Line<'_>,
    path: &str,
    diff: Option<&EditDiff>,
    end: Option<&StepEnd>,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let mut lines = asked_lines(row, path, width, theme);
    let below = match (end, diff) {
        (_, Some(diff)) => diff_lines(diff, width, theme),
        (Some(end), None) => detail_lines(&end.output, theme.quiet, width, theme),
        (None, None) => Vec::new(),
    };
    add_below(&mut lines, below, theme);
    lines
}

/// What stands below the `row` of a call that never ran and is open: what it `asked` for and why it did
/// not run.
pub(crate) fn not_run_lines(
    row: &Line<'_>,
    asked: &str,
    reason: &str,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let mut lines = asked_lines(row, asked, width, theme);
    let reason = detail_lines(reason, theme.quiet, width, theme);
    add_below(&mut lines, reason, theme);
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
    let words = prompt_rows(text, text_width(width)).into_iter();
    let words = words.map(|(writer, words)| {
        let colour = match writer {
            Writer::User => theme.text,
            Writer::Other => theme.quiet,
        };
        vec![Span::styled(words, Style::new().fg(colour))]
    });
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

/// What a rewind did: one line, and below it every part of its receipt when it is open.
pub(crate) fn rewound_lines(
    place: &str,
    kind: RewindKind,
    receipt: &Receipt,
    detail: Detail,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let summary = rewind_receipt::summary(place, kind, receipt);
    let mut rows: Vec<_> = wrap(&plain(&summary), text_width(width))
        .into_iter()
        .map(|words| vec![Span::styled(words, Style::new().fg(theme.text))])
        .collect();
    if detail == Detail::Open {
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
fn mark_colour(mark: &str, theme: &Theme) -> Color {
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

/// The last `most` lines of a running command's output. A line still being written counts.
fn newest_lines(live: &str, most: usize) -> Vec<String> {
    let lines: Vec<&str> = live
        .trim_end_matches('\n')
        .split('\n')
        .map(as_printed_last)
        .collect();
    if lines == [""] {
        return Vec::new();
    }
    let skip = lines.len().saturating_sub(most);
    lines[skip..].iter().map(|line| plain(line)).collect()
}

/// The line that says why a step failed, cut to the space beside the rail.
pub(crate) fn reason_row(reason: &str, width: usize, theme: &Theme) -> Line<'static> {
    let words = cut(&plain(reason), text_width(width));
    rail_spans(
        vec![Span::styled(words, Style::new().fg(theme.quiet))],
        theme,
    )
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

/// Shell and check results start with an exit summary already shown in the status row.
pub(crate) fn command_output<'a>(output: &'a str, mark: &str) -> &'a str {
    if matches!(mark, marks::COMMAND | marks::CHECK)
        && let Some((head, body)) = output.split_once('\n')
        && head.starts_with("exit code ")
    {
        return body;
    }
    output
}

/// The lines of `text` beside the rail, with the long ones broken to fit.
pub(crate) fn detail_lines(
    text: &str,
    colour: Color,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let text = plain(text);
    text.lines()
        .flat_map(|line| pieces(line, text_width(width)))
        .map(|line| rail_spans(vec![Span::styled(line, Style::new().fg(colour))], theme))
        .collect()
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

/// How a step went, in a few words and with their colour. None when it worked and there is no more to
/// say.
///
/// A wait that is done does not say whether the job itself worked, so its words tell of the job.
pub(crate) fn outcome(
    label: &str,
    tool: &str,
    end: &StepEnd,
    theme: &Theme,
) -> Option<(String, Color)> {
    if let Some(result) = &end.result {
        verdict_words(result, theme)
    } else if end.passed && tool == marks::PICTURE {
        Some((what_was_sent(label, &end.output), theme.quiet))
    } else if end.passed {
        None
    } else {
        // The time goes on in the same row, so a whole sentence loses its full stop.
        let reason = reason(&end.output);
        let words = format!("{} {}", marks::FAILED, reason.trim_end_matches('.'));
        Some((words, theme.red))
    }
}

/// How a command that ended went, or none when it worked and printed no counts of tests. What is not
/// known stands out, since it can hide a failure.
fn verdict_words(result: &CommandResult, theme: &Theme) -> Option<(String, Color)> {
    match result.verdict {
        CommandVerdict::Passed | CommandVerdict::Ended => {
            let words = || (result_words(result), theme.quiet);
            result.tests.is_some().then(words)
        }
        CommandVerdict::Failed => {
            let words = format!("{} {}", marks::FAILED, failure_words(result));
            Some((words, theme.red))
        }
        CommandVerdict::NotKnown => Some((result_words(result), theme.amber)),
    }
}

/// The mark in front of how a background job went, and its colour.
fn verdict_mark(verdict: CommandVerdict, theme: &Theme) -> (&'static str, Color) {
    match verdict {
        CommandVerdict::Failed => (marks::FAILED, theme.red),
        CommandVerdict::Passed | CommandVerdict::Ended => ("", theme.quiet),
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
) -> Option<(&'static str, String, Color)> {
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
) -> Option<(&'static str, String, Color)> {
    let target = command.strip_prefix("Wait for job ")?;
    if note == Some("The user sent a message, so this returned early.") {
        return Some(("", "wait ended early".to_owned(), theme.amber));
    }
    let (_, expected) = target.split_once(" to print ")?;
    let outcome = note.and_then(|note| note.strip_prefix(expected));
    Some(match outcome {
        Some(" appeared.") => ("", "expected output appeared".to_owned(), theme.quiet),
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

/// How long a step took, to stand after the `words` on how it went. None when that is not known or the
/// words say it themselves, as those of a time limit do.
pub(crate) fn took(end: &StepEnd, words: &str) -> Option<String> {
    let time = end.duration_ms.map(run_time)?;
    (!words.contains(" after ")).then_some(time)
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

/// The diff's rows beside the rail.
pub(crate) fn diff_lines(diff: &EditDiff, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let numbers = diff.rows.iter().filter_map(|row| row.number);
    let biggest = numbers.max().unwrap_or(0);
    let number_width = biggest.to_string().len().max(NUMBER_WIDTH);
    let rows = diff.rows.iter();
    rows.flat_map(|row| diff_rows(row, number_width, width, theme))
        .collect()
}

/// One line of a diff: its line number, a sign and the text, on a fill for a change. A
/// long line is broken across rows.
fn diff_rows(
    row: &DiffRow,
    number_width: usize,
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
    pieces(&plain(&row.text), room.max(1))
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
    use halter_core::event::ToolStatus;

    use super::*;
    use crate::ui::step_row::{KnownOfCommand, command_row, edit_row, not_run_row};
    use crate::ui::theme::DARK;

    /// The row of the step `label` that has ended with `end`, or else still runs, and what stands below it
    /// once it is open.
    fn open(
        mark: &'static str,
        [label, command]: [&str; 2],
        live: &str,
        end: Option<&StepEnd>,
        width: usize,
    ) -> Vec<String> {
        let at = Timestamp::UNIX_EPOCH;
        let now = Unended::Running(at);
        let row = command_row(
            (mark, label),
            at,
            end,
            now,
            KnownOfCommand::default(),
            width,
            &DARK,
        );
        let below = command_lines(&row, command, &Run { mark, live }, end, width, &DARK);
        let rows = [row].into_iter().chain(below);
        rows.map(|row| row.to_string()).collect()
    }

    fn lines(count: usize) -> Vec<String> {
        (1..=count).map(|number| format!("line {number}")).collect()
    }

    #[test]
    fn an_open_step_shows_every_line_of_output_and_the_whole_diff() {
        let output = format!("exit code 2\n{}", lines(40).join("\n"));
        let end = ended(ToolStatus::Completed, Some(2), &output);

        let rows = open(marks::COMMAND, ["make"; 2], "", Some(&end), 100);

        assert_eq!(rows.len(), 41, "the step's own row and 40 lines");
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
        assert_eq!(diff_lines(&diff, 100, &DARK).len(), 40);
    }

    #[test]
    fn long_lines_of_output_and_of_a_diff_wrap() {
        let long = "e".repeat(200);
        let output = format!("exit code 1\n{long}");
        let end = ended(ToolStatus::Completed, Some(1), &output);

        let rows = open(marks::COMMAND, ["make"; 2], "", Some(&end), 100);

        // 200 columns beside the rail, which has 91 in a window of 100: three rows.
        assert_eq!(rows.len(), 4, "{rows:#?}");
        assert_eq!(rows[1..].concat().matches('e').count(), 200);
        let diff = EditDiff {
            added: 1,
            removed: 0,
            rows: vec![DiffRow {
                kind: RowKind::Added,
                number: Some(7),
                text: long.clone(),
            }],
        };
        let rows: Vec<String> = diff_lines(&diff, 100, &DARK)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(rows.len(), 3, "{rows:#?}");
        assert!(rows[0].starts_with("   │     7 + e"), "{rows:#?}");
        assert!(rows[1].starts_with("   │         e"), "{rows:#?}");
    }

    #[test]
    fn an_open_script_shows_its_source_an_empty_row_and_what_it_printed() {
        let command = "python3 - <<'PY'\nprint('running checks')\nPY";
        let called = ["python3 script, 3 lines", command];

        let running = open(marks::COMMAND, called, "running checks", None, 80);
        let silent = open(marks::COMMAND, called, "", None, 80);
        let end = ended(ToolStatus::Completed, Some(0), "exit code 0\ndone");
        let over = open(marks::COMMAND, called, "", Some(&end), 80);

        assert!(running[0].starts_with("   $  python3 script, 3 lines  "));
        let source = [
            "   │  python3 - <<'PY'",
            "   │  print('running checks')",
            "   │  PY",
        ];
        assert_eq!(running[1..4], source);
        assert_eq!(running[4..], ["   │", "   ┆  running checks"]);
        assert_eq!(silent[1..], source);
        assert_eq!(over[4..], ["   │", "   │  done"]);
    }

    #[test]
    fn an_open_step_shows_what_was_asked_only_where_its_row_does_not() {
        let end = ended(ToolStatus::Completed, Some(0), "exit code 0\nok");
        let long = format!("make {}", "all ".repeat(20).trim_end());
        for (label, command, is_shown) in [
            ("make", "make\n", false),
            ("make", "cd /work/dates && make", true),
            (&long, &long, true),
        ] {
            let rows = open(marks::COMMAND, [label, command], "", Some(&end), 60);
            let command = command.trim();
            assert_eq!(
                rows[1..]
                    .concat()
                    .contains(&command[..20.min(command.len())]),
                is_shown
            );
        }

        let failed = ended(ToolStatus::Failed, None, "No such text in the file.");
        let path = format!("{}/dates.py", "deep".repeat(20));
        let row = edit_row(&path, None, Some(&failed), Unended::CutOff, 60, &DARK);
        let edit = shown_rows(&edit_lines(&row, &path, None, Some(&failed), 60, &DARK));
        assert_eq!(edit.len(), 4, "the path in two rows: {edit:#?}");
        assert_eq!(edit[2..], ["   │", "   │  No such text in the file."]);

        let status = ToolStatus::RefusedByBoundary;
        let row = not_run_row(("edit", "{}"), status, 60, &DARK);
        let not_run = not_run_lines(&row, "edit {}", "Outside.\nAsk first.", 60, &DARK);
        assert_eq!(shown_rows(&not_run), ["   │  Outside.", "   │  Ask first."]);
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
            page: None,
            outside_source: None,
            status,
            exit_code,
            duration_ms: Some(800),
            output: output.to_owned(),
            bytes_left_out: 0,
            result: (status == ToolStatus::Completed)
                .then_some(exit_code)
                .flatten()
                .map(|code| CommandResult::new("make", code, "")),
            passed: status == ToolStatus::Completed && exit_code == Some(0),
            picture: None,
        }
    }

    /// The rows of a call that showed a page, as open as `detail` says, on a screen of `width` columns.
    fn page_rows(
        opening: PageOpening,
        detail: Detail,
        key: Option<&str>,
        width: usize,
    ) -> Vec<String> {
        let page = ShownPage {
            page: "report-1a2b3c4d".to_owned(),
            version: 3,
            title: "How the small models did in December".to_owned(),
            kind: PageKind::Document,
            opening,
        };
        let told = ("show report.md", "What the model was told.");
        shown_rows(&page_lines(
            (&page, None),
            told,
            (detail, key),
            width,
            &DARK,
        ))
    }

    /// The same of an app.
    fn app_rows(opening: PageOpening, outside: Option<&str>, key: Option<&str>) -> Vec<String> {
        let page = ShownPage {
            page: "budget-1a2b3c4d".to_owned(),
            version: 1,
            title: "Retry budget calculator".to_owned(),
            kind: PageKind::App,
            opening,
        };
        let told = ("show budget.html", "What the model was told.");
        let place = (Detail::Closed, key);
        shown_rows(&page_lines((&page, outside), told, place, 80, &DARK))
    }

    #[test]
    fn an_app_waits_for_the_user_and_says_what_can_have_had_a_hand_in_it() {
        let key = Some("ctrl+s");
        let rows = app_rows(PageOpening::OnKey, None, key);
        assert!(rows[0].ends_with("  app, version 1"), "{}", rows[0]);
        assert_eq!(
            rows[1..],
            ["   │  An app waits for you. Press ctrl+s to open it."]
        );
        let rows = app_rows(PageOpening::OnKey, None, None);
        assert_eq!(rows[1..], ["   │  An app waits for you. /pages opens it."]);
        let click = "Your browser had an older version open. A click there gets this one.";
        let rows = app_rows(PageOpening::OnClick, None, None);
        assert_eq!(rows[1..], [format!("   │  {click}")]);
        let rows = app_rows(PageOpening::OnClick, None, key);
        assert_eq!(rows[1], format!("   │  {click}"));
        assert_eq!(rows[2..], ["   │  ctrl+s opens it too."]);
        let rows = app_rows(PageOpening::NoBrowser, None, key);
        assert_eq!(
            rows[1..],
            ["   │  Halter can't open a browser here. /pages has an address for yours."]
        );

        let rows = app_rows(PageOpening::OnKey, Some("a\u{1b}[2J\u{202e}\nb.pdf"), key);
        assert_eq!(
            rows[1],
            "   │  An app waits for you. Press ctrl+s to open it."
        );
        let warning = rows[2..].concat();
        assert!(warning.contains("has read "), "{warning}");
        assert!(warning.contains("b.pdf."), "{warning}");
        for hidden in ['\u{1b}', '\u{202e}'] {
            assert!(!warning.contains(hidden), "{warning}");
        }
    }

    #[test]
    fn a_page_has_its_title_its_version_and_how_to_open_it() {
        for (opening, newest, older) in [
            (
                PageOpening::Opened,
                "Opened in your browser. ctrl+s opens it again.",
                "Opened in your browser.",
            ),
            (
                PageOpening::Changed,
                "It went to the page open in your browser. ctrl+s opens it again.",
                "It went to the page open in your browser.",
            ),
            (
                PageOpening::OnKey,
                "ctrl+s opens it in your browser.",
                "It didn't open by itself. /pages opens it.",
            ),
            (
                PageOpening::Failed,
                "Your browser didn't open it. ctrl+s tries again.",
                "Your browser didn't open it. /pages opens it.",
            ),
            (
                PageOpening::NoBrowser,
                "Halter can't open a browser here. /pages has an address for yours.",
                "Halter can't open a browser here. /pages has an address for yours.",
            ),
        ] {
            let rows = page_rows(opening, Detail::Closed, Some("ctrl+s"), 80);
            assert_eq!(rows.len(), 2, "{rows:?}");
            let title = "   ▤  How the small models did in December ";
            assert!(rows[0].starts_with(title), "{}", rows[0]);
            assert!(rows[0].ends_with("  document, version 3"), "{}", rows[0]);
            assert_eq!(rows[0].chars().count(), 80 - MARGIN);
            assert_eq!(rows[1], format!("   │  {newest}"));
            let rows = page_rows(opening, Detail::Closed, None, 80);
            assert_eq!(rows[1], format!("   │  {older}"));
        }
        let full = page_rows(PageOpening::Opened, Detail::Open, None, 80);
        assert_eq!(full[2], "   │  show report.md");
        assert_eq!(full[3], "   │  What the model was told.");
    }

    #[test]
    fn a_page_on_a_narrow_screen_keeps_its_version_and_its_key() {
        let rows = page_rows(PageOpening::NoBrowser, Detail::Closed, Some("ctrl+s"), 40);
        assert!(rows.iter().all(|row| row.chars().count() <= 40), "{rows:?}");
        assert!(rows[0].contains("…  version 3"), "{}", rows[0]);
        assert_eq!(rows[0].chars().count(), 40 - MARGIN);
        assert!(rows.concat().contains("/pages"), "{rows:?}");
    }

    #[test]
    fn a_pages_title_can_not_turn_its_row_around() {
        let page = ShownPage {
            page: "report-1a2b3c4d".to_owned(),
            version: 1,
            title: "Costs \u{202e}rebmeceD".to_owned(),
            kind: PageKind::Document,
            opening: PageOpening::Opened,
        };
        let rows = page_lines((&page, None), ("", ""), (Detail::Closed, None), 80, &DARK);
        let row = rows[0].to_string();
        assert!(row.contains(r"Costs \u{202e}rebmeceD"), "{row}");
    }

    #[test]
    fn a_page_says_that_it_is_a_document_only_beside_its_whole_title() {
        let mut closest = usize::MAX;
        for width in 40..100 {
            let rows = page_rows(PageOpening::Opened, Detail::Closed, None, width);
            let Some((title, _)) = rows[0].split_once("document, version 3") else {
                continue;
            };
            assert!(title.contains("did in December "), "{width}: {title}");
            closest = closest.min(title.len() - title.trim_end().len());
        }
        assert_eq!(closest, 2);
    }

    #[test]
    fn a_look_at_a_file_ends_with_what_was_sent_of_it() {
        for (command, output, shown) in [
            (
                "view scan.pdf, page 3",
                "scan.pdf, page 3: sent at 952x1232.",
                "sent at 952x1232   0.8s",
            ),
            (
                "view a: b.pdf",
                "a: b.pdf: PDF, 2 pages.\nIts text is below.",
                "PDF, 2 pages   0.8s",
            ),
            ("view a.png", "The file is read.", "The file is read   0.8s"),
        ] {
            let mut end = ended(ToolStatus::Completed, None, output);
            end.passed = true;
            let rows = open(marks::PICTURE, [command; 2], "", Some(&end), 80);
            assert!(rows[0].ends_with(&format!("  {shown}")), "{}", rows[0]);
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
        let why = "wiki did not answer in time.\nThe call may have been done.";
        let end = ended(ToolStatus::TimedOut, None, why);
        let rows = open(marks::TOOL, ["wiki find {}"; 2], "", Some(&end), 60);
        assert_eq!(
            rows,
            [
                "   ◇  wiki find {}   ✗ wiki did not answer in time   0.8s",
                "   │  wiki did not answer in time.",
                "   │  The call may have been done.",
            ]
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
        let rows = open(marks::TOOL, [command; 2], "", Some(&end), 52);
        assert_eq!(rows[0], "   ◇  Wait for job 17  ✗ job exited with code 101");
        assert!(rows.last().unwrap().ends_with("test results"));
    }

    #[test]
    fn zero_exit_does_not_make_a_missing_or_unconfirmed_wait_a_good_one() {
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
                "",
                "expected output appeared",
                DARK.quiet,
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
    fn a_signal_is_visible_after_a_long_job_name() {
        let long = "a".repeat(80);
        let output = format!("Job 17 ({long}) was ended by signal SIGKILL after 9s.");
        let mut end = ended(ToolStatus::Completed, None, &output);
        end.passed = true;
        let called = (marks::TOOL, "Wait for job 17");
        let at = Timestamp::UNIX_EPOCH;

        let row = command_row(
            called,
            at,
            Some(&end),
            Unended::CutOff,
            KnownOfCommand::default(),
            40,
            &DARK,
        );

        let tells =
            |span: &Span| span.style.fg == Some(DARK.red) && span.content.contains("SIGKILL");
        assert!(row.spans.iter().any(tells), "{row}");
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
        let end = ended(
            ToolStatus::Completed,
            Some(0),
            "exit code 0\n(no output)\n\n",
        );
        let rows = open(marks::COMMAND, ["make"; 2], "", Some(&end), 40);
        assert_eq!(rows[1..], ["   │  (no output)", "   │  "]);
    }

    #[test]
    fn the_newest_lines_of_a_running_command_hold_one_still_being_written() {
        assert_eq!(newest_lines("", 5), Vec::<String>::new());
        assert_eq!(newest_lines("a\nb\n", 5), ["a", "b"]);
        let seven = format!("{}\npart", lines(6).join("\n"));
        assert_eq!(
            newest_lines(&seven, 5),
            ["line 3", "line 4", "line 5", "line 6", "part"]
        );
        assert_eq!(newest_lines("  1%\r  5%\r 20%", 5), [" 20%"]);
        assert_eq!(newest_lines("a\r\nb\r\n", 5), ["a", "b"]);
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

    /// What the row of `command` says of how it went, with the colour of the first word.
    fn shown_result(command: &str, exit_code: i32, output: &str) -> (String, Color) {
        let mut end = ended(ToolStatus::Completed, Some(exit_code), output);
        let result = CommandResult::new(command, exit_code, output);
        end.result = Some(result);
        end.passed = result.verdict == CommandVerdict::Passed;
        let (at, called) = (Timestamp::UNIX_EPOCH, (marks::COMMAND, command));
        let row = command_row(
            called,
            at,
            Some(&end),
            Unended::CutOff,
            KnownOfCommand::default(),
            120,
            &DARK,
        );
        let words = row.spans[5..].iter().map(|span| span.content.as_ref());
        (words.collect(), row.spans[5].style.fg.unwrap())
    }

    #[test]
    fn a_failure_and_an_unknown_result_stand_out_and_a_good_one_does_not() {
        let failed = "1 failed, 5 passed in 0.06s";
        for (command, exit_code, output, words, colour) in [
            (
                "pytest | tail",
                0,
                failed,
                "✗ 1 failed, 5 passed, exit code 0   0.8s",
                DARK.red,
            ),
            ("pytest", 1, failed, "✗ 1 failed, 5 passed   0.8s", DARK.red),
            (
                "pytest | tail",
                0,
                "6 passed in 0.06s",
                "6 passed   0.8s",
                DARK.quiet,
            ),
            ("make", 0, "", " 0.8s", DARK.faint),
            ("make", 2, "", "✗ exit code 2   0.8s", DARK.red),
            ("make | tail", 0, "", "result not known   0.8s", DARK.amber),
            ("rg dates | head", 0, "", " 0.8s", DARK.faint),
        ] {
            let shown = shown_result(command, exit_code, output);
            assert_eq!(shown, (words.to_owned(), colour), "{command}");
        }
    }
}
