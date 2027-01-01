//! Turns the conversation's items into styled lines for a given width. Every line holds plain
//! text only: control characters are escaped and tabs are spaces, so nothing a model or a
//! command printed can move the cursor or redraw the screen.

use std::borrow::Cow;

pub(crate) use halter_core::duration_words::duration;
use halter_core::event::{EndReason, ToolStatus, Totals};
use halter_core::model::ModelProgress;
use halter_core::picture::SavedPicture;
use jiff::Timestamp;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::text_log::shown;
use crate::ui::comment_rows::{Writer, prompt_rows};
use crate::ui::end_block::end_block;
use crate::ui::failure_reason::failure_reason;
use crate::ui::item_shape::{Gap, Shape, ShownReadsRow, StepPlace};
use crate::ui::layout::{Detail, Heading, Layout, Spacing};
use crate::ui::part_title::title_row;
use crate::ui::read_rows::{COMMAND_INSET, command_row_in_reads, further_in, reads_row};
use crate::ui::reply_text::reply_rows;
use crate::ui::run_parts::FilesOfCommand;
use crate::ui::state::{
    Activity, CHECK_START, Item, SentFile, StepEnd, newest_picture, seconds_between,
};
use crate::ui::step_lines::{
    Run, Unended, add_below, command_lines, command_output, detail_lines, edit_lines, live_rows,
    message_lines, not_run_lines, notice_lines, page_lines, picture_hint_rows, reason_row,
    rewound_lines, sent_rows,
};
use crate::ui::step_row::{asked_in_full, asked_words, command_row, edit_row, not_run_row};
use crate::ui::theme::{Theme, marks};

/// Empty columns on the left and the right of everything.
pub(crate) const MARGIN: usize = 3;

/// Where text starts: after the margin, the mark and two spaces.
pub(crate) const TEXT_START: usize = MARGIN + 3;

/// The widest a reply's lines get, however wide the window is, so they stay easy to read.
const REPLY_WIDTH: usize = 88;

/// How many lines of its newest output a command that runs shows while it is closed.
const LIVE_ROWS: usize = 3;

/// Tabs are drawn as spaces up to the next multiple of this.
const TAB_STOP: usize = 8;

/// Text in the conversation that a click on its copy icon copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Copyable {
    /// The line the icon is on.
    pub(crate) row: usize,
    /// The column where the screen draws the icon on that line, or none when it has no room,
    /// which leaves the whole line to click.
    pub(crate) column: Option<usize>,
    /// The text as it was written.
    pub(crate) text: String,
    /// What the text is, as the note after the copy names it.
    pub(crate) what: &'static str,
}

/// What the items of a conversation are laid out for. With the same look an item that has ended keeps
/// its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ItemLook {
    /// The window's columns.
    pub(crate) width: usize,
    /// The view and the spacing.
    pub(crate) layout: Layout,
    /// The colours.
    pub(crate) theme: Theme,
}

/// One item laid out. The numbers of its rows count from the first of its lines.
#[derive(Debug, Default)]
pub(crate) struct ItemRows {
    /// How many of the lines are empty ones that part it from the item before.
    pub(crate) above: usize,
    /// Its lines. With an item that starts a part of the work they begin with the part's title.
    pub(crate) lines: Vec<Line<'static>>,
    /// The text in it that a click copies: a prompt, a reply or a command, and each closed code block
    /// in a reply.
    pub(crate) copies: Vec<Copyable>,
    /// Each line that shows a picture or its step, with the picture that a click on it opens.
    pub(crate) pictures: Vec<(usize, SavedPicture)>,
    /// The rows that open and close something.
    pub(crate) headings: Vec<ShownHeading>,
}

/// A row that opens and closes something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShownHeading {
    /// The line it is on.
    pub(crate) row: usize,
    /// The column of its arrow.
    pub(crate) column: u16,
    /// What it opens.
    pub(crate) opens: Heading,
    /// Whether that is open.
    pub(crate) detail: Detail,
}

/// How a step with no end stands at `now`, while the session does `activity`.
pub(crate) fn unended(activity: Activity, now: Timestamp) -> Unended {
    match activity {
        Activity::Waiting(..) | Activity::Working => Unended::Running(now),
        Activity::Idle | Activity::CutOff => Unended::CutOff,
    }
}

/// The rows below the last item while the model has sent nothing back yet, or none. An empty row parts
/// them from `gap_above`.
pub(crate) fn waiting_rows(
    activity: Activity,
    now: Timestamp,
    gap_above: Gap,
    look: &ItemLook,
) -> Vec<Line<'static>> {
    let Activity::Waiting(since, progress) = activity else {
        return Vec::new();
    };
    let seconds = seconds_between(since, now);
    let mut lines = gap_above.rows(&look.theme);
    lines.push(waiting_row(progress, seconds, &look.theme));
    lines
}

/// Lays out `item`, the one at `index` in the conversation, in this `shape`.
pub(crate) fn item_rows(
    item: &Item,
    index: usize,
    shape: &Shape<'_>,
    is_newest_to_open: bool,
    unended: Unended,
    look: &ItemLook,
) -> ItemRows {
    #[cfg(test)]
    tests::LAID_OUT.with(|count| count.set(count.get() + 1));
    let mut rows = ItemRows::default();
    if let Some(title) = &shape.title {
        rows.lines = title.gap.rows(&look.theme);
        rows.above = rows.lines.len();
        rows.headings.push(ShownHeading {
            row: rows.above,
            column: ARROW_COLUMN,
            opens: Heading::Part(index),
            detail: title.detail,
        });
        rows.lines
            .push(title_row(title.part, look.width, &look.theme));
    }
    if let Some(reads) = &shape.reads {
        let gap = reads.gap.rows(&look.theme);
        if shape.title.is_none() {
            rows.above = gap.len();
        }
        rows.lines.extend(gap);
        rows.add_step(row_of_reads(index, reads, shape, look), shape, &look.theme);
    }
    if !shape.is_shown {
        return rows;
    }
    let gap = shape.gap.rows(&look.theme);
    if shape.title.is_none() && shape.reads.is_none() {
        rows.above = gap.len();
    }
    rows.lines.extend(gap);
    let own = own_rows(item, index, shape, is_newest_to_open, unended, look);
    rows.add_step(own, shape, &look.theme);
    rows
}

/// The columns that a step in this `shape` has, with those on its left and its right.
fn step_width(shape: &Shape<'_>, look: &ItemLook) -> usize {
    if shape.is_inset {
        look.width - INSET
    } else {
        look.width
    }
}

/// The row that the item at `index` shares with the commands after it.
fn row_of_reads(
    index: usize,
    reads: &ShownReadsRow<'_>,
    shape: &Shape<'_>,
    look: &ItemLook,
) -> ItemRows {
    ItemRows {
        lines: vec![reads_row(reads.reads, step_width(shape, look), &look.theme)],
        headings: vec![ShownHeading {
            row: 0,
            column: ARROW_COLUMN,
            opens: Heading::Reads(index),
            detail: reads.detail,
        }],
        ..ItemRows::default()
    }
}

/// The column of the arrow beside a title, and beside a step that no title holds.
pub(crate) const ARROW_COLUMN: u16 = 1;

/// How much further in a step stands than the title over it.
pub(crate) const INSET: usize = 4;

impl ItemRows {
    /// Puts the rows of a `step` in this `shape` below these.
    fn add_step(&mut self, step: ItemRows, shape: &Shape<'_>, theme: &Theme) {
        self.add(if shape.is_inset {
            step.set_in(theme)
        } else {
            step
        });
    }

    /// Puts the rows of `more` below these.
    fn add(&mut self, more: ItemRows) {
        let below = self.lines.len();
        self.lines.extend(more.lines);
        let copies = more.copies.into_iter().map(|copy| Copyable {
            row: below + copy.row,
            ..copy
        });
        self.copies.extend(copies);
        let pictures = more.pictures.into_iter();
        self.pictures
            .extend(pictures.map(|(row, picture)| (below + row, picture)));
        let headings = more.headings.into_iter().map(|heading| ShownHeading {
            row: below + heading.row,
            ..heading
        });
        self.headings.extend(headings);
    }

    /// The rows further in, beside the rail that goes on past them.
    fn set_in(mut self, theme: &Theme) -> ItemRows {
        for line in &mut self.lines {
            *line = line_set_in(std::mem::take(line), theme);
        }
        for column in self
            .copies
            .iter_mut()
            .filter_map(|copy| copy.column.as_mut())
        {
            *column += INSET;
        }
        for heading in &mut self.headings {
            heading.column = match heading.column {
                ARROW_COLUMN => INSET_ARROW_COLUMN,
                _ => INSET_READ_ARROW_COLUMN,
            };
        }
        self
    }
}

/// The column of the arrow beside a command that shares a row with others, where no title is above it.
const READ_ARROW_COLUMN: u16 = 6;

/// The column of the arrow beside a step that stands further in than a title.
const INSET_ARROW_COLUMN: u16 = 6;

/// The column of the arrow beside a command that shares a row with others, under a title.
const INSET_READ_ARROW_COLUMN: u16 = 10;

/// `line`, which starts with the margin, a mark or the rail and two spaces, moved further in with the
/// rail in the place where its mark was.
fn line_set_in(line: Line<'static>, theme: &Theme) -> Line<'static> {
    let mut spans = line.spans.into_iter();
    let (_, mark, _) = (spans.next(), spans.next().unwrap_or_default(), spans.next());
    let is_rail = [marks::RAIL, marks::RAIL_RUNNING].contains(&mark.content.as_ref());
    let (rail, mark) = if is_rail {
        (mark, Span::raw(" "))
    } else {
        (Span::styled(marks::RAIL, Style::new().fg(theme.rail)), mark)
    };
    let margin = Span::raw(" ".repeat(MARGIN));
    let to_the_mark = Span::raw(" ".repeat(INSET));
    let mut moved = vec![margin, rail, to_the_mark, mark, Span::raw(" ")];
    moved.extend(spans);
    Line::from(moved)
}

/// The rows of an item itself, without what parts it from the one before.
fn own_rows(
    item: &Item,
    index: usize,
    shape: &Shape<'_>,
    is_newest_to_open: bool,
    unended: Unended,
    look: &ItemLook,
) -> ItemRows {
    let ItemLook {
        layout, ref theme, ..
    } = *look;
    let width = step_width(shape, look);
    let mut copies = Vec::new();
    if let Some((text, what, row)) = copy_of(item, layout) {
        copies.push(Copyable {
            row,
            column: (width > MARGIN).then(|| icon_column(item, width)),
            text: text.to_owned(),
            what,
        });
    }
    let mut lines;
    if let Item::Reply { text } = item {
        let code_blocks;
        (lines, code_blocks) = reply(text, width, theme);
        copies.extend(code_blocks);
    } else {
        let layout = Layout {
            picture_hint: layout.picture_hint.filter(|_| is_newest_to_open),
            page_key: layout.page_key.filter(|_| is_newest_to_open),
            ..layout
        };
        lines = item_lines(item, shape, unended, width, layout, theme);
        if let Some(hint) = layout.picture_hint
            && matches!(item, Item::Command { .. })
            && newest_picture(item).is_some()
        {
            lines.extend(picture_hint_rows(hint, width, theme));
        }
    }
    let pictures = pictures_of(item, layout.spacing, lines.len());
    let heading = match item {
        Item::Command { .. } | Item::Edit { .. } | Item::NotRun { .. } => Some(ShownHeading {
            row: 0,
            column: match shape.place {
                StepPlace::OnItsOwn => ARROW_COLUMN,
                StepPlace::UnderReads => READ_ARROW_COLUMN,
            },
            opens: Heading::Step(index),
            detail: shape.detail,
        }),
        Item::Prompt { .. }
        | Item::Reply { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::Message { .. }
        | Item::End { .. } => None,
    };
    ItemRows {
        above: 0,
        lines,
        copies,
        pictures,
        headings: heading.into_iter().collect(),
    }
}

/// Which of the `lines` of `item` show a picture, and which one: each line of a step that showed one,
/// and the line of each picture that came with a message.
fn pictures_of(item: &Item, spacing: Spacing, lines: usize) -> Vec<(usize, SavedPicture)> {
    let (files, below) = match item {
        Item::Command { .. } => {
            let picture = newest_picture(item);
            return picture.map_or_else(Vec::new, |picture| {
                (0..lines).map(|line| (line, picture.clone())).collect()
            });
        }
        Item::Prompt { files, .. } => (files, usize::from(spacing.padding())),
        Item::Message { files, .. } => (files, 0),
        Item::Reply { .. }
        | Item::Edit { .. }
        | Item::NotRun { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::End { .. } => return Vec::new(),
    };
    // The rows of the files end the item.
    let first = lines.saturating_sub(below + files.len());
    (first..)
        .zip(files)
        .filter_map(|(line, file)| Some((line, file.picture.clone()?)))
        .collect()
}

/// The column of the copy icon beside a prompt, a reply or a command, where no text can reach:
/// just past a reply's widest row, so it stays near the words on a wide window, and in the
/// right margin for everything that may run to the margin, as a band or a command does.
fn icon_column(item: &Item, width: usize) -> usize {
    let margin = width - (MARGIN - 1);
    match item {
        Item::Reply { .. } => margin.min(TEXT_START + REPLY_WIDTH + 1),
        _ => margin,
    }
}

/// What a click on an item's own copy icon copies, with what it is and the line the icon is
/// on, counted from the item's first: the prompt beside its first words, a reply beside its
/// mark and a command beside its `$`. Other items have none.
fn copy_of(item: &Item, layout: Layout) -> Option<(&str, &'static str, usize)> {
    match item {
        Item::Prompt { text, .. } => {
            let below = usize::from(layout.spacing.padding());
            Some((text, "the prompt", below))
        }
        Item::Reply { text } => Some((text, "the reply", 0)),
        Item::Command { mark, command, .. } => {
            let (command, what) = exact_command(mark, command)?;
            Some((command, what, 0))
        }
        Item::Edit { .. }
        | Item::NotRun { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::Message { .. }
        | Item::End { .. } => None,
    }
}

/// What a step with this `mark` ran, without what Halter put before it, and what that is.
fn exact_command<'a>(mark: &str, command: &'a str) -> Option<(&'a str, &'static str)> {
    match mark {
        marks::COMMAND => Some((command, "the command")),
        marks::CHECK => Some((command.strip_prefix(CHECK_START)?, "the check")),
        _ => Some((command, "the call")),
    }
}

/// The exact text that the key for it copies from a step, with what that is: the command, the input of
/// another call, or the path of an edit. Other items have none.
pub(crate) fn copied_from(item: &Item) -> Option<(String, &'static str)> {
    match item {
        Item::Command { mark, command, .. } => {
            let (command, what) = exact_command(mark, command)?;
            Some((command.to_owned(), what))
        }
        Item::Edit { path, .. } => Some((path.clone(), "the path")),
        Item::NotRun { name, input, .. } => Some((asked_words(name, input), "the call")),
        Item::Prompt { .. }
        | Item::Reply { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::Message { .. }
        | Item::End { .. } => None,
    }
}

/// The lines of one item in this `shape`.
fn item_lines(
    item: &Item,
    shape: &Shape<'_>,
    unended: Unended,
    width: usize,
    layout: Layout,
    theme: &Theme,
) -> Vec<Line<'static>> {
    match item {
        Item::Prompt { text, files } => band(text, files, width, layout.spacing, theme),
        Item::Reply { text } => reply(text, width, theme).0,
        Item::Command {
            command,
            end:
                Some(StepEnd {
                    page: Some(page),
                    outside_source,
                    output,
                    ..
                }),
            ..
        } => {
            let place = (shape.detail, layout.page_key);
            let page = (page, outside_source.as_deref());
            page_lines(page, (command, output), place, width, theme)
        }
        Item::Command { .. } | Item::Edit { .. } | Item::NotRun { .. } => {
            step_lines(item, shape, unended, width, theme)
        }
        Item::Notice { text } => notice_lines(text, width, theme),
        Item::Rewound {
            place,
            kind,
            receipt,
        } => rewound_lines(place, *kind, receipt, shape.detail, width, theme),
        Item::Message { text, files } => message_lines(text, files, width, theme),
        Item::End {
            end,
            totals,
            seconds,
        } => {
            let mut lines = Vec::new();
            if let Some(result) = shape.result {
                lines.extend(end_block(result, width, theme));
                lines.extend((layout.spacing == Spacing::Roomy).then(|| rail_row(theme)));
            }
            lines.extend(end_rows(end, totals, *seconds, width, theme));
            lines
        }
    }
}

/// The row of a step in this `shape`, with what it did where it is open, and with what stays in sight where
/// it is closed.
fn step_lines(
    item: &Item,
    shape: &Shape<'_>,
    unended: Unended,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    if shape.place == StepPlace::UnderReads {
        return lines_in_reads(item, shape.detail, width, theme);
    }
    let row = match item {
        Item::Command {
            mark,
            label,
            started,
            end,
            ..
        } => {
            let called = (*mark, label.as_str());
            let end = end.as_ref();
            command_row(called, *started, end, unended, shape.known, width, theme)
        }
        Item::Edit {
            path, diff, end, ..
        } => edit_row(path, diff.as_ref(), end.as_ref(), unended, width, theme),
        Item::NotRun {
            name,
            input,
            status,
            ..
        } => not_run_row((name, input), *status, width, theme),
        Item::Prompt { .. }
        | Item::Reply { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::Message { .. }
        | Item::End { .. } => return Vec::new(),
    };
    let below = match shape.detail {
        Detail::Open => {
            let mut below = below_an_open_step(item, &row, width, theme);
            let quiet = |text| detail_lines(text, theme.quiet, width, theme);
            let files = match shape.known.changed {
                Some(FilesOfCommand::Read(files)) => files.lines(width, theme),
                Some(FilesOfCommand::NotReadYet) => quiet("The files it changed are not read yet."),
                Some(FilesOfCommand::NotRead) => quiet("The files it changed could not be read."),
                None => Vec::new(),
            };
            add_below(&mut below, files, theme);
            below
        }
        Detail::Closed => below_a_closed_step(item, shape, width, theme),
    };
    let mut lines = vec![row];
    lines.extend(below);
    lines
}

/// The row of a command that shares one with others, and its output when it is open.
fn lines_in_reads(item: &Item, detail: Detail, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let Item::Command { label, end, .. } = item else {
        return Vec::new();
    };
    let row = command_row_in_reads(label, end.as_ref(), width, theme);
    let below = match detail {
        Detail::Open => below_an_open_step(item, &row, width.saturating_sub(COMMAND_INSET), theme),
        Detail::Closed => Vec::new(),
    };
    let below = below.into_iter().map(further_in);
    [row].into_iter().chain(below).collect()
}

/// What stays in sight below the row of a step that is closed: the newest output of a command that runs,
/// unless the whole part is closed, and why it failed when that is not settled.
fn below_a_closed_step(
    item: &Item,
    shape: &Shape<'_>,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let stands = shape
        .known
        .failure
        .is_some_and(|failure| !failure.is_settled());
    let why = match item {
        Item::Command { live, end, .. } if end.is_none() && shape.shows_live => {
            return live_rows(live, LIVE_ROWS, width, theme);
        }
        // The output of a job is not that of the step.
        Item::Command {
            mark,
            end: Some(end),
            ..
        } if end.result.is_some() && stands => failure_reason(command_output(&end.output, mark)),
        Item::Edit { end: Some(end), .. } if end.status == ToolStatus::RefusedByBoundary => {
            Some(end.output.lines().next().unwrap_or_default())
        }
        Item::NotRun { reason, .. } => Some(reason.lines().next().unwrap_or_default()),
        Item::Prompt { .. }
        | Item::Reply { .. }
        | Item::Command { .. }
        | Item::Edit { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::Message { .. }
        | Item::End { .. } => None,
    };
    let why = why.map(|why| reason_row(why, width, theme));
    why.into_iter().collect()
}

/// What stands below the `row` of a step that is open.
fn below_an_open_step(
    item: &Item,
    row: &Line<'_>,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    match item {
        Item::Command {
            mark,
            command,
            live,
            end,
            ..
        } => {
            let run = Run { mark, live };
            command_lines(row, command, &run, end.as_ref(), width, theme)
        }
        Item::Edit {
            path, diff, end, ..
        } => edit_lines(row, path, diff.as_ref(), end.as_ref(), width, theme),
        Item::NotRun {
            name,
            input,
            reason,
            ..
        } => not_run_lines(row, &asked_in_full(name, input), reason, width, theme),
        Item::Prompt { .. }
        | Item::Reply { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::Message { .. }
        | Item::End { .. } => Vec::new(),
    }
}

/// The columns a prompt's words can use inside its band.
fn band_words_width(width: usize) -> usize {
    width
        .saturating_sub(2 * MARGIN)
        .saturating_sub(3 + MARGIN)
        .max(1)
}

/// One row of a prompt's band: the bar, the fill and the words in bold.
fn band_row(words: String, width: usize, theme: &Theme) -> Line<'static> {
    let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
    styled_band_row(words, bold, width, theme)
}

/// One row of a prompt's band with its words in this `style`.
fn styled_band_row(words: String, style: Style, width: usize, theme: &Theme) -> Line<'static> {
    let band_width = width.saturating_sub(2 * MARGIN);
    let fill = Style::new().bg(theme.band_fill);
    let used = 3 + display_width(&words);
    Line::from(vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::BAR, fill.fg(theme.amber)),
        Span::styled("  ", fill),
        Span::styled(words, fill.patch(style)),
        Span::styled(" ".repeat(band_width.saturating_sub(used)), fill),
    ])
}

/// The user's prompt in its band, with an empty row of fill above and below the words when
/// the spacing is roomy.
fn band(
    text: &str,
    files: &[SentFile],
    width: usize,
    spacing: Spacing,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let padding = usize::from(spacing.padding());
    let mut lines = vec![band_row(String::new(), width, theme); padding];
    let quiet = Style::new().fg(theme.quiet);
    let rows = prompt_rows(text, band_words_width(width)).into_iter();
    lines.extend(rows.map(|(writer, words)| match writer {
        Writer::User => band_row(words, width, theme),
        Writer::Other => styled_band_row(words, quiet, width, theme),
    }));
    if !files.is_empty() {
        lines.extend(vec![band_row(String::new(), width, theme); padding]);
        lines.extend(
            sent_rows(files, band_words_width(width))
                .into_iter()
                .map(|words| styled_band_row(words, quiet, width, theme)),
        );
    }
    lines.extend(vec![band_row(String::new(), width, theme); padding]);
    lines
}

/// Halter's reply, lightly formatted: its mark on the first line and the rail beside the rest,
/// with the copy of each closed code block in it.
fn reply(text: &str, width: usize, theme: &Theme) -> (Vec<Line<'static>>, Vec<Copyable>) {
    let reply_width = width
        .saturating_sub(TEXT_START + MARGIN)
        .clamp(1, REPLY_WIDTH);
    let (rows, copies) = reply_rows(&plain(text), reply_width, theme);
    // `plain` keeps every line break, so the copies' line numbers point into the text as
    // written, which is what a copy gives, tabs and all.
    let written: Vec<&str> = text.split('\n').collect();
    let blocks = copies
        .into_iter()
        .map(|copy| Copyable {
            row: copy.row,
            column: copy.column.map(|column| TEXT_START + column),
            text: written[copy.lines].join("\n"),
            what: "the code block",
        })
        .collect();
    let lines = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| {
            let mark = if index == 0 {
                Span::styled(marks::REPLY, Style::new().fg(theme.teal))
            } else {
                Span::styled(marks::RAIL, Style::new().fg(theme.rail))
            };
            let mut spans = vec![Span::raw(" ".repeat(MARGIN)), mark, Span::raw("  ")];
            spans.extend(row);
            Line::from(spans)
        })
        .collect();
    (lines, blocks)
}

/// An empty row with the rail through it, which keeps one prompt's steps together.
pub(crate) fn rail_row(theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::RAIL, Style::new().fg(theme.rail)),
    ])
}

/// The rail's end in as many rows as its words need: why the prompt ended, how long it took and
/// what it cost when that is known.
fn end_rows(
    end: &EndReason,
    totals: &Totals,
    seconds: u64,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let room = width.saturating_sub(TEXT_START + MARGIN).max(1);
    let mut words = wrap(&end_words(end, totals, seconds), room).into_iter();
    let mut lines = vec![end_row(words.next().unwrap_or_default(), theme)];
    lines.extend(words.map(|row| {
        Line::from(vec![
            Span::raw(" ".repeat(TEXT_START)),
            Span::styled(row, Style::new().fg(theme.quiet)),
        ])
    }));
    lines
}

/// The rail's end with `words` beside it.
fn end_row(words: String, theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::END, Style::new().fg(theme.rail)),
        Span::raw(" "),
        Span::styled(words, Style::new().fg(theme.quiet)),
    ])
}

/// Why a prompt ended, how long it took and what it cost when that is known.
fn end_words(end: &EndReason, totals: &Totals, seconds: u64) -> String {
    let cost = totals.cost_usd.map(dollars);
    let cost = cost.map_or_else(String::new, |cost| format!(" and cost {cost}"));
    format!("{} It took {}{cost}.", why_it_ended(end), duration(seconds))
}

/// The end of the rail while the model has sent nothing back yet, with what a model on this machine
/// does until then and a counter of seconds.
fn waiting_row(progress: Option<ModelProgress>, seconds: u64, theme: &Theme) -> Line<'static> {
    let doing = match progress {
        Some(ModelProgress::Loading) => "loading the model".to_owned(),
        Some(ModelProgress::Reading { read, tokens }) if read < tokens => {
            format!("processing the prompt, {}%", percent_read(read, tokens))
        }
        Some(ModelProgress::Reading { .. }) | None => "waiting for the model".to_owned(),
    };
    Line::from(vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::RAIL_RUNNING, Style::new().fg(theme.teal)),
        Span::raw("  "),
        Span::styled(doing, Style::new().fg(theme.teal)),
        Span::styled(
            format!(", {}", duration(seconds)),
            Style::new().fg(theme.faint),
        ),
    ])
}

/// How much of a prompt is read, rounded down, so 100 means that all of it is.
fn percent_read(read: u64, tokens: u64) -> u64 {
    read.saturating_mul(100) / tokens.max(1)
}

/// Why a prompt ended, in a sentence.
pub(crate) fn why_it_ended(end: &EndReason) -> Cow<'static, str> {
    let words = match end {
        EndReason::Completed => "Done.",
        EndReason::TurnCap => "Halter stopped at the turn limit.",
        EndReason::TimeCap => "Halter stopped at the time limit.",
        EndReason::CostCap => "Halter stopped at the cost limit.",
        EndReason::CostUnknown => "Halter stopped, because a reply came without its cost.",
        EndReason::Cancelled => "Stopped.",
        EndReason::Refused => "The model declined.",
        EndReason::OutputLimit => "The reply was cut off at the output token limit.",
        EndReason::NoUsableReply => {
            "The model gave an empty reply or wrote a tool call as text, so the work may not be done."
        }
        EndReason::ContextFull { largest: None } => "The context window is full.",
        EndReason::ContextFull {
            largest: Some(largest),
        } => {
            return format!(
                "The next request is over the context limit even with the older turns compacted. \
                 Its largest part is {largest}. Rewind to before it, or start a new session."
            )
            .into();
        }
        EndReason::CheckFailed => "The check still fails.",
        EndReason::CheckNotRun => "The check did not run to its end.",
        EndReason::ModelError { .. } => "The model call failed.",
    };
    words.into()
}

/// A count of tokens as the screen writes it, such as `850`, `42.1K` or `1.2M`.
pub(crate) fn token_count(tokens: u64) -> String {
    let in_tenths = |unit: u64, name: &str| {
        let tenths = tokens.saturating_add(unit / 20) / (unit / 10);
        match tenths % 10 {
            0 => format!("{}{name}", tenths / 10),
            tenth => format!("{}.{tenth}{name}", tenths / 10),
        }
    };
    match tokens {
        0..1_000 => tokens.to_string(),
        // A larger count would round to 1000K.
        1_000..999_950 => in_tenths(1_000, "K"),
        _ => in_tenths(1_000_000, "M"),
    }
}

/// What `tokens` cost at `price` per million.
#[expect(
    clippy::cast_precision_loss,
    reason = "no conversation has the 2^53 tokens past which a count is rounded"
)]
pub(crate) fn cost_of(tokens: u64, price: f64) -> f64 {
    tokens as f64 * price / 1_000_000.0
}

/// A cost in US dollars to four decimals, such as `$0.0041`.
pub(crate) fn dollars(cost: f64) -> String {
    format!("${cost:.4}")
}

/// Text made safe to draw: control characters escaped as the plain log does, and tabs turned
/// into spaces, since the drawing library gives a tab no width.
pub(crate) fn plain(text: &str) -> String {
    shown(text)
        .split('\n')
        .map(spaces_for_tabs)
        .collect::<Vec<_>>()
        .join("\n")
}

fn spaces_for_tabs(line: &str) -> String {
    if !line.contains('\t') {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len());
    let mut column = 0;
    for character in line.chars() {
        if character == '\t' {
            let spaces = TAB_STOP - column % TAB_STOP;
            out.push_str(&" ".repeat(spaces));
            column += spaces;
        } else {
            out.push(character);
            column += display_width(&character.to_string());
        }
    }
    out
}

/// Breaks text into lines no wider than `width` columns, at spaces where it can, keeping the
/// text's own line breaks. A line's leading spaces, such as code's indentation, start each
/// line it wraps to, up to just under half the width.
pub(crate) fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let words = paragraph.trim_start_matches(' ');
        // Capped below half the width, so a long line still has room, and a deeper line never
        // starts left of a shallower one.
        let indent = " ".repeat((paragraph.len() - words.len()).min(width.saturating_sub(1) / 2));
        let room = width - indent.len();
        lines.extend(
            wrap_words(words, room)
                .into_iter()
                .map(|line| format!("{indent}{line}")),
        );
    }
    lines
}

/// Breaks one line of text with no leading spaces into lines no wider than `width` columns.
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let gap = usize::from(!line.is_empty());
        if most_columns(&line) + gap + most_columns(word) <= width {
            if gap == 1 {
                line.push(' ');
            }
            line.push_str(word);
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        // Every piece but the last fills a line. The last one starts the next line, which
        // later words may join.
        let mut pieces = pieces(word, width);
        line = pieces.pop().unwrap_or_default();
        lines.extend(pieces);
    }
    lines.push(line);
    lines
}

/// Text cut into pieces of at most `width` columns, as a word too long for a line is.
pub(crate) fn pieces(word: &str, width: usize) -> Vec<String> {
    if columns_of_plain_ascii(word).is_some_and(|columns| columns <= width) {
        return vec![word.to_owned()];
    }
    let mut pieces = vec![String::new()];
    for character in word.chars() {
        let piece = pieces.last_mut().expect("pieces always holds one piece");
        if most_columns(piece) + most_columns(&character.to_string()) > width {
            pieces.push(character.to_string());
        } else {
            piece.push(character);
        }
    }
    pieces
}

/// The most columns text takes on any screen. Some terminals join characters, such as those of a
/// Khmer or an Arabic pair, and others draw each one in columns of its own, which must not push
/// a row past its end.
pub(crate) fn most_columns(text: &str) -> usize {
    if let Some(columns) = columns_of_plain_ascii(text) {
        return columns;
    }
    let one_by_one = text.chars().map(|character| {
        let mut bytes = [0; 4];
        display_width(character.encode_utf8(&mut bytes))
    });
    display_width(text).max(one_by_one.sum())
}

/// How many columns text takes on screen.
pub(crate) fn display_width(text: &str) -> usize {
    columns_of_plain_ascii(text).unwrap_or_else(|| Span::raw(text).width())
}

/// How many columns `text` takes when every character is one of ASCII that prints, each in a column of
/// its own, or none for any other text. Most output is such text, and a new window size has all of it
/// measured again.
fn columns_of_plain_ascii(text: &str) -> Option<usize> {
    let prints = |byte: &u8| matches!(byte, b' '..=b'~');
    text.as_bytes().iter().all(prints).then_some(text.len())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::ui::item_shape::{Arranged, Turned};
    use crate::ui::items::all_lines;
    use crate::ui::layout::View;
    use crate::ui::run_parts::ShownWork;
    use crate::ui::step_row::KnownOfCommand;
    use crate::ui::theme::DARK;

    /// The rows of `items`, which make no part, in a window so wide.
    fn rows_of(items: &[Item], width: usize) -> Vec<String> {
        let look = ItemLook {
            width,
            layout: Layout {
                view: View::default(),
                spacing: Spacing::Compact,
                picture_hint: None,
                page_key: None,
            },
            theme: DARK,
        };
        let without_parts = Arranged {
            items,
            work: &ShownWork::default(),
            turned: &Turned::default(),
        };
        let lines = all_lines(without_parts, Activity::Idle, Timestamp::UNIX_EPOCH, &look);
        lines.iter().map(ToString::to_string).collect()
    }

    thread_local! {
        /// How many items this thread has laid out.
        pub(crate) static LAID_OUT: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn text_of_ascii_alone_is_measured_and_cut_as_any_other() {
        let ascii: Vec<String> = (0..128_u8)
            .map(|byte| char::from(byte).to_string())
            .collect();
        let words = [
            "",
            "a",
            "two words",
            "day <= 31",
            "tab\there",
            "e\u{301}",
            "\u{1b}[1m",
        ];
        for text in ascii.iter().map(String::as_str).chain(words) {
            let columns = Span::raw(text).width();
            assert_eq!(display_width(text), columns, "{text:?}");
            let one_by_one = text.chars().map(|it| Span::raw(it.to_string()).width());
            assert_eq!(
                most_columns(text),
                columns.max(one_by_one.sum()),
                "{text:?}"
            );
        }
        assert_eq!(pieces("abcdef", 6), ["abcdef"]);
        assert_eq!(pieces("abcdefg", 6), ["abcdef", "g"]);
        assert_eq!(pieces("", 6), [""]);
    }

    #[test]
    fn a_window_with_no_column_beside_the_text_has_no_copy_icon() {
        let shape = Shape {
            title: None,
            reads: None,
            place: StepPlace::OnItsOwn,
            is_shown: true,
            gap: Gap::None,
            is_inset: false,
            detail: Detail::Closed,
            known: KnownOfCommand::default(),
            shows_live: false,
            result: None,
        };
        let reply = Item::Reply {
            text: "Done.".to_owned(),
        };
        for (width, column) in [(MARGIN, None), (MARGIN + 1, Some(2))] {
            let look = ItemLook {
                width,
                layout: Layout {
                    view: View::Summary,
                    spacing: Spacing::Compact,
                    picture_hint: None,
                    page_key: None,
                },
                theme: DARK,
            };
            let rows = item_rows(&reply, 0, &shape, false, Unended::CutOff, &look);
            assert_eq!(rows.copies[0].column, column, "{width} columns");
        }
    }

    #[test]
    fn an_open_call_that_never_ran_shows_all_that_it_asked_for() {
        let below = |input: &str| {
            let item = Item::NotRun {
                name: "shell".to_owned(),
                input: input.to_owned(),
                status: ToolStatus::Rejected,
                reason: "timeout_seconds must be from 1 to 3600".to_owned(),
            };
            let row = Line::from("   ! make");
            let lines = below_an_open_step(&item, &row, 80, &DARK);
            lines.iter().map(Line::to_string).collect::<String>()
        };
        let asked = below(r#"{"command":"make","timeout_seconds":9000}"#);
        assert!(asked.contains(r#""timeout_seconds":9000"#), "{asked}");
        let asked = below(r#"{"command":"make"}"#);
        assert!(!asked.contains("make"), "the row above says it: {asked}");
    }

    #[test]
    fn a_prompt_that_the_check_or_its_size_ended_says_what_became_of_it() {
        let totals = Totals {
            turns: 3,
            usage: halter_core::model::Usage::default(),
            cost_usd: None,
        };
        assert_eq!(
            end_words(&EndReason::CheckFailed, &totals, 102),
            "The check still fails. It took 1m 42s."
        );
        assert_eq!(
            end_words(&EndReason::CheckNotRun, &totals, 102),
            "The check did not run to its end. It took 1m 42s."
        );
        let largest = halter_core::event::LargestPart {
            part: halter_core::event::RequestPart::Digests,
            seq: None,
            tokens: 90_000,
        };
        let too_large = EndReason::ContextFull {
            largest: Some(largest),
        };
        assert_eq!(
            end_words(&too_large, &totals, 102),
            "The next request is over the context limit even with the older turns compacted. Its \
             largest part is the digests of the older turns, about 90K tokens. Rewind to before \
             it, or start a new session. It took 1m 42s."
        );
    }

    #[test]
    fn text_wraps_at_spaces_and_keeps_its_own_breaks() {
        assert_eq!(wrap("one two three\nfour", 7), ["one two", "three", "four"]);
    }

    #[test]
    fn characters_that_some_terminals_join_wrap_as_where_each_has_its_own_columns() {
        let khmer = "\u{1780}\u{17d2}";
        let arabic = "\u{644}\u{627}";
        assert_eq!(
            wrap(&khmer.repeat(20), 10),
            [khmer.repeat(10), khmer.repeat(10)]
        );
        assert_eq!(
            wrap(&arabic.repeat(10), 10),
            [arabic.repeat(5), arabic.repeat(5)]
        );
        let words = vec![khmer.repeat(4); 4].join(" ");
        assert_eq!(wrap(&words, 10).len(), 2);
    }

    #[test]
    fn indentation_is_kept_and_starts_each_wrapped_line() {
        assert_eq!(
            wrap(
                "def visit(u):\n    order.append(u.name)\n        a b c d e f g",
                20
            ),
            [
                "def visit(u):",
                "    order.append(u.n",
                "    ame)",
                "        a b c d e f",
                "        g"
            ]
        );
    }

    #[test]
    fn indentation_stops_just_under_half_the_width() {
        assert_eq!(
            wrap("   a\n    b\n        c", 10),
            ["   a", "    b", "    c"]
        );
    }

    #[test]
    fn a_word_longer_than_a_line_is_cut() {
        assert_eq!(wrap("abcdefghij k", 4), ["abcd", "efgh", "ij k"]);
    }

    #[test]
    fn wide_characters_that_leave_a_column_free_are_all_kept() {
        assert_eq!(wrap("一二三四五六", 5), ["一二", "三四", "五六"]);
        assert_eq!(wrap("a一二 b", 4), ["a一", "二 b"]);
    }

    #[test]
    fn tabs_become_spaces_to_the_next_stop_and_escapes_are_shown() {
        assert_eq!(plain("a\tb\n\tc"), "a       b\n        c");
        assert_eq!(plain("a\tb\tc"), "a       b       c");
        assert_eq!(plain("\u{1b}[2Jgone"), "\\u{1b}[2Jgone");
    }

    #[test]
    fn a_token_count_is_whole_below_a_thousand_and_has_one_digit_after_the_point_above() {
        for (tokens, shown) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1K"),
            (1_049, "1K"),
            (1_050, "1.1K"),
            (42_120, "42.1K"),
            (128_000, "128K"),
            (999_949, "999.9K"),
            (999_950, "1M"),
            (1_250_000, "1.3M"),
        ] {
            assert_eq!(token_count(tokens), shown);
        }
        assert!(token_count(u64::MAX).ends_with('M'));
    }

    #[test]
    fn a_cost_reads_as_the_screen_writes_it() {
        assert_eq!(dollars(0.004_12), "$0.0041");
    }

    #[test]
    fn a_prompt_as_wide_as_its_band_fits_on_one_row() {
        let rows = |text: &str| {
            let prompt = Item::Prompt {
                text: text.to_owned(),
                files: Vec::new(),
            };
            rows_of(&[prompt], 100).len()
        };
        // A window of 100 leaves 88 columns for the words, between the margins, the bar and
        // the space at the band's end.
        assert_eq!(rows(&"w".repeat(88)), 1);
        assert_eq!(rows(&"w".repeat(89)), 2);
    }

    #[test]
    fn a_prompts_end_goes_on_in_the_next_row_with_its_whole_cost() {
        let end = Item::End {
            end: EndReason::CostUnknown,
            totals: Totals {
                turns: 1,
                usage: halter_core::model::Usage::default(),
                cost_usd: Some(0.0041),
            },
            seconds: 102,
        };
        assert_eq!(
            rows_of(&[end], 60),
            [
                "   ╰─ Halter stopped, because a reply came without its",
                "      cost. It took 1m 42s and cost $0.0041.",
            ]
        );
    }
}
