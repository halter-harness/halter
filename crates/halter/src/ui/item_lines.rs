//! Turns the conversation's items into styled lines for a given width. Every line holds plain
//! text only: control characters are escaped and tabs are spaces, so nothing a model or a
//! command printed can move the cursor or redraw the screen.

use std::borrow::Cow;
use std::ops::Range;

pub(crate) use halter_core::duration_words::duration;
use halter_core::event::{EndReason, Totals};
use halter_core::model::ModelProgress;
use halter_core::picture::SavedPicture;
use jiff::Timestamp;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::text_log::shown;
use crate::ui::layout::{Layout, Spacing, View};
use crate::ui::outline_lines;
use crate::ui::reply_text::reply_rows;
use crate::ui::rewind_receipt;
use crate::ui::state::{Activity, CHECK_START, Item, SentFile, newest_picture, seconds_between};
use crate::ui::step_lines::{
    Run, Unended, command_lines, cut, edit_lines, message_lines, not_run_lines, notice_lines,
    picture_hint_rows, rewound_lines, sent_rows,
};
use crate::ui::theme::{Theme, marks};

/// Empty columns on the left and the right of everything.
pub(crate) const MARGIN: usize = 3;

/// Where text starts: after the margin, the mark and two spaces.
pub(crate) const TEXT_START: usize = MARGIN + 3;

/// The widest a reply's lines get, however wide the window is, so they stay easy to read.
const REPLY_WIDTH: usize = 88;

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

impl ItemLook {
    /// Whether an empty row with the rail parts the steps. The outline and compact spacing have none.
    fn has_gaps(&self) -> bool {
        self.layout.view != View::Outline && self.layout.spacing == Spacing::Roomy
    }

    /// Uses a step's own view without adding spacing to an outline.
    pub(crate) fn with_view(self, view: View) -> Self {
        let mut look = self;
        if look.layout.view == View::Outline {
            look.layout.spacing = Spacing::Compact;
        }
        look.layout.view = view;
        look
    }
}

/// One item laid out. The numbers of its rows count from the first of its lines.
#[derive(Debug)]
pub(crate) struct ItemRows {
    /// How many of the lines are empty ones that part it from the item before.
    pub(crate) above: usize,
    /// Its lines.
    pub(crate) lines: Vec<Line<'static>>,
    /// The text in it that a click copies: a prompt, a reply or a command, and each closed code block
    /// in a reply.
    pub(crate) copies: Vec<Copyable>,
    /// Each line that shows a picture or its step, with the picture that a click on it opens.
    pub(crate) pictures: Vec<(usize, SavedPicture)>,
    /// The heading row for a step that opens, if this item has one.
    pub(crate) disclosure: Option<usize>,
}

/// The whole conversation's lines, oldest first, for a window `width` columns wide, in the view and
/// spacing given. `now` times a model call that has sent nothing back yet.
///
/// The work grows with the conversation. A frame shows `Items::rows_in_sight` instead.
pub(crate) fn conversation_lines(
    items: &[Item],
    activity: Activity,
    now: Timestamp,
    width: usize,
    layout: Layout,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let look = ItemLook {
        width,
        layout,
        theme: *theme,
    };
    conversation_with(items, activity, now, &look, |_| layout.view)
}

/// Draws the whole conversation, using `view_of` for each individual item.
pub(crate) fn conversation_with(
    items: &[Item],
    activity: Activity,
    now: Timestamp,
    look: &ItemLook,
    view_of: impl Fn(usize) -> View,
) -> Vec<Line<'static>> {
    let newest = newest_with_a_picture(items);
    let mut lines = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let has_newest_picture = newest == Some(index);
        let rows = item_rows(
            item,
            index,
            has_newest_picture,
            unended(activity, now),
            &look.with_view(view_of(index)),
        );
        lines.extend(rows.lines);
    }
    lines.extend(waiting_rows(activity, now, look));
    lines
}

/// The newest of `items` that has a picture.
pub(crate) fn newest_with_a_picture(items: &[Item]) -> Option<usize> {
    items
        .iter()
        .rposition(|item| newest_picture(item).is_some())
}

/// How a step with no end stands at `now`, while the session does `activity`.
pub(crate) fn unended(activity: Activity, now: Timestamp) -> Unended {
    match activity {
        Activity::Waiting(..) | Activity::Working => Unended::Running(now),
        Activity::Idle | Activity::CutOff => Unended::CutOff,
    }
}

/// The rows below the last item while the model has sent nothing back yet, or none.
pub(crate) fn waiting_rows(
    activity: Activity,
    now: Timestamp,
    look: &ItemLook,
) -> Vec<Line<'static>> {
    let Activity::Waiting(since, progress) = activity else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    if look.has_gaps() {
        lines.push(rail_row(&look.theme));
    }
    let seconds = seconds_between(since, now);
    lines.push(waiting_row(progress, seconds, &look.theme));
    lines
}

/// Lays out `item`, the one at `index` in the conversation, with the empty row above it.
pub(crate) fn item_rows(
    item: &Item,
    index: usize,
    has_newest_picture: bool,
    unended: Unended,
    look: &ItemLook,
) -> ItemRows {
    #[cfg(test)]
    tests::LAID_OUT.with(|count| count.set(count.get() + 1));
    let ItemLook {
        width,
        layout,
        ref theme,
    } = *look;
    let mut lines = Vec::new();
    if let Item::Prompt { .. } = item {
        if index > 0 {
            lines.push(Line::default());
        }
    } else if look.has_gaps() {
        lines.push(rail_row(theme));
    }
    let above = lines.len();
    let mut copies = Vec::new();
    if let Some((text, what, below)) = copy_of(item, layout) {
        copies.push(Copyable {
            row: above + below,
            column: (width > MARGIN).then(|| icon_column(item, layout.view, width)),
            text: text.to_owned(),
            what,
        });
    }
    match (layout.view, item) {
        (View::Outline, _) => lines.push(outline_line(item, unended, width, theme)),
        (View::Folded | View::Full, Item::Reply { text }) => {
            let (reply_lines, reply_copies) = reply(text, width, theme);
            copies.extend(reply_copies.into_iter().map(|block| Copyable {
                row: above + block.row,
                ..block
            }));
            lines.extend(reply_lines);
        }
        (View::Folded | View::Full, _) => {
            lines.extend(item_lines(item, unended, width, layout, theme));
            if let (Some(hint), Item::Command { .. }) = (layout.picture_hint, item)
                && has_newest_picture
            {
                lines.extend(picture_hint_rows(hint, width, theme));
            }
        }
    }
    let pictures = pictures_of(item, layout, above..lines.len());
    let disclosure = matches!(
        item,
        Item::Command { .. } | Item::Edit { .. } | Item::NotRun { .. }
    )
    .then_some(above);
    ItemRows {
        above,
        lines,
        copies,
        pictures,
        disclosure,
    }
}

/// Which of the `lines` of `item` show a picture, and which one: each line of a step that showed one,
/// and the line of each picture that came with a message.
fn pictures_of(item: &Item, layout: Layout, lines: Range<usize>) -> Vec<(usize, SavedPicture)> {
    let (files, below) = match item {
        Item::Command { .. } => {
            let picture = newest_picture(item);
            return picture.map_or_else(Vec::new, |picture| {
                lines.map(|line| (line, picture.clone())).collect()
            });
        }
        Item::Prompt { files, .. } => (files, usize::from(layout.spacing.padding())),
        Item::Message { files, .. } => (files, 0),
        Item::Reply { .. }
        | Item::Edit { .. }
        | Item::NotRun { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::End { .. } => return Vec::new(),
    };
    if layout.view == View::Outline {
        return Vec::new();
    }
    // The rows of the files end the item.
    let first = lines.end.saturating_sub(below + files.len());
    (first..)
        .zip(files)
        .filter_map(|(line, file)| Some((line, file.picture.clone()?)))
        .collect()
}

/// The column of the copy icon beside a prompt, a reply or a command, where no text can reach:
/// just past a reply's widest row, so it stays near the words on a wide window, and in the
/// right margin for everything that may run to the margin, as a band, a command or an outline
/// row does.
fn icon_column(item: &Item, view: View, width: usize) -> usize {
    let margin = width - (MARGIN - 1);
    match (item, view) {
        (Item::Reply { .. }, View::Folded | View::Full) => margin.min(TEXT_START + REPLY_WIDTH + 1),
        _ => margin,
    }
}

/// What a click on an item's own copy icon copies, with what it is and the line the icon is
/// on, counted from the item's first: the prompt beside its first words, a reply beside its
/// mark and a command beside its `$`. Other items have none.
fn copy_of(item: &Item, layout: Layout) -> Option<(&str, &'static str, usize)> {
    match item {
        Item::Prompt { text, .. } => {
            let below = match layout.view {
                View::Outline => 0,
                View::Folded | View::Full => usize::from(layout.spacing.padding()),
            };
            Some((text, "the prompt", below))
        }
        Item::Reply { text } => Some((text, "the reply", 0)),
        Item::Command { mark, command, .. } if *mark == marks::COMMAND => {
            Some((command, "the command", 0))
        }
        Item::Command { mark, command, .. } if *mark == marks::CHECK => {
            Some((command.strip_prefix(CHECK_START)?, "the check", 0))
        }
        Item::Command { command, .. } => Some((command, "the call", 0)),
        Item::Edit { .. }
        | Item::NotRun { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::Message { .. }
        | Item::End { .. } => None,
    }
}

/// The lines of one item in the folded or full view.
fn item_lines(
    item: &Item,
    unended: Unended,
    width: usize,
    layout: Layout,
    theme: &Theme,
) -> Vec<Line<'static>> {
    match item {
        Item::Prompt { text, files } => band(text, files, width, layout.spacing, theme),
        Item::Reply { text } => reply(text, width, theme).0,
        Item::Command {
            mark,
            command,
            started,
            live,
            end,
            ..
        } => {
            let run = Run {
                mark,
                started: *started,
                live,
                unended,
            };
            command_lines(command, &run, end.as_ref(), layout.view, width, theme)
        }
        Item::Edit {
            path, diff, end, ..
        } => edit_lines(
            path,
            diff.as_ref(),
            end.as_ref(),
            unended,
            layout.view,
            width,
            theme,
        ),
        Item::NotRun {
            name,
            input,
            reason,
        } => not_run_lines(name, input, reason, layout.view, width, theme),
        Item::Notice { text } => notice_lines(text, width, theme),
        Item::Rewound {
            place,
            kind,
            receipt,
        } => rewound_lines(place, *kind, receipt, layout.view, width, theme),
        Item::Message { text, files } => message_lines(text, files, width, theme),
        Item::End {
            end,
            totals,
            seconds,
        } => end_rows(end, totals, *seconds, width, theme),
    }
}

/// The one line of an item in the outline view.
fn outline_line(item: &Item, unended: Unended, width: usize, theme: &Theme) -> Line<'static> {
    match item {
        Item::Prompt { text, .. } => {
            let first = plain(text.trim())
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned();
            band_row(cut(&first, band_words_width(width)), width, theme)
        }
        Item::Reply { text } => outline_lines::reply_line(text, width, theme),
        Item::Command {
            mark,
            command,
            started,
            end,
            ..
        } => outline_lines::command_line(
            mark,
            command,
            *started,
            end.as_ref(),
            unended,
            width,
            theme,
        ),
        Item::Edit {
            path, diff, end, ..
        } => outline_lines::edit_line(path, diff.as_ref(), end.as_ref(), unended, width, theme),
        Item::NotRun { name, input, .. } => {
            outline_lines::note_line(marks::NOTICE, &format!("{name} {input}"), width, theme)
        }
        Item::Notice { text } => outline_lines::note_line(marks::NOTICE, text, width, theme),
        Item::Rewound {
            place,
            kind,
            receipt,
        } => {
            let summary = rewind_receipt::summary(place, *kind, receipt);
            outline_lines::note_line(marks::REWOUND, &summary, width, theme)
        }
        Item::Message { text, .. } => outline_lines::note_line(marks::MESSAGE, text, width, theme),
        Item::End {
            end,
            totals,
            seconds,
        } => {
            let words = end_words(end, totals, *seconds);
            end_row(
                cut(&words, width.saturating_sub(TEXT_START + MARGIN)),
                theme,
            )
        }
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
    lines.extend(
        wrap(&plain(text), band_words_width(width))
            .into_iter()
            .map(|words| band_row(words, width, theme)),
    );
    if !files.is_empty() {
        lines.extend(vec![band_row(String::new(), width, theme); padding]);
        let quiet = Style::new().fg(theme.quiet);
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
fn rail_row(theme: &Theme) -> Line<'static> {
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
    use crate::ui::theme::DARK;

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
    fn a_prompt_as_wide_as_its_band_fits_on_one_outline_row() {
        let theme = &DARK;
        let layout = Layout {
            view: View::Outline,
            spacing: Spacing::Roomy,
            picture_hint: None,
        };
        let row = |text: &str| {
            let items = [Item::Prompt {
                text: text.to_owned(),
                files: Vec::new(),
            }];
            conversation_lines(
                &items,
                Activity::Idle,
                Timestamp::UNIX_EPOCH,
                100,
                layout,
                theme,
            )[0]
            .to_string()
        };
        // A window of 100 leaves 88 columns for the words, between the margins, the bar and
        // the space at the band's end.
        let fits = "w".repeat(88);

        assert!(row(&fits).contains(&fits));
        assert!(row(&"w".repeat(89)).contains(marks::FOLDED));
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
        let items = [end];
        let rows = |view| {
            let layout = Layout {
                view,
                spacing: Spacing::Compact,
                picture_hint: None,
            };
            let now = Timestamp::UNIX_EPOCH;
            let drawn = conversation_lines(&items, Activity::Idle, now, 60, layout, &DARK);
            let rows = drawn.iter().map(ToString::to_string);
            rows.collect::<Vec<_>>()
        };
        assert_eq!(
            rows(View::Folded),
            [
                "   ╰─ Halter stopped, because a reply came without its",
                "      cost. It took 1m 42s and cost $0.0041.",
            ]
        );
        assert_eq!(
            rows(View::Outline),
            ["   ╰─ Halter stopped, because a reply came without its c…"]
        );
    }
}
