//! Lays out one frame: the header, the conversation or the start table, the writing area and
//! the status line.

use std::ops::Range;
use std::path::PathBuf;

use halter_core::checkpoints::CheckpointsOff;
use halter_core::meter::{ColdCache, MeterRow};
use halter_core::project_instructions::{INSTRUCTIONS_FILE, ProjectInstructions};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui_textarea::WrapMode;

use crate::meter_line::grouped;
use crate::text_log::shown;
use crate::ui::checkpoint_words::Checkpoints;
use crate::ui::gate_question::{Asking, GateQuestion, READ_KEY};
use crate::ui::item_lines::{
    MARGIN, TEXT_START, conversation_lines, display_width, dollars, duration, pieces, plain, wrap,
};
use crate::ui::key_list::key_list_lines;
use crate::ui::key_names::KeyNames;
use crate::ui::layout::{Layout, Spacing, View};
use crate::ui::reply_text::COPY_ICON;
use crate::ui::selection::{ScreenText, Spot};
use crate::ui::short_id::short_id;
use crate::ui::slash_command::Choice;
use crate::ui::state::{Activity, ConversationView, CopyRow, Page, State};
use crate::ui::status_page::{self, status_page_lines};
use crate::ui::step_lines::cut;
use crate::ui::theme::{Theme, marks};

/// The smallest window the screen can be used in. A smaller one shows only a request for a
/// bigger window.
const SMALLEST: (u16, u16) = (40, 12);

/// The rows above the conversation: an empty row, the header and an empty row.
const HEADER_ROWS: u16 = 3;

/// The start table's columns: where its rules start, where its two dividers sit, and the
/// furthest its rules reach.
const TABLE_LEFT: usize = 6;
const FIRST_DIVIDER: usize = 19;
const SECOND_DIVIDER: usize = 45;
const TABLE_RIGHT: usize = 78;

/// The cells of the context bar in the status line.
const METER_CELLS: u8 = 8;

/// What the screen says about the session before its first prompt, and in its header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Facts {
    /// Halter's version.
    pub(crate) version: String,
    /// The model's id.
    pub(crate) model: String,
    /// Where the profile came from, such as `~/.halter/profile.toml`.
    pub(crate) profile: String,
    /// The workspace, with the home folder written as `~`.
    pub(crate) folder: String,
    /// The workspace, where the path of a script file the gate's question names starts.
    pub(crate) workspace: PathBuf,
    /// The workspace's git branch, if it is in a repository.
    pub(crate) branch: Option<String>,
    /// The session's id.
    pub(crate) session_id: String,
    /// The command that prints the session's meter, such as `halter meter <id>`.
    pub(crate) meter_command: String,
    /// Whether the profile names the model's window, so the context share can be shown.
    pub(crate) window_known: bool,
    /// Whether the profile has prices, so the session's cost can be shown.
    pub(crate) prices_known: bool,
    /// Why the session takes no checkpoints, when it does not.
    pub(crate) checkpoints_off: Option<CheckpointsOff>,
    /// The user's time zone.
    pub(crate) time_zone: TimeZone,
}

/// What is known of the session's checkpoints.
fn checkpoints<'a>(state: &'a State, facts: &'a Facts) -> Checkpoints<'a> {
    Checkpoints {
        off: facts.checkpoints_off.as_ref(),
        storing: state.storing,
        store: &state.store,
    }
}

/// How the screen looks: its colours and its names for keys.
#[derive(Debug, Clone, Copy)]
struct Look {
    /// The colours.
    theme: Theme,
    /// The names of keys, as the keyboard labels them.
    keys: KeyNames,
}

/// Draws the whole screen in the state's theme and characters, naming keys as `keys` does.
/// `now` times a model call that has sent nothing back yet.
pub(crate) fn draw(
    frame: &mut Frame,
    state: &mut State,
    facts: &Facts,
    keys: &KeyNames,
    now: Timestamp,
) {
    let marked = draw_everything(frame, state, facts, keys, now);
    let buffer = frame.buffer_mut();
    // Read before the plain stand-ins go in, so a copy has the text as it was written.
    state.set_screen_text(ScreenText::read(buffer, marked, TEXT_START));
    state.glyphs.cells(buffer);
    if let Some(selection) = state.selection {
        let area = buffer.area;
        for row in area.top()..area.bottom() {
            for column in area.left()..area.right() {
                if selection.holds(Spot { row, column }) {
                    buffer[(column, row)].modifier.insert(Modifier::REVERSED);
                }
            }
        }
    }
}

fn draw_everything(
    frame: &mut Frame,
    state: &mut State,
    facts: &Facts,
    keys: &KeyNames,
    now: Timestamp,
) -> Range<u16> {
    let look = &Look {
        theme: state.colours(),
        keys: *keys,
    };
    let area = frame.area();
    let theme = &look.theme;
    let buffer = frame.buffer_mut();
    buffer.set_style(area, Style::new().bg(theme.background).fg(theme.text));
    // Kept only when the bar is drawn below, so its keys settle again after a page hid it.
    let bar_seen_since = state
        .cut_off
        .as_mut()
        .and_then(|cut_off| cut_off.shown_at.take());
    if area.width < SMALLEST.0 || area.height < SMALLEST.1 {
        let line = Line::styled(
            "Make the window bigger to use Halter.",
            Style::new().fg(theme.quiet),
        );
        buffer.set_line(0, 0, &line, area.width);
        return 0..0;
    }
    let width = usize::from(area.width);
    put(buffer, area, 1, &header(facts, width, theme));
    if state.page.is_some() {
        draw_page(frame, state, facts, now, look);
        return 0..0;
    }
    let spacing = state
        .spacing
        .unwrap_or_else(|| Spacing::for_rows(area.height));
    let pad = spacing.padding();
    let writing_rows = writing_rows(state, area, spacing);
    // The writing area sits above an empty row, when there is room for one, and the status
    // line.
    let writing_top = area.height - 1 - pad - writing_rows;
    // The command list sits above the writing area, with an empty row between.
    let list_top = draw_command_list(frame.buffer_mut(), state, writing_top, pad, look);
    let buffer = frame.buffer_mut();
    // Messages waiting to be read sit above that, with an empty row between.
    let unread = waiting_lines(state, width, look);
    let room = list_top.saturating_sub(HEADER_ROWS + 3);
    let unread_rows = u16::try_from(unread.len()).unwrap_or(u16::MAX).min(room);
    let unread_top = list_top - unread_rows - u16::from(unread_rows > 0) * pad;
    for (row, line) in (unread_top..).zip(unread.iter().take(usize::from(unread_rows))) {
        put(buffer, area, row, line);
    }
    // An empty row parts the conversation from what is below it, when there is room for one.
    let conversation = Rect::new(0, HEADER_ROWS, area.width, unread_top - pad - HEADER_ROWS);
    let (lines, copies) = if state.has_conversation() {
        let layout = Layout {
            view: state.view,
            spacing,
        };
        let drawn = conversation_lines(&state.items, state.activity, now, width, layout, theme);
        state.set_item_starts(drawn.item_starts);
        (drawn.lines, drawn.copies)
    } else {
        (start_lines(facts, state, width, look), Vec::new())
    };
    state.set_view(ConversationView {
        lines: lines.len(),
        rows: usize::from(conversation.height),
    });
    let top = state.top_line();
    put_lines(buffer, conversation, &lines, top);
    let copy_rows = copies
        .into_iter()
        .filter_map(|copy| {
            let row = shown_row(conversation, top, copy.row)?;
            let column = copy.column.and_then(|column| u16::try_from(column).ok());
            if state.clicks
                && let Some(column) = column
            {
                // The icon keeps the fill of the cell it is drawn on, as a code panel's.
                let fill = buffer[(column, row)].bg;
                buffer.set_string(
                    column,
                    row,
                    COPY_ICON,
                    Style::new().fg(theme.quiet).bg(fill),
                );
            }
            Some(CopyRow {
                row,
                column,
                text: copy.text,
                what: copy.what,
            })
        })
        .collect();
    state.set_copy_rows(copy_rows);
    note_drawn(state, bar_seen_since, now);
    draw_writing(frame, state, writing_top, writing_rows, pad, now, look);
    let status = status_line(state, facts, width, look);
    put(frame.buffer_mut(), area, area.height - 1, &status);
    conversation.top()..conversation.bottom()
}

/// Notes that the conversation and what waits for a key beside it are drawn at `now`, from which
/// their keys start to settle. The bar of a cut-off prompt was drawn since `bar_seen_since`.
fn note_drawn(state: &mut State, bar_seen_since: Option<Timestamp>, now: Timestamp) {
    if let Some(question) = &mut state.question {
        question.shown_at.get_or_insert(now);
    }
    if let Some(after) = &mut state.after_rewind {
        after.shown_at.get_or_insert(now);
    }
    if let Some(cut_off) = &mut state.cut_off {
        cut_off.shown_at = bar_seen_since;
        cut_off.drawn_at(now);
    }
}

/// The lines above the first row of the rewind page: its heading and an empty one.
const PAGE_HEADING: usize = 2;

/// A page in place of the conversation and the writing area, scrolled where it is too long
/// for the window. The key list has how it reads on the other kind of keyboard at its foot, and
/// the rewind page the keys it takes.
fn draw_page(frame: &mut Frame, state: &mut State, facts: &Facts, now: Timestamp, look: &Look) {
    let area = frame.area();
    let width = usize::from(area.width);
    let buffer = frame.buffer_mut();
    let mut copy_lines = 0..0;
    let mut in_sight = None;
    let foot_line = |text: &str| {
        Line::from(vec![
            Span::raw(" ".repeat(TEXT_START)),
            Span::styled(
                cut(text, width.saturating_sub(TEXT_START + MARGIN)),
                Style::new().fg(look.theme.faint),
            ),
        ])
    };
    let (lines, foot) = match &mut state.page {
        None => return,
        Some(Page::Keys) => (
            key_list_lines(width, &look.keys, &look.theme),
            vec![foot_line(look.keys.elsewhere)],
        ),
        Some(Page::Rewind(page)) => {
            page.drawn_at(now);
            let (lines, chosen) = page.lines(now, width, &look.theme);
            in_sight = chosen.map(|line| (line..line + 1, PAGE_HEADING));
            let keys = page.keys(&look.keys);
            (lines, keys.iter().map(|keys| foot_line(keys)).collect())
        }
        Some(Page::Notes(page)) => {
            let (lines, chosen, heading) = page.lines(now, &facts.time_zone, width, &look.theme);
            in_sight = Some((chosen, heading));
            (
                lines,
                page.foot().iter().map(|row| foot_line(row)).collect(),
            )
        }
        Some(Page::Status) => {
            let session = status_page::Session {
                id: &facts.session_id,
                prompts: state.prompt_count(),
                meter_command: &facts.meter_command,
                copy_key: look.keys.copy,
                clicks: state.clicks,
                prices_known: facts.prices_known,
                checkpoints: &checkpoints(state, facts).paragraphs(now),
            };
            let rows = state.meter_rows();
            let (lines, command) = status_page_lines(&session, &rows, width, &look.theme);
            copy_lines = command;
            (lines, Vec::new())
        }
    };
    let status_row = area.height - 1;
    let bottom = match foot.len() {
        0 => status_row,
        rows => status_row.saturating_sub(1 + u16::try_from(rows).unwrap_or(0)),
    };
    let shown = Rect::new(
        0,
        HEADER_ROWS + 1,
        area.width,
        bottom.saturating_sub(HEADER_ROWS + 2),
    );
    let rows = usize::from(shown.height);
    if let Some((chosen, heading)) = in_sight {
        // The heading comes back into sight with the first row, where both fit.
        let first = if chosen.start <= heading && chosen.end <= rows {
            0
        } else {
            chosen.start
        };
        state.page_top = state
            .page_top
            .max(chosen.end.saturating_sub(rows))
            .min(first);
        if let Some(Page::Notes(page)) = &mut state.page {
            let drawn = state.page_top..state.page_top + rows;
            page.drawn_at(now, drawn.start <= chosen.start && chosen.end <= drawn.end);
        }
    }
    state.page_top = state.page_top.min(lines.len().saturating_sub(rows));
    state.page_fits = lines.len() <= rows;
    put_lines(buffer, shown, &lines, state.page_top);
    let copy_rows = copy_lines
        .filter_map(|line| {
            Some(CopyRow {
                row: shown_row(shown, state.page_top, line)?,
                column: None,
                text: facts.meter_command.clone(),
                what: "the halter meter command",
            })
        })
        .collect();
    state.set_copy_rows(copy_rows);
    for (row, line) in (bottom..status_row).zip(&foot) {
        put(buffer, area, row, line);
    }
    let status = status_line(state, facts, width, look);
    put(buffer, area, status_row, &status);
}

/// The fewest columns a command list row gives its label.
const LABEL_WIDTH: usize = 11;

/// The empty columns between a label and what it does.
const LABEL_GAP: usize = 2;

/// Draws the command list above the writing area, when the text being written has choices,
/// and says the row the list starts at, or `writing_top` when nothing is listed. The list
/// shows as many rows as fit above the conversation's few rows, the chosen one among them.
fn draw_command_list(
    buffer: &mut Buffer,
    state: &State,
    writing_top: u16,
    pad: u16,
    look: &Look,
) -> u16 {
    let (choices, chosen) = state.command_list();
    let room = usize::from(writing_top.saturating_sub(HEADER_ROWS + 3 + 3 * pad));
    let shown = choices.len().min(room);
    if shown == 0 {
        return writing_top;
    }
    let first = (chosen + 1).saturating_sub(shown);
    let rows = u16::try_from(shown).unwrap_or(0) + 2 * pad;
    let top = writing_top - pad - rows;
    let width = buffer.area.width;
    let margin = u16::try_from(MARGIN).unwrap_or(0);
    let panel = Rect::new(margin, top, width.saturating_sub(2 * margin), rows);
    let theme = &look.theme;
    let label_width = label_width(&choices, usize::from(width));
    buffer.set_style(panel, Style::new().bg(theme.writing_fill));
    for (row, (index, choice)) in
        (top + pad..).zip(choices.iter().enumerate().skip(first).take(shown))
    {
        let picked = index == chosen;
        let fill = if picked {
            theme.chosen_fill
        } else {
            theme.writing_fill
        };
        buffer.set_style(
            Rect::new(panel.x, row, panel.width, 1),
            Style::new().bg(fill),
        );
        let line = choice_line(choice, label_width, picked, usize::from(width), theme);
        buffer.set_line(margin, row, &line, panel.width);
    }
    top
}

/// The columns the labels of `choices` get in a window of `width` columns: enough for the longest,
/// up to half the window.
fn label_width(choices: &[Choice], width: usize) -> usize {
    let longest = choices.iter().map(|choice| choice.label.len()).max();
    let wanted = longest.unwrap_or_default() + LABEL_GAP;
    wanted.min(width / 2).max(LABEL_WIDTH)
}

/// One row of the command list: its label in `label_width` columns, and what it does cut to fit.
fn choice_line(
    choice: &Choice,
    label_width: usize,
    picked: bool,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let label = Style::new().fg(theme.text);
    let (label, about) = if picked {
        (
            label.add_modifier(Modifier::BOLD),
            Style::new().fg(theme.text),
        )
    } else {
        (label, Style::new().fg(theme.quiet))
    };
    let room = width.saturating_sub(TEXT_START + label_width + 2 * MARGIN);
    let shown = cut(&choice.label, label_width - LABEL_GAP);
    Line::from(vec![
        Span::raw(" ".repeat(TEXT_START - MARGIN)),
        Span::styled(format!("{shown:<label_width$}"), label),
        Span::styled(cut(&choice.about, room.max(1)), about),
    ])
}

/// Writes one line at a row, clipped to the window.
fn put(buffer: &mut Buffer, area: Rect, row: u16, line: &Line) {
    buffer.set_line(0, row, line, area.width);
}

/// Writes into `area` as many lines as fit, from line `top` on.
fn put_lines(buffer: &mut Buffer, area: Rect, lines: &[Line], top: usize) {
    for (row, line) in (area.y..area.bottom()).zip(lines.iter().skip(top)) {
        buffer.set_line(0, row, line, area.width);
    }
}

/// The screen row that `put_lines` drew line `line` on, from `top`, or none when it is out of
/// sight.
fn shown_row(area: Rect, top: usize, line: usize) -> Option<u16> {
    let below = u16::try_from(line.checked_sub(top)?).ok()?;
    (below < area.height).then(|| area.y + below)
}

/// The header: Halter's mark and name, the folder and branch, and the model at the right.
fn header(facts: &Facts, width: usize, theme: &Theme) -> Line<'static> {
    let quiet = Style::new().fg(theme.quiet);
    let mut spans = vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::HALTER, Style::new().fg(theme.amber)),
        Span::raw(" "),
        Span::styled("halter", Style::new().add_modifier(Modifier::BOLD)),
        Span::raw("   "),
        Span::styled(shown(&facts.folder), quiet),
    ];
    if let Some(branch) = &facts.branch {
        spans.push(Span::styled(" · ", Style::new().fg(theme.faint)));
        spans.push(Span::styled(shown(branch), quiet));
    }
    let model = shown(&facts.model);
    let used: usize = spans.iter().map(Span::width).sum();
    let room = width.saturating_sub(used + MARGIN);
    // The model goes when the window is too narrow for it and a gap of two.
    if display_width(&model) + 2 <= room {
        spans.push(Span::raw(" ".repeat(room - display_width(&model))));
        spans.push(Span::styled(model, quiet));
    }
    Line::from(spans)
}

/// What became of the project's AGENTS.md, in a few words for the start table.
fn instructions_note(instructions: Option<&ProjectInstructions>) -> String {
    match instructions {
        None => String::new(),
        Some(ProjectInstructions::Read { bytes_cut: 0, .. }) => format!("{INSTRUCTIONS_FILE} read"),
        Some(ProjectInstructions::Read { .. }) => format!("{INSTRUCTIONS_FILE} read, end cut"),
        Some(ProjectInstructions::NotUsed { reason }) => {
            format!("{INSTRUCTIONS_FILE} not used: {}", shown(reason))
        }
    }
}

/// What the first message holds beside the prompt, for the project's row: AGENTS.md and the notes.
fn project_note(instructions: Option<&ProjectInstructions>, notes_sent: usize) -> String {
    let instructions = instructions_note(instructions);
    let notes = match notes_sent {
        0 => return instructions,
        1 => "1 note".to_owned(),
        count => format!("{count} notes"),
    };
    if instructions.is_empty() {
        notes
    } else {
        format!("{instructions} · {notes}")
    }
}

/// The start screen: Halter's name and version, the ruled table of model, project, checkpoints
/// and session, and one line on what to do. The project's row says what became of its AGENTS.md
/// and how many notes were sent, once the session has started.
fn start_lines(facts: &Facts, state: &State, width: usize, look: &Look) -> Vec<Line<'static>> {
    let theme = &look.theme;
    let indent = || Span::raw(" ".repeat(TABLE_LEFT));
    let mut project = shown(&facts.folder);
    if let Some(branch) = &facts.branch {
        project = format!("{project} · {}", shown(branch));
    }
    let session = short_id(&facts.session_id);
    let table = Table::fitting(width);
    let (checkpoints, checkpoints_note) = checkpoints(state, facts).row(table.note_room());
    let mut lines = vec![
        Line::default(),
        Line::from(vec![
            indent(),
            Span::styled("Halter", Style::new().add_modifier(Modifier::BOLD)),
            Span::styled(format!(" {}", facts.version), Style::new().fg(theme.faint)),
        ]),
        Line::default(),
        table.rule('┬', theme),
        table.row(
            "model",
            &shown(&facts.model),
            &format!("from {}", shown(&facts.profile)),
            theme,
        ),
        table.rule('┼', theme),
        table.row(
            "project",
            &project,
            &project_note(state.instructions.as_ref(), state.notes_sent),
            theme,
        ),
        table.rule('┼', theme),
        table.row("checkpoints", &checkpoints, &checkpoints_note, theme),
        table.rule('┼', theme),
        table.row("session", &session, "new", theme),
        table.rule('┴', theme),
        Line::default(),
        Line::default(),
    ];
    lines.push(Line::from(vec![
        indent(),
        Span::raw(format!(
            "Say what you want done and press {}.",
            look.keys.send
        )),
    ]));
    lines
}

/// The start table's shape for a window: open at the sides, with a column of notes when the
/// window has room for it.
struct Table {
    right: usize,
    notes: bool,
}

impl Table {
    fn fitting(width: usize) -> Table {
        let right = TABLE_RIGHT.min(width.saturating_sub(MARGIN + 1));
        Table {
            right,
            notes: right > SECOND_DIVIDER + 2,
        }
    }

    /// The columns a note has.
    fn note_room(&self) -> usize {
        // One more stays free at its end.
        self.right.saturating_sub(SECOND_DIVIDER + 2)
    }

    /// A rule across the table, with `junction` where it meets each divider.
    fn rule(&self, junction: char, theme: &Theme) -> Line<'static> {
        let rule: String = (TABLE_LEFT..=self.right)
            .map(|column| {
                if column == FIRST_DIVIDER || (self.notes && column == SECOND_DIVIDER) {
                    junction
                } else {
                    '─'
                }
            })
            .collect();
        Line::from(vec![
            Span::raw(" ".repeat(TABLE_LEFT)),
            Span::styled(rule, Style::new().fg(theme.rail)),
        ])
    }

    /// One row: a label, a value and a note, each one cell in from its divider.
    fn row(&self, label: &str, value: &str, note: &str, theme: &Theme) -> Line<'static> {
        let rail = Style::new().fg(theme.rail);
        let faint = Style::new().fg(theme.faint);
        let value_end = if self.notes {
            SECOND_DIVIDER
        } else {
            self.right + 1
        };
        let mut spans = vec![
            Span::raw(" ".repeat(TABLE_LEFT + 1)),
            Span::styled(cell(label, FIRST_DIVIDER - TABLE_LEFT - 1), faint),
            Span::styled(marks::RAIL, rail),
            Span::raw(" "),
            Span::raw(cell(value, value_end - FIRST_DIVIDER - 2)),
        ];
        if self.notes {
            spans.push(Span::styled(marks::RAIL, rail));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(
                cell(note, self.right - SECOND_DIVIDER - 1),
                faint,
            ));
        }
        Line::from(spans)
    }
}

/// Text cut or padded to exactly `width` columns, keeping a column free at its end.
fn cell(text: &str, width: usize) -> String {
    let room = width.saturating_sub(1);
    let mut out = String::new();
    for character in text.chars() {
        if display_width(&out) + display_width(&character.to_string()) > room {
            break;
        }
        out.push(character);
    }
    let pad = width.saturating_sub(display_width(&out));
    out + &" ".repeat(pad)
}

/// The rows of the bar about a prompt that was cut off: what was cut off and the keys.
const CUT_OFF_ROWS: u16 = 2;

/// How many rows the writing area takes: what is written plus an empty row above and below,
/// up to a third of the window.
fn writing_rows(state: &State, area: Rect, spacing: Spacing) -> u16 {
    let text_width = writing_text_width(usize::from(area.width)).max(1);
    if let Some(question) = &state.question {
        let rows = question_lines(question, text_width, question_room(area, spacing))
            .lines
            .len();
        return u16::try_from(rows).unwrap_or(u16::MAX) + 2 * spacing.padding();
    }
    if state.cut_off.is_some() {
        return CUT_OFF_ROWS + 2 * spacing.padding();
    }
    let wrapped: usize = state
        .writing
        .lines()
        .iter()
        .map(|line| display_width(line).div_ceil(text_width).max(1))
        .sum();
    let padding = 2 * spacing.padding();
    let most = usize::from(area.height / 3)
        .saturating_sub(usize::from(padding))
        .max(1);
    u16::try_from(wrapped.clamp(1, most)).unwrap_or(1) + padding
}

/// The rows the gate's question can take: half the window less the padding, so a long command
/// leaves the conversation in sight.
fn question_room(area: Rect, spacing: Spacing) -> usize {
    usize::from(area.height / 2)
        .saturating_sub(usize::from(2 * spacing.padding()))
        .max(1)
}

/// The gate's question as drawn in `width` columns and `room` rows.
struct QuestionView {
    /// What stopped, the command's window, why, what it reaches, its script files and the keys.
    lines: Vec<String>,
    /// The command's first row in the window, kept within the command.
    top: usize,
    /// Whether these lines show the command's last row and everything after it, so the whole
    /// command has now been in sight.
    shows_the_end: bool,
}

/// The gate's question in `width` columns and `room` rows: what stopped, the command from its
/// `command_top` row, why, what it reaches, its script files and the keys that answer. A
/// command too long for its rows shows a window of them, which Up and Down move, and says which
/// rows it shows; `y` answers only once its last row has been in sight. A window too small for
/// the rest cuts it and keeps the keys, and then only `n` answers.
fn question_lines(question: &GateQuestion, width: usize, room: usize) -> QuestionView {
    let command: Vec<String> = question
        .command
        .split('\n')
        .flat_map(|line| pieces(line, width.saturating_sub(2).max(1)))
        .map(|piece| format!("  {piece}"))
        .collect();
    let mut after: Vec<String> = Vec::new();
    for text in [&question.finding, &question.reach]
        .into_iter()
        .chain(&question.script_files)
    {
        after.extend(wrap(text, width));
    }
    let read = if question.files.is_empty() {
        String::new()
    } else {
        format!(" · {READ_KEY}")
    };
    let refuse = question.refuse_key();
    let answer_keys = format!("{}{read}", question.answer_keys());
    let bigger_keys = format!("make the window bigger to answer y · {refuse}{read}");
    let scroll_keys = format!("↓ to the last row to answer y · {refuse}{read}");
    // The rows the keys take are set aside first, whichever keys end up shown, so wrapped keys
    // never push the last line about the command out of sight.
    let key_rows = [&answer_keys, &bigger_keys, &scroll_keys]
        .iter()
        .map(|keys| wrap(keys, width).len())
        .max()
        .unwrap_or(1);
    let command_rows = room
        .saturating_sub(1 + key_rows + after.len())
        .clamp(1, command.len().max(1));
    let top = question
        .command_top
        .min(command.len().saturating_sub(command_rows));
    let cut = 1 + key_rows + command_rows + after.len() > room;
    let shows_the_end = !cut && top + command_rows >= command.len();
    let first = if command_rows < command.len() {
        format!(
            "{} (rows {}-{} of {}):",
            question.first_line().trim_end_matches(':'),
            top + 1,
            top + command_rows,
            command.len()
        )
    } else {
        question.first_line().to_owned()
    };
    let keys = if question.seen_all || shows_the_end {
        answer_keys
    } else if cut {
        bigger_keys
    } else {
        scroll_keys
    };
    let mut lines = vec![first];
    lines.extend(command.into_iter().skip(top).take(command_rows));
    lines.extend(after);
    // The keys wrap rather than lose their end, which says how to refuse.
    let keys = wrap(&keys, width);
    lines.truncate(room.saturating_sub(keys.len()));
    lines.extend(keys);
    QuestionView {
        lines,
        top,
        shows_the_end,
    }
}

/// The colour of a question's bar and first line: red for a command the gate stopped, green
/// for hosts the proxy refused.
fn question_colour(question: &GateQuestion, theme: &Theme) -> Color {
    match question.asking {
        Asking::Command => theme.red,
        Asking::Hosts => theme.green,
    }
}

/// The columns the writing area's text can use: from where text starts to a column before the
/// right margin.
fn writing_text_width(width: usize) -> usize {
    width.saturating_sub(TEXT_START + MARGIN + 1)
}

/// The writing area: a quiet panel with a bar on its left whose colour says whose turn it is.
fn draw_writing(
    frame: &mut Frame,
    state: &mut State,
    top: u16,
    rows: u16,
    pad: u16,
    now: Timestamp,
    look: &Look,
) {
    let theme = &look.theme;
    let area = frame.area();
    let fill = Style::new().bg(theme.writing_fill);
    let bar = match state.activity {
        // A question waits for the user: red for a command the gate stopped, green for hosts
        // the proxy refused.
        _ if let Some(question) = &state.question => question_colour(question, theme),
        // A command runs on the screen and not in the session, so its bar is neither colour.
        _ if state.typing_command() => theme.faint,
        Activity::Idle => theme.green,
        Activity::CutOff => theme.red,
        Activity::Waiting(_) | Activity::Working if state.stop_armed => theme.red,
        Activity::Waiting(_) | Activity::Working => theme.amber,
    };
    let panel = Rect::new(
        u16::try_from(MARGIN).unwrap_or(0),
        top,
        area.width
            .saturating_sub(u16::try_from(2 * MARGIN).unwrap_or(0)),
        rows,
    );
    let buffer = frame.buffer_mut();
    buffer.set_style(panel, fill);
    for row in top..top + rows {
        buffer.set_string(panel.x, row, marks::BAR, fill.fg(bar));
    }
    let text = Rect::new(
        u16::try_from(TEXT_START).unwrap_or(0),
        top + pad,
        u16::try_from(writing_text_width(usize::from(area.width))).unwrap_or(0),
        rows - 2 * pad,
    );
    if let Some(question) = &mut state.question {
        // `writing_rows` gave the area the rows these lines need, so they fit it.
        let room = usize::from(text.height);
        let width = usize::from(text.width);
        let QuestionView {
            lines,
            top,
            shows_the_end,
        } = question_lines(question, width, room);
        // Kept within the command as it draws, as a page's top is.
        question.command_top = top;
        question.seen_all |= shows_the_end;
        let buffer = frame.buffer_mut();
        for (row, line) in (text.y..text.y + text.height).zip(&lines) {
            let style = if row == text.y {
                fill.fg(question_colour(question, theme))
                    .add_modifier(Modifier::BOLD)
            } else if row + 1 == text.y + u16::try_from(lines.len()).unwrap_or(0) {
                fill.fg(theme.faint)
            } else {
                fill.fg(theme.text)
            };
            buffer.set_line(text.x, row, &Line::styled(line.clone(), style), text.width);
        }
        return;
    }
    if let Some(cut_off) = &state.cut_off {
        let [said, keys] = cut_off.lines(now, usize::from(text.width), &look.keys);
        let said = Line::styled(said, fill.fg(theme.red).add_modifier(Modifier::BOLD));
        let keys = Line::styled(keys, fill.fg(theme.faint));
        for (row, line) in (text.y..text.bottom()).zip([said, keys]) {
            buffer.set_line(text.x, row, &line, text.width);
        }
        return;
    }
    let cursor = cursor_style(theme);
    if state.writing.is_empty() {
        // The cursor sits where text will start, and the placeholder waits one space after it.
        buffer.set_string(text.x, text.y, " ", cursor);
        let words = Line::styled(format!(" {}", placeholder(state)), fill.fg(theme.faint));
        buffer.set_line(text.x + 1, text.y, &words, text.width.saturating_sub(1));
        return;
    }
    let writing = &mut state.writing;
    writing.set_style(fill.fg(theme.text));
    writing.set_cursor_line_style(Style::new());
    writing.set_cursor_style(cursor);
    writing.set_wrap_mode(WrapMode::WordOrGlyph);
    frame.render_widget(&*writing, text);
}

/// The writing area's cursor: a block in the text colour, or the cell's colours swapped when the
/// theme leaves text and background to the terminal, since the same colour twice would hide it.
fn cursor_style(theme: &Theme) -> Style {
    if theme.text == theme.background {
        Style::new().add_modifier(Modifier::REVERSED)
    } else {
        Style::new().bg(theme.text).fg(theme.background)
    }
}

/// What an empty writing area says Enter, or a second Esc, will do.
fn placeholder(state: &State) -> &'static str {
    match (state.activity, state.has_conversation()) {
        (Activity::Idle | Activity::CutOff, false) => "Say what you want done",
        (Activity::Idle | Activity::CutOff, true) => "Say what you want done next",
        (Activity::Waiting(_) | Activity::Working, _) if state.stop_armed => "esc again to stop",
        (Activity::Waiting(_) | Activity::Working, _) if !state.waiting.is_empty() => {
            "Add another message"
        }
        (Activity::Waiting(_) | Activity::Working, _) => {
            "Add a message. Halter reads it after this step."
        }
    }
}

/// The most messages listed above the writing area. Past it the last row counts the rest.
const WAITING_SHOWN: usize = 3;

/// One row for each message Halter has not read yet: its first line, cut to fit, and when it
/// will be read.
fn waiting_lines(state: &State, width: usize, look: &Look) -> Vec<Line<'static>> {
    let theme = &look.theme;
    let when = "waiting · Halter reads it after this step";
    let mut lines = Vec::new();
    for (index, message) in state.waiting.iter().enumerate() {
        if index + 1 == WAITING_SHOWN && state.waiting.len() > WAITING_SHOWN {
            let rest = state.waiting.len() - index;
            lines.push(Line::from(vec![
                Span::raw(" ".repeat(MARGIN)),
                Span::styled(marks::MESSAGE, Style::new().fg(theme.amber)),
                Span::styled(format!("  and {rest} more"), Style::new().fg(theme.faint)),
            ]));
            break;
        }
        let first_line = plain(message.text.lines().next().unwrap_or_default());
        let room = width.saturating_sub(TEXT_START + MARGIN + display_width(when) + 2);
        let text = cut(&first_line, room.max(1));
        let gap =
            width.saturating_sub(TEXT_START + display_width(&text) + display_width(when) + MARGIN);
        lines.push(Line::from(vec![
            Span::raw(" ".repeat(MARGIN)),
            Span::styled(marks::MESSAGE, Style::new().fg(theme.amber)),
            Span::raw("  "),
            Span::styled(text, Style::new().fg(theme.text)),
            Span::raw(" ".repeat(gap.max(2))),
            Span::styled(when, Style::new().fg(theme.faint)),
        ]));
    }
    lines
}

/// The keys that leave a page or move in it. The menu moves its choice and scrolls by itself.
fn page_hints(page: &Page, fits: bool, keys: &KeyNames) -> String {
    let (escape, scrolls) = match page {
        Page::Rewind(page) if page.goes_back() => ("goes back", true),
        Page::Rewind(_) | Page::Notes(_) => ("closes", false),
        Page::Keys | Page::Status => ("closes", true),
    };
    let scroll = if scrolls && !fits {
        format!(" · ↑ ↓ {} scroll", keys.page)
    } else {
        String::new()
    };
    format!("{} {escape}{scroll}", keys.escape)
}

/// The status line: key hints on the left, and the meter on the right.
fn status_line(state: &State, facts: &Facts, width: usize, look: &Look) -> Line<'static> {
    let theme = &look.theme;
    let keys = &look.keys;
    let hints = if state.quit_armed {
        format!("{} again to quit", keys.stop)
    } else if state.stop_armed {
        let stays = if state.waiting.is_empty() {
            ""
        } else {
            " · your message stays"
        };
        format!("{} again to stop{stays}", keys.escape)
    } else if state.rewind_armed {
        format!("{} again to rewind", keys.escape)
    } else if let Some(note) = &state.note {
        plain(note)
    } else if let Some(question) = &state.question {
        let shown = match question.asking {
            Asking::Command => "the command",
            Asking::Hosts => "the hosts",
        };
        format!(
            "↑ ↓ show more of {shown} · {} {} stop",
            keys.escape, keys.escape
        )
    } else if let Some(page) = &state.page {
        page_hints(page, state.page_fits, keys)
    } else if !state.command_list().0.is_empty() {
        format!("↑ ↓ choose · {} run · {} close", keys.send, keys.escape)
    } else if state.typing_command() {
        format!("{} run · {} clear", keys.send, keys.escape)
    } else if state.scrolled_to.is_some() {
        format!("scrolled up · {} back to the newest", keys.newest)
    } else if state.view != View::Folded {
        let what = match state.view {
            View::Full => "folds",
            View::Outline | View::Folded => "shows more",
        };
        let then = match state.activity {
            Activity::Idle | Activity::CutOff => format!("{} scroll", keys.page),
            Activity::Waiting(_) | Activity::Working => {
                format!("{} {} stop", keys.escape, keys.escape)
            }
        };
        format!(
            "view: {} · {} {what} · {then}",
            state.view.name(),
            keys.view
        )
    } else if let Some(progress) = state.storing {
        format!(
            "checkpoint: {} of {} files stored",
            grouped(progress.stored as u64),
            grouped(progress.files as u64)
        )
    } else {
        match state.activity {
            Activity::CutOff => format!("{} scroll · ? keys", keys.page),
            Activity::Idle => format!(
                "{} send · {} new line · / commands · ? keys",
                keys.send, keys.new_line
            ),
            Activity::Waiting(_) | Activity::Working => format!(
                "{} {} stop · {} adds a message · ? keys",
                keys.escape, keys.escape, keys.send
            ),
        }
    };
    // The one hint that asks for a decision stands out, as the writing area's bar does.
    let hints = if state.stop_armed && !state.quit_armed {
        Span::styled(
            hints,
            Style::new().fg(theme.amber).add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(hints, Style::new().fg(theme.faint))
    };
    let meter = meter_spans(state.meter.as_ref(), facts, theme);
    let meter_width: usize = meter.iter().map(Span::width).sum();
    // When both don't fit with a gap of two, the meter stays, since it shows what nothing
    // else does, and the hints are behind a key anyway. A note says what the last key did,
    // which nothing else shows, so it stays in the meter's place.
    let mut spans = vec![Span::raw(" ".repeat(MARGIN))];
    if MARGIN + hints.width() + 2 + meter_width + MARGIN <= width {
        spans.push(hints);
    } else if state.note.is_some() || MARGIN + meter_width + MARGIN > width {
        spans.push(hints);
        return Line::from(spans);
    }
    let used: usize = spans.iter().map(Span::width).sum();
    spans.push(Span::raw(" ".repeat(width - MARGIN - used - meter_width)));
    spans.extend(meter);
    Line::from(spans)
}

/// The meter: the share of the window in use as a bar and a number, the cache share of the
/// latest call, and the session's cost. A part that is not known is left out. Before the first
/// call, the share and the cost show as nothing used yet.
fn meter_spans(row: Option<&MeterRow>, facts: &Facts, theme: &Theme) -> Vec<Span<'static>> {
    let faint = Style::new().fg(theme.faint);
    let quiet = Style::new().fg(theme.quiet);
    let mut parts: Vec<Vec<Span<'static>>> = Vec::new();
    let window_share = match row {
        Some(row) => row.window_share,
        None if facts.window_known => Some(0.0),
        None => None,
    };
    if let Some(share) = window_share {
        // The bar lights halves of a cell, as close to the share as they get, so it says
        // what the number says.
        let halves = share_halves(share);
        let (full, half) = (halves / 2, halves % 2);
        parts.push(vec![
            Span::styled("context ", faint),
            Span::styled(marks::METER.repeat(full), Style::new().fg(theme.teal)),
            Span::styled(marks::METER_HALF.repeat(half), Style::new().fg(theme.teal)),
            Span::styled(
                marks::METER.repeat(usize::from(METER_CELLS) - full - half),
                Style::new().fg(theme.rail),
            ),
            Span::styled(format!(" {}", window_percent(share)), quiet),
        ]);
    }
    if let Some(share) = row.and_then(|row| row.cache_read_share) {
        parts.push(cache_spans(share, row.and_then(|row| row.cold), theme));
    }
    let cost = match row {
        Some(row) => row.session_cost_usd,
        None if facts.prices_known => Some(0.0),
        None => None,
    };
    if let Some(cost) = cost {
        parts.push(vec![Span::styled(dollars(cost), quiet)]);
    }
    let mut spans = Vec::new();
    for (index, part) in parts.into_iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw("   "));
        }
        spans.extend(part);
    }
    spans
}

/// The cache share of the latest call: green when it held, red with the reason when it went
/// cold.
fn cache_spans(share: f64, cold: Option<ColdCache>, theme: &Theme) -> Vec<Span<'static>> {
    let faint = Style::new().fg(theme.faint);
    match cold {
        None => vec![
            Span::styled("cache ", faint),
            Span::styled(percent(share), Style::new().fg(theme.green)),
        ],
        Some(cold) => vec![
            Span::styled("cache ", faint),
            Span::styled(
                format!("{} cold", percent(share)),
                Style::new().fg(theme.red),
            ),
            Span::styled(
                if cold.after_clear {
                    " after a clear".to_owned()
                } else {
                    format!(" after a {} pause", duration(cold.pause.as_secs()))
                },
                faint,
            ),
        ],
    }
}

/// How many halves of the bar's cells a share lights: the nearest count, from none to all.
fn share_halves(share: f64) -> usize {
    let lit = share * f64::from(2 * METER_CELLS);
    (1..=2 * METER_CELLS)
        .filter(|half| f64::from(*half) - 0.5 <= lit)
        .count()
}

/// The share of the window as a percentage. Below what rounds to 1% it shows tenths, so a session that
/// uses a little of a large window still shows it moving, and a share too small for a tenth
/// says so rather than read as none.
pub(crate) fn window_percent(share: f64) -> String {
    if share <= 0.0 || share >= 0.0095 {
        percent(share)
    } else if share < 0.001 {
        "<0.1%".to_owned()
    } else {
        format!("{:.1}%", share * 100.0)
    }
}

/// A share as a whole percentage, such as `96%`.
pub(crate) fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use crate::ui::gate_question::{ANSWER_KEYS, DONT_RUN_KEY, HOST_KEYS, HOSTS_REFUSED, STOPPED};
    use std::path::PathBuf;
    use std::time::Duration;

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::style::Color;

    use super::*;
    use crate::ui::cut_off_bar::CutOffPrompt;
    use crate::ui::glyphs::Glyphs;
    use crate::ui::key_names::MAC;
    use crate::ui::note_words::made_up_notes;
    use crate::ui::sample::{
        call_finished, command_started, delta, edit_started, line, prompt_ended, prompt_started,
        reply, reply_with_calls, session_started, session_started_in, turn_started,
    };
    use crate::ui::screen_fixture::{assert_fixture, fills, text};
    use crate::ui::state::{Action, NotesAsk, ScreenAction};
    use crate::ui::theme::{ColourSupport, DARK, LIGHT, ThemeName};
    use halter_core::checkpoint_store::snapshot::SnapshotProgress;
    use halter_core::checkpoint_store::snapshot_note::{LeftOut, LeftOutReason};
    use halter_core::checkpoint_store::store_summary::StoreSummary;
    use halter_core::event::Entry;
    use halter_core::notes::NoteAnswer;
    use halter_core::receipt::{Receipt, RestoreAction, RestoredPath};
    use halter_core::session::Event;
    use halter_core::sha256::sha256_hex;
    use halter_core::workspace_path::WorkspacePath;
    use serde_json::json;

    fn facts() -> Facts {
        Facts {
            version: "0.2.0".to_owned(),
            model: "deepseek-flash".to_owned(),
            profile: "~/.halter/profile.toml".to_owned(),
            folder: "~/code/dates".to_owned(),
            workspace: PathBuf::from("/home/dev/code/dates"),
            branch: Some("main".to_owned()),
            session_id: "0193f2a1-6c1e-7b3a-9d2f-4e5a6b7c8d90".to_owned(),
            meter_command: "halter meter 0193f2a1-6c1e-7b3a-9d2f-4e5a6b7c8d90".to_owned(),
            window_known: true,
            prices_known: true,
            checkpoints_off: None,
            time_zone: TimeZone::UTC,
        }
    }

    const LOOK: Look = Look {
        theme: DARK,
        keys: MAC,
    };

    fn at(time: &str) -> Timestamp {
        format!("2027-01-10T09:{time}Z")
            .parse()
            .expect("the time is valid")
    }

    fn drawn(state: &mut State, width: u16, height: u16, now: &str) -> Buffer {
        let mut terminal =
            Terminal::new(TestBackend::new(width, height)).expect("a test backend never fails");
        terminal
            .draw(|frame| draw(frame, state, &facts(), &LOOK.keys, at(now)))
            .expect("a test backend never fails");
        terminal.backend().buffer().clone()
    }

    fn colour_at(buffer: &Buffer, x: u16, y: u16) -> (Color, Color) {
        let cell = &buffer[(x, y)];
        (cell.fg, cell.bg)
    }

    /// A session with one finished prompt.
    fn finished() -> State {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "fix the failing date test"));
        state.take_event(turn_started(2, "00:00.010"));
        state.take_event(reply(
            3,
            "00:04.000",
            "The check let day 30 through in February. valid only compared the day with 31, so \
             it now looks up the real length of the month, and the test passes.",
            3000,
        ));
        state.take_event(prompt_ended(4, "00:42.000"));
        state
    }

    /// A session whose model call has sent nothing back for three seconds.
    fn waiting() -> State {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "fix the failing date test"));
        state.take_event(turn_started(2, "00:00.500"));
        state
    }

    /// The row of the writing area's first text row, found by its bar from the bottom.
    fn writing_rows(buffer: &Buffer) -> Vec<u16> {
        let height = buffer.area.height;
        (0..height - 2)
            .filter(|y| {
                buffer[(3, *y)].symbol() == marks::BAR && buffer[(3, *y)].bg == DARK.writing_fill
            })
            .collect()
    }

    #[test]
    fn a_small_share_of_the_window_shows_tenths() {
        assert_eq!(window_percent(0.0), "0%");
        assert_eq!(window_percent(0.0004), "<0.1%");
        assert_eq!(window_percent(0.001), "0.1%");
        assert_eq!(window_percent(0.0049), "0.5%");
        assert_eq!(window_percent(0.0094), "0.9%");
        assert_eq!(window_percent(0.0099), "1%");
        assert_eq!(window_percent(0.01), "1%");
        assert_eq!(window_percent(0.42), "42%");
    }

    fn store_known() -> Event {
        store_without("node_modules")
    }

    /// A store with the ignored folder `path` left out.
    fn store_without(path: &str) -> Event {
        Event::CheckpointStore(Ok(Some(Box::new(StoreSummary {
            files: 1_240,
            left_out: vec![LeftOut {
                path: WorkspacePath::new(path).expect("the path is inside"),
                reason: LeftOutReason::IgnoredFolder,
            }],
            unnamed: 0,
            bytes: 7 << 20,
            oldest_second: Some(
                (at("00:00.000") - jiff::SignedDuration::from_hours(50)).as_second(),
            ),
        }))))
    }

    #[test]
    fn the_start_table_names_a_folder_only_where_a_space_is_left_after_it() {
        let row = |letters: usize| {
            let mut state = State::new();
            state.take_event(session_started());
            state.take_event(store_without(&"m".repeat(letters)));
            row_text(&drawn(&mut state, 100, 38, "00:00.000"), 11)
        };
        assert!(row(17).ends_with(&format!("not covered: {}/", "m".repeat(17))));
        assert_eq!(row(17).chars().count(), TABLE_RIGHT);
        assert!(row(18).contains("1 path not covered"), "{}", row(18));
    }

    #[test]
    fn the_start_screen_shows_the_table_and_what_to_do() {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(store_known());
        let buffer = drawn(&mut state, 100, 38, "00:00.000");
        assert_fixture("start", &buffer);
        // The bar is green: it is the user's turn.
        assert_eq!(colour_at(&buffer, 3, 34), (DARK.green, DARK.writing_fill));
    }

    #[test]
    fn the_start_table_drops_its_notes_in_a_narrow_window() {
        let mut state = State::new();
        assert_fixture("start-60", &drawn(&mut state, 60, 38, "00:00.000"));
        let narrow = text(&drawn(&mut state, 44, 20, "00:00.000"));
        assert!(!narrow.contains("from ~/"), "{narrow}");
        assert!(narrow.contains("deepseek-flash"), "{narrow}");
    }

    #[test]
    fn a_finished_prompt_shows_its_band_its_reply_and_its_end() {
        let mut state = finished();
        let buffer = drawn(&mut state, 100, 38, "00:50.000");
        assert_fixture("finished", &buffer);
        assert_eq!(colour_at(&buffer, 3, 4), (DARK.amber, DARK.band_fill));
        assert_eq!(colour_at(&buffer, 3, 7).0, DARK.teal, "the reply's mark");
    }

    #[test]
    fn a_finished_prompt_wraps_to_a_narrow_window() {
        let mut state = finished();
        assert_fixture("finished-60", &drawn(&mut state, 60, 38, "00:50.000"));
    }

    #[test]
    fn a_waiting_call_counts_seconds_and_the_bar_turns_amber() {
        let mut state = waiting();
        let buffer = drawn(&mut state, 100, 38, "00:03.900");
        assert_fixture("waiting", &buffer);
        assert!(text(&buffer).contains("waiting for the model · 3 s"));
        let row = writing_rows(&buffer)[0];
        assert_eq!(colour_at(&buffer, 3, row).0, DARK.amber);
    }

    #[test]
    fn a_streaming_reply_is_drawn_as_it_comes() {
        let mut state = waiting();
        state.take_event(delta("I'll run the tests"));
        let screen = text(&drawn(&mut state, 100, 38, "00:01.000"));
        assert!(screen.contains("●  I'll run the tests"), "{screen}");
        assert!(!screen.contains("waiting for the model"), "{screen}");
    }

    #[test]
    fn escape_codes_and_tabs_from_a_reply_come_out_harmless() {
        let mut state = waiting();
        state.take_event(delta("\u{1b}[2J\u{1b}]0;title\u{7}\tdone"));
        let buffer = drawn(&mut state, 100, 38, "00:01.000");
        let screen = text(&buffer);

        assert!(!screen.contains('\u{1b}') && !screen.contains('\t') && !screen.contains('\u{7}'));
        assert!(
            screen.contains("\\u{1b}[2J\\u{1b}]0;title\\u{7}"),
            "{screen}"
        );
        // The escaped text takes 28 columns, so the tab runs to column 32.
        assert!(screen.contains("title\\u{7}    done"), "{screen}");
    }

    #[test]
    fn the_writing_area_grows_with_its_text_up_to_a_third_of_the_window() {
        let mut state = finished();
        assert_eq!(
            writing_rows(&drawn(&mut state, 100, 38, "00:50.000")).len(),
            3
        );
        state.take_paste("one\ntwo\nthree");
        assert_eq!(
            writing_rows(&drawn(&mut state, 100, 38, "00:50.000")).len(),
            5
        );
        state.take_paste(&"more\n".repeat(30));
        let buffer = drawn(&mut state, 100, 38, "00:50.000");
        let rows = writing_rows(&buffer);
        assert_eq!(rows.len(), 12, "a third of 38 rows");
        // An empty row parts the conversation from the writing area.
        let above: String = (0..100)
            .map(|x| buffer[(x, rows[0] - 1)].symbol())
            .collect();
        assert_eq!(above.trim(), "");
    }

    #[test]
    fn the_status_line_shows_the_meter_and_a_cold_cache_in_red() {
        let mut state = finished();
        let status = text(&drawn(&mut state, 100, 38, "00:50.000"));
        let last = status.lines().last().expect("the screen has rows");
        assert!(
            last.ends_with("context ━━━━━━━━ 2%   cache 96%   $0.0041"),
            "{last:?}"
        );

        let mut cold = state.meter.clone().expect("the reply gave a row");
        cold.cache_read_share = Some(0.02);
        cold.cold = Some(ColdCache {
            pause: Duration::from_secs(420),
            after_clear: false,
        });
        state.meter = Some(cold.clone());
        let buffer = drawn(&mut state, 100, 38, "00:50.000");
        let last = text(&buffer)
            .lines()
            .last()
            .expect("the screen has rows")
            .to_owned();
        assert!(
            last.contains("cache 2% cold after a 7 min pause"),
            "{last:?}"
        );
        let cold_at = last.find("2% cold").expect("the cold share is shown");
        let column = u16::try_from(last[..cold_at].chars().count()).expect("the row is short");
        assert_eq!(colour_at(&buffer, column, 37).0, DARK.red);

        cold.cold = Some(ColdCache {
            pause: Duration::from_secs(420),
            after_clear: true,
        });
        state.meter = Some(cold);
        let buffer = drawn(&mut state, 100, 38, "00:51.000");
        let last = text(&buffer)
            .lines()
            .last()
            .expect("the screen has rows")
            .to_owned();
        assert!(last.contains("cache 2% cold after a clear"), "{last:?}");
    }

    #[test]
    fn the_status_line_leaves_out_what_the_profile_cannot_tell() {
        let mut state = State::new();
        let mut terminal = Terminal::new(TestBackend::new(100, 38)).expect("never fails");
        let mut unknown = facts();
        unknown.window_known = false;
        unknown.prices_known = false;
        terminal
            .draw(|frame| draw(frame, &mut state, &unknown, &LOOK.keys, at("00:00.000")))
            .expect("never fails");
        let last = text(terminal.backend().buffer())
            .lines()
            .last()
            .unwrap_or_default()
            .to_owned();
        assert!(!last.contains("context") && !last.contains('$'), "{last:?}");
    }

    #[test]
    fn a_window_too_small_to_use_says_so() {
        let mut state = finished();
        let screen = text(&drawn(&mut state, 39, 20, "00:50.000"));
        assert_eq!(
            screen.lines().next(),
            Some("Make the window bigger to use Halter.")
        );
        assert_eq!(screen.trim_end().lines().count(), 1);
    }

    #[test]
    fn a_snapshot_that_still_stores_files_shows_how_far_it_is_until_it_is_done() {
        let mut state = waiting();
        let mut status = |stored| {
            let files = 15_000;
            state.take_event(Event::CheckpointProgress(SnapshotProgress {
                stored,
                files,
            }));
            let screen = text(&drawn(&mut state, 100, 38, "00:01.000"));
            screen.lines().last().unwrap_or_default().to_owned()
        };

        assert!(status(5_000).starts_with("   checkpoint: 5,000 of 15,000 files stored"));
        assert!(status(15_000).starts_with("   esc esc stop"));
    }

    #[test]
    fn the_status_line_says_what_the_keys_do_now() {
        let mut state = finished();
        let idle = text(&drawn(&mut state, 100, 38, "00:50.000"));
        assert!(
            idle.lines()
                .last()
                .unwrap_or_default()
                .starts_with("   return send · ⌃J new line · / commands · ? keys")
        );
        state.quit_armed = true;
        let armed = text(&drawn(&mut state, 100, 38, "00:50.000"));
        assert!(
            armed
                .lines()
                .last()
                .unwrap_or_default()
                .starts_with("   ⌃C again to quit")
        );
        let mut busy = waiting();
        let working = text(&drawn(&mut busy, 100, 38, "00:01.000"));
        assert!(
            working
                .lines()
                .last()
                .unwrap_or_default()
                .starts_with("   esc esc stop · return adds a message · ? keys  ")
        );
        assert!(working.contains("Add a message. Halter reads it after this step."));
        busy.take_key(KeyEvent::from(KeyCode::Esc));
        let stopping = text(&drawn(&mut busy, 100, 38, "00:01.000"));
        assert!(
            stopping
                .lines()
                .last()
                .unwrap_or_default()
                .starts_with("   esc again to stop  ")
        );
    }

    #[test]
    fn a_second_prompt_starts_a_new_rope_after_an_empty_row() {
        let mut state = finished();
        state.take_event(prompt_started(
            5,
            "01:00.000",
            "now make leap years work too: 29 February is a real day in 2028 but not in 2027, \
             and the check should say why when it refuses a date",
        ));
        let buffer = drawn(&mut state, 100, 38, "01:00.500");
        assert_fixture("second-prompt", &buffer);
    }

    #[test]
    fn the_smallest_usable_window_draws_the_whole_screen() {
        let mut state = finished();
        let screen = text(&drawn(&mut state, 40, 12, "00:50.000"));
        assert!(screen.contains("◆ halter"), "{screen}");
        for (width, height) in [(39, 12), (40, 11)] {
            let small = text(&drawn(&mut state, width, height, "00:50.000"));
            assert!(
                small.starts_with("Make the window bigger"),
                "{width} by {height}"
            );
        }
    }

    #[test]
    fn the_start_table_keeps_its_notes_while_two_columns_of_them_fit() {
        assert!(Table::fitting(52).notes, "a note column of 5");
        assert!(!Table::fitting(51).notes);
        assert_eq!(Table::fitting(200).right, TABLE_RIGHT);
        assert_eq!(Table::fitting(60).right, 56);
    }

    #[test]
    fn the_header_drops_the_model_when_it_does_not_fit_with_a_gap_of_two() {
        let left = "   ◆ halter   ~/code/dates · main";
        let fits = display_width(left) + 2 + display_width("deepseek-flash") + MARGIN;
        let width_of = |line: &Line| line.spans.iter().map(Span::width).sum::<usize>();
        let wide = header(&facts(), fits, &DARK);
        assert_eq!(width_of(&wide), fits - MARGIN);
        assert!(wide.to_string().ends_with("  deepseek-flash"));
        let narrow = header(&facts(), fits - 1, &DARK);
        assert_eq!(narrow.to_string(), left);
    }

    #[test]
    fn a_long_conversation_shows_its_newest_lines_above_an_empty_row() {
        let mut state = waiting();
        let long: Vec<String> = (1..=60).map(|n| format!("line {n}")).collect();
        state.take_event(delta(&long.join("\n")));
        let buffer = drawn(&mut state, 100, 38, "00:01.000");
        let rows: Vec<String> = text(&buffer).lines().map(str::to_owned).collect();
        let first_writing_row = usize::from(writing_rows(&buffer)[0]);

        assert_eq!(
            rows[first_writing_row - 1],
            "",
            "the row above the writing area"
        );
        assert_eq!(rows[first_writing_row - 2], "   │  line 60");
        assert_eq!(
            rows[3],
            format!("   │  line {}", 60 - (first_writing_row - 2 - 3))
        );
    }

    #[test]
    fn the_writing_area_wraps_its_text_at_the_right_margin_less_one() {
        let mut state = finished();
        state.take_paste(&"x".repeat(90));
        assert_eq!(
            writing_rows(&drawn(&mut state, 100, 38, "00:50.000")).len(),
            3
        );
        state.take_paste("x");
        let buffer = drawn(&mut state, 100, 38, "00:50.000");
        assert_eq!(writing_rows(&buffer).len(), 4);
        let rows: Vec<String> = text(&buffer).lines().map(str::to_owned).collect();
        let top = usize::from(writing_rows(&buffer)[0]);
        assert_eq!(rows[top + 1], format!("   ┃  {}", "x".repeat(90)));
        assert_eq!(rows[top + 2], "   ┃  x");
    }

    #[test]
    fn text_past_a_full_writing_area_stays_off_its_padding_rows() {
        let mut state = finished();
        let lines: Vec<String> = (1..=30).map(|n| format!("draft {n}")).collect();
        state.take_paste(&lines.join("\n"));
        let buffer = drawn(&mut state, 100, 38, "00:50.000");
        let rows: Vec<String> = text(&buffer).lines().map(str::to_owned).collect();
        let panel = writing_rows(&buffer);

        assert_eq!(rows[usize::from(panel[0])], "   ┃");
        assert_eq!(
            rows[usize::from(*panel.last().expect("the panel has rows"))],
            "   ┃"
        );
        assert_eq!(rows[usize::from(panel[panel.len() - 2])], "   ┃  draft 30");
    }

    #[test]
    fn a_long_value_in_a_table_without_notes_is_cut_a_column_before_the_edge() {
        let mut long = facts();
        long.model = "a-model-with-a-very-long-name-indeed".to_owned();
        let table = Table::fitting(44);
        let row = table.row("model", &long.model, "", &DARK).to_string();

        assert_eq!(row, "       model       │ a-model-with-a-very ");
        assert_eq!(display_width(&row), table.right + 1);
    }

    #[test]
    fn the_status_line_keeps_the_meter_and_drops_the_hints_when_both_do_not_fit() {
        let state = finished();
        let hints = "   return send · ⌃J new line · / commands · ? keys";
        let meter = "context ━━━━━━━━ 2%   cache 96%   $0.0041";
        let both = display_width(hints) + 2 + display_width(meter) + MARGIN;
        let line = |width: usize| status_line(&state, &facts(), width, &LOOK).to_string();

        assert_eq!(line(both), format!("{hints}  {meter}"));
        assert_eq!(line(both - 1).trim_start(), meter);
        assert_eq!(display_width(&line(both - 1)), both - 1 - MARGIN);
        let alone = MARGIN + display_width(meter) + MARGIN;
        assert_eq!(line(alone).trim_start(), meter);
        assert_eq!(line(alone - 1), hints);
    }

    #[test]
    fn the_meter_starts_with_its_first_part() {
        let spans = meter_spans(None, &facts(), &DARK);
        assert_eq!(spans[0].content, "context ");
    }

    #[test]
    fn the_context_bar_lights_what_its_number_says() {
        let bar = |share: f64| {
            let row = MeterRow {
                seq: 3,
                prompt: 1,
                turn: 1,
                outcome: halter_core::meter::CallOutcome::Reply,
                usage: None,
                request_tokens: None,
                cache_read_share: None,
                cost_usd: None,
                session_cost_usd: None,
                window_share: Some(share),
                cold: None,
            };
            let spans = meter_spans(Some(&row), &facts(), &DARK);
            let lit: String = spans[1..3]
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            (lit, spans[4].content.to_string())
        };

        assert_eq!(bar(0.01), (String::new(), " 1%".to_owned()));
        assert_eq!(bar(0.004), (String::new(), " 0.4%".to_owned()));
        assert_eq!(bar(0.5), ("━━━━".to_owned(), " 50%".to_owned()));
        assert_eq!(bar(0.25), ("━━".to_owned(), " 25%".to_owned()));
        assert_eq!(bar(0.31), ("━━╸".to_owned(), " 31%".to_owned()));
    }

    #[test]
    fn a_share_lights_the_nearest_count_of_half_cells() {
        assert_eq!(share_halves(0.0), 0);
        assert_eq!(share_halves(0.01), 0, "1% lights nothing");
        assert_eq!(share_halves(0.03), 0);
        assert_eq!(share_halves(0.04), 1);
        assert_eq!(share_halves(0.5), 8);
        assert_eq!(share_halves(1.0), 16);
        assert_eq!(share_halves(1.7), 16);
    }

    /// A folder of its own for one test, removed when the test ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let path =
                std::env::temp_dir().join(format!("halter-screen-{}-{name}", std::process::id()));
            std::fs::create_dir_all(path.join("src")).expect("the temp folder is writable");
            Folder(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    const TEST_COMMAND: &str = "python3 -m pytest tests/test_dates.py";

    /// The made-up file the run edits, with the check on line 42.
    fn dates_file(check: &str) -> String {
        let mut text = "# A made-up file for the screen's tests.\n".to_owned();
        text.push_str(&"\n".repeat(39));
        text.push_str("def valid(day, month, year):\n");
        text.push_str(check);
        text.push_str("        return None\n    return (year, month, day)\n");
        text
    }

    /// A run that tests, edits a file and tests again, up to its second command starting.
    fn run_up_to_the_second_test(folder: &Folder) -> State {
        let old_check = "    if day > 31:\n";
        let new_check = "    if day > days_in(month, year):\n";
        let before = dates_file(old_check);
        let after = dates_file(new_check);
        std::fs::write(folder.0.join("src/dates.py"), &after).expect("the file is writable");
        let before_hash = sha256_hex(before.as_bytes());
        let after_hash = sha256_hex(after.as_bytes());
        let edit = json!({"path": "src/dates.py", "old_text": old_check, "new_text": new_check});

        let mut state = State::new();
        for event in [
            session_started_in(&folder.0),
            prompt_started(1, "00:00.000", "fix the failing date test"),
            turn_started(2, "00:00.010"),
            reply_with_calls(
                3,
                "00:01.000",
                "I'll run the tests first to see what fails.",
                &[("call-1", "shell", json!({"command": TEST_COMMAND}))],
            ),
            command_started(4, "00:01.010", "call-1", TEST_COMMAND),
            call_finished(
                5,
                "00:01.810",
                "call-1",
                "completed",
                "exit code 1\nF.....\nE   AssertionError: assert '2026-02-30' is None",
                Some(1),
                Some(800),
            ),
            turn_started(6, "00:01.820"),
            reply_with_calls(
                7,
                "00:04.000",
                "The check lets day 30 through in February. valid only compares the day with 31, \
                 so I'll make it look up the real length of the month.",
                &[("call-2", "edit", edit.clone())],
            ),
            edit_started(
                8,
                "00:04.010",
                "call-2",
                &edit,
                (Some(&before_hash), &after_hash),
            ),
            call_finished(
                9,
                "00:04.013",
                "call-2",
                "completed",
                "edited src/dates.py: replaced 1 line with 1 line",
                None,
                Some(3),
            ),
            turn_started(10, "00:04.020"),
            reply_with_calls(
                11,
                "00:05.000",
                "",
                &[("call-3", "shell", json!({"command": TEST_COMMAND}))],
            ),
            command_started(12, "00:06.000", "call-3", TEST_COMMAND),
        ] {
            state.take_event(event);
        }
        state
    }

    #[test]
    fn a_running_command_counts_seconds_on_a_dashed_rail_under_the_steps_before_it() {
        let folder = Folder::new("running");
        let mut state = run_up_to_the_second_test(&folder);
        state.take_event(halter_core::session::Event::ToolOutput {
            call_seq: 12,
            text: "......".to_owned(),
            bytes_skipped: 0,
        });
        assert!(state.counting());
        assert_fixture("run-running", &drawn(&mut state, 100, 38, "00:09.400"));
    }

    #[test]
    fn a_message_waits_above_the_writing_area_and_esc_turns_the_bar_red() {
        let folder = Folder::new("queued");
        let mut state = run_up_to_the_second_test(&folder);
        for character in "also run the linter once the tests pass".chars() {
            state.take_key(KeyEvent::from(KeyCode::Char(character)));
        }
        state.take_key(KeyEvent::from(KeyCode::Enter));
        state.take_key(KeyEvent::from(KeyCode::Esc));

        let buffer = drawn(&mut state, 100, 38, "00:09.400");
        assert_fixture("run-queued", &buffer);
        let row = writing_rows(&buffer)[0];
        assert_eq!(colour_at(&buffer, 3, row).0, DARK.red);
        assert_eq!(
            colour_at(&buffer, 3, 37).0,
            DARK.amber,
            "the stop hint stands out"
        );
    }

    #[test]
    fn a_read_message_sits_on_the_rail_where_halter_read_it() {
        let folder = Folder::new("read-message");
        let mut state = run_up_to_the_second_test(&folder);
        for character in "also run the linter".chars() {
            state.take_key(KeyEvent::from(KeyCode::Char(character)));
        }
        state.take_key(KeyEvent::from(KeyCode::Enter));
        for event in [
            line(
                13,
                "00:06.100",
                "user_message",
                json!({"prompt": 1, "text": "also run the linter"}),
            ),
            call_finished(
                14,
                "00:06.700",
                "call-3",
                "completed",
                "exit code 0\n......",
                Some(0),
                Some(700),
            ),
            turn_started(15, "00:06.710"),
        ] {
            state.take_event(event);
        }

        let drawn_text = text(&drawn(&mut state, 100, 46, "00:07.000"));

        assert!(
            drawn_text.contains("↳  also run the linter"),
            "{drawn_text}"
        );
        assert!(!drawn_text.contains("waiting · Halter reads it"));
    }

    #[test]
    fn three_waiting_messages_are_all_listed() {
        let mut state = waiting();
        for message in ["one", "two", "three"] {
            for character in message.chars() {
                state.take_key(KeyEvent::from(KeyCode::Char(character)));
            }
            state.take_key(KeyEvent::from(KeyCode::Enter));
        }

        let drawn_text = text(&drawn(&mut state, 100, 38, "00:01.000"));

        assert!(drawn_text.contains("↳  three "), "{drawn_text}");
        assert!(!drawn_text.contains("more"), "{drawn_text}");
    }

    #[test]
    fn many_waiting_messages_end_in_a_count() {
        let mut state = waiting();
        for message in ["one", "two", "three", "four", "five"] {
            for character in message.chars() {
                state.take_key(KeyEvent::from(KeyCode::Char(character)));
            }
            state.take_key(KeyEvent::from(KeyCode::Enter));
        }

        let drawn_text = text(&drawn(&mut state, 100, 38, "00:01.000"));

        assert!(drawn_text.contains("↳  two "), "{drawn_text}");
        assert!(drawn_text.contains("↳  and 3 more"), "{drawn_text}");
        assert!(!drawn_text.contains("↳  three"), "{drawn_text}");
        assert!(drawn_text.contains("Add another message"), "{drawn_text}");
        let buffer = drawn(&mut state, 100, 38, "00:01.000");
        assert_eq!(
            colour_at(&buffer, 3, 37).0,
            DARK.faint,
            "hints are quiet with nothing to decide"
        );
    }

    #[test]
    fn a_long_message_is_cut_and_its_wait_ends_at_the_right_margin() {
        let mut state = waiting();
        for character in
            "check every date format the module accepts, including the odd ones".chars()
        {
            state.take_key(KeyEvent::from(KeyCode::Char(character)));
        }
        state.take_key(KeyEvent::from(KeyCode::Enter));

        let drawn_text = text(&drawn(&mut state, 80, 24, "00:01.000"));

        let row = drawn_text
            .lines()
            .find(|row| row.contains('↳'))
            .expect("the message has a row");
        assert_eq!(
            row,
            "   ↳  check every date format the…  waiting · Halter reads it after this step"
        );
    }

    #[test]
    fn waiting_messages_give_way_in_the_smallest_window() {
        let mut state = waiting();
        for message in ["one", "two", "three"] {
            for character in message.chars() {
                state.take_key(KeyEvent::from(KeyCode::Char(character)));
            }
            state.take_key(KeyEvent::from(KeyCode::Enter));
        }
        // A draft of several lines takes the writing area's whole third of the window.
        state.take_paste("a\nb\nc\nd");

        let drawn_text = text(&drawn(&mut state, 60, 12, "00:01.000"));

        assert_eq!(drawn_text.matches('↳').count(), 1, "{drawn_text}");
    }

    #[test]
    fn a_run_scrolled_up_a_page_shows_earlier_steps_and_how_to_get_back() {
        let folder = Folder::new("scrolled");
        let mut state = finished_run(&folder);
        drawn(&mut state, 100, 38, "00:50.000");

        state.take_key(KeyEvent::from(KeyCode::PageUp));

        assert!(state.scrolled_to.is_some());
        assert_fixture("run-scrolled", &drawn(&mut state, 100, 38, "00:50.000"));
    }

    /// The run up to the second test, with that test passed and the prompt ended.
    fn finished_run(folder: &Folder) -> State {
        let mut state = run_up_to_the_second_test(folder);
        for event in [
            call_finished(
                13,
                "00:06.700",
                "call-3",
                "completed",
                "exit code 0\n......",
                Some(0),
                Some(700),
            ),
            turn_started(14, "00:06.710"),
            reply(
                15,
                "00:09.000",
                "Fixed. valid now checks the day against the real length of the month, leap \
                 years included. All 6 tests pass.",
                3000,
            ),
            prompt_ended(16, "00:42.000"),
        ] {
            state.take_event(event);
        }
        state
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn at_ms(ms: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH + jiff::SignedDuration::from_millis(ms)
    }

    #[test]
    fn a_drag_selects_text_highlights_it_and_copies_it_on_release() {
        let mut state = finished();
        let screen = text(&drawn(&mut state, 80, 30, "00:50.000"));
        let reply = screen
            .lines()
            .position(|line| line.contains("The check let"))
            .unwrap_or_else(|| panic!("{screen}"));
        let row = u16::try_from(reply).unwrap();
        let left = MouseButton::Left;

        // From the reply's first word, over the mark, to the end of the next row.
        state.take_mouse(mouse(MouseEventKind::Down(left), 6, row), at_ms(0));
        state.take_mouse(mouse(MouseEventKind::Drag(left), 40, row + 1), at_ms(10));
        assert_eq!(state.screen_action, None);
        let buffer = drawn(&mut state, 80, 30, "00:50.000");
        assert!(buffer[(6, row)].modifier.contains(Modifier::REVERSED));
        assert!(buffer[(79, row)].modifier.contains(Modifier::REVERSED));
        assert!(!buffer[(41, row + 1)].modifier.contains(Modifier::REVERSED));
        state.take_mouse(mouse(MouseEventKind::Up(left), 40, row + 1), at_ms(20));

        let Some(ScreenAction::Copy(copied)) = state.screen_action.take() else {
            panic!("nothing was copied");
        };
        let lines: Vec<&str> = screen.lines().collect();
        assert_eq!(
            copied,
            format!(
                "{}\n{}",
                lines[reply]
                    .chars()
                    .skip(6)
                    .collect::<String>()
                    .trim_end_matches([' ', '⧉']),
                lines[reply + 1]
                    .chars()
                    .skip(6)
                    .take(35)
                    .collect::<String>()
                    .trim_end()
            )
        );
        assert!(!copied.contains('●') && !copied.contains('│'), "{copied}");
        assert_eq!(
            state.note.as_deref(),
            Some("sent the selection to the clipboard")
        );

        // The highlight stays until the next key.
        assert!(state.selection.is_some());
        state.take_key(KeyEvent::from(KeyCode::Char('x')));
        assert_eq!(state.selection, None);
    }

    #[test]
    fn a_click_that_does_not_move_selects_nothing() {
        let mut state = finished();
        drawn(&mut state, 80, 30, "00:50.000");
        let left = MouseButton::Left;

        state.take_mouse(mouse(MouseEventKind::Down(left), 10, 5), at_ms(0));
        state.take_mouse(mouse(MouseEventKind::Up(left), 10, 5), at_ms(10));

        assert_eq!(state.selection, None);
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn two_quick_presses_copy_a_word_and_three_the_row() {
        let mut state = finished();
        let screen = text(&drawn(&mut state, 80, 30, "00:50.000"));
        let row = u16::try_from(
            screen
                .lines()
                .position(|line| line.contains("The check let"))
                .unwrap(),
        )
        .unwrap();
        let down = |state: &mut State, ms| {
            state.take_mouse(
                mouse(MouseEventKind::Down(MouseButton::Left), 11, row),
                at_ms(ms),
            );
            state.take_mouse(
                mouse(MouseEventKind::Up(MouseButton::Left), 11, row),
                at_ms(ms),
            );
        };

        down(&mut state, 0);
        down(&mut state, 300);
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Copy("check".to_owned()))
        );
        down(&mut state, 600);
        let Some(ScreenAction::Copy(row_text)) = state.screen_action.take() else {
            panic!("the row was not copied");
        };
        assert!(row_text.starts_with("The check let day 30"), "{row_text}");

        // A press that comes too late starts again.
        down(&mut state, 1200);
        down(&mut state, 1800);
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn moving_the_pointer_keeps_a_selection_and_a_new_layout_drops_it() {
        let mut state = finished();
        let screen = text(&drawn(&mut state, 80, 30, "00:50.000"));
        let row = u16::try_from(
            screen
                .lines()
                .position(|line| line.contains("The check let"))
                .unwrap(),
        )
        .unwrap();
        let left = MouseButton::Left;
        state.take_mouse(mouse(MouseEventKind::Down(left), 6, row), at_ms(0));
        state.take_mouse(mouse(MouseEventKind::Drag(left), 20, row), at_ms(10));
        state.take_mouse(mouse(MouseEventKind::Up(left), 20, row), at_ms(20));
        assert!(state.screen_action.take().is_some());

        state.take_mouse(mouse(MouseEventKind::Moved, 30, 8), at_ms(30));
        drawn(&mut state, 80, 30, "00:50.000");
        assert!(state.selection.is_some());

        // A wider window moves every row's text, so the highlight would sit on other text.
        drawn(&mut state, 90, 30, "00:50.000");
        assert_eq!(state.selection, None);
    }

    #[test]
    fn with_plain_marks_a_selection_copies_the_text_as_written() {
        let mut state = State::new();
        state.glyphs = Glyphs::Plain;
        state.take_event(prompt_started(1, "00:00.000", "go"));
        state.take_event(reply(3, "00:02.000", "valid → checks the day", 0));
        let screen = text(&drawn(&mut state, 80, 30, "00:05.000"));
        let row = u16::try_from(
            screen
                .lines()
                .position(|line| line.contains("checks the day"))
                .unwrap_or_else(|| panic!("{screen}")),
        )
        .unwrap();

        state.take_mouse(
            mouse(MouseEventKind::Down(MouseButton::Left), 0, row),
            at_ms(0),
        );
        state.take_mouse(
            mouse(MouseEventKind::Drag(MouseButton::Left), 79, row),
            at_ms(10),
        );
        state.take_mouse(
            mouse(MouseEventKind::Up(MouseButton::Left), 79, row),
            at_ms(20),
        );

        assert_eq!(
            state.screen_action,
            Some(ScreenAction::Copy("valid → checks the day".to_owned()))
        );
    }

    #[test]
    fn the_wheel_drops_a_selection() {
        let mut state = finished();
        drawn(&mut state, 80, 30, "00:50.000");
        let left = MouseButton::Left;
        state.take_mouse(mouse(MouseEventKind::Down(left), 6, 5), at_ms(0));
        state.take_mouse(mouse(MouseEventKind::Drag(left), 20, 6), at_ms(10));

        state.take_mouse(mouse(MouseEventKind::ScrollUp, 6, 5), at_ms(20));

        assert_eq!(state.selection, None);
        state.take_mouse(mouse(MouseEventKind::Up(left), 20, 6), at_ms(30));
        assert_eq!(state.screen_action, None);
    }

    #[test]
    fn the_icon_beside_a_prompt_a_reply_or_a_command_copies_it_in_any_view() {
        let folder = Folder::new("icons");
        let mut state = finished_run(&folder);
        for view_keys in [0, 2] {
            for _ in 0..view_keys {
                state.take_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
            }
            let screen = text(&drawn(&mut state, 100, 46, "00:50.000"));
            for (words, copied, what) in [
                ("fix the failing", "fix the failing date test", "the prompt"),
                (
                    "run the tests first",
                    "I'll run the tests first to see what fails.",
                    "the reply",
                ),
                (
                    "pytest",
                    "python3 -m pytest tests/test_dates.py",
                    "the command",
                ),
            ] {
                let (column, row) = icon_beside(&screen, words, true);
                state.take_mouse(left_click_at(column - 1, row), Timestamp::UNIX_EPOCH);
                assert_eq!(
                    state.screen_action.take(),
                    Some(ScreenAction::Copy(copied.to_owned())),
                    "{screen}"
                );
                assert_eq!(
                    state.note.as_deref(),
                    Some(format!("sent {what} to the clipboard").as_str())
                );
                // A click on the words themselves copies nothing.
                state.take_mouse(left_click_at(8, row), Timestamp::UNIX_EPOCH);
                assert_eq!(state.screen_action, None);
            }
        }
    }

    #[test]
    fn a_finished_run_shows_each_command_its_result_and_the_edit_with_line_numbers() {
        let folder = Folder::new("done");
        let mut state = finished_run(&folder);
        assert!(!state.counting());
        assert_fixture("run-done", &drawn(&mut state, 100, 46, "00:50.000"));
    }

    fn control(letter: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL)
    }

    #[test]
    fn the_outline_shows_each_step_on_one_line_with_its_result_at_the_right() {
        let folder = Folder::new("outline");
        let mut state = finished_run(&folder);
        state.take_key(control('o'));
        state.take_key(control('o'));
        assert_eq!(state.view, View::Outline);

        let buffer = drawn(&mut state, 100, 38, "00:50.000");

        assert_fixture("run-outline", &buffer);
        let drawn_text = text(&buffer);
        assert!(
            drawn_text.contains("view: outline · ⌃O shows more · fn↑ fn↓ scroll"),
            "{drawn_text}"
        );
    }

    #[test]
    fn a_window_under_24_rows_drops_the_empty_rows() {
        let folder = Folder::new("compact");
        let mut state = finished_run(&folder);

        assert_fixture("run-compact", &drawn(&mut state, 100, 22, "00:50.000"));
    }

    #[test]
    fn the_full_view_says_so_and_how_to_fold() {
        let folder = Folder::new("full");
        let mut state = finished_run(&folder);
        state.take_key(control('o'));

        let drawn_text = text(&drawn(&mut state, 100, 38, "00:50.000"));

        assert!(
            drawn_text.contains("view: full · ⌃O folds · fn↑ fn↓ scroll"),
            "{drawn_text}"
        );
    }

    #[test]
    fn a_failed_build_folds_to_its_last_lines_beside_a_notice_and_a_call_that_never_ran() {
        let mut output = "exit code 101\n".to_owned();
        for number in 1..=148 {
            writeln!(output, "   Compiling crate-{number} v0.1.0").expect("a string takes text");
        }
        output.push_str(
            "error[E0308]: mismatched types\n  --> src/lib.rs:88:12\n   |\n88 |     Some(days)\n   \
             |     ^^^^^^^^^^ expected `u8`, found `Option<u8>`\n   |\n   = note: expected type \
             `u8`\n              found enum `Option<u8>`\n\nerror: could not compile `dates` \
             (lib) due to 1 previous error",
        );
        let mut state = State::new();
        for event in [
            session_started(),
            prompt_started(1, "00:00.000", "build the release and run the whole suite"),
            turn_started(2, "00:00.010"),
            reply_with_calls(
                3,
                "00:01.000",
                "",
                &[(
                    "call-1",
                    "shell",
                    json!({"command": "cargo build --release"}),
                )],
            ),
            command_started(4, "00:01.010", "call-1", "cargo build --release"),
            call_finished(
                5,
                "00:42.210",
                "call-1",
                "completed",
                &output,
                Some(101),
                Some(41_200),
            ),
            turn_started(6, "00:42.220"),
            line(
                7,
                "00:43.000",
                "model_call_failed",
                json!({
                    "turn": 2, "attempt": 1,
                    "failure": {"kind": "rate_limited", "retry_after_ms": null},
                    "retry_in_ms": 4000, "usage": null, "cost_usd": null
                }),
            ),
            reply_with_calls(
                8,
                "00:49.000",
                "The build stops on a type mismatch at src/lib.rs line 88.",
                &[("call-2", "read_file", json!({"path": "src/lib.rs"}))],
            ),
            call_finished(
                9,
                "00:49.001",
                "call-2",
                "rejected",
                "there is no tool called read_file; the tools are shell and edit",
                None,
                None,
            ),
        ] {
            state.take_event(event);
        }
        assert_fixture("run-failure", &drawn(&mut state, 100, 38, "00:50.000"));
    }

    #[test]
    fn the_project_row_says_what_became_of_agents_md_and_counts_the_notes() {
        assert_eq!(instructions_note(None), "");
        let read = |bytes_cut| ProjectInstructions::Read {
            text: "Run the tests.".to_owned(),
            sha256: "0".repeat(64),
            bytes_cut,
        };
        assert_eq!(instructions_note(Some(&read(0))), "AGENTS.md read");
        assert_eq!(instructions_note(Some(&read(9))), "AGENTS.md read, end cut");
        let refused = ProjectInstructions::NotUsed {
            reason: "it is a link".to_owned(),
        };
        assert_eq!(
            instructions_note(Some(&refused)),
            "AGENTS.md not used: it is a link"
        );
        assert_eq!(project_note(Some(&read(0)), 0), "AGENTS.md read");
        assert_eq!(project_note(Some(&read(0)), 1), "AGENTS.md read · 1 note");
        assert_eq!(project_note(None, 12), "12 notes");
    }

    #[test]
    fn a_notice_mark_is_amber_and_a_command_mark_teal() {
        let mut state = State::new();
        for event in [
            session_started(),
            prompt_started(1, "00:00.000", "fix the failing date test"),
            command_started(2, "00:01.000", "call-1", "true"),
            line(
                3,
                "00:02.000",
                "model_call_stopped",
                json!({"turn": 1, "attempt": 1, "usage": null, "cost_usd": null}),
            ),
        ] {
            state.take_event(event);
        }
        let buffer = drawn(&mut state, 100, 38, "00:03.000");
        let rows: Vec<String> = text(&buffer).lines().map(str::to_owned).collect();
        let row_of = |mark: &str| {
            let index = rows
                .iter()
                .position(|row| row.starts_with(&format!("   {mark}  ")))
                .expect("the mark is drawn");
            u16::try_from(index).expect("the screen is small")
        };
        assert_eq!(colour_at(&buffer, 3, row_of("$")).0, DARK.teal);
        assert_eq!(colour_at(&buffer, 3, row_of("!")).0, DARK.amber);
    }

    fn typed(state: &mut State, text: &str) {
        for character in text.chars() {
            state.take_key(KeyEvent::from(KeyCode::Char(character)));
        }
    }

    #[test]
    fn a_slash_lists_the_commands_above_a_grey_bar() {
        let mut state = finished();
        typed(&mut state, "/");

        let buffer = drawn(&mut state, 100, 38, "00:50.000");

        assert_fixture("command-list", &buffer);
        let writing_row = (0..38)
            .rev()
            .find(|row| buffer[(3, *row)].symbol() == marks::BAR)
            .expect("the writing area has its bar");
        assert_eq!(colour_at(&buffer, 3, writing_row).0, DARK.faint);
    }

    #[test]
    fn the_list_after_a_command_shows_its_choices_with_the_chosen_one_filled() {
        let mut state = finished();
        typed(&mut state, "/view ");
        state.take_key(KeyEvent::from(KeyCode::Down));

        let buffer = drawn(&mut state, 100, 38, "00:50.000");
        let screen = text(&buffer);

        let row = screen
            .lines()
            .position(|line| line.trim_start().starts_with("folded"))
            .expect("the view's choices are listed");
        assert_eq!(
            colour_at(&buffer, 10, u16::try_from(row).unwrap()).1,
            DARK.chosen_fill
        );
        assert!(
            screen.contains("↑ ↓ choose · return run · esc close"),
            "{screen}"
        );
    }

    #[test]
    fn a_wrong_command_shows_why_in_the_status_line() {
        let mut state = finished();
        typed(&mut state, "/nope");
        state.take_key(KeyEvent::from(KeyCode::Enter));

        let screen = text(&drawn(&mut state, 100, 38, "00:50.000"));

        assert!(
            screen
                .lines()
                .last()
                .unwrap_or_default()
                .starts_with("   /nope is not a command · a space first sends it as words"),
            "{screen}"
        );
    }

    #[test]
    fn the_key_list_takes_the_place_of_the_conversation() {
        let mut state = finished();
        typed(&mut state, "?");

        assert_fixture("key-list", &drawn(&mut state, 100, 38, "00:50.000"));
    }

    #[test]
    fn the_light_theme_draws_the_same_screen_in_its_own_colours() {
        let mut state = finished();
        state.theme = ThemeName::Light;

        let buffer = drawn(&mut state, 100, 38, "00:50.000");

        assert_eq!(buffer[(0, 0)].bg, LIGHT.background);
        assert_eq!(
            text(&buffer),
            text(&drawn(&mut finished(), 100, 38, "00:50.000"))
        );
        let colours: std::collections::HashSet<_> = buffer
            .content()
            .iter()
            .flat_map(|cell| [cell.fg, cell.bg])
            .collect();
        assert!(
            !colours.contains(&DARK.background),
            "nothing is left in the dark colours"
        );
        assert!(colours.contains(&LIGHT.band_fill) && colours.contains(&LIGHT.teal));
    }

    #[test]
    fn with_no_colour_the_screen_keeps_its_words_and_marks_and_drops_every_colour() {
        let mut state = finished();
        state.colour_support = ColourSupport::None;

        let buffer = drawn(&mut state, 100, 38, "00:50.000");

        assert_eq!(
            text(&buffer),
            text(&drawn(&mut finished(), 100, 38, "00:50.000"))
        );
        assert!(
            buffer
                .content()
                .iter()
                .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset),
            "a cell kept a colour"
        );
    }

    #[test]
    fn the_cursor_shows_in_every_theme_and_with_no_colour() {
        for (theme, support) in [
            (ThemeName::Dark, ColourSupport::Full),
            (ThemeName::Terminal, ColourSupport::Full),
            (ThemeName::Dark, ColourSupport::None),
        ] {
            for words in ["", "fix the dates"] {
                let mut state = State::new();
                state.theme = theme;
                state.colour_support = support;
                typed(&mut state, words);
                let colours = state.colours();

                let buffer = drawn(&mut state, 100, 38, "00:00.000");

                let cursor = buffer.content().iter().find(|cell| {
                    cell.modifier.contains(Modifier::REVERSED)
                        || (cell.bg == colours.text && cell.bg != colours.background)
                });
                assert!(
                    cursor.is_some(),
                    "no cursor for {theme:?} on {support:?} with {words:?} typed"
                );
            }
        }
    }

    #[test]
    fn a_plain_locale_draws_the_same_screen_in_ascii() {
        let mut state = finished();
        state.glyphs = Glyphs::Plain;

        let plain = text(&drawn(&mut state, 100, 38, "00:50.000"));

        assert!(plain.is_ascii(), "{plain}");
        let unicode = text(&drawn(&mut finished(), 100, 38, "00:50.000"));
        assert!(unicode.contains(marks::REPLY) && unicode.contains(marks::RAIL));
        assert_eq!(plain.lines().count(), unicode.lines().count());
        for (plain_line, unicode_line) in plain.lines().zip(unicode.lines()) {
            assert_eq!(
                plain_line.len(),
                unicode_line.chars().count(),
                "{plain_line:?} from {unicode_line:?}"
            );
        }
    }

    #[test]
    fn the_terminal_theme_uses_only_the_terminals_own_colours() {
        let mut state = finished();
        state.theme = ThemeName::Terminal;

        let buffer = drawn(&mut state, 100, 38, "00:50.000");

        assert!(
            buffer
                .content()
                .iter()
                .all(|cell| !matches!(cell.fg, Color::Rgb(..)) && cell.bg == Color::Reset),
            "a cell used a colour of its own or a fill"
        );
        assert!(buffer.content().iter().any(|cell| cell.fg == Color::Cyan));
    }

    #[test]
    fn slash_status_shows_every_call_in_place_of_the_conversation() {
        let mut state = finished();
        state.take_event(prompt_started(5, "01:00.000", "and the leap years?"));
        state.take_event(turn_started(6, "01:00.010"));
        state.take_event(reply(7, "01:03.000", "They pass too.", 3100));
        state.take_event(prompt_ended(8, "01:04.000"));
        state.take_event(store_known());
        typed(&mut state, "/status");
        state.take_key(KeyEvent::from(KeyCode::Enter));

        assert_fixture("status-page", &drawn(&mut state, 100, 30, "01:10.000"));
    }

    /// The notes page of the made-up notes, opened with /notes.
    fn on_the_notes_page() -> State {
        let mut state = finished();
        typed(&mut state, "/notes");
        state.take_key(KeyEvent::from(KeyCode::Enter));
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Notes(NotesAsk::Show))
        );
        state.show_notes(made_up_notes());
        state
    }

    #[test]
    fn the_notes_page_shows_what_waits_and_what_is_kept() {
        let mut state = on_the_notes_page();
        assert_fixture("notes", &drawn(&mut state, 100, 24, "00:50.000"));
        for _ in 0..3 {
            state.take_key(KeyEvent::from(KeyCode::Down));
        }
        assert_fixture("notes-60", &drawn(&mut state, 60, 18, "00:50.000"));
        for _ in 0..3 {
            state.take_key(KeyEvent::from(KeyCode::Up));
        }
        let back = text(&drawn(&mut state, 60, 18, "00:50.000"));
        assert!(back.contains("Notes on this project"), "{back}");
        state.show_notes(Vec::new());
        assert_fixture("notes-none", &drawn(&mut state, 60, 14, "00:50.000"));
    }

    #[test]
    fn the_first_note_brings_the_title_back_however_narrow_the_window_is() {
        for (width, height) in [(80, 18), (45, 22), (SMALLEST.0, 22)] {
            let mut state = on_the_notes_page();
            for _ in 0..3 {
                state.take_key(KeyEvent::from(KeyCode::Down));
            }
            let end = text(&drawn(&mut state, width, height, "00:50.000"));
            assert!(!end.contains("Notes on this project"), "{end}");
            for _ in 0..3 {
                state.take_key(KeyEvent::from(KeyCode::Up));
            }
            let start = text(&drawn(&mut state, width, height, "00:50.000"));
            assert!(start.contains("Notes on this project"), "{start}");
        }
    }

    #[test]
    fn a_note_too_long_for_the_window_is_kept_only_in_a_bigger_one() {
        let mut state = on_the_notes_page();
        let y = KeyEvent::from(KeyCode::Char('y'));
        let screen = text(&drawn(&mut state, SMALLEST.0, SMALLEST.1, "00:50.000"));
        assert!(screen.contains("Tests need"), "{screen}");
        state.take_key(y);
        assert_eq!(state.screen_action, None);
        let screen = text(&drawn(&mut state, SMALLEST.0, SMALLEST.1, "00:50.000"));
        assert!(screen.contains("Make the window bigger"), "{screen}");

        drawn(&mut state, 60, 18, "00:50.000");
        state.take_key(y);

        let first = made_up_notes().swap_remove(0).note;
        assert_eq!(
            state.screen_action,
            Some(ScreenAction::Notes(NotesAsk::Answer(
                first,
                NoteAnswer::Keep
            )))
        );
        assert_eq!(state.note, None);
    }

    #[test]
    fn a_short_window_scrolls_the_status_page() {
        let mut state = finished();
        typed(&mut state, "/status");
        state.take_key(KeyEvent::from(KeyCode::Enter));
        let top = text(&drawn(&mut state, 80, 14, "00:50.000"));
        assert!(top.contains("Session 6b7c8d90"), "{top}");
        assert!(top.contains("esc closes · ↑ ↓ fn↑ fn↓ scroll"), "{top}");

        for _ in 0..5 {
            state.take_key(KeyEvent::from(KeyCode::PageDown));
        }

        let end = text(&drawn(&mut state, 80, 14, "00:50.000"));
        assert!(!end.contains("Session 6b7c8d90"), "{end}");
        let rows: Vec<&str> = end.lines().collect();
        // The page's last line sits above an empty row and the status line.
        assert!(rows[9].contains("halter meter 0193f2a1"), "{end}");
        assert!(rows[11].contains("click ⧉ or ⌃Y to copy it"), "{end}");
        assert_eq!(rows[12].trim(), "", "{end}");

        // A click on the command, where the scrolled page drew it, copies it.
        state.take_mouse(left_click(9), Timestamp::UNIX_EPOCH);
        assert_eq!(
            state.screen_action,
            Some(ScreenAction::Copy(
                "halter meter 0193f2a1-6c1e-7b3a-9d2f-4e5a6b7c8d90".to_owned()
            ))
        );
    }

    fn left_click(row: u16) -> MouseEvent {
        left_click_at(20, row)
    }

    fn left_click_at(column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    /// The row and column of the copy icon on the first row of `screen` that holds `words`
    /// before an icon, counting columns in characters as the screen's cells are.
    fn icon_beside(screen: &str, words: &str, last: bool) -> (u16, u16) {
        let (row, line) = screen
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(words) && line.contains('⧉'))
            .unwrap_or_else(|| panic!("no icon beside {words}:\n{screen}"));
        let icons: Vec<usize> = line
            .chars()
            .enumerate()
            .filter(|(_, character)| *character == '⧉')
            .map(|(column, _)| column)
            .collect();
        let column = if last {
            icons[icons.len() - 1]
        } else {
            icons[0]
        };
        (u16::try_from(column).unwrap(), u16::try_from(row).unwrap())
    }

    #[test]
    fn a_line_is_shown_only_on_the_rows_of_its_area() {
        let area = Rect::new(0, 2, 80, 5);

        assert_eq!(shown_row(area, 10, 9), None);
        assert_eq!(shown_row(area, 10, 10), Some(2));
        assert_eq!(shown_row(area, 10, 14), Some(6));
        assert_eq!(shown_row(area, 10, 15), None);
    }

    #[test]
    fn a_copied_code_block_keeps_its_tabs_and_without_the_mouse_shows_no_icon() {
        let mut state = State::new();
        state.take_event(prompt_started(1, "00:00.000", "show me"));
        state.take_event(reply(
            3,
            "00:02.000",
            "```make\nall:\n\tcargo build\n```",
            0,
        ));
        let screen = text(&drawn(&mut state, 80, 30, "00:05.000"));
        // The reply's first row is the block's label, so it has the reply's icon at the right
        // and the block's inside the panel.
        let (column, row) = icon_beside(&screen, "make", false);

        state.take_mouse(left_click_at(column, row), Timestamp::UNIX_EPOCH);
        assert_eq!(
            state.screen_action,
            Some(ScreenAction::Copy("all:\n\tcargo build".to_owned()))
        );

        state.clicks = false;
        let screen = text(&drawn(&mut state, 80, 30, "00:05.000"));
        assert!(!screen.contains('⧉'), "{screen}");
    }

    #[test]
    fn a_click_on_a_code_blocks_icon_copies_its_code_wherever_it_scrolled() {
        let mut state = State::new();
        state.take_event(prompt_started(1, "00:00.000", "show me"));
        state.take_event(reply(
            3,
            "00:02.000",
            "Here:\n```sh\ncargo test\n```\nThat runs them.",
            0,
        ));
        let screen = text(&drawn(&mut state, 80, 30, "00:05.000"));
        let (column, label) = icon_beside(&screen, "sh ", false);

        state.take_mouse(left_click_at(column, label + 1), Timestamp::UNIX_EPOCH);
        assert_eq!(state.screen_action, None);
        state.take_mouse(left_click_at(column - 3, label), Timestamp::UNIX_EPOCH);
        assert_eq!(state.screen_action, None);
        state.take_mouse(left_click_at(column + 1, label), Timestamp::UNIX_EPOCH);
        assert_eq!(
            state.screen_action,
            Some(ScreenAction::Copy("cargo test".to_owned()))
        );
        assert_eq!(
            state.note.as_deref(),
            Some("sent the code block to the clipboard")
        );
    }

    #[test]
    fn a_chosen_spacing_wins_over_the_windows_size() {
        let writing_rows = |state: &mut State| {
            let buffer = drawn(state, 100, 38, "00:50.000");
            fills(&buffer)
                .lines()
                .filter(|row| row.contains('w'))
                .count()
        };
        let mut state = finished();
        assert_eq!(writing_rows(&mut state), 3);

        state.spacing = Some(Spacing::Compact);

        assert_eq!(writing_rows(&mut state), 1);
    }

    #[test]
    fn a_short_window_scrolls_the_key_list_to_its_end() {
        let mut state = finished();
        typed(&mut state, "?");
        let top = text(&drawn(&mut state, 80, 24, "00:50.000"));
        assert!(!top.contains("/quit"), "{top}");
        assert!(top.contains("esc closes · ↑ ↓ fn↑ fn↓ scroll"), "{top}");

        for _ in 0..5 {
            state.take_key(KeyEvent::from(KeyCode::PageDown));
        }

        assert_fixture("key-list-short", &drawn(&mut state, 80, 24, "00:50.000"));
    }

    #[test]
    fn a_list_with_too_little_room_shows_the_rows_around_the_chosen_one() {
        let mut state = finished();
        state.spacing = Some(Spacing::Roomy);
        typed(&mut state, "/");
        state.take_key(KeyEvent::from(KeyCode::Down));

        assert_fixture(
            "command-list-short",
            &drawn(&mut state, 60, 17, "00:50.000"),
        );
    }

    #[test]
    fn a_compact_screen_lists_the_commands_with_no_empty_rows() {
        let mut state = finished();
        typed(&mut state, "/");

        assert_fixture(
            "command-list-compact",
            &drawn(&mut state, 100, 20, "00:50.000"),
        );
    }

    #[test]
    fn a_reply_shows_its_headings_lists_and_code_formatted() {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(
            1,
            "00:00.000",
            "show me a depth-first search",
        ));
        state.take_event(turn_started(2, "00:00.010"));
        state.take_event(reply(
            3,
            "00:04.000",
            "## Iterative, with a stack\n\nIt avoids the recursion limit. `graph` maps each \
             node to its neighbours.\n\n```python\ndef dfs(graph, start):\n    seen = set()\n    \
             stack = [start]\n```\n\n- **Mark on push** to keep the stack small.\n- Push the \
             neighbours reversed for the same order.",
            3000,
        ));
        state.take_event(prompt_ended(4, "00:42.000"));

        let buffer = drawn(&mut state, 100, 38, "00:50.000");

        assert_fixture("reply-formatted", &buffer);
    }

    /// A running prompt whose shell call `command` the gate stopped.
    fn questioned(command: &str) -> State {
        let findings = json!([
            {"finding": "listed", "effect": "infrastructure_teardown", "words": ["terraform", "destroy"]},
            {"finding": "grant", "name": "CLOUD_TOKEN"}
        ]);
        let script = json!({"path": "deploy.sh", "size": 412, "sha256": "9".repeat(64), "changed_in_session": true});
        asked_for(command, &findings, &json!([script]))
    }

    /// A session waiting on the gate's question about `command`, with these `findings` and
    /// `script_files`.
    fn asked_for(
        command: &str,
        findings: &serde_json::Value,
        script_files: &serde_json::Value,
    ) -> State {
        let mut state = waiting();
        state.take_event(reply_with_calls(
            3,
            "00:01.000",
            "",
            &[("call_7", "shell", json!({ "command": command }))],
        ));
        state.take_event(line(
            4,
            "00:02.000",
            "approval_requested",
            json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {
                    "kind": "command",
                    "findings": findings,
                    "script_files": script_files
                }
            }),
        ));
        state
    }

    #[test]
    fn keys_that_wrap_never_push_the_last_line_about_the_command_out_of_sight() {
        let file = halter_core::approval::ScriptFile {
            path: "deploy.sh".to_owned(),
            size: 412,
            sha256: "9".repeat(64),
            changed_in_session: true,
        };
        let question = GateQuestion {
            call_id: "call_7".to_owned(),
            asking: Asking::Command,
            command: "bash deploy.sh".to_owned(),
            finding: "It matches an ask rule.".to_owned(),
            reach: "No sandbox holds it.".to_owned(),
            script_files: vec![
                "It runs deploy.sh (412 bytes).".to_owned(),
                "It runs project code that Halter can't show.".to_owned(),
            ],
            files: vec![file],
            command_top: 0,
            shown_at: None,
            seen_all: false,
        };
        let last = "It runs project code that Halter can't show.";
        for room in 4..12 {
            let view = question_lines(&question, 45, room);
            let text = view.lines.join("\n");
            assert!(view.lines.len() <= room, "{room}: {text}");
            if view.shows_the_end {
                assert!(text.contains(last), "room {room}:\n{text}");
                assert!(text.contains("y run it once"), "room {room}:\n{text}");
            }
            assert!(
                view.lines.join(" ").contains(DONT_RUN_KEY),
                "room {room}:\n{text}"
            );
        }
    }

    #[test]
    fn a_gate_question_takes_the_writing_area_with_a_red_bar() {
        let mut state = questioned("terraform destroy -auto-approve");

        let buffer = drawn(&mut state, 100, 38, "00:03.000");

        assert_fixture("gate-question", &buffer);
        let screen = text(&buffer);
        assert!(screen.contains(STOPPED), "{screen}");
        assert!(
            screen.contains("  terraform destroy -auto-approve"),
            "{screen}"
        );
        assert!(screen.contains("CLOUD_TOKEN"), "{screen}");
        assert!(
            screen.contains("deploy.sh (412 bytes, changed in this session)"),
            "{screen}"
        );
        assert!(
            screen.contains(&format!("{ANSWER_KEYS} · {READ_KEY}")),
            "{screen}"
        );
        let first = writing_rows(&buffer)[0];
        let rows: Vec<u16> = (0..38)
            .filter(|y| colour_at(&buffer, 3, *y) == (DARK.red, DARK.writing_fill))
            .collect();
        assert!(
            rows.contains(&first),
            "the bar rows {rows:?} miss row {first}"
        );
    }

    #[test]
    fn a_host_question_lists_the_hosts_with_a_green_bar() {
        let mut state = waiting();
        state.take_event(reply_with_calls(
            3,
            "00:01.000",
            "",
            &[(
                "call_7",
                "shell",
                json!({ "command": "pip install requests" }),
            )],
        ));
        state.take_event(line(
            4,
            "00:01.500",
            "tool_call_started",
            json!({"call_id": "call_7", "name": "shell", "input": {"command": "pip install requests"}}),
        ));
        state.take_event(line(
            5,
            "00:02.000",
            "approval_requested",
            json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {"kind": "hosts", "hosts": ["pypi.org", "files.pythonhosted.org"]}
            }),
        ));

        let buffer = drawn(&mut state, 100, 38, "00:03.000");

        let screen = text(&buffer);
        assert!(screen.contains(HOSTS_REFUSED), "{screen}");
        assert!(screen.contains("  pypi.org"), "{screen}");
        assert!(screen.contains("  files.pythonhosted.org"), "{screen}");
        assert!(
            screen.contains("allowed_hosts = [\"pypi.org\", \"files.pythonhosted.org\"]"),
            "{screen}"
        );
        assert!(screen.contains(HOST_KEYS), "{screen}");
        assert!(!screen.contains(STOPPED), "{screen}");
        let first = writing_rows(&buffer)[0];
        assert_eq!(
            colour_at(&buffer, 3, first),
            (DARK.green, DARK.writing_fill)
        );
        let asked_row = screen
            .lines()
            .position(|row| row.contains(HOSTS_REFUSED))
            .unwrap();
        let asked_row = u16::try_from(asked_row).unwrap();
        let start = u16::try_from(TEXT_START).unwrap();
        assert_eq!(colour_at(&buffer, start, asked_row).0, DARK.green);
    }

    #[test]
    fn an_answered_question_gives_the_writing_area_back() {
        let mut state = questioned("terraform destroy -auto-approve");
        state.take_event(line(
            5,
            "00:04.000",
            "approval_decided",
            json!({"call_id": "call_7", "decision": "allowed", "decided_by": "person", "waited_ms": 2000}),
        ));

        let screen = text(&drawn(&mut state, 100, 38, "00:05.000"));

        assert!(!screen.contains(STOPPED), "{screen}");
    }

    /// The steps of a stopped `echo step` command that the screen shows, by number.
    fn steps_shown(screen: &str) -> Vec<u32> {
        screen
            .lines()
            .filter_map(|row| row.split_once("┃    echo step "))
            .map(|(_, number)| number.trim().parse().unwrap())
            .collect()
    }

    #[test]
    fn a_long_command_shows_a_window_of_its_rows_that_down_moves_and_the_keys_stay_in_sight() {
        let steps: Vec<String> = (1..=40).map(|n| format!("echo step {n}")).collect();
        let mut state = questioned(&steps.join("\n"));

        let buffer = drawn(&mut state, 100, 30, "00:03.000");
        // The question takes half the window: its rows and the padding above and below.
        assert_eq!(writing_rows(&buffer).len(), 15);
        let screen = text(&buffer);
        assert_eq!(
            steps_shown(&screen),
            (1..=7).collect::<Vec<_>>(),
            "{screen}"
        );
        for wanted in [
            "Halter stopped this command before it ran (rows 1-7 of 40):",
            "It would tear down",
            "It runs deploy.sh",
            "↓ to the last row to answer y · n don't run it",
        ] {
            assert!(screen.contains(wanted), "{wanted:?} in {screen}");
        }

        for _ in 0..100 {
            state.take_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        let screen = text(&drawn(&mut state, 100, 30, "00:03.000"));
        assert_eq!(
            steps_shown(&screen),
            (34..=40).collect::<Vec<_>>(),
            "{screen}"
        );
        assert!(screen.contains("(rows 34-40 of 40):"), "{screen}");
        assert!(screen.contains(ANSWER_KEYS), "{screen}");

        // The draw kept the top within the command, so one Up moves the window one row back,
        // and the command, once read to its end, can still be run.
        state.take_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        let screen = text(&drawn(&mut state, 100, 30, "00:03.000"));
        assert_eq!(
            steps_shown(&screen),
            (33..=39).collect::<Vec<_>>(),
            "{screen}"
        );
        assert!(screen.contains(ANSWER_KEYS), "{screen}");

        let buffer = drawn(&mut state, 100, 38, "00:03.000");
        assert_eq!(writing_rows(&buffer).len(), 19);
    }

    #[test]
    fn y_runs_a_long_command_only_once_its_last_row_has_been_drawn() {
        let steps: Vec<String> = (1..=40).map(|n| format!("echo step {n}")).collect();
        let mut state = questioned(&steps.join("\n"));
        drawn(&mut state, 100, 30, "00:03.000");
        let y = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE);

        assert_eq!(state.take_key(y), None);
        for _ in 0..33 {
            state.take_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        // Moved to the end but not drawn there yet: still no.
        assert_eq!(state.take_key(y), None);
        drawn(&mut state, 100, 30, "00:03.000");

        assert!(matches!(
            state.take_key(y),
            Some(crate::ui::state::Action::Decide { .. })
        ));
    }

    #[test]
    fn a_short_command_can_be_run_once_it_is_drawn() {
        let mut state = questioned("terraform destroy");
        let y = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(state.take_key(y), None);

        let screen = text(&drawn(&mut state, 100, 38, "00:03.000"));

        assert!(screen.contains(&format!("{STOPPED}\n")), "{screen}");
        assert!(matches!(
            state.take_key(y),
            Some(crate::ui::state::Action::Decide { .. })
        ));
    }

    #[test]
    fn the_question_says_what_stopped_in_bold_red_and_its_keys_faintly() {
        let mut state = questioned("terraform destroy -auto-approve");
        let buffer = drawn(&mut state, 100, 38, "00:03.000");
        let screen = text(&buffer);
        let row_of = |wanted: &str| {
            u16::try_from(screen.lines().position(|row| row.contains(wanted)).unwrap()).unwrap()
        };
        let column = u16::try_from(TEXT_START).unwrap();

        let stopped = &buffer[(column, row_of(STOPPED))];
        assert_eq!((stopped.fg, stopped.bg), (DARK.red, DARK.writing_fill));
        assert!(stopped.modifier.contains(Modifier::BOLD));
        let command = &buffer[(column + 2, row_of("  terraform destroy"))];
        assert_eq!((command.fg, command.bg), (DARK.text, DARK.writing_fill));
        assert!(!command.modifier.contains(Modifier::BOLD));
        let keys = &buffer[(column, row_of(ANSWER_KEYS))];
        assert_eq!((keys.fg, keys.bg), (DARK.faint, DARK.writing_fill));
    }

    #[test]
    fn a_question_too_long_for_a_small_window_is_cut_and_keeps_its_keys() {
        let words: Vec<String> = (0..60).map(|n| format!("word{n}")).collect();
        let mut state = waiting();
        state.take_event(reply_with_calls(
            3,
            "00:01.000",
            "",
            &[("call_7", "shell", json!({ "command": "make deploy" }))],
        ));
        state.take_event(line(
            4,
            "00:02.000",
            "approval_requested",
            json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {
                    "kind": "command",
                    "findings": [{"finding": "ask_rule", "words": words, "from": "/home/dev/.halter/policy.toml"}],
                    "script_files": []
                }
            }),
        ));

        // Too small to show the whole question, only `n` answers.
        for (width, height) in [(SMALLEST.0, SMALLEST.1), (60, 16)] {
            let screen = text(&drawn(&mut state, width, height, "00:03.000"));
            for wanted in ["make the window bigger", "n don't run"] {
                assert!(screen.contains(wanted), "{width}x{height}:\n{screen}");
            }
            assert!(screen.contains("halter"), "{width}x{height}:\n{screen}");
            let y = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE);
            assert_eq!(state.take_key(y), None);
        }
        let screen = text(&drawn(&mut state, 100, 38, "00:03.000"));
        assert!(screen.contains(ANSWER_KEYS), "{screen}");
    }

    #[test]
    fn a_chosen_roomy_spacing_in_a_short_window_still_shows_the_keys() {
        let steps: Vec<String> = (1..=40).map(|n| format!("echo step {n}")).collect();
        let mut state = questioned(&steps.join("\n"));
        state.spacing = Some(Spacing::Roomy);

        let screen = text(&drawn(&mut state, 100, 20, "00:03.000"));

        assert!(
            screen.contains("↓ to the last row to answer y · n don't run it"),
            "{screen}"
        );
        assert!(screen.contains("It runs deploy.sh"), "{screen}");
    }

    #[test]
    fn a_question_that_quotes_a_cut_off_command_can_be_answered_in_a_small_window() {
        // The most the gate quotes: 60 columns, plain, wide or escaped.
        for command in ["x".repeat(60), "字".repeat(30), "\u{1b}".repeat(10)] {
            let finding = json!({
                "finding": "shares_cut_off_grant",
                "names": ["DEPLOY_TOKEN"],
                "started_at": "2026-03-04T14:02:00.000Z",
                "command": format!("{command}…"),
            });
            let findings = json!([{"finding": "grant", "name": "DEPLOY_TOKEN"}, finding]);
            let mut state = asked_for("./status.sh", &findings, &json!([]));
            state.question.as_mut().unwrap().reach = "In the sandbox it can write \
                /home/dev/code/site, /tmp/halter-3f9c2a and /home/dev/.cache/halter/site and \
                reach registry.npmjs.org, api.example.com, uploads.example.com and this \
                machine's own ports."
                .to_owned();

            let screen = text(&drawn(&mut state, 80, 24, "00:30.000"));

            assert!(state.question.as_ref().unwrap().seen_all, "{screen}");
            assert!(screen.contains("y run it once"), "{screen}");
        }
    }

    #[test]
    fn the_first_draw_starts_the_pause_before_keys_answer() {
        let mut state = questioned("terraform destroy");
        drawn(&mut state, 100, 38, "00:30.000");
        drawn(&mut state, 100, 38, "00:31.000");

        let question = state.question.as_ref().unwrap();
        assert_eq!(question.shown_at, Some(at("00:30.000")));
    }

    #[test]
    fn a_compact_window_gives_the_cut_off_bar_its_two_rows_alone() {
        let mut state = questioned("true");
        state.question = None;
        state.cut_off = Some(CutOffPrompt {
            number: 1,
            last_line: at("00:20.000"),
            doing: None,
            question: None,
            open: false,
            shown_at: None,
            stop_armed: false,
        });
        for (spacing, rows) in [(Spacing::Roomy, 4), (Spacing::Compact, 2)] {
            state.spacing = Some(spacing);
            let buffer = drawn(&mut state, 100, 38, "00:30.000");
            let filled = fills(&buffer);
            let bar_rows = filled.lines().filter(|row| row.contains('w')).count();
            assert_eq!(bar_rows, rows, "{spacing:?}");
            assert!(text(&buffer).contains("return carry on"));
        }
    }

    #[test]
    fn the_cut_off_bars_keys_settle_again_after_something_hid_it() {
        let mut state = State::new();
        let recorded = |event| match event {
            halter_core::session::Event::Recorded(line) => line,
            other => unreachable!("only recorded lines are made here, not {other:?}"),
        };
        state.show_earlier(&[
            recorded(session_started()),
            recorded(prompt_started(1, "00:00.000", "build the site")),
        ]);
        let seen_since = |state: &State| state.cut_off.as_ref().and_then(|bar| bar.shown_at);
        state.cut_off.as_mut().unwrap().open = true;
        drawn(&mut state, 100, 38, "00:01.000");
        drawn(&mut state, 100, 38, "00:02.000");
        assert_eq!(seen_since(&state), Some(at("00:01.000")));

        state.page = Some(Page::Keys);
        drawn(&mut state, 100, 38, "00:03.000");
        assert_eq!(seen_since(&state), None);
        state.page = None;
        drawn(&mut state, 100, 38, "00:04.000");
        assert_eq!(seen_since(&state), Some(at("00:04.000")));

        drawn(&mut state, SMALLEST.0 - 1, 38, "00:05.000");
        assert_eq!(seen_since(&state), None);
    }

    /// The text of one of the screen's rows.
    fn row_text(buffer: &Buffer, row: usize) -> String {
        let text = text(buffer);
        text.lines().nth(row).unwrap_or_default().to_owned()
    }

    /// A session that was rewound once.
    fn rewound_record() -> Vec<halter_core::event::Line> {
        include_str!("../../../halter-core/tests/fixtures/rewound_record.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).expect("the fixture's lines are record lines"))
            .collect()
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// The rewind page of `record`, on its first place.
    fn choosing_a_rewind(record: &[halter_core::event::Line]) -> State {
        let mut state = State::new();
        state.show_earlier(record);
        state.take_key(key(KeyCode::Esc));
        state.take_key(key(KeyCode::Esc));
        state
    }

    #[test]
    fn the_rewind_page_lists_the_places_and_then_what_going_back_would_do() {
        let mut state = choosing_a_rewind(&rewound_record());
        assert_fixture("rewind-menu", &drawn(&mut state, 100, 24, "55:00.000"));

        let Entry::Rewound { receipt, .. } = &rewound_record()[19].entry else {
            panic!("line 19 is the rewind");
        };
        let Some(Action::PreviewRewind(to)) = state.take_key(key(KeyCode::Enter)) else {
            panic!("the send key asks what it would do");
        };
        state.take_event(Event::RewindPreview {
            to,
            receipt: receipt.clone(),
        });
        assert_fixture("rewind-preview", &drawn(&mut state, 100, 24, "55:01.000"));
    }

    #[test]
    fn esc_at_rest_says_what_a_second_press_does() {
        let mut state = State::new();
        state.show_earlier(&rewound_record()[..18]);
        state.take_key(key(KeyCode::Esc));
        let buffer = drawn(&mut state, 100, 24, "55:00.000");
        assert!(row_text(&buffer, 23).contains("esc again to rewind"));
    }

    #[test]
    fn a_long_list_of_places_keeps_the_chosen_one_in_sight() {
        let one = rewound_record();
        let mut record = one[..9].to_vec();
        for number in 2..30u32 {
            let mut started = one[1].clone();
            started.seq = record.len() as u64;
            started.parent = Some(started.seq - 1);
            started.entry = Entry::PromptStarted {
                prompt: number,
                text: format!("prompt number {number}"),
            };
            let mut ended = one[8].clone();
            ended.seq = started.seq + 1;
            ended.parent = Some(started.seq);
            record.extend([started, ended]);
        }
        let mut state = choosing_a_rewind(&record);
        let rows = |state: &mut State| {
            let buffer = drawn(state, 100, 24, "55:00.000");
            let rows: Vec<String> = (0..24).map(|row| row_text(&buffer, row)).collect();
            rows.join("\n")
        };
        let top = rows(&mut state);
        assert!(top.contains("Rewind to") && top.contains("before prompt 29"));
        assert!(!top.contains("before prompt 1 "));
        for _ in 0..40 {
            state.take_key(key(KeyCode::Down));
            rows(&mut state);
        }
        let end = rows(&mut state);
        assert!(end.contains("❯  before prompt 1 "), "{end}");
        assert!(!end.contains("before prompt 29"));
        for _ in 0..40 {
            state.take_key(key(KeyCode::Up));
            rows(&mut state);
        }
        assert_eq!(rows(&mut state), top);
    }

    #[test]
    fn a_long_preview_scrolls_to_its_end() {
        let mut state = choosing_a_rewind(&rewound_record()[..18]);
        let Some(Action::PreviewRewind(to)) = state.take_key(key(KeyCode::Enter)) else {
            panic!("the send key asks what it would do");
        };
        let restored = |index| RestoredPath {
            path: format!("file-{index}."),
            action: RestoreAction::Removed,
        };
        state.take_event(Event::RewindPreview {
            to,
            receipt: Box::new(Receipt {
                restored: (0..60).map(restored).collect(),
                ..Receipt::default()
            }),
        });
        let has = |state: &mut State, wanted: &str| {
            let buffer = drawn(state, 100, 24, "55:00.000");
            (0..24).any(|row| row_text(&buffer, row).contains(wanted))
        };
        assert!(has(&mut state, "file-0."));
        assert!(!has(&mut state, "file-59."));
        for _ in 0..10 {
            state.take_key(key(KeyCode::PageDown));
        }
        assert!(has(&mut state, "file-59."));
        assert!(!has(&mut state, "file-0."));
    }

    #[test]
    fn a_rewind_shows_as_one_line_and_with_its_whole_receipt_in_the_full_view() {
        let record = &rewound_record()[..20];
        for (view, fixture) in [
            (View::Folded, "rewound"),
            (View::Outline, "rewound-outline"),
            (View::Full, "rewound-full"),
        ] {
            let mut state = State::new();
            for line in record {
                state.take_event(Event::Recorded(line.clone()));
            }
            state.view = view;

            let buffer = drawn(&mut state, 100, 38, "00:50.000");

            assert_fixture(fixture, &buffer);
        }
    }

    #[test]
    fn a_session_opened_on_a_cut_off_command_says_so_beside_a_red_bar() {
        let command = json!({"command": "npm run build"});
        let edit = json!({"path": "src/dates.py", "old_text": "31", "new_text": "30"});
        for (view, fixture) in [
            (View::Folded, "cut-off"),
            (View::Outline, "cut-off-outline"),
        ] {
            let mut state = State::new();
            let lines: Vec<_> = [
                session_started(),
                prompt_started(1, "00:00.000", "build the site"),
                turn_started(2, "00:00.010"),
                reply_with_calls(
                    3,
                    "00:01.000",
                    "I'll build it.",
                    &[("call_1", "shell", command.clone())],
                ),
                command_started(4, "00:01.010", "call_1", "npm run build"),
                edit_started(5, "00:01.020", "call_2", &edit, (None, "0")),
            ]
            .into_iter()
            .map(|event| match event {
                Event::Recorded(line) => line,
                _ => unreachable!("the made-up events are recorded lines"),
            })
            .collect();
            state.show_earlier(&lines);
            state.view = view;

            let buffer = drawn(&mut state, 100, 38, "45:00.000");

            assert_fixture(fixture, &buffer);
            let bar_row = (0..38)
                .rev()
                .find(|row| buffer[(3, *row)].symbol() == marks::BAR)
                .expect("the writing area has its bar");
            assert_eq!(colour_at(&buffer, 3, bar_row).0, DARK.red);
        }
    }
}
