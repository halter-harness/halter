//! Lays out one frame: the header, the conversation or the start table, the writing area and
//! the status line.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use halter_core::check_said::CheckSaid;
use halter_core::helper_run::HelperRole;
use halter_core::meter::{ColdCache, MeterRow};
use halter_core::project_instructions::{INSTRUCTIONS_FILE, ProjectInstructions};
use halter_core::request_estimate::conversation_tokens;
use halter_core::unseen_characters::with_unseen_written_out;
use halter_core::user_check::check_now;
use halter_core::web_tools::WebTool;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui_textarea::WrapMode;

use crate::meter_line::grouped;
use crate::page_lines::size_words;
use crate::text_log::shown;
use crate::ui::cache_time::CacheTime;
use crate::ui::changes_page::{ChangesPage, Project};
use crate::ui::checkpoint_words::Checkpoints;
use crate::ui::comment_rows::in_one_line;
use crate::ui::cut_off_bar::CutOffPrompt;
use crate::ui::download_words::progress_words;
use crate::ui::file_list::ListedFile;
use crate::ui::gate_question::{Asking, GateQuestion};
use crate::ui::helpers_page::HelpersPage;
use crate::ui::inspection_page::InspectionPage;
use crate::ui::item_lines::{
    ItemLook, MARGIN, ShownHeading, TEXT_START, display_width, dollars, duration, most_columns,
    pieces, plain, wrap,
};
use crate::ui::items::RowsInSight;
use crate::ui::key_hints::{KEY_GAP, KeyHint, first_that_fit, one_to_a_row, side_by_side};
use crate::ui::key_list::key_list_lines;
use crate::ui::key_names::KeyNames;
use crate::ui::layout::{Detail, Layout, PictureHint, Spacing};
use crate::ui::listed_helpers::role_name;
use crate::ui::mode_switch::who_answers_now;
use crate::ui::model_facts::{ModelFacts, price_of_a_cache_miss};
use crate::ui::model_page::ModelPage;
use crate::ui::model_page::switch::SwitchPage;
use crate::ui::named_rows::{Reader, named_rows};
use crate::ui::notes_page::{HOW_TO_ADD_A_NOTE, NotesPage};
use crate::ui::pages_page::PagesPage;
use crate::ui::reply_text::COPY_ICON;
use crate::ui::rewind_page::RewindPage;
use crate::ui::selection::{ScreenText, Spot};
use crate::ui::session_picker;
use crate::ui::settings_page::InForce;
use crate::ui::slash_command::Choice;
use crate::ui::state::{
    Activity, CHECK_RUNS, ConversationView, CopyRow, HeadingRow, Page, PictureRow, State,
};
use crate::ui::status_page::{self, status_page_lines};
use crate::ui::step_lines::{cut, cut_front};
use crate::ui::theme::{Theme, marks};
use halter_core::when_asked::WhenAsked;

/// The smallest window the screen can be used in. A smaller one shows only a request for a
/// bigger window.
const SMALLEST: (u16, u16) = (40, 12);

/// How many rows a window has for each key of a page when every key gets a row of its own.
const ROWS_FOR_EACH_KEY: usize = 6;

/// The smallest window with room for empty rows between the parts of a page and for keys that are
/// explained in full sentences.
const ROOM_FOR_SENTENCES: (u16, u16) = (76, 20);

/// The rows above the conversation: an empty row, the header and an empty row.
const HEADER_ROWS: u16 = 3;

/// The start table's columns: where its rules start, where its divider sits, and the furthest
/// its rules reach.
const TABLE_LEFT: usize = 6;
const DIVIDER: usize = 20;
const TABLE_RIGHT: usize = 78;

/// The cells of the context bar in the status line.
const METER_CELLS: u8 = 8;

/// What the screen says about the session before its first prompt, and in its header.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Facts {
    /// Halter's version.
    pub(crate) version: String,
    /// The model the session was opened with. `State::model` has the one it goes by.
    pub(crate) model: ModelFacts,
    /// Where the choice of the model came from, such as `Set in ~/.halter/profile.toml.`
    pub(crate) model_from: String,
    /// The workspace, with the home folder written as `~`.
    pub(crate) folder: String,
    /// The workspace, where the path of a script file the gate's question names starts.
    pub(crate) workspace: PathBuf,
    /// The workspace's git branch as last read, if it is in a repository.
    pub(crate) branch: Option<String>,
    /// The session's id.
    pub(crate) session_id: String,
    /// The command that prints the session's meter, such as `halter meter <id>`.
    pub(crate) meter_command: String,
    /// The settings the session goes by, whatever the policy file says by now.
    pub(crate) in_force: InForce,
    /// The user's time zone.
    pub(crate) time_zone: TimeZone,
}

/// What is known of the session's checkpoints.
fn checkpoints<'a>(state: &'a State, facts: &'a Facts) -> Checkpoints<'a> {
    Checkpoints {
        off: facts.in_force.checkpoints_off.as_ref(),
        copy: state.copy.as_ref(),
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

fn is_too_small(area: Rect) -> bool {
    area.width < SMALLEST.0 || area.height < SMALLEST.1
}

fn ask_for_a_bigger_window(buffer: &mut Buffer, theme: &Theme) {
    let words = "Make the window bigger to use Halter.";
    let line = Line::styled(words, Style::new().fg(theme.quiet));
    buffer.set_line(0, 0, &line, buffer.area.width);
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
    if is_too_small(area) {
        state.hide_heading_rows();
        ask_for_a_bigger_window(buffer, theme);
        return 0..0;
    }
    let width = usize::from(area.width);
    put(
        buffer,
        area,
        1,
        &header(facts, state.model(&facts.model), width, theme),
    );
    if state.page.is_some() {
        state.hide_heading_rows();
        draw_page(frame, state, facts, now, look);
        return 0..0;
    }
    let spacing = Spacing::for_rows(area.height);
    let pad = spacing.padding();
    let writing_rows = writing_rows(state, area, spacing, look);
    let writing_top = draw_named(buffer, state, facts, writing_rows, spacing, look);
    // The command list sits above the writing area, with an empty row between.
    let list_top = draw_command_list(frame.buffer_mut(), state, writing_top, pad, look);
    let buffer = frame.buffer_mut();
    // Messages waiting to be read sit above that, with an empty row between.
    let unread_top = draw_waiting(buffer, state, list_top, pad, look);
    let unread_top = draw_loading(buffer, state, unread_top, pad, theme);
    // An empty row parts the conversation from what is below it, when there is room for one.
    let conversation = Rect::new(0, HEADER_ROWS, area.width, unread_top - pad - HEADER_ROWS);
    let rows = usize::from(conversation.height);
    let sight = rows_in_sight(state, facts, (width, rows), spacing, now, look);
    put_lines(buffer, conversation, &sight.lines, 0);
    let copy_rows = sight
        .copies
        .into_iter()
        .filter_map(|copy| {
            let row = shown_row(conversation, 0, copy.row)?;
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
    let picture_rows = sight.pictures.into_iter().filter_map(|(line, picture)| {
        let row = shown_row(conversation, 0, line)?;
        Some(PictureRow { row, picture })
    });
    state.set_picture_rows(picture_rows.collect());
    let chosen = state.chosen_row();
    let mut headings = Vec::new();
    for heading in sight.headings {
        if let Some(row) = shown_row(conversation, 0, heading.row) {
            draw_arrow(buffer, row, &heading, chosen == Some(heading.opens), theme);
            headings.push(HeadingRow {
                row,
                column: heading.column,
                opens: heading.opens,
            });
        }
    }
    if !state.clicks {
        headings.clear();
    }
    state.set_heading_rows(headings);
    note_drawn(state, bar_seen_since, now);
    draw_writing(frame, state, writing_top, writing_rows, spacing, now, look);
    let status = status_line(state, facts, now, width, look);
    put(frame.buffer_mut(), area, area.height - 1, &status);
    conversation.top()..conversation.bottom()
}

/// Draws the arrow of `heading` on the screen's row `row`, or the mark of the row that is chosen.
fn draw_arrow(
    buffer: &mut Buffer,
    row: u16,
    heading: &ShownHeading,
    is_chosen: bool,
    theme: &Theme,
) {
    let (arrow, style) = match heading.detail {
        _ if is_chosen => {
            let line = Rect::new(0, row, buffer.area.width, 1);
            buffer.set_style(line, Style::new().bg(theme.chosen_fill));
            let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
            (marks::CHOSEN, bold)
        }
        Detail::Open => ("▾", Style::new().fg(theme.faint)),
        Detail::Closed => ("▸", Style::new().fg(theme.faint)),
    };
    buffer.set_string(heading.column, row, arrow, style);
}

/// The rows of the conversation, or of the start page before there is one, that a place of `width`
/// columns and `rows` rows shows.
fn rows_in_sight(
    state: &mut State,
    facts: &Facts,
    (width, rows): (usize, usize),
    spacing: Spacing,
    now: Timestamp,
    look: &Look,
) -> RowsInSight {
    if state.has_conversation() {
        let picture_hint = state.has_viewer.then_some(PictureHint {
            key: look.keys.open_picture,
            clicks: state.clicks,
        });
        let look = ItemLook {
            width,
            layout: Layout {
                view: state.view,
                spacing,
                picture_hint,
                page_key: Some(look.keys.open_picture),
            },
            theme: look.theme,
        };
        return state.conversation_in_sight(rows, now, &look);
    }
    let mut lines = start_lines(facts, state, width, look);
    state.set_view(ConversationView {
        lines: lines.len(),
        rows,
    });
    lines.drain(..state.top_line().min(lines.len()));
    RowsInSight {
        lines,
        ..RowsInSight::default()
    }
}

/// Draws the messages waiting to be read, `pad` rows above the row `below`, and gives the row that
/// they start at.
fn draw_waiting(buffer: &mut Buffer, state: &State, below: u16, pad: u16, look: &Look) -> u16 {
    let area = buffer.area;
    let unread = waiting_lines(state, usize::from(area.width), look);
    let room = below.saturating_sub(HEADER_ROWS + 3);
    let rows = u16::try_from(unread.len()).unwrap_or(u16::MAX).min(room);
    let top = below - rows - u16::from(rows > 0) * pad;
    for (row, line) in (top..).zip(unread.iter().take(usize::from(rows))) {
        put(buffer, area, row, line);
    }
    top
}

/// Draws how far the download of a model is, `pad` rows above the row `below`, and gives the row that
/// this is in. In a window with no room for it, nothing is drawn.
fn draw_loading(buffer: &mut Buffer, state: &State, below: u16, pad: u16, theme: &Theme) -> u16 {
    let Some(loading) = &state.loading else {
        return below;
    };
    if below < HEADER_ROWS + 4 + pad {
        return below;
    }
    let area = buffer.area;
    let room = usize::from(area.width).saturating_sub(TEXT_START + MARGIN);
    let words = format!("{}   {}", loading.id, progress_words(loading));
    let line = Line::from(vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::LOADING, Style::new().fg(theme.teal)),
        Span::raw(" ".repeat(TEXT_START - MARGIN - 1)),
        Span::styled(cut(&words, room), Style::new().fg(theme.quiet)),
    ]);
    let row = below - 1 - pad;
    put(buffer, area, row, &line);
    row
}

/// Draws what goes with the message under where the writing area of `writing_rows` rows is, and gives
/// the row that this starts at.
fn draw_named(
    buffer: &mut Buffer,
    state: &State,
    facts: &Facts,
    writing_rows: u16,
    spacing: Spacing,
    look: &Look,
) -> u16 {
    let area = buffer.area;
    let pad = spacing.padding();
    // The conversation keeps a few rows.
    let room = area
        .height
        .saturating_sub(HEADER_ROWS + 4 + 4 * pad + writing_rows);
    // The list needs the room while it is open, so the files are only counted then.
    let room = if state.has_a_list() {
        room.min(1)
    } else {
        room
    };
    let model = state.model(&facts.model);
    let named = named_rows(
        &state.named_files(),
        Reader {
            model: &model.id,
            reads_pictures: model.reads_pictures,
        },
        usize::from(area.width),
        usize::from(room),
        spacing,
        &look.theme,
    );
    let height = u16::try_from(named.len()).unwrap_or(0);
    // An empty row, when there is room for one, parts each of these from the status line below.
    let top = area.height - 1 - pad - height;
    for (row, line) in (top..).zip(&named) {
        put(buffer, area, row, line);
    }
    top - u16::from(height > 0) * pad - writing_rows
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

/// The lines above the first row of a page that is a list: its title, an empty one and the
/// headings of its columns.
const PAGE_HEADING: usize = 3;

/// The rows of keys at the foot of the rewind page.
fn rewind_keys(page: &RewindPage, area: Rect, look: &Look) -> Vec<Vec<Span<'static>>> {
    let explained = area.width >= ROOM_FOR_SENTENCES.0 && area.height >= ROOM_FOR_SENTENCES.1;
    let keys = if explained {
        page.keys(&look.keys)
    } else {
        page.short_keys(&look.keys)
    };
    foot_keys(&keys, area, &look.theme)
}

/// The rows of keys at the foot of the notes page, or how to add a note when there is none.
fn notes_keys(page: &NotesPage, area: Rect, theme: &Theme) -> Vec<Vec<Span<'static>>> {
    let keys = page.keys();
    if keys.is_empty() {
        let room = page_text_width(area);
        let quiet = Style::new().fg(theme.quiet);
        let rows = wrap(HOW_TO_ADD_A_NOTE, room).into_iter();
        return rows.map(|row| vec![Span::styled(row, quiet)]).collect();
    }
    foot_keys(&keys, area, theme)
}

/// A page's `keys`, one to a row where the window has room for that.
fn foot_keys(keys: &[KeyHint], area: Rect, theme: &Theme) -> Vec<Vec<Span<'static>>> {
    let height = usize::from(area.height);
    if area.height >= ROOM_FOR_SENTENCES.1 && height >= ROWS_FOR_EACH_KEY * keys.len() {
        one_to_a_row(keys, theme)
    } else {
        side_by_side(keys, page_text_width(area), theme)
    }
}

/// What the question about the conversation shows in `area`, as `SwitchPage::lines` gives it.
fn switch_lines(
    page: &SwitchPage,
    area: Rect,
    look: &Look,
) -> (Vec<Line<'static>>, Range<usize>, usize) {
    let width = usize::from(area.width);
    if area.height < ROOM_FOR_SENTENCES.1 {
        page.tight_lines(width, &look.theme)
    } else {
        page.lines(width, &look.theme)
    }
}

/// The columns a page's text can take.
fn page_text_width(area: Rect) -> usize {
    usize::from(area.width).saturating_sub(TEXT_START + MARGIN)
}

/// What the status page says of the time the cache lasts, or none while Halter works and before
/// there is a cache.
fn cache_time_on_the_page(state: &State, facts: &Facts, now: Timestamp) -> Option<String> {
    let used = state.cache_use?;
    let model = state.model(&facts.model);
    if model.cache_life.is_none() {
        return Some(
            "Halter doesn't know how long an unused cache is kept here, so it shows no countdown."
                .to_owned(),
        );
    }
    let time = state.cache_time(&facts.model, now)?;
    // The next request carries the last reply too, so it can have the prices of a long prompt where
    // the last one had not.
    let next = conversation_tokens(state.lines());
    let prices = model.prices.as_ref().zip(next);
    let price_of_a_miss = prices.map(|(prices, tokens)| price_of_a_cache_miss(prices, tokens, now));
    Some(time.sentences(used.request_tokens, price_of_a_miss))
}

/// The rows of the status page, and those a click copies the meter's command from.
fn status_rows(
    state: &State,
    facts: &Facts,
    now: Timestamp,
    width: usize,
    look: &Look,
) -> (Vec<Line<'static>>, Range<usize>) {
    let session = status_page::Session {
        id: &facts.session_id,
        prompts: state.prompt_count(),
        meter_command: &facts.meter_command,
        copy_key: look.keys.copy,
        clicks: state.clicks,
        prices_known: state.model(&facts.model).prices.is_some(),
        searches: state.web_calls(WebTool::Search),
        pages_asked_for: state.web_calls(WebTool::Fetch),
        checkpoints: &checkpoints(state, facts).paragraphs(now),
        helpers: &state.helpers_that_ended(),
        cache_time: cache_time_on_the_page(state, facts, now),
    };
    let rows = state.meter_rows();
    status_page_lines(&session, &rows, width, &look.theme)
}

/// The row that the `keys` keys at a page's foot start on.
fn foot_top(area: Rect, keys: usize) -> u16 {
    let status_row = area.height - 1;
    match keys {
        0 => status_row,
        keys => status_row.saturating_sub(1 + u16::try_from(keys).unwrap_or(0)),
    }
}

/// Where the lines of a page go that has `keys` keys at its foot.
fn place_of_page(area: Rect, keys: usize) -> Rect {
    let low = area.height < ROOM_FOR_SENTENCES.1;
    let gap = u16::from(!low || keys == 0);
    let height = foot_top(area, keys).saturating_sub(HEADER_ROWS + 2 * gap);
    Rect::new(0, HEADER_ROWS + gap, area.width, height)
}

/// Notes that the page is drawn at `now`, and whether the `whole` chosen part of it is in sight.
fn note_page_drawn(state: &mut State, now: Timestamp, whole: bool) {
    match &mut state.page {
        Some(Page::Notes(page)) => page.drawn_at(now, whole),
        Some(Page::Settings(page)) => page.drawn_at(now, whole),
        Some(Page::Models(page)) => page.drawn_at(now, whole),
        Some(Page::Switch(page)) => page.drawn_at(now),
        Some(Page::Closing(page)) => page.drawn_at(now),
        Some(
            Page::Keys
            | Page::Status
            | Page::Rewind(_)
            | Page::Changes(_)
            | Page::Jobs(_)
            | Page::Helpers(_)
            | Page::Report(_)
            | Page::Pages(_)
            | Page::Inspection(_),
        )
        | None => {}
    }
}

/// Notes that a click on one of the page's `copy_lines`, as they are `shown`, copies the meter's
/// command, and that no other row takes one.
fn note_what_a_click_does(state: &mut State, facts: &Facts, copy_lines: Range<usize>, shown: Rect) {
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
    state.set_picture_rows(Vec::new());
}

/// Keeps the first line shown of a page at `last_top` or before it, where its end is in sight. The
/// output of a job stays at its end as more comes, once the user has gone there.
fn keep_within_the_page(state: &mut State, last_top: usize) {
    if let Some(Page::Jobs(page)) = &mut state.page {
        page.drawn(state.page_top >= last_top);
        if page.follows_the_end() {
            state.page_top = last_top;
        }
    }
    state.page_top = state.page_top.min(last_top);
}

/// The page of helpers with the keys at its foot, for a window of this `area`. The chosen row and the
/// words about it go into `in_sight`.
fn helpers_page(
    page: &HelpersPage,
    in_sight: &mut Option<(Range<usize>, usize)>,
    area: Rect,
    look: &Look,
) -> (Arc<[Line<'static>]>, Vec<Vec<Span<'static>>>) {
    let foot = foot_keys(&page.keys(&look.keys), area, &look.theme);
    let rows = usize::from(place_of_page(area, foot.len()).height);
    let page = page.lines(usize::from(area.width), &look.theme);
    let page = page.folded_into(rows);
    *in_sight = Some((page.in_sight, page.first_row));
    (page.lines.into(), foot)
}

/// The lines of the page with the inspector's faults, the keys at its foot and, in `in_sight`, the
/// chosen fault.
fn inspection_page(
    page: &InspectionPage,
    in_sight: &mut Option<(Range<usize>, usize)>,
    area: Rect,
    look: &Look,
) -> (Arc<[Line<'static>]>, Vec<Vec<Span<'static>>>) {
    let (lines, chosen, heading) = page.lines(usize::from(area.width), &look.theme);
    *in_sight = Some((chosen, heading));
    let foot = foot_keys(&page.keys(&look.keys), area, &look.theme);
    (lines.into(), foot)
}

/// The lines of the page with the project's pages, the keys at its foot and, in `in_sight`, the chosen
/// row.
fn pages_page(
    page: &PagesPage,
    in_sight: &mut Option<(Range<usize>, usize)>,
    now: Timestamp,
    area: Rect,
    look: &Look,
) -> (Arc<[Line<'static>]>, Vec<Vec<Span<'static>>>) {
    let (lines, chosen, heading) = page.lines(now, usize::from(area.width), &look.theme);
    *in_sight = Some((chosen, heading));
    let keys = if area.height < ROOM_FOR_SENTENCES.1 {
        page.short_keys(&look.keys)
    } else {
        page.keys(&look.keys)
    };
    let foot = foot_keys(&keys, area, &look.theme);
    (lines.into(), foot)
}

/// A page in place of the conversation and the writing area, scrolled where it is too long
/// for the window. The rewind and notes pages have the keys they take at their foot.
fn draw_page(frame: &mut Frame, state: &mut State, facts: &Facts, now: Timestamp, look: &Look) {
    let area = frame.area();
    let width = usize::from(area.width);
    let buffer = frame.buffer_mut();
    let low = area.height < ROOM_FOR_SENTENCES.1;
    let mut copy_lines = 0..0;
    let mut in_sight = None;
    let mut fits = true;
    let look_now = state.appearance();
    let (lines, foot): (Arc<[Line]>, _) = match &mut state.page {
        None => return,
        Some(Page::Keys) => (
            key_list_lines(width, &look.keys, &look.theme).into(),
            Vec::new(),
        ),
        Some(Page::Rewind(page)) => {
            page.drawn_at(now);
            let (lines, chosen) = if low {
                page.tight_lines(now, width, &look.theme)
            } else {
                page.lines(now, width, &look.theme)
            };
            in_sight = chosen.map(|line| (line..line + 1, PAGE_HEADING));
            (lines.into(), rewind_keys(page, area, look))
        }
        Some(Page::Notes(page)) => {
            let (lines, chosen, heading) = page.lines(now, &facts.time_zone, width, &look.theme);
            in_sight = Some((chosen, heading));
            (lines.into(), notes_keys(page, area, &look.theme))
        }
        Some(Page::Models(page)) => {
            let (lines, chosen, heading) = page.lines(now, &facts.time_zone, width, &look.theme);
            let foot = model_page_foot(
                page,
                area,
                (&chosen, heading),
                state.page_top,
                now,
                (look.keys.send, &look.theme),
            );
            in_sight = Some((chosen, heading));
            (lines.into(), foot)
        }
        Some(Page::Switch(page)) => {
            let (lines, chosen, heading) = switch_lines(page, area, look);
            in_sight = Some((chosen, heading));
            let keys = page.keys(look.keys.send);
            (lines.into(), foot_keys(&keys, area, &look.theme))
        }
        Some(Page::Settings(page)) => {
            let keys = page.keys(&look.keys, look_now);
            let foot = foot_keys(&keys, area, &look.theme);
            let rows = usize::from(place_of_page(area, foot.len()).height);
            let page_lines = page.lines(look_now, width, &look.theme);
            fits = page_lines.has_a_yes_in(rows);
            let page_lines = page_lines.folded_into(rows);
            in_sight = (!page.is_broken()).then_some((page_lines.in_sight, page_lines.first_row));
            (page_lines.lines.into(), foot)
        }
        Some(Page::Changes(page)) => changes_page(page, facts, area, look),
        Some(Page::Jobs(page)) => {
            let rows = page.lines(now, width, &look.theme);
            in_sight = rows.chosen;
            let keys = page.keys(&look.keys);
            (rows.lines, foot_keys(&keys, area, &look.theme))
        }
        Some(Page::Helpers(page)) => helpers_page(page, &mut in_sight, area, look),
        Some(Page::Closing(page)) => {
            page.drawn_at(now);
            let lines = page.lines(width, &look.theme).into();
            (lines, foot_keys(&page.keys(&look.keys), area, &look.theme))
        }
        Some(Page::Report(page)) => {
            let (lines, chosen, heading) = page.lines(width, &look.theme);
            in_sight = Some((chosen, heading));
            let keys = page.keys(&look.keys);
            (lines.into(), foot_keys(&keys, area, &look.theme))
        }
        Some(Page::Inspection(page)) => inspection_page(page, &mut in_sight, area, look),
        Some(Page::Pages(page)) => pages_page(page, &mut in_sight, now, area, look),
        Some(Page::Status) => {
            let (lines, command) = status_rows(state, facts, now, width, look);
            copy_lines = command;
            (lines.into(), Vec::new())
        }
    };
    let status_row = area.height - 1;
    let shown = place_of_page(area, foot.len());
    let rows = usize::from(shown.height);
    if let Some((chosen, heading)) = in_sight {
        let whole;
        (state.page_top, whole) = top_with(&chosen, heading, state.page_top, rows);
        note_page_drawn(state, now, whole && fits);
    }
    keep_within_the_page(state, lines.len().saturating_sub(rows));
    state.page_fits = lines.len() <= rows;
    put_lines(buffer, shown, &lines, state.page_top);
    note_what_a_click_does(state, facts, copy_lines, shown);
    put_foot(buffer, area, foot);
    let status = status_line(state, facts, now, width, look);
    put(buffer, area, status_row, &status);
}

/// The lines of the page with the session's changes, and the keys at its foot.
fn changes_page(
    page: &mut ChangesPage,
    facts: &Facts,
    area: Rect,
    look: &Look,
) -> (Arc<[Line<'static>]>, Vec<Vec<Span<'static>>>) {
    let project = Project {
        in_git: facts.branch.is_some(),
        keep_days: facts.in_force.keep_days,
    };
    let lines = page.lines(project, usize::from(area.width), &look.theme);
    let keys = ChangesPage::keys(&look.keys);
    (lines, foot_keys(&keys, area, &look.theme))
}

/// The keys at the foot of the model page, whose chosen lines and heading are `in_sight`. The keys
/// are named with `send` and in the colours of `theme`. Some count only once the end of a text is in sight, so the page is told of that first.
fn model_page_foot(
    page: &mut ModelPage,
    area: Rect,
    in_sight: (&Range<usize>, usize),
    top: usize,
    now: Timestamp,
    (send, theme): (&str, &Theme),
) -> Vec<Vec<Span<'static>>> {
    let (chosen, heading) = in_sight;
    let foot = |page: &ModelPage| {
        let keys = page.keys(send, area.width < ROOM_FOR_SENTENCES.0);
        foot_keys(&keys, area, theme)
    };
    let rows = usize::from(place_of_page(area, foot(page).len()).height);
    let (_, whole) = top_with(chosen, heading, top, rows);
    page.drawn_at(now, whole);
    foot(page)
}

/// The first line to show of a page with room for `rows` of them, so that its `chosen` lines are in
/// sight, and whether all of those are. It is as near to `top`, the one of before, as it can be.
fn top_with(chosen: &Range<usize>, heading: usize, top: usize, rows: usize) -> (usize, bool) {
    // The heading comes back into sight with the first row, where both fit.
    let first = if chosen.start <= heading && chosen.end <= rows {
        0
    } else {
        chosen.start
    };
    let top = top.max(chosen.end.saturating_sub(rows)).min(first);
    (top, top <= chosen.start && chosen.end <= top + rows)
}

/// Writes a page's keys above the last row of the screen.
fn put_foot(buffer: &mut Buffer, area: Rect, foot: Vec<Vec<Span<'static>>>) {
    for (row, mut spans) in (foot_top(area, foot.len())..).zip(foot) {
        spans.insert(0, Span::raw(" ".repeat(TEXT_START)));
        put(buffer, area, row, &Line::from(spans));
    }
}

/// Draws the `page` that stands on the screen before the first session, in the project `folder`,
/// with `note` in the last row. Its first line in sight was `top`, and it returns which one is now.
pub(crate) fn draw_first_start(
    frame: &mut Frame,
    page: &mut ModelPage,
    top: usize,
    folder: &str,
    note: Option<&str>,
    look: &session_picker::Look,
    now: Timestamp,
) -> usize {
    let area = frame.area();
    let theme = &look.theme;
    let width = usize::from(area.width);
    let buffer = frame.buffer_mut();
    buffer.set_style(area, Style::new().bg(theme.background).fg(theme.text));
    if is_too_small(area) {
        ask_for_a_bigger_window(buffer, theme);
        page.drawn_at(now, false);
        return top;
    }
    let (lines, chosen, heading) = page.lines(now, &look.time_zone, width, theme);
    let foot = model_page_foot(
        page,
        area,
        (&chosen, heading),
        top,
        now,
        (look.keys.send, theme),
    );
    let shown = place_of_page(area, foot.len());
    let rows = usize::from(shown.height);
    let (top, whole) = top_with(&chosen, heading, top, rows);
    let top = top.min(lines.len().saturating_sub(rows));
    page.drawn_at(now, whole);
    put(buffer, area, 1, &Line::from(name_and_folder(folder, theme)));
    put_lines(buffer, shown, &lines, top);
    put_foot(buffer, area, foot);
    let mut last = vec![Span::raw(" ".repeat(MARGIN))];
    if let Some(note) = note {
        last.push(Span::styled(note.to_owned(), Style::new().fg(theme.quiet)));
    } else {
        let escape = [KeyHint::new(look.keys.escape, page.escape())];
        last.extend(first_that_fit(&escape, width.saturating_sub(MARGIN), theme));
    }
    put(buffer, area, area.height - 1, &Line::from(last));
    look.glyphs.cells(buffer);
    top
}

/// The fewest columns a command list row gives its label.
const LABEL_WIDTH: usize = 12;

/// The empty columns between a label and what it does.
const LABEL_GAP: usize = 2;

/// The columns kept for the size of a file in the list behind an `@`.
const SIZE_WIDTH: usize = 9;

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
    let ListRows {
        rows: choices,
        chosen,
        label_width,
    } = listed_rows(state, usize::from(buffer.area.width));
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

/// A row of the list above the writing area, as it is drawn.
struct ListRow {
    label: String,
    about: String,
}

/// The list above the writing area, as it is drawn.
struct ListRows {
    rows: Vec<ListRow>,
    /// The row that Enter picks.
    chosen: usize,
    /// The columns each label gets, with the gap after it.
    label_width: usize,
}

/// The list that is open, of commands or of files, for a window of `width` columns.
fn listed_rows(state: &State, width: usize) -> ListRows {
    let (labels, chosen, most) = if let Some((files, chosen)) = state.file_list() {
        let row = |file: &ListedFile| {
            let about = file.size.map_or_else(String::new, size_words);
            (with_unseen_written_out(&file.name), about)
        };
        // A path says more than its size does.
        let most = width.saturating_sub(TEXT_START + 2 * MARGIN + SIZE_WIDTH);
        (files.into_iter().map(row).collect(), chosen, most)
    } else {
        let (choices, chosen) = state.command_list();
        let row = |choice: Choice| (choice.label.into_owned(), choice.about.into_owned());
        let rows: Vec<_> = choices.into_iter().map(row).collect();
        (rows, chosen, width / 2)
    };
    let longest = labels.iter().map(|(label, _)| display_width(label)).max();
    let wanted = longest.unwrap_or_default() + LABEL_GAP;
    let label_width = wanted.min(most).max(LABEL_WIDTH);
    let rows = labels.into_iter().map(|(label, about)| ListRow {
        // The end of a path says most.
        label: if state.typing_command() {
            cut(&label, label_width - LABEL_GAP)
        } else {
            cut_front(&label, label_width - LABEL_GAP)
        },
        about,
    });
    ListRows {
        rows: rows.collect(),
        chosen,
        label_width,
    }
}

/// One row of the command list: its label in `label_width` columns, and what it does cut to fit.
fn choice_line(
    choice: &ListRow,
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
    let gap = " ".repeat(label_width.saturating_sub(display_width(&choice.label)));
    Line::from(vec![
        Span::raw(" ".repeat(TEXT_START - MARGIN)),
        Span::styled(format!("{}{gap}", choice.label), label),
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

/// What every header begins with: Halter's mark and name, and the project's `folder`.
fn name_and_folder(folder: &str, theme: &Theme) -> Vec<Span<'static>> {
    vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::HALTER, Style::new().fg(theme.amber)),
        Span::raw(" "),
        Span::styled("halter", Style::new().add_modifier(Modifier::BOLD)),
        Span::raw("   "),
        Span::styled(shown(folder), Style::new().fg(theme.quiet)),
    ]
}

/// The header: Halter's mark and name, the folder and branch, and the model at the right.
fn header(facts: &Facts, model: &ModelFacts, width: usize, theme: &Theme) -> Line<'static> {
    let quiet = Style::new().fg(theme.quiet);
    let faint = Style::new().fg(theme.faint);
    let mut spans = name_and_folder(&facts.folder, theme);
    if let Some(branch) = &facts.branch {
        spans.push(Span::styled("  on branch ", faint));
        spans.push(Span::styled(shown(branch), quiet));
    }
    let model = shown(&model.id);
    let used: usize = spans.iter().map(Span::width).sum();
    let room = width.saturating_sub(used + MARGIN);
    // A gap of two goes before the model. Where the window is too narrow, its label goes first
    // and then its name.
    let wide = |label: &str| display_width(label) + display_width(&model);
    if let Some(label) = ["model ", ""]
        .into_iter()
        .find(|label| wide(label) + 2 <= room)
    {
        spans.push(Span::raw(" ".repeat(room - wide(label))));
        spans.push(Span::styled(label, faint));
        spans.push(Span::styled(model, quiet));
    }
    Line::from(spans)
}

/// Where the project stands and what the first message brings the model of it, in full
/// sentences: the branch, its AGENTS.md and the user's notes about it.
fn project_words(
    branch: Option<&str>,
    instructions: Option<&ProjectInstructions>,
    notes_sent: usize,
) -> String {
    let mut sentences = Vec::new();
    if let Some(branch) = branch {
        sentences.push(format!("On branch {}.", shown(branch)));
    }
    let (sent, trouble) = match instructions {
        None => (None, None),
        Some(ProjectInstructions::Read { bytes_cut: 0, .. }) => (Some(INSTRUCTIONS_FILE), None),
        Some(ProjectInstructions::Read { .. }) => (
            Some(INSTRUCTIONS_FILE),
            Some(format!(
                "{INSTRUCTIONS_FILE} is too long, so its end is left out."
            )),
        ),
        Some(ProjectInstructions::NotUsed { reason }) => (
            None,
            Some(format!(
                "Halter can't use {INSTRUCTIONS_FILE}, because {}.",
                shown(reason)
            )),
        ),
    };
    let notes = match notes_sent {
        0 => None,
        1 => Some("your note about it".to_owned()),
        count => Some(format!("your {count} notes about it")),
    };
    let sent: Vec<String> = sent.map(str::to_owned).into_iter().chain(notes).collect();
    if !sent.is_empty() {
        sentences.push(format!(
            "Halter sends {} with your first message.",
            sent.join(" and ")
        ));
    }
    sentences.extend(trouble);
    sentences.join(" ")
}

/// The start screen: Halter's name and version, and the ruled table of project, model and
/// checkpoints, each with what it means for the user under it. What to know as this
/// session begins goes below.
fn start_lines(facts: &Facts, state: &State, width: usize, look: &Look) -> Vec<Line<'static>> {
    let theme = &look.theme;
    let table = Table::fitting(width);
    let (checkpoints, checkpoints_words) = checkpoints(state, facts).row();
    let mut lines = vec![
        Line::default(),
        Line::from(vec![
            Span::raw(" ".repeat(TABLE_LEFT)),
            Span::styled("Halter", Style::new().add_modifier(Modifier::BOLD)),
            Span::styled(format!(" {}", facts.version), Style::new().fg(theme.faint)),
        ]),
        Line::default(),
        table.rule('┬', theme),
    ];
    lines.extend(table.row(
        "Project",
        &shown(&facts.folder),
        &project_words(
            facts.branch.as_deref(),
            state.instructions.as_ref(),
            state.notes_sent,
        ),
        theme,
    ));
    lines.push(table.rule('┼', theme));
    lines.extend(table.row(
        "Model",
        &shown(&state.model(&facts.model).id),
        &shown(&facts.model_from),
        theme,
    ));
    lines.push(table.rule('┼', theme));
    lines.extend(table.row("Checkpoints", checkpoints, &checkpoints_words, theme));
    // The notice about a check stands in the conversation, which this page takes the place of.
    if let Some(command) = check_now(state.lines()) {
        lines.push(table.rule('┼', theme));
        lines.extend(table.row("Check", &shown(command), CHECK_RUNS, theme));
    }
    lines.push(table.rule('┴', theme));
    if !state.start_says.is_empty() {
        lines.push(Line::default());
    }
    for said in &state.start_says {
        lines.push(Line::default());
        lines.extend(
            wrap(&plain(said), table.right.saturating_sub(TABLE_LEFT))
                .into_iter()
                .map(|row| {
                    Line::from(vec![
                        Span::raw(" ".repeat(TABLE_LEFT)),
                        Span::styled(row, Style::new().fg(theme.text)),
                    ])
                }),
        );
    }
    lines
}

/// The start table's shape for a window: open at the sides, with a column of labels and one of
/// what they name.
struct Table {
    right: usize,
}

impl Table {
    fn fitting(width: usize) -> Table {
        Table {
            right: TABLE_RIGHT.min(width.saturating_sub(MARGIN + 1)),
        }
    }

    /// A rule across the table, with `junction` where it meets the divider.
    fn rule(&self, junction: char, theme: &Theme) -> Line<'static> {
        let rule: String = (TABLE_LEFT..=self.right)
            .map(|column| if column == DIVIDER { junction } else { '─' })
            .collect();
        Line::from(vec![
            Span::raw(" ".repeat(TABLE_LEFT)),
            Span::styled(rule, Style::new().fg(theme.rail)),
        ])
    }

    /// The rows of one label: beside it its value, and under that what the value means, both
    /// wrapped to the table.
    fn row(&self, label: &str, value: &str, words: &str, theme: &Theme) -> Vec<Line<'static>> {
        let room = self.right.saturating_sub(DIVIDER + 1).max(1);
        let value = wrap(value, room)
            .into_iter()
            .map(|text| Span::styled(text, Style::new().fg(theme.text)));
        let words = wrap(words, room)
            .into_iter()
            .filter(|text| !text.is_empty())
            .map(|text| Span::styled(text, Style::new().fg(theme.quiet)));
        let label_width = DIVIDER - TABLE_LEFT - 1;
        value
            .chain(words)
            .enumerate()
            .map(|(row, text)| {
                let label = if row == 0 { label } else { "" };
                Line::from(vec![
                    Span::raw(" ".repeat(TABLE_LEFT + 1)),
                    Span::styled(
                        format!("{label:<label_width$}"),
                        Style::new().fg(theme.faint),
                    ),
                    Span::styled(marks::RAIL, Style::new().fg(theme.rail)),
                    Span::raw(" "),
                    text,
                ])
            })
            .collect()
    }
}

/// The keys of the bar about a prompt that was cut off, under what it says: each explained in a
/// row of its own after an empty one, or in as few rows as they take where that has no room.
fn cut_off_keys(
    cut_off: &CutOffPrompt,
    area: Rect,
    spacing: Spacing,
    look: &Look,
) -> Vec<Vec<Span<'static>>> {
    let width = writing_text_width(usize::from(area.width));
    let explained = one_to_a_row(&cut_off.keys(&look.keys), &look.theme);
    let fits = |row: &Vec<Span>| row.iter().map(Span::width).sum::<usize>() <= width;
    if spacing == Spacing::Roomy
        && area.height >= ROOM_FOR_SENTENCES.1
        && explained.iter().all(fits)
    {
        return std::iter::once(Vec::new()).chain(explained).collect();
    }
    side_by_side(&cut_off.short_keys(&look.keys), width, &look.theme)
}

/// How many rows the writing area takes: what is written plus an empty row above and below,
/// up to a third of the window.
fn writing_rows(state: &State, area: Rect, spacing: Spacing, look: &Look) -> u16 {
    let text_width = writing_text_width(usize::from(area.width)).max(1);
    if let Some(question) = &state.question {
        let room = question_room(area, spacing);
        let rows = question_lines(question, text_width, room, &look.theme)
            .lines
            .len();
        return u16::try_from(rows).unwrap_or(u16::MAX) + 2 * spacing.padding();
    }
    if let Some(cut_off) = &state.cut_off {
        let rows = 1 + cut_off_keys(cut_off, area, spacing, look).len();
        return u16::try_from(rows).unwrap_or(u16::MAX) + 2 * spacing.padding();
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
    lines: Vec<Vec<Span<'static>>>,
    /// The command's first row in the window, kept within the command.
    top: usize,
    /// Whether these lines show the command's last row and everything after it, so the whole
    /// command has now been in sight.
    shows_the_end: bool,
    /// Whether some of the command's rows are out of sight.
    scrolls: bool,
}

/// The gate's question in `width` columns and `room` rows: what stopped, the command, why, what
/// it reaches, its script files and the keys that answer. Where all of it fits with an empty
/// row between its parts and each key in a row of its own, it is drawn so, and else tightly.
fn question_lines(
    question: &GateQuestion,
    width: usize,
    room: usize,
    theme: &Theme,
) -> QuestionView {
    let command = command_rows(question, width);
    let mut after: Vec<String> = Vec::new();
    for text in [&question.finding, &question.reach]
        .into_iter()
        .chain(&question.script_files)
    {
        after.extend(wrap(text, width));
    }
    let mut keys = vec![question.allow_key()];
    keys.extend(question.open_key());
    keys.extend(question.other_keys());
    let heading = wrap(&question.first_line, width);
    // An empty row goes before the command, before why it was stopped and before the keys.
    if heading.len() + command.len() + after.len() + keys.len() + 3 > room
        || keys
            .iter()
            .any(|hint| display_width(&hint.key) + KEY_GAP + display_width(&hint.does) > width)
    {
        return tight_question_lines(question, command, after, width, room, theme);
    }
    let mut lines = question_heading(heading, question, theme);
    lines.push(Vec::new());
    lines.extend(command.into_iter().map(|row| body_row(row, theme)));
    lines.push(Vec::new());
    lines.extend(after.into_iter().map(|row| body_row(row, theme)));
    lines.push(Vec::new());
    lines.extend(one_to_a_row(&keys, theme));
    QuestionView {
        lines,
        top: 0,
        shows_the_end: true,
        scrolls: false,
    }
}

/// The rows of what a question is about, each two columns in.
fn command_rows(question: &GateQuestion, width: usize) -> Vec<String> {
    let hanging = " ".repeat(question.hanging);
    let room = width.saturating_sub(2 + question.hanging).max(1);
    let mut rows = Vec::new();
    for line in question.command.split('\n') {
        let (mut start, rest) = split_at_column(line, question.hanging);
        // A command's rows are cut at the last column, where a break can't be taken for one of its
        // own. The rows of an argument stand under one another, so they can end with a word.
        let pieces = if question.hanging == 0 {
            pieces(rest, room)
        } else {
            pieces_of_words(rest, room)
        };
        for piece in pieces {
            rows.push(format!("  {start}{piece}"));
            start = &hanging;
        }
    }
    rows
}

/// Text cut into pieces of at most `width` columns that hold every character of it, each ending
/// with a word where it can.
fn pieces_of_words(text: &str, width: usize) -> Vec<String> {
    let mut cut = vec![String::new()];
    for word in text.split_inclusive(' ') {
        let row = cut.last_mut().expect("there is always one row");
        // The space after a word may stand past the last column, where nothing shows it.
        if most_columns(row) + most_columns(word.trim_end_matches(' ')) <= width {
            row.push_str(word);
        } else {
            cut.extend(pieces(word, width));
        }
    }
    cut.retain(|row| !row.is_empty());
    if cut.is_empty() {
        cut.push(String::new());
    }
    cut
}

/// The first `columns` columns of a line, and the rest of it.
fn split_at_column(line: &str, columns: usize) -> (&str, &str) {
    let end = line
        .char_indices()
        .map(|(start, character)| start + character.len_utf8())
        .take_while(|end| display_width(&line[..*end]) <= columns)
        .last();
    line.split_at(end.unwrap_or_default())
}

/// The gate's question without empty rows, with the rows of its `command` from its
/// `command_top` on and what stands `after` it. A command too long for its rows shows a window
/// of them, which Up and Down move, and says which rows it shows; `y` answers only once its last
/// row has been in sight. A window too small for the rest cuts it and keeps the keys, and then
/// only `n` answers.
fn tight_question_lines(
    question: &GateQuestion,
    command: Vec<String>,
    after: Vec<String>,
    width: usize,
    room: usize,
    theme: &Theme,
) -> QuestionView {
    let with_the_others = |first: KeyHint, second: Option<KeyHint>| {
        let mut keys = vec![first];
        keys.extend(second);
        keys.extend(question.other_keys());
        side_by_side(&keys, width, theme)
    };
    let answer_keys = with_the_others(question.allow_key(), question.open_key());
    let bigger_keys = with_the_others(KeyHint::new("y", "needs a bigger window"), None);
    let scroll_keys = with_the_others(KeyHint::new("↓", "to the last row, then y answers"), None);
    // The rows the keys take are set aside first, whichever keys end up shown, so keys in two
    // rows never push the last line about the command out of sight.
    let key_rows = [&answer_keys, &bigger_keys, &scroll_keys]
        .iter()
        .map(|keys| keys.len())
        .max()
        .unwrap_or(1);
    let all = command.len();
    let first_line = question.first_line.trim_end_matches(':');
    let heading_of = |top: usize, last: usize| {
        wrap(
            &format!("{first_line} (rows {top} to {last} of {all}):"),
            width,
        )
    };
    let whole_heading = wrap(&question.first_line, width);
    let scrolls = whole_heading.len() + key_rows + all + after.len() > room;
    // No rows are longer to name than the last ones.
    let heading_rows = if scrolls {
        heading_of(all, all).len()
    } else {
        whole_heading.len()
    };
    let command_rows = room
        .saturating_sub(heading_rows + key_rows + after.len())
        .clamp(1, all.max(1));
    let top = question
        .command_top
        .min(command.len().saturating_sub(command_rows));
    let cut = heading_rows + key_rows + command_rows + after.len() > room;
    let shows_the_end = !cut && top + command_rows >= all;
    let scrolls = command_rows < all;
    let heading = if scrolls {
        heading_of(top + 1, top + command_rows)
    } else {
        whole_heading
    };
    let keys = if question.seen_all || shows_the_end {
        answer_keys
    } else if cut {
        bigger_keys
    } else {
        scroll_keys
    };
    let mut lines = question_heading(heading, question, theme);
    lines.extend(
        command
            .into_iter()
            .skip(top)
            .take(command_rows)
            .chain(after)
            .map(|row| body_row(row, theme)),
    );
    // What is cut is never the keys, which say how to refuse.
    lines.truncate(room.saturating_sub(keys.len()));
    lines.extend(keys);
    QuestionView {
        lines,
        top,
        shows_the_end,
        scrolls,
    }
}

/// A question's first line in its `rows`, in the colour of what it asks about.
fn question_heading(
    rows: Vec<String>,
    question: &GateQuestion,
    theme: &Theme,
) -> Vec<Vec<Span<'static>>> {
    let style = Style::new()
        .fg(question_colour(question, theme))
        .add_modifier(Modifier::BOLD);
    rows.into_iter()
        .map(|row| vec![Span::styled(row, style)])
        .collect()
}

/// A line of a question between its first one and its keys.
fn body_row(text: String, theme: &Theme) -> Vec<Span<'static>> {
    vec![Span::styled(text, Style::new().fg(theme.text))]
}

/// The colour of a question's bar and first line: red for one step that could do harm, green for
/// what is allowed from then on.
fn question_colour(question: &GateQuestion, theme: &Theme) -> Color {
    match question.asking {
        Asking::Command
        | Asking::ToolCall
        | Asking::Address
        | Asking::Copy
        | Asking::Push
        | Asking::Install => theme.red,
        Asking::Keys | Asking::Hosts | Asking::Folder | Asking::Search => theme.green,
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
    spacing: Spacing,
    now: Timestamp,
    look: &Look,
) {
    let theme = &look.theme;
    let area = frame.area();
    let pad = spacing.padding();
    let fill = Style::new().bg(theme.writing_fill);
    let bar = match state.activity {
        // A question waits for the user: red for a command the gate stopped, green for hosts
        // the proxy refused.
        _ if let Some(question) = &state.question => question_colour(question, theme),
        // The keys go to the conversation.
        _ if state.chosen_row().is_some() => theme.rail,
        // A command runs on the screen and not in the session, so its bar is neither colour.
        _ if state.typing_command() => theme.faint,
        Activity::Idle => theme.green,
        Activity::CutOff => theme.red,
        Activity::Waiting(..) | Activity::Working if state.stop_armed => theme.red,
        Activity::Waiting(..) | Activity::Working => theme.amber,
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
        // The same room as in `writing_rows`, so these are the lines it gave the area its rows for.
        let room = question_room(area, spacing);
        let width = usize::from(text.width);
        let QuestionView {
            lines,
            top,
            shows_the_end,
            scrolls,
        } = question_lines(question, width, room, theme);
        // Kept within the command as it draws, as a page's top is.
        question.command_top = top;
        question.seen_all |= shows_the_end;
        question.scrolls = scrolls;
        put_in_writing_area(frame.buffer_mut(), text, lines);
        return;
    }
    if let Some(cut_off) = &state.cut_off {
        let width = usize::from(text.width);
        let said = Span::styled(
            cut_off.said(now, width),
            Style::new().fg(theme.red).add_modifier(Modifier::BOLD),
        );
        let mut lines = vec![vec![said]];
        lines.extend(cut_off_keys(cut_off, area, spacing, look));
        put_in_writing_area(buffer, text, lines);
        return;
    }
    // No cursor shows while the keys go to the conversation.
    let cursor = if state.chosen_row().is_some() {
        fill
    } else {
        cursor_style(theme)
    };
    if state.writing.is_empty() {
        // The cursor sits where text will start, and the placeholder waits one space after it.
        buffer.set_string(text.x, text.y, " ", cursor);
        let words = Line::styled(
            format!(" {}", placeholder(state, usize::from(text.width))),
            fill.fg(theme.faint),
        );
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

/// Writes rows of `lines` from the top of the writing area's `text`, on the fill that is there.
fn put_in_writing_area(buffer: &mut Buffer, text: Rect, lines: Vec<Vec<Span<'static>>>) {
    for (row, line) in (text.y..text.bottom()).zip(lines) {
        buffer.set_line(text.x, row, &Line::from(line), text.width);
    }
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

/// What an empty writing area says where its width has room for all of it.
const NEW_PROMPT: &str = "Type what you want done, or @ to add a file";
const NEXT_PROMPT: &str = "Type what you want done next, or @ to add a file";
const BACK_TO_TYPING: &str = "Press esc to go back to typing";

/// What an empty writing area of `width` columns is for at this moment.
fn placeholder(state: &State, width: usize) -> &'static str {
    let fits = |words: &str| display_width(words) < width;
    if state.chosen_row().is_some() {
        return if fits(BACK_TO_TYPING) {
            BACK_TO_TYPING
        } else {
            "Press esc to type"
        };
    }
    match (state.activity, state.has_conversation()) {
        (Activity::Idle | Activity::CutOff, false) if fits(NEW_PROMPT) => NEW_PROMPT,
        (Activity::Idle | Activity::CutOff, false) => "Type what you want done",
        (Activity::Idle | Activity::CutOff, true) if fits(NEXT_PROMPT) => NEXT_PROMPT,
        (Activity::Idle | Activity::CutOff, true) => "Type what you want done next",
        (Activity::Waiting(..) | Activity::Working, _) if !state.waiting.is_empty() => {
            "Add another message"
        }
        _ if state.inspecting.is_some() => "Add a message. Halter reads it after the inspection.",
        (Activity::Waiting(..) | Activity::Working, _) => {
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
    let when = if state.inspecting.is_some() {
        "Halter reads it afterwards"
    } else {
        "Halter reads it after this step"
    };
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
        let first_line = in_one_line(&message.text);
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

/// What the left of the status line has.
enum StatusWords {
    /// What just happened or what the next press of a key does, in a sentence.
    Said(String),
    /// Keys and what each does, the one that matters most first.
    Keys(Vec<KeyHint>),
}

impl StatusWords {
    /// The columns to keep for these beside the meter where it can be shorter: all of a sentence,
    /// and of the keys the first two, which are the way on or out and the way to the rest.
    fn least_width(&self, theme: &Theme) -> usize {
        match self {
            StatusWords::Said(said) => display_width(said),
            StatusWords::Keys(keys) => {
                let first_two = &keys[..keys.len().min(2)];
                let spans = first_that_fit(first_two, usize::MAX, theme);
                spans.iter().map(Span::width).sum()
            }
        }
    }
}

/// The keys that leave a page or move in it. The menu moves its choice and scrolls by itself.
fn page_keys(page: &Page, fits: bool, keys: &KeyNames) -> Vec<KeyHint> {
    let (escape, scrolls) = match page {
        Page::Rewind(page) if page.goes_back() => ("go back", true),
        Page::Pages(page) if page.is_in_a_step() => ("go back", false),
        Page::Rewind(_) | Page::Notes(_) | Page::Pages(_) => ("close", false),
        Page::Models(page) => (page.escape(), false),
        Page::Switch(page) => {
            return vec![KeyHint::new(keys.escape, page.escape())];
        }
        Page::Settings(page) => (page.escape(), page.is_broken()),
        Page::Keys | Page::Status => ("close", true),
        Page::Changes(_) => ("go back", true),
        Page::Jobs(page) => ("go back", page.shows_output()),
        Page::Helpers(_) | Page::Closing(_) | Page::Report(_) | Page::Inspection(_) => {
            ("go back", false)
        }
    };
    let mut hints = vec![KeyHint::new(keys.escape, escape)];
    if scrolls && !fits {
        hints.push(KeyHint::new("↑ ↓", "scroll"));
    }
    hints
}

/// The keys for the chosen row, where `detail` says whether it is open. The way out comes first, so
/// that it always has room.
fn keys_at_a_row(detail: Detail, keys: &KeyNames) -> [KeyHint; 4] {
    let opens = match detail {
        Detail::Closed => "open",
        Detail::Open => "close",
    };
    [
        KeyHint::new(keys.escape, "type"),
        KeyHint::new(keys.send, opens),
        KeyHint::new("↑ ↓", "choose"),
        KeyHint::new("c", "copy"),
    ]
}

/// The keys that open parts of the conversation, once there is something to open.
fn opening_keys(state: &State, keys: &KeyNames) -> Vec<KeyHint> {
    if state.items.headings().next().is_none() {
        return Vec::new();
    }
    vec![
        KeyHint::new("tab", "open"),
        KeyHint::new(keys.view, "detail"),
    ]
}

/// What the left of the status line has at `now`, where all of the line is `width` columns wide.
fn status_words(
    state: &State,
    facts: &Facts,
    now: Timestamp,
    width: usize,
    keys: &KeyNames,
) -> StatusWords {
    let stop = || KeyHint::new(format!("{} {}", keys.escape, keys.escape), "stop");
    let scroll = || KeyHint::new(keys.page, "scroll");
    let all_keys = || KeyHint::new("?", "all keys");
    let send = |does: &str| KeyHint::new(keys.send, does);
    let or_read = |does| {
        if state.offers_the_digest() {
            "read the digest"
        } else {
            does
        }
    };
    let escape = |does: &str| KeyHint::new(keys.escape, does);
    let opening = opening_keys(state, keys);
    if state.quit_armed {
        return StatusWords::Said(format!("Press {} again to quit.", keys.stop));
    }
    if state.stop_armed {
        let stays = if state.waiting.is_empty() {
            ""
        } else {
            " Your message stays."
        };
        return StatusWords::Said(format!("Press {} again to stop.{stays}", keys.escape));
    }
    if state.rewind_armed {
        return StatusWords::Said(format!("Press {} again to rewind.", keys.escape));
    }
    if let Some(note) = &state.note {
        return StatusWords::Said(plain(note));
    }
    StatusWords::Keys(if let Some(question) = &state.question {
        let mut keys = vec![stop()];
        if question.scrolls {
            keys.insert(0, KeyHint::new("↑ ↓", question.more()));
        }
        keys
    } else if let Some(page) = &state.page {
        page_keys(page, state.page_fits, keys)
    } else if let Some(chosen) = state.chosen_row() {
        let stop = state.runs().then(stop);
        let at_the_row = keys_at_a_row(state.items.detail_of(chosen, state.view), keys);
        stop.into_iter().chain(at_the_row).collect()
    } else if state.file_list().is_some_and(|(rows, _)| !rows.is_empty()) {
        vec![KeyHint::new("↑ ↓", "choose"), send("add"), escape("close")]
    } else if !state.command_list().0.is_empty() {
        vec![KeyHint::new("↑ ↓", "choose"), send("run"), escape("close")]
    } else if state.typing_command() {
        vec![send("run"), escape("clear")]
    } else if state.scrolled_to.is_some() {
        let newest = KeyHint::new(keys.newest, "go to the newest line");
        let stop = state.runs().then(stop);
        stop.into_iter().chain([newest]).collect()
    } else if let Some(wait) = &state.model_wait {
        return StatusWords::Said(wait.words(now, &facts.time_zone, keys, width));
    } else if let Some(progress) = state.storing {
        return StatusWords::Said(format!(
            "Saving your files: {} of {} so far.",
            grouped(progress.stored as u64),
            grouped(progress.files as u64)
        ));
    } else {
        match state.activity {
            Activity::CutOff => vec![scroll(), all_keys()],
            Activity::Idle if state.waits_for_notes() => {
                vec![escape("stay with this model"), all_keys()]
            }
            Activity::Idle => {
                let commands = KeyHint::new("/", "commands");
                let rest = [
                    all_keys(),
                    commands,
                    KeyHint::new(keys.new_line, "new line"),
                ];
                [vec![send(or_read("send"))], opening, rest.to_vec()].concat()
            }
            Activity::Waiting(..) | Activity::Working if let Some(calls) = state.inspecting => {
                let noun = if calls == 1 { "call" } else { "calls" };
                let stops = format!("{} twice", keys.escape);
                let said = format!(
                    "Inspecting the work, {calls} model {noun} so far. Press {stops} to stop."
                );
                return StatusWords::Said(if display_width(&said) > width {
                    format!("{calls} model {noun}. {stops}: stop")
                } else {
                    said
                });
            }
            Activity::Waiting(..) | Activity::Working => {
                let rest = vec![send(or_read("add a message")), all_keys()];
                [vec![stop()], opening, rest].concat()
            }
        }
    })
}

/// The status line: what the keys do on the left, and the meter on the right.
fn status_line(
    state: &State,
    facts: &Facts,
    now: Timestamp,
    width: usize,
    look: &Look,
) -> Line<'static> {
    let theme = &look.theme;
    let margin = || Span::raw(" ".repeat(MARGIN));
    let model = state.model(&facts.model);
    let cache_time = state.cache_time(&facts.model, now);
    let mut parts = meter_parts(state.meter.as_ref(), model, cache_time, theme);
    if let Some(jobs) = jobs_part(state.jobs_running, theme) {
        parts.insert(0, jobs);
    }
    if let Some(helpers) = helpers_part(&state.helpers_running, theme) {
        parts.insert(0, helpers);
    }
    if let Some(mode) = mode_part(who_answers_now(state, &facts.in_force), theme) {
        let before_the_cost = parts.partition_point(|part| part.shows != Shows::Cost);
        parts.insert(before_the_cost, mode);
    }
    if let Some(said) = state.check_said {
        let before_the_cost = parts.partition_point(|part| part.shows != Shows::Cost);
        parts.insert(before_the_cost, check_part(said, theme));
    }
    // The columns beside the meter and a gap of two.
    let beside = |parts: &[MeterPart]| {
        let spans = joined(parts);
        let meter: usize = spans.iter().map(Span::width).sum();
        let gap = if parts.is_empty() { 0 } else { 2 };
        width.saturating_sub(2 * MARGIN + gap + meter)
    };
    let mut spans = vec![margin()];
    let room = width.saturating_sub(2 * MARGIN);
    let words = status_words(state, facts, now, room, &look.keys);
    // One part at a time, since a shorter one may already be enough.
    for index in 0..parts.len() {
        if words.least_width(theme) <= beside(&parts) {
            break;
        }
        if let Some(shorter) = parts[index].shorter.take() {
            parts[index].spans = shorter;
        }
    }
    match words {
        StatusWords::Said(said) => {
            // The one sentence that asks for a decision stands out, as the writing area's bar
            // does.
            let style = if state.stop_armed && !state.quit_armed {
                Style::new().fg(theme.amber).add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(theme.quiet)
            };
            let said = Span::styled(said, style);
            let fits = said.width() <= beside(&parts);
            spans.push(said);
            // Nothing else says this, so the meter gives way to it.
            if !fits {
                return Line::from(spans);
            }
        }
        StatusWords::Keys(keys) => {
            // The first key is the way out of what is on the screen, so the meter gives way to
            // it too, a part at a time and the cost last.
            while first_that_fit(&keys, beside(&parts), theme).is_empty()
                && let Some(first_to_go) = parts.iter().map(|part| part.shows).min()
            {
                parts.retain(|part| part.shows != first_to_go);
            }
            spans.extend(first_that_fit(&keys, beside(&parts), theme));
        }
    }
    let used: usize = spans.iter().map(Span::width).sum();
    let meter = joined(&parts);
    let meter_width: usize = meter.iter().map(Span::width).sum();
    spans.push(Span::raw(" ".repeat(width - MARGIN - used - meter_width)));
    spans.extend(meter);
    Line::from(spans)
}

/// What stands between two parts of the meter.
const METER_GAP: &str = "   ";

/// What a part of the meter shows. The first of these gives way first where there is no room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Shows {
    Cache,
    Context,
    Jobs,
    Helpers,
    Check,
    AllowMode,
    Cost,
    /// It must not be forgotten that nobody is asked, so this goes last.
    BypassMode,
}

/// One part of the meter.
struct MeterPart {
    shows: Shows,
    spans: Vec<Span<'static>>,
    /// What stands in its place where the words on the left need the room.
    shorter: Option<Vec<Span<'static>>>,
}

impl MeterPart {
    /// A part that has no shorter form.
    fn new(shows: Shows, spans: Vec<Span<'static>>) -> MeterPart {
        MeterPart {
            shows,
            spans,
            shorter: None,
        }
    }
}

/// The parts of the meter in a row, each with a gap before the next.
fn joined(parts: &[MeterPart]) -> Vec<Span<'static>> {
    let spans: Vec<_> = parts.iter().map(|part| part.spans.clone()).collect();
    spans.join(&Span::raw(METER_GAP))
}

/// How many background jobs run, as a part of the status line, or none when none does.
fn jobs_part(running: usize, theme: &Theme) -> Option<MeterPart> {
    let words = match running {
        0 => return None,
        1 => "1 job".to_owned(),
        several => format!("{several} jobs"),
    };
    let spans = vec![Span::styled(words, Style::new().fg(theme.teal))];
    Some(MeterPart::new(Shows::Jobs, spans))
}

/// How many helpers run and of which role, as a part of the status line, or none when none does.
fn helpers_part(running: &[HelperRole], theme: &Theme) -> Option<MeterPart> {
    let first = role_name(*running.first()?);
    // All that run at once were asked by one reply, so they are of one role.
    let words = match running.len() {
        1 => format!("1 {first}"),
        several => format!("{several} {first}s"),
    };
    let spans = vec![Span::styled(words, Style::new().fg(theme.teal))];
    Some(MeterPart::new(Shows::Helpers, spans))
}

/// The mode, where the reviewer model answers for the user or nobody is asked. Without this part they
/// answer themselves, unless an older flag said otherwise as the session began.
fn mode_part(when_asked: WhenAsked, theme: &Theme) -> Option<MeterPart> {
    let (shows, words, colour) = match when_asked {
        WhenAsked::Review => (Shows::AllowMode, "allow mode", theme.amber),
        WhenAsked::Bypass => (Shows::BypassMode, "bypass mode", theme.red),
        WhenAsked::Ask | WhenAsked::Wait | WhenAsked::Refuse | WhenAsked::Allow => return None,
    };
    let spans = vec![Span::styled(words, Style::new().fg(colour))];
    Some(MeterPart::new(shows, spans))
}

/// What the last run of the user's check said of the work.
fn check_part(said: CheckSaid, theme: &Theme) -> MeterPart {
    let (said, colour) = match said {
        CheckSaid::Passed => ("passed", theme.green),
        CheckSaid::Failed => ("failed", theme.red),
        CheckSaid::NotRun => ("not run", theme.red),
        CheckSaid::NotKnown => ("not known", theme.amber),
    };
    let spans = vec![
        Span::styled("check ", Style::new().fg(theme.faint)),
        Span::styled(said, Style::new().fg(colour)),
    ];
    MeterPart::new(Shows::Check, spans)
}

/// The parts of the meter: the share of the window in use as a bar and a number, the cache share of the
/// latest call, and the session's cost. A part that is not known is left out. Before the first
/// call, the share and the cost show as nothing used yet.
fn meter_parts(
    row: Option<&MeterRow>,
    model: &ModelFacts,
    cache_time: Option<CacheTime>,
    theme: &Theme,
) -> Vec<MeterPart> {
    let faint = Style::new().fg(theme.faint);
    let quiet = Style::new().fg(theme.quiet);
    let mut parts = Vec::new();
    let window_share = match row {
        Some(row) => row.window_share,
        None if model.window_known => Some(0.0),
        None => None,
    };
    if let Some(share) = window_share {
        // The bar lights halves of a cell, as close to the share as they get, so it says
        // what the number says.
        let halves = share_halves(share);
        let (full, half) = (halves / 2, halves % 2);
        let spans = vec![
            Span::styled("context ", faint),
            Span::styled(marks::METER.repeat(full), Style::new().fg(theme.teal)),
            Span::styled(marks::METER_HALF.repeat(half), Style::new().fg(theme.teal)),
            Span::styled(
                marks::METER.repeat(usize::from(METER_CELLS) - full - half),
                Style::new().fg(theme.rail),
            ),
            Span::styled(format!(" {}", window_percent(share)), quiet),
        ];
        // The time the cache lasts takes room that a narrow window has no more of, and the number
        // says what the bar does.
        let without_the_bar = vec![
            Span::styled("context ", faint),
            Span::styled(window_percent(share), quiet),
        ];
        parts.push(MeterPart {
            shows: Shows::Context,
            spans,
            shorter: cache_time.map(|_| without_the_bar),
        });
    }
    parts.extend(cache_part(row, cache_time, theme));
    let cost = match row {
        Some(row) => row.session_cost_usd,
        None if model.prices.is_some() => Some(0.0),
        None => None,
    };
    if let Some(cost) = cost {
        let spans = vec![
            Span::styled("cost ", faint),
            Span::styled(dollars(cost), quiet),
        ];
        parts.push(MeterPart::new(Shows::Cost, spans));
    }
    parts
}

/// The cache share of the latest call and how long the cache still lasts, or none when neither is
/// known.
///
/// The time stands alone where there is little room and after a call that brought no share. So does
/// the word that the cache has expired, since the share says nothing of the next call then.
fn cache_part(row: Option<&MeterRow>, time: Option<CacheTime>, theme: &Theme) -> Option<MeterPart> {
    let share = row.and_then(|row| Some(cache_spans(row.cache_read_share?, row.cold, theme)));
    let Some(time) = time else {
        return share.map(|share| MeterPart::new(Shows::Cache, share));
    };
    let faint = Style::new().fg(theme.faint);
    let colour = if time.is_running_out() {
        theme.amber
    } else {
        theme.quiet
    };
    let words = Span::styled(time.words(), Style::new().fg(colour));
    let alone = vec![Span::styled("cache ", faint), words.clone()];
    let (CacheTime::Left { .. }, Some(mut spans)) = (time, share) else {
        return Some(MeterPart::new(Shows::Cache, alone));
    };
    spans.extend([Span::styled(", ", faint), words]);
    Some(MeterPart {
        shows: Shows::Cache,
        spans,
        shorter: Some(alone),
    })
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
                    " after shortening the context".to_owned()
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
pub(crate) mod tests {
    use halter_core::model::ModelProgress;
    use std::fmt::Write as _;

    use crate::ui::gate_question::{HOSTS_REFUSED, STOPPED};
    use crate::ui::model_wait::ModelWait;
    use crate::ui::push_question::tests::{plain_push, risky_push};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::style::Color;

    use super::*;
    use crate::held_prompts::HeldPrompts;
    use crate::hub_work::tests::{made_up_came, made_up_loading};
    use crate::hub_work::{HubAnswer, HubAsk, HubWork};
    use crate::model_choices::ModelChoices;
    use crate::model_choices::tests::{
        made_up_choices, made_up_choices_with_keys_to_add, made_up_choices_with_servers,
    };
    use crate::open_models::NoOffer;
    use crate::open_models::tests::{
        made_up_changed_offer, made_up_downloads, made_up_offer, made_up_search,
        made_up_unknown_offer,
    };
    use crate::skill_commands::SkillCommand;
    use crate::stored_keys::MissingKey;
    use crate::ui::changes_page::tests::some_changes;
    use crate::ui::glyphs::Glyphs;
    use crate::ui::item_lines::tests::LAID_OUT;
    use crate::ui::key_names::MAC;
    use crate::ui::layout::{Heading, View};
    use crate::ui::listed_helpers::tests::a_record_with_helpers;
    use crate::ui::model_page::BesideTheAdvisor;
    use crate::ui::named_files::{Answer, NamedFile};
    use crate::ui::note_words::made_up_notes;
    use crate::ui::pages_page::tests::{here, made_up_pages};
    use crate::ui::pages_page::{Copy, Edited, PagesAsk, WayIn};
    use crate::ui::sample::{
        a_long_conversation, a_run_of_three_parts, call_finished, changed_files, changed_to,
        command_started, delta, edit_started, inspection, job_ended, job_exit, job_started, line,
        own_call_started, prompt_ended, prompt_started, reply, reply_with_calls, search_started,
        session_of, session_started, session_started_in, turn_started, two_faults,
    };
    use crate::ui::screen_fixture::{assert_fixture, fills, text};
    use crate::ui::settings::Setting;
    use crate::ui::settings_page::PolicyFile;
    use crate::ui::settings_page::tests::{file as policy_file, in_force};
    use crate::ui::state::{Action, ModelsAsk, NotesAsk, ScreenAction, SettingsAsk};
    use crate::ui::theme::{ColourSupport, DARK, LIGHT, ThemeName};
    use crate::ui::to_open::ToOpen;
    use halter_core::checkpoint_store::snapshot::SnapshotProgress;
    use halter_core::checkpoint_store::snapshot_note::{LeftOut, LeftOutReason};
    use halter_core::checkpoint_store::store_summary::StoreSummary;
    use halter_core::event::{self, Entry};
    use halter_core::file_reader::request::{FileKind, PictureFormat, PixelSize, WrittenPicture};
    use halter_core::job_ending::JobEnding;
    use halter_core::model_list::ModelList;
    use halter_core::notes::NoteAnswer;
    use halter_core::page_comments::{PageComment, PageComments};
    use halter_core::page_store::PageList;
    use halter_core::peak_hours::{PeakHours, TimeOfDay};
    use halter_core::picked_file::{NotPicked, PickedFile};
    use halter_core::policy::PolicyChange;
    use halter_core::profile::{LongPromptPrices, Prices};
    use halter_core::receipt::{
        LeftAlonePath, LeftAloneReason, Receipt, RestoreAction, RestoredPath, StoppedJob,
    };
    use halter_core::rewind::checkbox_file::{CheckboxFile, ItemAtTheEnd, ItemsAtTheEnd, Tick};
    use halter_core::rewind::part_changes::{ChangedFile, ChangedLines, PartChanges};
    use halter_core::session::Event;
    use halter_core::sha256::sha256_hex;
    use halter_core::shown_page::PageKind;
    use halter_core::tool_word::ToolWord;
    use halter_core::workspace_path::WorkspacePath;
    use halter_models::{CacheLife, KNOWN_PROVIDERS, ModelFileError};
    use serde_json::json;

    pub(crate) fn facts() -> Facts {
        Facts {
            version: "0.2.0".to_owned(),
            model: ModelFacts {
                id: "deepseek-flash".to_owned(),
                window_known: true,
                prices: Some(Prices {
                    input: 0.14,
                    output: 0.28,
                    cache_read: 0.0,
                    cache_write: 0.0,
                    long_prompts: Vec::new(),
                    peak_hours: Vec::new(),
                }),
                reads_pictures: Some(true),
                cache_life: None,
            },
            model_from: "Set in ~/.halter/profile.toml.".to_owned(),
            folder: "~/code/dates".to_owned(),
            workspace: PathBuf::from("/home/dev/code/dates"),
            branch: Some("main".to_owned()),
            session_id: "0193f2a1-6c1e-7b3a-9d2f-4e5a6b7c8d90".to_owned(),
            meter_command: "halter meter 0193f2a1-6c1e-7b3a-9d2f-4e5a6b7c8d90".to_owned(),
            in_force: in_force(),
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
        drawn_by(state, &facts(), width, height, now)
    }

    /// `state` drawn in a session that goes by `facts`.
    fn drawn_by(state: &mut State, facts: &Facts, width: u16, height: u16, now: &str) -> Buffer {
        let mut terminal =
            Terminal::new(TestBackend::new(width, height)).expect("a test backend never fails");
        terminal
            .draw(|frame| draw(frame, state, facts, &LOOK.keys, at(now)))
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

    /// A store that leaves an ignored folder out.
    fn store_known() -> Event {
        Event::CheckpointStore(Ok(Some(Box::new(StoreSummary {
            files: 1_240,
            left_out: vec![LeftOut {
                path: WorkspacePath::new("node_modules").expect("the path is inside"),
                reason: LeftOutReason::IgnoredFolder,
            }],
            unnamed: 0,
            not_watched: 0,
            bytes: 7 << 20,
            oldest_second: Some(
                (at("00:00.000") - jiff::SignedDuration::from_hours(50)).as_second(),
            ),
        }))))
    }

    #[test]
    fn the_start_screen_says_what_the_project_the_model_and_the_checkpoints_mean() {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(store_known());
        let buffer = drawn(&mut state, 100, 38, "00:00.000");
        assert_fixture("start", &buffer);
        // The bar is green: it is the user's turn.
        assert_eq!(colour_at(&buffer, 3, 34), (DARK.green, DARK.writing_fill));
    }

    #[test]
    fn a_new_session_says_where_the_one_before_it_is() {
        let mut state = State::new();
        state.start_says = vec![
            crate::ui::new_session("/resume"),
            crate::ui::NO_LONGER_READ_ONLY.to_owned(),
            crate::ui::NO_LONGER_IN_THE_SANDBOX.to_owned(),
        ];
        state.take_event(session_started());
        assert_fixture("new-session", &drawn(&mut state, 100, 38, "00:00.000"));
        state.start_says.truncate(2);
        let small = text(&drawn(&mut state, 40, 16, "00:00.000"));
        assert!(small.contains("This is a new session."), "{small}");
    }

    #[test]
    fn the_start_table_wraps_its_sentences_in_a_narrow_window() {
        let mut state = State::new();
        assert_fixture("start-60", &drawn(&mut state, 60, 38, "00:00.000"));
        let narrow = text(&drawn(&mut state, 44, 38, "00:00.000"));
        assert!(narrow.contains("deepseek-flash"), "{narrow}");
        assert!(narrow.contains("so /rewind can undo"), "{narrow}");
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
        assert!(text(&buffer).contains("waiting for the model, 3s"));
        let row = writing_rows(&buffer)[0];
        assert_eq!(colour_at(&buffer, 3, row).0, DARK.amber);
    }

    #[test]
    fn a_model_on_this_machine_says_what_it_does_until_its_reply_begins() {
        let mut state = waiting();
        let mut row_after = |progress| {
            state.take_event(Event::ModelProgress(progress));
            text(&drawn(&mut state, 100, 38, "00:03.900"))
        };
        let reading = |read| ModelProgress::Reading {
            read,
            tokens: 48_000,
        };
        for (progress, words) in [
            (ModelProgress::Loading, "loading the model, 3s"),
            (reading(0), "processing the prompt, 0%, 3s"),
            (reading(47_999), "processing the prompt, 99%, 3s"),
            (reading(48_000), "waiting for the model, 3s"),
        ] {
            let screen = row_after(progress);
            assert!(screen.contains(words), "{screen}");
        }
        state.take_event(delta("Done"));
        state.take_event(Event::ModelProgress(ModelProgress::Loading));
        let screen = text(&drawn(&mut state, 100, 38, "00:04.000"));
        assert!(!screen.contains("loading the model"), "{screen}");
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
            last.ends_with("context ━━━━━━━━ 2%   cache 96%   cost $0.0041"),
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
        assert!(last.contains("cache 2% cold after a 7m pause"), "{last:?}");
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
        assert!(
            last.contains("cache 2% cold after shortening the context"),
            "{last:?}"
        );
    }

    #[test]
    fn the_header_and_the_status_line_go_by_the_model_the_session_changed_to() {
        let mut state = State::new();
        state.take_event(session_started());
        let before = text(&drawn(&mut state, 100, 38, "00:50.000"));
        assert!(before.contains("model deepseek-flash"), "{before}");
        assert!(before.contains("cost $0.0000"), "{before}");
        let profile = json!({"schema_version": 1, "model": {
            "provider": "anthropic", "id": "claude-opus-5-5", "effort": "high",
            "max_output_tokens": 64_000,
        }});
        let change = json!({"sha256": "a".repeat(64), "settings": profile});
        state.take_event(line(
            1,
            "00:51.000",
            "session_changed",
            json!({"profile": change}),
        ));

        let after = text(&drawn(&mut state, 100, 38, "00:52.000"));

        assert!(after.contains("model claude-opus-5-5"), "{after}");
        assert!(!after.contains("deepseek-flash"), "{after}");
        let last = after.lines().last().unwrap();
        assert!(
            !last.contains("cost") && !last.contains("context"),
            "{last}"
        );
        state.page = Some(Page::Status);
        let page = text(&drawn(&mut state, 100, 38, "00:52.000"));
        assert!(page.contains("the profile has no prices"), "{page}");
    }

    #[test]
    fn the_status_line_leaves_out_what_the_profile_cannot_tell() {
        let mut state = State::new();
        let mut terminal = Terminal::new(TestBackend::new(100, 38)).expect("never fails");
        let mut unknown = facts();
        unknown.model.window_known = false;
        unknown.model.prices = None;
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

        assert!(status(5_000).starts_with("   Saving your files: 5,000 of 15,000 so far."));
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
                .starts_with("   return send   ? all keys   / commands")
        );
        state.quit_armed = true;
        let armed = text(&drawn(&mut state, 100, 38, "00:50.000"));
        assert!(
            armed
                .lines()
                .last()
                .unwrap_or_default()
                .starts_with("   Press ⌃C again to quit.")
        );
        let mut busy = waiting();
        let working = text(&drawn(&mut busy, 100, 38, "00:01.000"));
        assert!(
            working
                .lines()
                .last()
                .unwrap_or_default()
                .starts_with("   esc esc stop   return add a message   ? all keys  ")
        );
        assert!(working.contains("Add a message. Halter reads it after this step."));
        busy.take_key(KeyEvent::from(KeyCode::Esc));
        let stopping = text(&drawn(&mut busy, 100, 38, "00:01.000"));
        assert!(
            stopping
                .lines()
                .last()
                .unwrap_or_default()
                .starts_with("   Press esc again to stop.  ")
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
    fn the_start_table_ends_at_its_right_edge_or_a_column_before_the_margin() {
        assert_eq!(Table::fitting(200).right, TABLE_RIGHT);
        assert_eq!(Table::fitting(60).right, 56);
    }

    #[test]
    fn the_header_drops_the_models_label_and_then_its_name_when_they_do_not_fit() {
        let left = "   ◆ halter   ~/code/dates  on branch main";
        let fits = display_width(left) + 2 + display_width("model deepseek-flash") + MARGIN;
        let width_of = |line: &Line| line.spans.iter().map(Span::width).sum::<usize>();
        let wide = header(&facts(), &facts().model, fits, &DARK);
        assert_eq!(width_of(&wide), fits - MARGIN);
        assert!(wide.to_string().ends_with("  model deepseek-flash"));
        let without_its_label = header(&facts(), &facts().model, fits - 1, &DARK).to_string();
        assert!(!without_its_label.contains("model"));
        assert!(without_its_label.ends_with("  deepseek-flash"));
        let label = display_width("model ");
        let narrowest = header(&facts(), &facts().model, fits - label, &DARK).to_string();
        assert_eq!(narrowest, format!("{left}  deepseek-flash"));
        let narrower = header(&facts(), &facts().model, fits - label - 1, &DARK).to_string();
        assert_eq!(narrower, left);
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
    fn a_long_value_in_the_start_table_goes_on_in_the_next_row() {
        let table = Table::fitting(44);
        let rows = table.row("Model", "a-model-with-a-very-long-name", "Set here.", &DARK);
        let rows: Vec<String> = rows.iter().map(Line::to_string).collect();

        assert_eq!(
            rows,
            [
                "       Model        │ a-model-with-a-very",
                "                    │ -long-name",
                "                    │ Set here."
            ]
        );
        assert_eq!(display_width(&rows[0]), table.right + 1);
    }

    #[test]
    fn the_status_line_tells_of_a_wait_for_the_model_in_every_view() {
        for view in [View::Summary, View::Steps, View::Full] {
            let mut state = finished();
            state.view = view;
            state.model_wait = Some(ModelWait {
                server: "DeepSeek".to_owned(),
                since: at("02:00.000"),
                next_try_at: at("20:00.000"),
            });
            let line = status_line(&state, &facts(), at("17:00.000"), 80, &LOOK).to_string();
            assert_eq!(
                line.trim_end(),
                "   Waiting for DeepSeek since 09:02, next try in 3m. esc esc stops it."
            );
        }
    }

    #[test]
    fn only_the_sentence_that_asks_for_a_second_press_to_stop_stands_out() {
        let style = |change: fn(&mut State)| {
            let mut state = finished();
            change(&mut state);
            status_line(&state, &facts(), at("00:00.000"), 100, &LOOK).spans[1].style
        };
        let quiet = Style::new().fg(DARK.quiet);
        let amber = Style::new().fg(DARK.amber).add_modifier(Modifier::BOLD);
        assert_eq!(style(|state| state.stop_armed = true), amber);
        assert_eq!(style(|state| state.quit_armed = true), quiet);
        assert_eq!(style(|state| state.note = Some("Copied.".into())), quiet);
    }

    /// What the screen is told of a session whose provider keeps an unused cache so long.
    fn facts_with(life: CacheLife) -> Facts {
        let mut facts = facts();
        facts.model.cache_life = Some(life);
        facts
    }

    const FIVE_MINUTES: CacheLife = CacheLife::Exactly(Duration::from_mins(5));

    #[test]
    fn the_status_line_counts_down_to_when_the_cache_expires() {
        let state = finished();
        let line = |life, now: &str| status_line(&state, &facts_with(life), at(now), 100, &LOOK);
        let colour = |line: &Line, words: &str| {
            let span = line.spans.iter().find(|span| span.content == words);
            span.expect("the words have a span of their own").style.fg
        };

        let counting = line(FIVE_MINUTES, "00:42.000");
        assert!(
            counting
                .to_string()
                .ends_with("context ━━━━━━━━ 2%   cache 96%, 4m left   cost $0.0041"),
            "{counting}"
        );
        assert_eq!(colour(&counting, "96%"), Some(DARK.green));
        assert_eq!(colour(&counting, "4m left"), Some(DARK.quiet));

        let last_minute = line(FIVE_MINUTES, "04:22.010");
        assert_eq!(colour(&last_minute, "38s left"), Some(DARK.amber));

        let expired = line(FIVE_MINUTES, "07:00.000");
        assert!(
            expired
                .to_string()
                .ends_with("2%   cache expired   cost $0.0041"),
            "{expired}"
        );
        assert_eq!(colour(&expired, "expired"), Some(DARK.quiet));

        let promised = line(CacheLife::AtLeast(Duration::from_mins(5)), "07:00.000");
        assert!(
            promised
                .to_string()
                .ends_with("2%   cache may be gone   cost $0.0041"),
            "{promised}"
        );
    }

    #[test]
    fn the_countdown_stays_after_a_call_that_brought_no_tokens() {
        let mut state = finished();
        let failed = serde_json::json!({
            "turn": 1, "attempt": 1, "failure": {"kind": "overloaded"}, "retry_in_ms": null,
            "usage": null, "cost_usd": null
        });
        state.take_event(prompt_started(5, "01:00.000", "and the leap years?"));
        state.take_event(turn_started(6, "01:00.010"));
        state.take_event(line(7, "01:03.000", "model_call_failed", failed));
        state.take_event(prompt_ended(8, "01:04.000"));

        let status = status_line(
            &state,
            &facts_with(FIVE_MINUTES),
            at("01:10.000"),
            100,
            &LOOK,
        );

        let status = status.to_string();
        assert!(status.contains("   cache 3m left"), "{status}");
    }

    #[test]
    fn a_narrow_window_has_room_for_the_time_the_cache_lasts_and_the_first_two_keys() {
        let mut state = finished();
        let facts = facts_with(FIVE_MINUTES);
        let line = |state: &State, width| {
            status_line(state, &facts, at("00:42.000"), width, &LOOK).to_string()
        };
        let keys = "   return send   ? all keys";
        let forms = [
            "context ━━━━━━━━ 2%   cache 96%, 4m left   cost $0.0041",
            "context 2%   cache 96%, 4m left   cost $0.0041",
            "context 2%   cache 4m left   cost $0.0041",
        ];
        for (index, meter) in forms.iter().enumerate() {
            let width = display_width(keys) + 2 + display_width(meter) + MARGIN;
            assert_eq!(line(&state, width), format!("{keys}  {meter}"));
            if let Some(shorter) = forms.get(index + 1) {
                let narrower = line(&state, width - 1);
                assert!(narrower.starts_with(keys), "{narrower}");
                assert!(narrower.ends_with(&format!("  {shorter}")), "{narrower}");
            }
        }

        // A sentence takes the room it needs in the same way.
        state.note = Some("x".repeat(40));
        let width = MARGIN + 40 + 2 + display_width(forms[0]) + MARGIN;
        assert!(line(&state, width).ends_with(forms[0]));
        assert!(line(&state, width - 1).ends_with(&format!("  {}", forms[1])));
    }

    #[test]
    fn slash_status_says_what_a_call_costs_once_the_cache_has_expired() {
        let mut state = finished();
        state.take_event(store_known());
        typed(&mut state, "/status");
        press(&mut state, &[ENTER]);
        let facts = facts_with(FIVE_MINUTES);
        for (name, width, height, now) in [
            ("status-cache-time", 100, 30, "00:42.000"),
            ("status-cache-time-80", 80, 24, "00:42.000"),
            ("status-cache-time-40", 40, 40, "00:42.000"),
            ("status-cache-expired", 100, 30, "07:00.000"),
        ] {
            let mut terminal =
                Terminal::new(TestBackend::new(width, height)).expect("the test screen opens");
            terminal
                .draw(|frame| draw(frame, &mut state, &facts, &MAC, at(now)))
                .expect("the test screen draws");
            assert_fixture(name, terminal.backend().buffer());
        }
    }

    #[test]
    fn a_long_conversation_out_of_the_cache_is_read_again_at_the_long_prompts_price() {
        let state = finished();
        let used = state.cache_use.expect("the call used the cache");
        let said = |over_tokens| {
            let mut facts = facts_with(FIVE_MINUTES);
            let prices = facts.model.prices.as_mut().expect("the model has prices");
            // At a million dollars per million tokens, the cost is the count.
            prices.long_prompts.push(LongPromptPrices {
                over_tokens,
                input: 1_000_000.0,
                output: 0.0,
                cache_read: 0.0,
                cache_write: 0.0,
            });
            cache_time_on_the_page(&state, &facts, at("07:00.000")).expect("the cache has a time")
        };
        let long = format!("about ${}.0000 more", used.request_tokens);
        // The next request is longer than the last by the reply, which had 60 tokens.
        let next = used.request_tokens + 60;
        assert!(said(next - 1).contains(&long), "{long}");
        assert!(!said(next).contains(&long), "{long}");
    }

    #[test]
    fn a_conversation_out_of_the_cache_is_read_again_at_the_price_of_a_peak_hour() {
        let state = finished();
        let used = state.cache_use.expect("the call used the cache");
        let mut facts = facts_with(FIVE_MINUTES);
        let day = at("07:00.000").to_zoned_datetime(jiff::tz::TimeZone::UTC);
        let prices = facts.model.prices.as_mut().expect("the model has prices");
        // At a million dollars per million tokens, the cost is the count.
        (prices.input, prices.cache_read, prices.cache_write) = (1_000_000.0, 0.0, 0.0);
        let more_at = |facts: &Facts| {
            cache_time_on_the_page(&state, facts, at("07:00.000")).expect("the cache has a time")
        };
        let usual = format!("about ${}.0000 more", used.request_tokens);
        assert!(more_at(&facts).contains(&usual), "{usual}");

        let prices = facts.model.prices.as_mut().expect("the model has prices");
        prices.peak_hours.push(PeakHours {
            days: vec![day.date().weekday().into()],
            from: TimeOfDay::START,
            to: TimeOfDay::END,
            factor: 2.0,
        });
        let twice = format!("about ${}.0000 more", used.request_tokens * 2);
        assert!(more_at(&facts).contains(&twice), "{twice}");
    }

    #[test]
    fn the_status_line_keeps_the_meter_and_as_many_keys_as_fit_beside_it() {
        let state = finished();
        let meter = "context ━━━━━━━━ 2%   cache 96%   cost $0.0041";
        let line =
            |width: usize| status_line(&state, &facts(), at("00:00.000"), width, &LOOK).to_string();
        let mut hints = vec!["return send", "? all keys", "/ commands", "⌃J new line"];
        while hints.len() > 1 {
            let left = format!("   {}", hints.join("   "));
            let both = display_width(&left) + 2 + display_width(meter) + MARGIN;
            assert_eq!(line(both), format!("{left}  {meter}"));
            assert_eq!(display_width(&line(both - 1)), both - 1 - MARGIN);
            assert!(!line(both - 1).contains(hints.pop().unwrap()));
        }
        // The meter gives way to the last key, a part at a time.
        for (meter, less) in [
            (meter, "context ━━━━━━━━ 2%   cost $0.0041"),
            ("context ━━━━━━━━ 2%   cost $0.0041", "cost $0.0041"),
        ] {
            let both = display_width("   return send  ") + display_width(meter) + MARGIN;
            assert_eq!(line(both), format!("   return send  {meter}"));
            let narrower = line(both - 1);
            assert!(narrower.starts_with("   return send  "), "{narrower}");
            assert!(narrower.ends_with(&format!("  {less}")), "{narrower}");
            assert_eq!(display_width(&narrower), both - 1 - MARGIN);
        }
        assert_eq!(line(30), "   return send   ? all keys");
    }

    #[test]
    fn what_just_happened_takes_the_place_of_a_meter_it_does_not_fit_beside() {
        let mut state = finished();
        state.note = Some("Sent the latest reply to the clipboard.".to_owned());
        let line =
            |width: usize| status_line(&state, &facts(), at("00:00.000"), width, &LOOK).to_string();

        assert!(line(100).contains("cost $0.0041"), "{}", line(100));
        assert_eq!(line(60), "   Sent the latest reply to the clipboard.");
    }

    #[test]
    fn the_verdict_of_the_check_stands_before_the_cost_and_outlasts_the_context() {
        let mut state = finished();
        for (verdict, said) in [
            (CheckSaid::Passed, "check passed   cost $0.0041"),
            (CheckSaid::Failed, "check failed   cost $0.0041"),
            (CheckSaid::NotRun, "check not run   cost $0.0041"),
            (CheckSaid::NotKnown, "check not known   cost $0.0041"),
        ] {
            state.check_said = Some(verdict);
            let line = |width: usize| {
                status_line(&state, &facts(), at("00:00.000"), width, &LOOK).to_string()
            };

            assert!(line(100).trim_end().ends_with(said), "{}", line(100));
            assert!(line(100).contains("context "), "{}", line(100));
            assert!(line(100).contains("cache "), "{}", line(100));
            let narrow = line(50);
            assert!(narrow.trim_end().ends_with(said), "{narrow}");
            assert!(!narrow.contains("context "), "{narrow}");
            let narrowest = line(34);
            assert!(narrowest.contains("cost "), "{narrowest}");
            assert!(!narrowest.contains("check "), "{narrowest}");
        }
    }

    #[test]
    fn the_start_page_shows_the_check_while_there_is_one() {
        let mut state = State::new();
        state.take_event(session_started());
        let page = |state: &State| {
            let lines = start_lines(&facts(), state, 100, &LOOK);
            lines.iter().map(Line::to_string).collect::<String>()
        };
        for (seq, check, shown) in [
            (1, serde_json::json!({"command": "make test"}), true),
            (2, serde_json::json!("off"), false),
        ] {
            let fields = serde_json::json!({ "check": check });
            state.take_event(line(seq, "00:01.000", "session_changed", fields));
            assert_eq!(
                page(&state).contains("Check        │ make test"),
                shown,
                "{}",
                page(&state)
            );
            assert_eq!(page(&state).contains("Halter runs it before"), shown);
        }
    }

    #[test]
    fn the_meter_starts_with_its_first_part() {
        let spans = joined(&meter_parts(None, &facts().model, None, &DARK));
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
            let spans = joined(&meter_parts(Some(&row), &facts().model, None, &DARK));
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
        // It is not listed as waiting any more.
        assert_eq!(drawn_text.matches('↳').count(), 1, "{drawn_text}");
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
            colour_at(&buffer, 11, 37).0,
            DARK.quiet,
            "what a key does is quiet with nothing to decide"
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
            "   ↳  check every date format the module ac…  Halter reads it after this step"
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
        state.view = View::Steps;
        drawn(&mut state, 100, 14, "00:50.000");

        state.take_key(KeyEvent::from(KeyCode::PageUp));

        assert!(state.scrolled_to.is_some());
        assert_fixture("run-scrolled", &drawn(&mut state, 100, 14, "00:50.000"));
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

    /// Drags with the left button from one column and row to another.
    fn drag(state: &mut State, from: (u16, u16), to: (u16, u16)) {
        let left = MouseButton::Left;
        state.take_mouse(mouse(MouseEventKind::Down(left), from.0, from.1), at_ms(0));
        state.take_mouse(mouse(MouseEventKind::Drag(left), to.0, to.1), at_ms(10));
        state.take_mouse(mouse(MouseEventKind::Up(left), to.0, to.1), at_ms(20));
    }

    fn click(state: &mut State, column: u16, row: u16) {
        drag(state, (column, row), (column, row));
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
            Some("Sent the selection to the clipboard.")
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
    fn the_icon_beside_a_prompt_a_reply_or_a_command_copies_it() {
        let folder = Folder::new("icons");
        let mut state = finished_run(&folder);
        for view in [View::Steps, View::Full] {
            state.view = view;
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
                    Some(format!("Sent {what} to the clipboard.").as_str())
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

    fn row_with(screen: &str, words: &str) -> u16 {
        let row = screen.lines().position(|line| line.contains(words));
        u16::try_from(row.unwrap_or_else(|| panic!("no row with {words}:\n{screen}"))).unwrap()
    }

    /// Where the arrow is in the row with these `words`.
    fn arrow_at(screen: &str, words: &str) -> (u16, u16) {
        let row = row_with(screen, words);
        let line = screen.lines().nth(usize::from(row)).unwrap_or_default();
        let column = line.chars().position(|mark| matches!(mark, '▸' | '▾'));
        let column = column.unwrap_or_else(|| panic!("no arrow beside {words}:\n{screen}"));
        (u16::try_from(column).unwrap(), row)
    }

    fn click_step(state: &mut State, (column, row): (u16, u16), ms: i64) {
        let left = MouseButton::Left;
        state.take_mouse(mouse(MouseEventKind::Down(left), column, row), at_ms(ms));
        state.take_mouse(mouse(MouseEventKind::Up(left), column, row), at_ms(ms + 20));
    }

    #[test]
    fn clicking_a_command_or_edit_only_opens_that_step() {
        let folder = Folder::new("disclosure");
        let mut state = finished_run(&folder);
        state.view = View::Steps;
        let screen = |state: &mut State| text(&drawn(state, 100, 35, "00:50.000"));
        let before = screen(&mut state);
        let test = arrow_at(&before, "python3 -m pytest tests/test_dates.py");
        assert!(!before.contains("AssertionError"));
        assert!(!before.contains("if day >"));
        click_step(&mut state, test, 0);
        let opened = screen(&mut state);
        assert!(opened.contains("AssertionError"), "{opened}");
        assert!(!opened.contains("   │  ......"), "{opened}");
        assert!(!opened.contains("if day >"), "{opened}");
        assert!(opened.lines().any(|line| line.contains("▾ $")), "{opened}");
        assert_eq!(state.view, View::Steps);
        click_step(&mut state, arrow_at(&opened, "▾ $"), 100);
        let closed = screen(&mut state);
        assert!(!closed.contains("▾ $"), "{closed}");

        let edit = row_with(&closed, "± src/dates.py");
        click_step(&mut state, (10, edit), 200);
        assert!(state.time_passed(at_ms(800)));
        let edited = screen(&mut state);
        assert!(edited.contains("if day >"), "{edited}");
        assert!(!edited.contains("......"), "{edited}");
        assert!(edited.lines().any(|line| line.contains("▾ ±")), "{edited}");
    }

    fn helper_and_job() -> State {
        let mut state = State::new();
        state.view = View::Steps;
        let helper = own_call_started(
            2,
            "00:01.000",
            "helper",
            (
                "explore",
                &json!({
                    "question": "Find where Halter prints its tool calls.\nHELPER-QUESTION-DETAIL",
                }),
            ),
        );
        let wait = own_call_started(
            4,
            "00:03.000",
            "wait",
            ("job", &json!({"action": "wait", "job": 17})),
        );
        for event in [
            session_started(),
            prompt_started(1, "00:00.000", "Check Halter's steps"),
            helper,
            call_finished(
                3,
                "00:02.000",
                "helper",
                "completed",
                "HELPER-ANSWER-DETAIL",
                None,
                Some(1000),
            ),
            wait,
            call_finished(
                5,
                "00:04.000",
                "wait",
                "completed",
                "Job 17 (scripts/check.sh) ended after 19s with exit code 101.\nJOB-OUTPUT-DETAIL",
                None,
                Some(1000),
            ),
            prompt_ended(6, "00:05.000"),
        ] {
            state.take_event(event);
        }
        state
    }

    #[test]
    fn a_helper_question_and_a_job_result_open_independently() {
        let mut state = helper_and_job();
        let screen = |state: &mut State| text(&drawn(state, 80, 26, "00:07.000"));
        let brief = screen(&mut state);
        for hidden in [
            "HELPER-QUESTION-DETAIL",
            "HELPER-ANSWER-DETAIL",
            "JOB-OUTPUT-DETAIL",
        ] {
            assert!(!brief.contains(hidden), "{brief}");
        }
        let job_end = row_with(&brief, "job exited with code 101");
        let line = brief.lines().nth(usize::from(job_end)).unwrap();
        let mark = line.chars().position(|mark| mark == '✗').unwrap();
        let buffer = drawn(&mut state, 80, 26, "00:07.000");
        assert_eq!(
            colour_at(&buffer, u16::try_from(mark).unwrap(), job_end).0,
            DARK.red
        );
        let job = arrow_at(&brief, "Wait for job 17");
        click_step(&mut state, job, 0);
        let open = screen(&mut state);
        assert!(open.contains("JOB-OUTPUT-DETAIL"), "{open}");
        assert!(!open.contains("HELPER-QUESTION-DETAIL"), "{open}");
        click_step(&mut state, arrow_at(&open, "Wait for job 17"), 100);
        let closed = screen(&mut state);
        assert!(!closed.contains("JOB-OUTPUT-DETAIL"), "{closed}");
        click_step(&mut state, arrow_at(&closed, "◇ explore"), 200);
        let open = screen(&mut state);
        assert!(
            open.contains("HELPER-QUESTION-DETAIL") && open.contains("HELPER-ANSWER-DETAIL"),
            "{open}"
        );
        assert!(!open.contains("JOB-OUTPUT-DETAIL"), "{open}");
    }

    #[test]
    fn two_quick_clicks_on_different_headings_open_both_steps() {
        let mut state = helper_and_job();
        let brief = text(&drawn(&mut state, 80, 26, "00:07.000"));
        click_step(&mut state, (7, row_with(&brief, "◇ explore")), 0);
        click_step(&mut state, (7, row_with(&brief, "Wait for job 17")), 100);
        assert!(state.time_passed(at_ms(800)));
        let open = text(&drawn(&mut state, 80, 26, "00:07.000"));
        assert!(open.contains("HELPER-ANSWER-DETAIL"), "{open}");
        assert!(open.contains("JOB-OUTPUT-DETAIL"), "{open}");
    }

    fn three_steps() -> State {
        steps_that_print(&[
            ("alpha", "ALPHA-FIRST\nALPHA-SECOND"),
            ("bravo", "BRAVO-DETAIL"),
            ("charlie", "CHARLIE-DETAIL"),
        ])
    }

    /// A prompt with one step for each of these names, which prints the text beside it.
    fn steps_that_print(steps: &[(&str, &str)]) -> State {
        let mut state = State::new();
        state.view = View::Steps;
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "Check all three steps"));
        for ((name, output), seq) in steps.iter().zip((2..).step_by(2)) {
            state.take_event(command_started(
                seq,
                "00:01.000",
                name,
                &format!("make {name}"),
            ));
            state.take_event(call_finished(
                seq + 1,
                "00:02.000",
                name,
                "completed",
                &format!("exit code 0\n{output}"),
                Some(0),
                None,
            ));
        }
        let end = 2 + 2 * u64::try_from(steps.len()).unwrap();
        state.take_event(prompt_ended(end, "00:03.000"));
        state
    }

    #[test]
    fn reflow_between_press_and_release_does_not_open_a_different_step() {
        let mut state = steps_that_print(&[
            ("alpha", "ALPHA-FIRST\nALPHA-SECOND\nALPHA-THIRD"),
            ("bravo", "BRAVO-DETAIL"),
            ("charlie", "CHARLIE-DETAIL"),
            ("delta", "DELTA-DETAIL"),
            ("echo", "ECHO-DETAIL"),
        ]);
        let screen = |state: &mut State| text(&drawn(state, 80, 22, "00:04.000"));
        let before = screen(&mut state);
        click_step(&mut state, (7, row_with(&before, "$ make alpha")), 0);
        let (arrow, at) = arrow_at(&before, "make echo");
        let left = MouseButton::Left;
        state.take_mouse(mouse(MouseEventKind::Down(left), arrow, at), at_ms(510));
        assert!(state.time_passed(at_ms(530)));
        let shifted = screen(&mut state);
        assert_eq!(row_with(&shifted, "make bravo"), at, "{shifted}");
        state.take_mouse(mouse(MouseEventKind::Up(left), arrow, at), at_ms(540));
        let after = screen(&mut state);
        assert!(after.contains("ALPHA-FIRST"), "{after}");
        assert!(
            !after.contains("BRAVO-DETAIL") && !after.contains("ECHO-DETAIL"),
            "{after}"
        );
    }

    #[test]
    fn a_heading_click_survives_a_scroll_at_the_bottom_of_a_short_window() {
        let mut state = three_steps();
        let screen = |state: &mut State| text(&drawn(state, 40, 12, "00:04.000"));
        let before = screen(&mut state);
        let row = row_with(&before, "make charlie");
        click_step(&mut state, (7, row), 0);
        state.take_mouse(mouse(MouseEventKind::ScrollDown, 7, row), at_ms(100));
        assert!(state.time_passed(at_ms(600)));
        let opened = screen(&mut state);
        assert!(
            opened.contains("▾ $  make charlie") && opened.contains("CHARLIE-DETAIL"),
            "{opened}"
        );
        assert!(!opened.contains("BRAVO-DETAIL"), "{opened}");
    }

    #[test]
    fn a_page_over_the_conversation_takes_back_a_click_that_still_waits() {
        let mut state = three_parts_done();
        let screen = |state: &mut State| text(&drawn(state, 100, 38, "00:30.000"));
        let closed = screen(&mut state);
        click_step(&mut state, (10, row_with(&closed, "Changed dates.py")), 0);
        typed(&mut state, "/status");
        state.take_key(key(KeyCode::Enter));
        assert_ne!(screen(&mut state), closed);
        state.time_passed(at_ms(900));
        state.take_key(key(KeyCode::Esc));
        let after = screen(&mut state);
        assert!(!after.contains("The report takes every year"), "{after}");
    }

    #[test]
    fn a_press_counts_though_the_screen_is_drawn_again_before_the_release() {
        let mut state = three_parts_done();
        let screen = |state: &mut State| text(&drawn(state, 100, 38, "00:30.000"));
        let closed = screen(&mut state);
        let row = row_with(&closed, "Changed dates.py");
        let left = MouseButton::Left;
        state.take_mouse(mouse(MouseEventKind::Down(left), 10, row), at_ms(0));
        screen(&mut state);
        state.take_mouse(mouse(MouseEventKind::Up(left), 10, row), at_ms(20));
        assert!(state.time_passed(at_ms(900)));
        let open = screen(&mut state);
        assert!(open.contains("The report takes every year"), "{open}");
    }

    /// More steps than a short window has rows for.
    fn many_steps() -> State {
        let names: Vec<String> = (0..20).map(|number| format!("step-{number}")).collect();
        let details: Vec<String> = names
            .iter()
            .map(|name| format!("detail of {name}"))
            .collect();
        let steps = names.iter().zip(&details);
        let steps: Vec<_> = steps
            .map(|(name, detail)| (name.as_str(), detail.as_str()))
            .collect();
        steps_that_print(&steps)
    }

    #[test]
    fn a_step_that_opens_in_the_first_row_stays_there() {
        let mut state = many_steps();
        let screen = |state: &mut State| text(&drawn(state, 80, 14, "00:04.000"));
        let closed = screen(&mut state);
        let first = closed.lines().nth(usize::from(HEADER_ROWS));
        let words = first.unwrap_or_default().split_whitespace();
        let name = words.filter(|word| word.starts_with("step-"));
        let name = name.collect::<String>();
        assert!(!name.is_empty(), "{closed}");
        click_step(&mut state, arrow_at(&closed, &name), 0);
        let open = screen(&mut state);
        assert!(open.contains(&format!("detail of {name}")), "{open}");
        assert_eq!(row_with(&open, "▾ $"), HEADER_ROWS, "{open}");
    }

    #[test]
    fn a_step_that_opens_in_the_last_row_makes_room_for_what_is_in_it() {
        let mut state = many_steps();
        let screen = |state: &mut State| text(&drawn(state, 80, 14, "00:04.000"));
        screen(&mut state);
        state.scrolled_to = Some(4);
        let closed = screen(&mut state);
        let last = closed.lines().rfind(|row| row.contains("step-"));
        click_step(&mut state, arrow_at(&closed, last.unwrap_or_default()), 0);
        let open = screen(&mut state);
        assert!(open.contains("detail of step-"), "{open}");
    }

    #[test]
    fn a_step_that_opens_above_the_window_leaves_it_at_the_newest_row() {
        let mut state = three_steps();
        let screen = |state: &mut State| text(&drawn(state, 80, 14, "00:07.000"));
        let before = screen(&mut state);
        click_step(&mut state, (7, row_with(&before, "charlie")), 0);
        state.take_event(prompt_started(9, "00:04.000", "Continue"));
        state.take_event(reply(10, "00:05.000", &"Later text.\n\n".repeat(15), 0));
        screen(&mut state);
        assert!(state.time_passed(at_ms(900)));
        state.take_event(reply(11, "00:06.000", "The newest text.", 0));
        let after = screen(&mut state);
        assert!(after.contains("The newest text."), "{after}");
        assert_eq!(state.scrolled_to, None);
    }

    fn three_steps_with_scroll_room() -> State {
        let mut state = three_steps();
        state.take_event(prompt_started(9, "00:04.000", "Continue"));
        state.take_event(reply(10, "00:05.000", &"Later text.\n\n".repeat(15), 0));
        state.take_event(prompt_ended(11, "00:06.000"));
        state
    }

    #[test]
    fn a_deferred_click_preserves_the_exact_row_after_scrolling_away() {
        let mut state = three_steps_with_scroll_room();
        let screen = |state: &mut State| text(&drawn(state, 40, 12, "00:07.000"));
        screen(&mut state);
        let bravo = state.items.first_row(2).unwrap();
        state.scrolled_to = Some(bravo - 2);
        let start = screen(&mut state);
        let row = row_with(&start, "$  make alpha");
        click_step(&mut state, (7, row), 0);
        state.take_mouse(mouse(MouseEventKind::ScrollDown, 7, row), at_ms(100));
        let scrolled = screen(&mut state);
        let top = state.top_line();
        assert_eq!(top, bravo + 1);
        assert!(!scrolled.contains("$  make alpha"), "{scrolled}");
        assert!(state.time_passed(at_ms(600)));
        let reflowed = screen(&mut state);
        assert_eq!(
            state.top_line(),
            top + 2,
            "two Alpha rows opened above the window"
        );
        assert_eq!(
            reflowed.lines().nth(usize::from(HEADER_ROWS)),
            scrolled.lines().nth(usize::from(HEADER_ROWS))
        );
    }

    #[test]
    fn a_deferred_close_leaves_the_row_of_its_step_at_the_top() {
        let mut state = three_steps_with_scroll_room();
        let screen = |state: &mut State| text(&drawn(state, 40, 12, "00:07.000"));
        screen(&mut state);
        let bravo = state.items.first_row(2).unwrap();
        state.scrolled_to = Some(bravo - 2);
        let start = screen(&mut state);
        click_step(&mut state, arrow_at(&start, "make bravo"), 0);
        let open = screen(&mut state);
        let row = row_with(&open, "▾ $  make bravo");
        click_step(&mut state, (7, row), 100);
        state.take_mouse(mouse(MouseEventKind::ScrollDown, 7, row), at_ms(200));
        let scrolled = screen(&mut state);
        assert!(scrolled.contains("BRAVO-DETAIL"), "{scrolled}");
        assert_eq!(state.top_line(), bravo + 1);
        assert!(state.time_passed(at_ms(700)));
        let closed = screen(&mut state);
        assert!(!closed.contains("BRAVO-DETAIL"), "{closed}");
        assert_eq!(state.top_line(), bravo);
        assert_eq!(
            closed.lines().nth(usize::from(HEADER_ROWS)),
            start.lines().nth(usize::from(HEADER_ROWS) + 2)
        );
    }

    #[test]
    fn a_deferred_close_preserves_the_divider_before_the_next_step() {
        let mut state = three_steps_with_scroll_room();
        state.view = View::Full;
        let screen = |state: &mut State| text(&drawn(state, 80, 24, "00:07.000"));
        screen(&mut state);
        let bravo = state.items.first_row(2).unwrap();
        state.scrolled_to = Some(bravo - 1);
        let open = screen(&mut state);
        let at = row_with(&open, "▾ $ make bravo");
        click_step(&mut state, (7, at), 100);
        state.take_mouse(mouse(MouseEventKind::ScrollDown, 7, at), at_ms(200));
        let scrolled = screen(&mut state);
        let top = state.top_line();
        assert_eq!(top, state.items.first_row(3).unwrap() - 1);
        assert_eq!(scrolled.lines().nth(usize::from(HEADER_ROWS)), Some("   │"));
        assert!(state.time_passed(at_ms(700)));
        let closed = screen(&mut state);
        assert_eq!(state.top_line(), top - 1);
        assert_eq!(closed.lines().nth(usize::from(HEADER_ROWS)), Some("   │"));
    }

    #[test]
    fn a_step_can_be_opened_by_itself_and_closed_by_itself_in_the_full_view() {
        let mut state = three_steps();
        let screen = |state: &mut State| text(&drawn(state, 80, 22, "00:04.000"));
        let steps = screen(&mut state);
        click_step(&mut state, arrow_at(&steps, "make bravo"), 0);
        let one = screen(&mut state);
        assert_eq!(state.view, View::Steps);
        assert!(
            one.contains("BRAVO-DETAIL") && !one.contains("CHARLIE-DETAIL"),
            "{one}"
        );
        state.take_key(control('o'));
        let full = screen(&mut state);
        assert!(
            full.contains("BRAVO-DETAIL") && full.contains("CHARLIE-DETAIL"),
            "{full}"
        );
        click_step(&mut state, arrow_at(&full, "make bravo"), 100);
        let two = screen(&mut state);
        assert_eq!(state.view, View::Full);
        assert!(
            !two.contains("BRAVO-DETAIL") && two.contains("CHARLIE-DETAIL"),
            "{two}"
        );
    }

    #[test]
    fn a_click_on_a_title_opens_its_part_alone_and_another_one_closes_it() {
        let mut state = three_parts_done();
        let screen = |state: &mut State| text(&drawn(state, 100, 38, "00:30.000"));
        let closed = screen(&mut state);
        let title = arrow_at(&closed, "Changed dates.py");
        click_step(&mut state, title, 0);
        let open = screen(&mut state);
        assert!(open.contains("The report takes every year"), "{open}");
        assert!(!open.contains("$ cat src/report.py"), "{open}");
        assert_eq!(arrow_at(&open, "Changed dates.py"), title, "{open}");
        // Once open, its first step opens too.
        click_step(&mut state, arrow_at(&open, "± src/dates.py"), 100);
        let both = screen(&mut state);
        assert!(both.contains("return 366 if leap(year)"), "{both}");

        click_step(&mut state, title, 200);
        assert_eq!(screen(&mut state), closed);
        // Its words open it as well, once no second click can follow.
        click_step(&mut state, (10, title.1), 300);
        assert!(state.time_passed(at_ms(900)));
        let again = screen(&mut state);
        assert!(again.contains("The report takes every year"), "{again}");
    }

    #[test]
    fn a_double_click_on_a_step_selects_a_word_instead_of_opening_it() {
        let mut state = helper_and_job();
        let buffer = drawn(&mut state, 80, 26, "00:07.000");
        let row = row_with(&text(&buffer), "◇ explore");
        click_step(&mut state, (12, row), 0);
        click_step(&mut state, (12, row), 100);
        assert!(!state.time_passed(at_ms(800)));
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Copy("explore".to_owned()))
        );
        assert!(!text(&drawn(&mut state, 80, 26, "00:07.000")).contains("HELPER-ANSWER-DETAIL"));
    }

    #[test]
    fn the_steps_view_shows_each_step_on_one_row_with_its_result_at_the_right() {
        let folder = Folder::new("steps");
        let mut state = finished_run(&folder);
        state.take_key(control('o'));
        assert_eq!(state.view, View::Steps);

        let buffer = drawn(&mut state, 100, 38, "00:50.000");

        assert_fixture("run-steps", &buffer);
    }

    /// The run of three parts, over and with a last reply.
    fn three_parts_done() -> State {
        let mut state = three_parts();
        let seq = state.lines().len() as u64;
        for event in [
            call_finished(
                seq,
                "00:24.000",
                "report",
                "completed",
                "exit code 0\nDecember 31\n",
                Some(0),
                Some(1500),
            ),
            reply(seq + 1, "00:26.000", "The report counts leap days now.", 0),
            prompt_ended(seq + 2, "00:26.000"),
        ] {
            state.take_event(event);
        }
        state
    }

    fn three_parts() -> State {
        let mut state = State::new();
        for event in a_run_of_three_parts() {
            state.take_event(event);
        }
        state
    }

    #[test]
    fn a_run_shows_the_titles_of_its_parts_with_what_still_matters_under_them() {
        for (width, height) in SIZES {
            let working = drawn(&mut three_parts(), width, height, "00:24.000");
            assert_fixture(&format!("parts-working-{width}"), &working);
            let done = drawn(&mut three_parts_done(), width, height, "00:30.000");
            assert_fixture(&format!("parts-done-{width}"), &done);
            let mut state = three_parts_done();
            state.view = View::Steps;
            let steps = drawn(&mut state, width, height, "00:30.000");
            assert_fixture(&format!("parts-steps-{width}"), &steps);
        }
    }

    /// A prompt that is over and worked through the list in `todo.md`. Its tests failed before one step
    /// ticked two items.
    fn list_worked_through() -> State {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "work through todo.md"));
        let tests = "python3 -m pytest -q";
        for (seq, command, snapshots, code, printed) in [
            (2, "./scripts/blocks.sh", ["s1", "s2"], 0, ""),
            (4, tests, ["s2", "s2"], 0, "31 passed in 2.40s"),
            (6, "./scripts/progress.sh", ["s2", "s3"], 0, ""),
            (8, tests, ["s3", "s3"], 1, "1 failed, 32 passed in 2.50s"),
            (10, "./scripts/tick.sh 1 2", ["s3", "s4"], 0, ""),
            (12, "mypy src", ["s4", "s4"], 0, "Success: no issues found"),
        ] {
            let call = format!("call-{seq}");
            let started = json!({
                "call_id": call, "name": "shell", "input": {"command": command},
                "before_sha256": null, "after_sha256": null, "workspace_before": snapshots[0]
            });
            state.take_event(line(seq, "00:01.000", "tool_call_started", started));
            let output = format!("exit code {code}\n{printed}\n");
            let finished = json!({
                "call_id": call, "status": "completed", "output": output, "exit_code": code,
                "duration_ms": 200, "bytes_left_out": 0, "workspace_after": snapshots[1]
            });
            state.take_event(line(seq + 1, "00:02.000", "tool_call_finished", finished));
        }
        let answer = "The first two items are done. The other three are still open.";
        state.take_event(reply(14, "00:26.000", answer, 0));
        state.take_event(prompt_ended(15, "00:26.000"));
        state
    }

    #[test]
    fn a_list_that_was_worked_through_shows_each_item_at_the_end() {
        let file = |path: &str, added, removed| ChangedFile {
            path: path.to_owned(),
            lines: Some(ChangedLines { added, removed }),
        };
        let changes = PartChanges {
            files: vec![
                file("src/importer.py", 22, 9),
                file("src/progress.py", 31, 0),
                file("todo.md", 2, 2),
            ],
            ..PartChanges::default()
        };
        let items = [
            ("Read large files in blocks of 64 KB", Tick::SetBy(4)),
            ("Show progress during an import", Tick::SetBy(4)),
            ("Refuse a file with a bad header", Tick::Open),
            ("Add the new flags to the README", Tick::Open),
            ("Raise the version to 1.4", Tick::FromBefore),
        ];
        let items = items.map(|(text, tick)| ItemAtTheEnd {
            text: text.to_owned(),
            tick,
        });
        let list = CheckboxFile {
            path: "todo.md".to_owned(),
            items: ItemsAtTheEnd::Read(items.into()),
            fewer: 0,
            only_changed_by: [4].into(),
        };
        for (width, height) in SIZES {
            let mut state = list_worked_through();
            while let Some(action) = state.due() {
                match action {
                    Action::ReadPart(of) => state.part_read(&of, &Ok(Some(changes.clone()))),
                    Action::ReadList(of) => state.list_read(&of, Ok(Some(list.clone()))),
                    other => panic!("{other:?}"),
                }
            }
            let shown = drawn(&mut state, width, height, "00:30.000");
            assert_fixture(&format!("list-at-the-end-{width}"), &shown);
        }
    }

    #[test]
    fn a_window_under_24_rows_drops_the_empty_rows() {
        let folder = Folder::new("compact");
        let mut state = finished_run(&folder);

        assert_fixture("run-compact", &drawn(&mut state, 100, 22, "00:50.000"));
    }

    #[test]
    fn the_keys_that_open_and_change_the_view_are_listed_in_every_view() {
        let folder = Folder::new("full");
        let mut state = finished_run(&folder);
        for _ in 0..3 {
            let rest = text(&drawn(&mut state, 100, 38, "00:50.000"));
            assert!(
                rest.contains("return send   tab open   ⌃O detail"),
                "{rest}"
            );
            state.take_key(control('o'));
        }
    }

    #[test]
    fn a_chosen_row_is_marked_and_opens_with_its_keys_at_the_foot() {
        for (width, height) in SIZES {
            let mut state = three_parts();
            drawn(&mut state, width, height, "00:24.000");
            state.take_key(key(KeyCode::Tab));
            let first = drawn(&mut state, width, height, "00:24.000");
            assert_fixture(&format!("row-chosen-at-work-{width}"), &first);
            let bar = row_with(&text(&first), "Press esc");
            assert_eq!(first[(3, bar)].fg, DARK.rail, "the keys are not there");

            let mut state = three_parts_done();
            drawn(&mut state, width, height, "00:30.000");
            state.take_key(key(KeyCode::Tab));
            state.take_key(key(KeyCode::Up));
            state.take_key(key(KeyCode::Up));
            state.take_key(key(KeyCode::Enter));
            let opened = drawn(&mut state, width, height, "00:30.000");
            assert_fixture(&format!("row-chosen-open-{width}"), &opened);
        }
    }

    #[test]
    fn commands_that_only_looked_share_a_row_which_opens_to_each_of_them() {
        for (width, height) in SIZES {
            let mut state = three_parts_done();
            state.view = View::Steps;
            drawn(&mut state, width, height, "00:30.000");
            state.items.turn(Heading::Reads(2), View::Steps);
            state.items.turn(Heading::Step(2), View::Steps);
            drawn(&mut state, width, height, "00:30.000");
            state.scrolled_to = Some(0);
            let opened = drawn(&mut state, width, height, "00:30.000");
            assert_fixture(&format!("reads-open-{width}"), &opened);
        }
    }

    /// A prompt at work whose first step is a script that changed a file, and whose second one changed
    /// two and failed.
    fn two_scripts() -> State {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "count leap years right"));
        let first = "cd /home/dev/dates && python3 - <<'EOF'\nfrom pathlib import Path\n\
                     path = Path('src/dates.py')\n\
                     path.write_text(path.read_text().replace('365', '366'))\nEOF";
        let second = "./scripts/rename.sh days length && make";
        for (seq, command, snapshots, code) in
            [(2, first, ["s1", "s2"], 0), (4, second, ["s2", "s3"], 2)]
        {
            let call = format!("call-{seq}");
            let started = json!({
                "call_id": call, "name": "shell", "input": {"command": command},
                "before_sha256": null, "after_sha256": null, "workspace_before": snapshots[0]
            });
            state.take_event(line(seq, "00:01.000", "tool_call_started", started));
            let output = format!("exit code {code}\n");
            let finished = json!({
                "call_id": call, "status": "completed", "output": output, "exit_code": code,
                "duration_ms": 200, "bytes_left_out": 0, "workspace_after": snapshots[1]
            });
            state.take_event(line(seq + 1, "00:02.000", "tool_call_finished", finished));
        }
        state
    }

    #[test]
    fn a_script_names_the_file_it_changed_and_opens_to_its_diff() {
        let text = "def days(year):\n    return 365\n\n\ndef week(day):\n    return day // 7\n";
        let fixed = text.replace("365", "366");
        let one = changed_files(&[("src/dates.py", Some(text), Some(&fixed))]);
        let two = changed_files(&[
            ("src/dates.py", Some("days\n"), Some("length\n")),
            ("src/report.py", Some("days\n"), Some("length\n")),
        ]);
        for (width, height) in SIZES {
            let mut state = two_scripts();
            state.view = View::Steps;
            // The newest step is read first.
            let mut read = [&two, &one].into_iter();
            drawn(&mut state, width, height, "00:05.000");
            while let Some(action) = state.due() {
                match action {
                    Action::ReadPart(files) => state.part_read(&files, &Ok(None)),
                    Action::ReadStep(files) => {
                        state.step_read(&files, Ok(read.next().cloned()));
                    }
                    other => panic!("{other:?}"),
                }
            }
            drawn(&mut state, width, height, "00:05.000");
            state.items.turn(Heading::Step(1), View::Steps);
            let opened = drawn(&mut state, width, height, "00:05.000");
            assert_fixture(&format!("script-files-{width}"), &opened);
        }
    }

    #[test]
    fn with_no_mouse_the_arrows_still_show_what_the_keys_open() {
        let mut state = three_parts();
        state.clicks = false;
        let screen = drawn(&mut state, 100, 30, "00:24.000");
        let drawn_text = text(&screen);
        let arrows = drawn_text.lines().filter(|row| row.contains('▸'));
        assert_eq!(arrows.count(), state.items.headings().count());
        click_step(
            &mut state,
            (1, row_with(&drawn_text, "Changed dates.py")),
            0,
        );
        assert_eq!(text(&drawn(&mut state, 100, 30, "00:24.000")), drawn_text);
    }

    #[test]
    fn a_scrolled_up_window_still_lists_the_stop_key_while_halter_works() {
        let mut state = three_parts();
        drawn(&mut state, 100, 12, "00:24.000");
        state.take_key(key(KeyCode::PageUp));
        let screen = text(&drawn(&mut state, 100, 12, "00:24.000"));
        assert!(
            screen.contains("esc esc stop   fn→ go to the newest line"),
            "{screen}"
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
    fn the_project_row_says_what_goes_to_the_model_with_the_first_message() {
        let read = |bytes_cut| ProjectInstructions::Read {
            text: "Run the tests.".to_owned(),
            sha256: "0".repeat(64),
            bytes_cut,
        };
        let refused = ProjectInstructions::NotUsed {
            reason: "it is a link".to_owned(),
        };
        for (branch, instructions, notes, words) in [
            (None, None, 0, ""),
            (Some("main"), None, 0, "On branch main."),
            (
                Some("main"),
                Some(read(0)),
                0,
                "On branch main. Halter sends AGENTS.md with your first message.",
            ),
            (
                None,
                Some(read(0)),
                1,
                "Halter sends AGENTS.md and your note about it with your first message.",
            ),
            (
                None,
                None,
                12,
                "Halter sends your 12 notes about it with your first message.",
            ),
            (
                None,
                Some(read(9)),
                0,
                "Halter sends AGENTS.md with your first message. AGENTS.md is too long, so its end \
                 is left out.",
            ),
            (
                None,
                Some(refused),
                0,
                "Halter can't use AGENTS.md, because it is a link.",
            ),
        ] {
            assert_eq!(project_words(branch, instructions.as_ref(), notes), words);
        }
    }

    #[test]
    fn a_notice_and_a_message_have_an_amber_mark_and_a_command_a_teal_one() {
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
            line(
                4,
                "00:02.500",
                "user_message",
                json!({"prompt": 1, "text": "keep the old file name"}),
            ),
            turn_started(5, "00:02.600"),
        ] {
            state.take_event(event);
        }
        let buffer = drawn(&mut state, 100, 38, "00:03.000");
        let rows: Vec<String> = text(&buffer).lines().map(str::to_owned).collect();
        let row_of = |column: usize, mark: &str| {
            let index = rows
                .iter()
                .position(|row| row.chars().nth(column) == mark.chars().next())
                .expect("the mark is drawn");
            u16::try_from(index).expect("the screen is small")
        };
        assert_eq!(colour_at(&buffer, 8, row_of(8, "$")).0, DARK.teal);
        assert_eq!(colour_at(&buffer, 3, row_of(3, "!")).0, DARK.amber);
        assert_eq!(colour_at(&buffer, 3, row_of(3, "↳")).0, DARK.amber);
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
        typed(&mut state, "/theme ");
        state.take_key(KeyEvent::from(KeyCode::Down));

        let buffer = drawn(&mut state, 100, 38, "00:50.000");
        let screen = text(&buffer);

        let row = screen
            .lines()
            .position(|line| line.trim_start().starts_with("dark"))
            .expect("the themes are listed");
        assert_eq!(
            colour_at(&buffer, 10, u16::try_from(row).unwrap()).1,
            DARK.chosen_fill
        );
        assert!(
            screen.contains("↑ ↓ choose   return run   esc close"),
            "{screen}"
        );
    }

    #[test]
    fn the_name_of_a_skill_is_whole_in_a_wide_window_and_cut_in_a_narrow_one() {
        let mut state = finished();
        let name = "fill-in-the-forms-of-the-shop";
        state.skills = vec![SkillCommand::new(name, "Fills in forms.", "Any.")];
        typed(&mut state, "/fill");

        let wide = text(&drawn(&mut state, 100, 38, "00:50.000"));
        let narrow = text(&drawn(&mut state, 40, 38, "00:50.000"));

        let row = |screen: &str| {
            let mut rows = screen.lines().map(str::trim);
            let row = rows.find(|row| row.starts_with("/fill-in"));
            row.map(str::to_owned)
        };
        let whole = format!("/{name}  skill: Fills in forms.");
        assert_eq!(row(&wide), Some(whole));
        assert_eq!(
            row(&narrow).as_deref(),
            Some("/fill-in-the-form…  skill: …")
        );
    }

    #[test]
    fn a_wrong_command_shows_why_in_the_status_line() {
        let mut state = finished();
        typed(&mut state, "/nope");
        state.take_key(KeyEvent::from(KeyCode::Enter));

        let screen = text(&drawn(&mut state, 100, 38, "00:50.000"));

        assert!(
            screen.lines().last().unwrap_or_default().starts_with(
                "   /nope is not a command. To send it as text, type a space before it."
            ),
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

    #[test]
    fn the_status_page_counts_the_calls_to_the_web() {
        let mut state = finished();
        state.take_event(prompt_started(5, "01:00.000", "and the leap years?"));
        state.take_event(turn_started(6, "01:00.010"));
        state.take_event(search_started(7, "01:01.000", "call_9", "leap year rules"));
        let page = serde_json::json!({"address": "https://docs.example/leap"});
        let opened = own_call_started(8, "01:02.000", "call_10", ("web_fetch", &page));
        state.take_event(opened);
        state.take_event(prompt_ended(9, "01:04.000"));
        state.take_event(store_known());
        typed(&mut state, "/status");
        press(&mut state, &[ENTER]);

        assert_fixture("status-web", &drawn(&mut state, 100, 30, "01:10.000"));
        assert_fixture("status-web-40", &drawn(&mut state, 40, 40, "01:10.000"));
    }

    fn lines_of(record: &str) -> Vec<halter_core::event::Line> {
        let lines = record.lines().map(serde_json::from_str);
        lines
            .collect::<Result<_, _>>()
            .expect("the fixture's lines are valid")
    }

    /// A session opened again whose check failed until the prompt ended.
    fn after_a_long_run() -> State {
        let mut state = State::new();
        state.show_earlier(&lines_of(include_str!(
            "../../../halter-core/tests/fixtures/long_run_record.jsonl"
        )));
        state
    }

    #[test]
    fn slash_inspect_shows_the_faults_and_counts_the_calls_until_then() {
        let mut state = finished();
        typed(&mut state, "/inspect");
        let asked = state.take_key(KeyEvent::from(ENTER));
        assert_eq!(asked, Some(Action::Inspect));
        state.take_event(Event::HelperProgress {
            helper: 1,
            calls: 12,
        });
        assert!(placeholder(&state, 80).ends_with("Halter reads it after the inspection."));
        typed(&mut state, "and the week view?");
        press(&mut state, &[ENTER]);
        assert_fixture("inspecting", &drawn(&mut state, 100, 30, "00:44.000"));
        assert_fixture("inspecting-40", &drawn(&mut state, 40, 12, "00:44.000"));

        let mut state = finished();
        for event in inspection(5, "turn_cap", &two_faults()) {
            state.take_event(event);
        }
        typed(&mut state, "/inspect");
        press(&mut state, &[ENTER]);
        assert_fixture("inspection", &drawn(&mut state, 100, 40, "00:50.000"));
        press(&mut state, &[KeyCode::Char(' ')]);
        assert_fixture("inspection-80", &drawn(&mut state, 80, 24, "00:50.000"));
        assert_fixture("inspection-40", &drawn(&mut state, 40, 12, "00:50.000"));
    }

    #[test]
    fn the_words_on_an_inspection_are_short_only_where_the_sentence_does_not_fit() {
        let mut state = finished();
        state.activity = Activity::Working;
        state.inspecting = Some(1);
        let sentence = "Inspecting the work, 1 model call so far. Press esc twice to stop.";
        let said = |width| match status_words(&state, &facts(), at("00:44.000"), width, &MAC) {
            StatusWords::Said(words) => words,
            StatusWords::Keys(_) => panic!("an inspection is told in words"),
        };
        assert_eq!(said(sentence.len()), sentence);
        assert_eq!(said(sentence.len() - 1), "1 model call. esc twice: stop");
        // The line keeps a margin on both sides of them.
        let line =
            |width: usize| status_line(&state, &facts(), at("00:44.000"), width, &LOOK).to_string();
        let fits = sentence.len() + 2 * MARGIN;
        assert!(line(fits).contains(sentence), "{}", line(fits));
        assert!(!line(fits - 1).contains(sentence), "{}", line(fits - 1));
    }

    #[test]
    fn slash_report_tells_what_happened_and_opens_the_conversation_there() {
        let mut state = after_a_long_run();
        typed(&mut state, "/report");
        let asked = state.take_key(KeyEvent::from(ENTER));
        assert_eq!(asked, Some(Action::ReadChanges));
        assert_fixture("report", &drawn(&mut state, 100, 30, "02:00.000"));
        assert_fixture("report-80", &drawn(&mut state, 80, 24, "02:00.000"));
        assert_fixture("report-40", &drawn(&mut state, 40, 12, "02:00.000"));

        // The third run of the check, below what waits, the two prompts and the check's first row.
        press(&mut state, &[DOWN; 6]);
        let chosen = text(&drawn(&mut state, 40, 12, "02:00.000"));
        assert!(chosen.contains("❯  #28"), "{chosen}");
        press(&mut state, &[ENTER]);
        assert_eq!(state.page, None);
        let there = text(&drawn(&mut state, 80, 12, "02:00.000"));
        let first = there.lines().nth(3).expect("the conversation has rows");
        assert!(first.contains("check make test"), "{there}");

        // The model's notes, the row before its last words, stand nowhere in the conversation.
        typed(&mut state, "/report");
        state.take_key(KeyEvent::from(ENTER));
        press(&mut state, &[DOWN; 40]);
        press(&mut state, &[KeyCode::Up]);
        let foot = text(&drawn(&mut state, 80, 24, "02:00.000"));
        assert!(foot.contains("read all of it"), "{foot}");
        press(&mut state, &[ENTER]);
        let notes = "The test wants whole days. Next: run the test.".to_owned();
        assert_eq!(state.screen_action, Some(ScreenAction::ReadText(notes)));
        assert!(state.page.is_some(), "the report is there again after it");
    }

    #[test]
    fn slash_diff_shows_every_file_halter_changed_as_a_list_and_then_line_by_line() {
        let mut state = finished();
        typed(&mut state, "/diff");
        let asked = state.take_key(KeyEvent::from(KeyCode::Enter));
        assert_eq!(asked, Some(Action::ReadChanges));
        assert_fixture("diff-waiting", &drawn(&mut state, 80, 24, "00:50.000"));

        state.take_event(Event::Changes(Ok(Box::new(some_changes()))));
        assert_fixture("diff", &drawn(&mut state, 100, 30, "00:50.000"));
        assert_fixture("diff-80", &drawn(&mut state, 80, 24, "00:50.000"));
        assert_fixture("diff-40", &drawn(&mut state, 40, 12, "00:50.000"));
        press(&mut state, &[KeyCode::PageDown; 9]);
        assert_fixture("diff-end", &drawn(&mut state, 80, 24, "00:50.000"));

        press(&mut state, &[KeyCode::Esc]);
        assert_eq!(state.page, None);
        state.take_event(Event::Changes(Ok(Box::default())));
        assert_eq!(state.page, None, "an answer that comes late opens nothing");
    }

    /// The settings page of a session nobody set up, whose policy file holds `text`.
    fn on_the_settings_page(text: &str) -> State {
        let mut state = finished();
        typed(&mut state, "/settings");
        state.take_key(KeyEvent::from(KeyCode::Enter));
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Settings(SettingsAsk::Show))
        );
        state.show_settings(policy_file(text), in_force(), None);
        state
    }

    fn press(state: &mut State, codes: &[KeyCode]) {
        for code in codes {
            state.take_key(KeyEvent::from(*code));
        }
    }

    const ENTER: KeyCode = KeyCode::Enter;
    const DOWN: KeyCode = KeyCode::Down;

    #[test]
    fn a_copied_github_link_is_called_that() {
        use crate::ui::settings_page::GitHubStep;
        use crate::ui::settings_page::tests::repository_step;

        let mut state = on_the_settings_page("");
        let step = GitHubStep::Repositories(Box::new(repository_step()));
        state.settings_page().unwrap().show_github(step);
        press(&mut state, &[KeyCode::Char('c')]);
        let note = state.note.as_deref();
        assert_eq!(note, Some("Sent the GitHub link to the clipboard."));
    }

    #[test]
    fn github_is_not_waited_for_while_the_session_works() {
        use crate::github_setup::tests::draft_for_review;
        use crate::ui::settings_page::{GitHubAsk, GitHubStep};

        let mut state = on_the_settings_page("");
        let draft = Box::new(draft_for_review());
        let review = GitHubStep::Review(draft.clone());
        state.settings_page().unwrap().show_github(review);
        drawn(&mut state, 100, 30, "00:50.000");
        let activity = std::mem::replace(&mut state.activity, Activity::Working);
        press(&mut state, &[ENTER]);
        assert_eq!(state.screen_action, None);
        assert!(state.note.as_deref().unwrap().contains("still working"));

        // The review is still there to answer.
        state.activity = activity;
        drawn(&mut state, 100, 30, "00:59.000");
        press(&mut state, &[ENTER]);
        let enable = SettingsAsk::GitHub(GitHubAsk::Enable(draft));
        assert_eq!(state.screen_action, Some(ScreenAction::Settings(enable)));
    }

    #[test]
    fn slash_settings_shows_the_settings_and_each_sheet_of_them() {
        let mut state = on_the_settings_page("when_asked = \"refuse\"\n");
        assert_fixture("settings", &drawn(&mut state, 100, 30, "00:50.000"));
        assert_fixture("settings-80", &drawn(&mut state, 80, 24, "00:50.000"));
        assert_fixture("settings-40", &drawn(&mut state, 40, 12, "00:50.000"));
        press(&mut state, &[DOWN; 4]);
        assert_fixture("settings-search", &drawn(&mut state, 100, 30, "00:50.000"));
        assert_fixture(
            "settings-search-80",
            &drawn(&mut state, 80, 24, "00:50.000"),
        );
        assert_fixture(
            "settings-search-40",
            &drawn(&mut state, 40, 12, "00:50.000"),
        );
        press(&mut state, &[ENTER]);
        assert_fixture(
            "settings-search-question",
            &drawn(&mut state, 80, 24, "00:50.000"),
        );
        assert_fixture(
            "settings-search-question-40",
            &drawn(&mut state, 40, 12, "00:50.000"),
        );
        press(&mut state, &[KeyCode::Esc, DOWN]);
        assert_fixture("settings-notes", &drawn(&mut state, 80, 24, "00:50.000"));
        press(&mut state, &[DOWN, ENTER]);
        assert_fixture(
            "settings-checkpoints",
            &drawn(&mut state, 80, 24, "00:50.000"),
        );
        press(&mut state, &[ENTER]);
        assert_fixture("settings-question", &drawn(&mut state, 80, 24, "00:50.000"));
        assert_fixture(
            "settings-question-40",
            &drawn(&mut state, 40, 12, "00:50.000"),
        );
        press(&mut state, &[KeyCode::Esc, KeyCode::Esc, DOWN, ENTER]);
        assert_fixture(
            "settings-approvals",
            &drawn(&mut state, 80, 24, "00:50.000"),
        );
        press(&mut state, &[KeyCode::Esc, DOWN, DOWN, DOWN, ENTER, ENTER]);
        assert_fixture("settings-theme", &drawn(&mut state, 80, 24, "00:50.000"));
    }

    #[test]
    fn the_advisor_is_picked_from_the_settings_and_its_row_stands_there_afterwards() {
        let mut state = on_the_settings_page("");
        press(&mut state, &[DOWN; 14]);
        assert_at_all_sizes("settings-advisor", &mut state);
        let ask = Some(ScreenAction::Models(ModelsAsk::ShowForTheAdvisor));
        press(&mut state, &[ENTER]);
        assert_eq!(state.screen_action.take(), ask);
        let choices = made_up_choices_with_keys_to_add();
        let beside = BesideTheAdvisor {
            session: Some(choices.used[0].profile.model.clone()),
            advisor: None,
        };
        let page = ModelPage::for_the_advisor(choices, beside);
        state.show_models_for_the_advisor(page.clone());
        assert_at_all_sizes("advisor-models", &mut state);
        press(&mut state, &[KeyCode::Char('r')]);
        assert_eq!(state.screen_action.take(), ask);
        // Escape leads back to the row, also from a page that was made anew.
        state.show_models_for_the_advisor(page.clone());
        press(&mut state, &[KeyCode::Esc, ENTER]);
        assert_eq!(state.screen_action.take(), ask);

        state.show_models_for_the_advisor(page);
        press(&mut state, &[ENTER]);
        let Some(ScreenAction::Settings(SettingsAsk::NameAdvisor(picked))) =
            state.screen_action.take()
        else {
            panic!("a pick names the advisor");
        };
        assert!(state.settings_page().is_some());
        let file = PolicyFile {
            advisor: Some(Ok(picked.profile.model)),
            ..policy_file("[advisor]\nprofile = \"~/.halter/advisor.toml\"\n")
        };
        state.show_settings(file, in_force(), None);
        press(&mut state, &[DOWN; 14]);
        assert_at_all_sizes("settings-advisor-model", &mut state);
    }

    #[test]
    fn the_allowed_hosts_are_listed_with_where_they_hold_and_one_can_be_added() {
        let mut state = on_the_settings_page(
            "[network]\nallowed_hosts = [\"pypi.org\", \"files.pythonhosted.org\"]\n\
             [[project]]\npath = \"/project\"\npublic_hosts = [\"api.dates.example\"]\n",
        );
        press(&mut state, &[DOWN, DOWN, DOWN, ENTER, DOWN, DOWN]);
        assert_fixture("settings-hosts", &drawn(&mut state, 100, 30, "00:50.000"));
        press(&mut state, &[DOWN]);
        assert_fixture("settings-hosts-80", &drawn(&mut state, 80, 24, "00:50.000"));
        assert_fixture("settings-hosts-40", &drawn(&mut state, 40, 12, "00:50.000"));
        press(&mut state, &[ENTER]);
        state.take_paste("https://api.frankfurter.dev/v1\n");
        press(&mut state, &[ENTER]);
        assert_fixture("settings-add-host", &drawn(&mut state, 80, 24, "00:50.000"));
        assert_fixture(
            "settings-add-host-40",
            &drawn(&mut state, 40, 12, "00:50.000"),
        );
        press(&mut state, &[KeyCode::Backspace; 30]);
        state.take_paste("api.frankfurter.dev\n");
        press(&mut state, &[ENTER]);
        assert_fixture(
            "settings-allow-host",
            &drawn(&mut state, 80, 24, "00:50.000"),
        );
        assert_fixture(
            "settings-allow-host-40",
            &drawn(&mut state, 40, 12, "00:50.000"),
        );
        drawn(&mut state, 80, 24, "00:50.000");
        let yes = KeyEvent::from(KeyCode::Char('y'));
        state.take_key_at(yes, at("00:55.000"));
        assert!(matches!(
            state.screen_action,
            Some(ScreenAction::Settings(SettingsAsk::Change(
                _,
                PolicyChange::Host { ref host, allowed: true }
            ))) if host == "api.frankfurter.dev"
        ));
    }

    #[test]
    fn the_mcp_servers_are_listed_and_each_has_a_sheet_with_its_switch_and_tools() {
        use crate::ui::settings_page::server_examples::{here, server, unreviewed, with};

        let mut state = finished();
        let file = with(vec![
            server("docs", true),
            server("github", true),
            unreviewed("linear", true),
        ]);
        state.show_settings(file, here(), None);
        assert_fixture(
            "settings-with-servers",
            &drawn(&mut state, 100, 30, "00:50.000"),
        );
        press(&mut state, &[ENTER, DOWN]);
        assert_fixture("settings-servers", &drawn(&mut state, 100, 30, "00:50.000"));
        assert_fixture(
            "settings-servers-80",
            &drawn(&mut state, 80, 24, "00:50.000"),
        );
        assert_fixture(
            "settings-servers-40",
            &drawn(&mut state, 40, 12, "00:50.000"),
        );
        press(&mut state, &[ENTER]);
        assert_fixture("settings-server", &drawn(&mut state, 100, 30, "00:50.000"));
        assert_fixture(
            "settings-server-80",
            &drawn(&mut state, 80, 24, "00:50.000"),
        );
        assert_fixture(
            "settings-server-40",
            &drawn(&mut state, 40, 12, "00:50.000"),
        );
        press(&mut state, &[ENTER]);
        assert!(matches!(
            state.screen_action,
            Some(ScreenAction::Settings(SettingsAsk::Change(
                _,
                PolicyChange::Server { ref name, on: false }
            ))) if name == "github"
        ));
    }

    #[test]
    fn a_server_is_added_by_its_config_with_no_key_in_sight() {
        use crate::server_setup::Found;
        use crate::server_setup::tests::new_server;
        use crate::ui::settings_page::server_examples::{here, with};

        const CONFIG: &str = r#"{ "mcpServers": { "linear": {
    "command": "npx", "args": ["-y", "linear-mcp@2.3.1"],
    "env": { "LINEAR_API_KEY": "made-up-key" } } } }"#;
        let mut state = finished();
        state.show_settings(with(Vec::new()), here(), None);
        press(&mut state, &[ENTER]);
        assert_fixture(
            "settings-no-servers",
            &drawn(&mut state, 100, 30, "00:50.000"),
        );
        press(&mut state, &[ENTER]);
        // Where rows are few, the reason stays in sight with the row that is typed.
        state.take_paste("{\"a\": {},\n\"b\": {},\n\"c\": {},\n\"d\": {},\n\"e\": {}\n}");
        press(&mut state, &[ENTER]);
        let screen = drawn(&mut state, 40, 12, "00:50.000");
        assert_fixture("settings-add-server-refused-40", &screen);
        press(&mut state, &[KeyCode::Backspace; 60]);
        state.take_paste(CONFIG);
        let sizes = [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)];
        for (size, columns, rows) in sizes {
            let screen = drawn(&mut state, columns, rows, "00:50.000");
            assert_fixture(&format!("settings-add-server{size}"), &screen);
        }
        press(&mut state, &[ENTER]);
        let Some(ScreenAction::Settings(SettingsAsk::FindServer(config))) =
            state.screen_action.take()
        else {
            panic!("return looks for the server");
        };
        let command = "npm install --prefix ~/mcp/linear linear-mcp@2.3.1".to_owned();
        let page = state.settings_page().unwrap();
        page.show_found((*config).clone(), Found::NotInstalled(command));
        for (size, columns, rows) in sizes {
            let screen = drawn(&mut state, columns, rows, "00:50.000");
            assert_fixture(&format!("settings-add-server-install{size}"), &screen);
        }
        let page = state.settings_page().unwrap();
        page.show_found(*config, Found::Server(new_server(&[])));
        for (size, columns, rows) in sizes {
            let screen = drawn(&mut state, columns, rows, "00:50.000");
            assert_fixture(&format!("settings-add-server-hosts{size}"), &screen);
        }
    }

    #[test]
    fn a_server_is_reviewed_in_two_steps_and_a_yes_needs_the_whole_step_in_sight() {
        use halter_core::tool_word::ToolWord::{Ask, Read};

        use crate::server_review::Started;
        use crate::server_review::tests::read_server;
        use crate::ui::settings_page::review_examples::{tracker, two_tools};
        use crate::ui::settings_page::server_examples::{here, with};

        const Y: KeyCode = KeyCode::Char('y');
        let mut state = finished();
        let file = with(vec![tracker(&[("erase", Ask), ("look", Read)])]);
        state.show_settings(file, here(), None);
        press(&mut state, &[ENTER]);
        let sizes = [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)];
        state.settings_page().unwrap().show_server(read_server());
        for (size, columns, rows) in sizes {
            let name = format!("settings-server-step-1{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:50.000"));
        }
        press(&mut state, &[Y]);
        assert!(state.screen_action.is_none());
        let why = state.note.clone().unwrap_or_default();
        assert!(why.contains("Not all of it is in sight."), "{why}");
        drawn(&mut state, 100, 30, "00:51.000");
        press(&mut state, &[Y]);
        assert!(matches!(
            state.screen_action,
            Some(ScreenAction::Settings(SettingsAsk::StartServer(_, false)))
        ));

        state.settings_page().unwrap().show_starting("tracker");
        assert_fixture(
            "settings-server-starting",
            &drawn(&mut state, 80, 24, "00:51.000"),
        );
        // The page takes in the policy file again before it shows what came of it.
        let file = with(vec![tracker(&[("erase", Ask), ("look", Read)])]);
        state.show_settings(file, here(), None);
        let started = Started::Offers(Box::new(two_tools()));
        state.settings_page().unwrap().show_started(started);
        for (size, columns, rows) in sizes {
            let name = format!("settings-server-step-2{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:52.000"));
        }
        state.screen_action = None;
        press(&mut state, &[Y]);
        assert!(state.screen_action.is_none());
        // Every row is in sight here, but the column with the tools' permissions is not.
        drawn(&mut state, 40, 60, "00:52.500");
        state.note = None;
        press(&mut state, &[Y]);
        assert!(state.screen_action.is_none());
        let why = state.note.clone().unwrap_or_default();
        assert!(why.contains("Not all of it is in sight."), "{why}");
        // What the server is was there to read in the first step, so its tools are enough here.
        drawn(&mut state, 80, 24, "00:53.000");
        press(&mut state, &[Y]);
        assert!(matches!(
            state.screen_action,
            Some(ScreenAction::Settings(SettingsAsk::ApproveServer(_)))
        ));
    }

    #[test]
    fn the_skills_are_listed_with_their_switch_and_where_each_is() {
        use halter_core::extensions::SkillPlace::{Home, Workspace};
        use halter_core::pins::Pin;

        use crate::listed_skills::{ListedSkill, SkillProblem};
        use crate::skills_review::ReadSkill;
        use crate::ui::settings_page::skill_examples::{session_with, skill};
        use crate::ui::settings_page::tests::file;
        use crate::ui::settings_page::{PolicyFile, Reviewed, ToReview};

        let mut state = finished();
        let skills = vec![
            ListedSkill {
                description: Some(
                    "Writes a changelog entry from the commits since the last release.".to_owned(),
                ),
                ..skill("changelog", Home, true)
            },
            ListedSkill {
                description: None,
                problem: Some(SkillProblem::NotApproved),
                ..skill("migrate-db", Workspace, true)
            },
            skill("release", Workspace, false),
        ];
        let in_force = session_with(&[&skills[0], &skills[2]]);
        let file = PolicyFile { skills, ..file("") };
        state.show_settings(file, in_force, None);
        press(&mut state, &[DOWN]);
        assert_fixture(
            "settings-with-skills",
            &drawn(&mut state, 100, 30, "00:50.000"),
        );
        press(&mut state, &[ENTER]);
        for (name, columns, rows) in [
            ("settings-skills", 100, 30),
            ("settings-skills-80", 80, 24),
            ("settings-skills-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, columns, rows, "00:50.000"));
        }
        press(&mut state, &[KeyCode::Char('d')]);
        assert!(matches!(
            state.screen_action.take(),
            Some(ScreenAction::Settings(SettingsAsk::ShowSkill(skill))) if skill.name == "changelog"
        ));
        press(&mut state, &[DOWN]);
        assert_fixture(
            "settings-skill-to-review",
            &drawn(&mut state, 80, 24, "00:50.000"),
        );
        press(&mut state, &[ENTER]);
        let Some(ScreenAction::Settings(SettingsAsk::Review(ToReview::Skill(found)))) =
            state.screen_action.take()
        else {
            panic!("return asks for the review");
        };
        let pin = Pin::default();
        state
            .settings_page()
            .unwrap()
            .ask_about(Reviewed::Skill(Box::new(ReadSkill { found, pin })));
        for (name, columns, rows) in [
            ("settings-skill-question", 80, 24),
            ("settings-skill-question-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, columns, rows, "00:50.000"));
        }
        press(&mut state, &[KeyCode::Esc]);
        press(&mut state, &[DOWN, ENTER]);
        assert!(matches!(
            state.screen_action,
            Some(ScreenAction::Settings(SettingsAsk::Change(
                _,
                PolicyChange::Skill { ref name, on: true }
            ))) if name == "release"
        ));
    }

    #[test]
    fn a_hook_that_waits_for_a_review_says_what_it_holds_up_and_can_be_turned_off() {
        use halter_core::extensions::HookTime;
        use halter_core::pins::Pin;

        use crate::hooks::ReadHook;
        use crate::listed_hooks::HookProblem;
        use crate::ui::settings_page::hook_examples::hook;
        use crate::ui::settings_page::tests::{file, in_force};
        use crate::ui::settings_page::{PolicyFile, Reviewed};

        let mut state = finished();
        let mut guard = hook("no-publish.sh", HookTime::BeforeCall, &["shell"], true);
        guard.in_file.as_mut().unwrap().problem = Some(HookProblem::NotApproved);
        let file = PolicyFile {
            hooks: vec![guard],
            ..file("")
        };
        state.show_settings(file, in_force(), None);
        press(&mut state, &[DOWN, DOWN, ENTER]);
        for (name, columns, rows) in [
            ("settings-hook-to-review", 80, 24),
            ("settings-hook-to-review-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, columns, rows, "00:50.000"));
        }
        state.settings_page().unwrap().ask_about(Reviewed::Hook {
            hook: Box::new(ReadHook {
                settings: crate::hooks::tests::hook("/home/dev/hooks/no-publish.sh"),
                pin: Pin::default(),
            }),
            is_on: true,
        });
        assert_fixture(
            "settings-hook-approval",
            &drawn(&mut state, 80, 24, "00:50.000"),
        );
    }

    #[test]
    fn the_hooks_are_listed_with_their_switch_and_a_guard_is_turned_off_with_a_yes() {
        use halter_core::extensions::HookTime;

        use crate::ui::settings_page::PolicyFile;
        use crate::ui::settings_page::hook_examples::{hook, session_with};
        use crate::ui::settings_page::tests::file;

        let mut state = finished();
        let hooks = vec![
            hook("no-publish.sh", HookTime::BeforeCall, &["shell"], true),
            hook("format.sh", HookTime::AfterCall, &["edit"], false),
        ];
        let in_force = session_with(&hooks);
        let file = PolicyFile { hooks, ..file("") };
        state.show_settings(file, in_force, None);
        press(&mut state, &[DOWN; 2]);
        assert_fixture(
            "settings-with-hooks",
            &drawn(&mut state, 100, 30, "00:50.000"),
        );
        press(&mut state, &[ENTER]);
        for (name, columns, rows) in [
            ("settings-hooks", 100, 30),
            ("settings-hooks-80", 80, 24),
            ("settings-hooks-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, columns, rows, "00:50.000"));
        }
        press(&mut state, &[KeyCode::Char('d')]);
        assert!(matches!(
            state.screen_action.take(),
            Some(ScreenAction::Settings(SettingsAsk::ShowScript(command)))
                if command == ["/home/dev/hooks/no-publish.sh"]
        ));
        press(&mut state, &[ENTER]);
        for (name, columns, rows) in [
            ("settings-hook-question-40", 40, 12),
            ("settings-hook-question", 80, 24),
        ] {
            assert_fixture(name, &drawn(&mut state, columns, rows, "00:50.000"));
        }
        let yes = KeyEvent::from(KeyCode::Char('y'));
        state.take_key_at(yes, at("00:55.000"));
        assert!(matches!(
            state.screen_action,
            Some(ScreenAction::Settings(SettingsAsk::Change(
                _,
                PolicyChange::Hook { on: false, .. }
            )))
        ));
    }

    #[test]
    fn a_tools_permissions_are_listed_and_a_freer_one_asks_first() {
        use crate::ui::settings_page::server_examples::{here, server, with};

        let mut state = finished();
        let mut github = server("github", true);
        github.tools[1].word = ToolWord::Ask;
        let mut in_force = here();
        let name = "github__get_issue".to_owned();
        in_force.tools = [(name, ToolWord::Ask)].into();
        state.show_settings(with(vec![github]), in_force, None);
        press(&mut state, &[ENTER, ENTER, DOWN, DOWN, ENTER, DOWN]);
        for (name, columns, rows) in [
            ("settings-tool", 100, 30),
            ("settings-tool-80", 80, 24),
            ("settings-tool-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, columns, rows, "00:50.000"));
        }
        press(&mut state, &[ENTER]);
        for (name, columns, rows) in [
            ("settings-tool-question-40", 40, 12),
            ("settings-tool-question", 100, 30),
        ] {
            assert_fixture(name, &drawn(&mut state, columns, rows, "00:50.000"));
        }
        let yes = KeyEvent::from(KeyCode::Char('y'));
        state.take_key_at(yes, at("00:55.000"));
        assert!(matches!(
            state.screen_action,
            Some(ScreenAction::Settings(SettingsAsk::Change(
                _,
                PolicyChange::Tool { ref tool, word: ToolWord::Free, .. }
            ))) if tool == "get_issue"
        ));
    }

    #[test]
    fn a_yes_on_the_settings_page_waits_a_moment_and_leaving_does_not() {
        let mut state = on_the_settings_page("");
        press(
            &mut state,
            &[DOWN, DOWN, DOWN, DOWN, DOWN, DOWN, ENTER, ENTER],
        );
        drawn(&mut state, 100, 30, "00:50.000");
        let yes = KeyEvent::from(KeyCode::Char('y'));
        assert_eq!(state.take_key_at(yes, at("00:50.010")), None);
        assert_eq!(state.screen_action, None);
        let leave = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
        state.take_key_at(leave, at("00:50.010"));
        assert_eq!(state.page, None);

        let mut state = on_the_settings_page("");
        press(
            &mut state,
            &[DOWN, DOWN, DOWN, DOWN, DOWN, DOWN, ENTER, ENTER],
        );
        drawn(&mut state, 100, 30, "00:50.000");
        state.take_key_at(yes, at("00:55.000"));
        assert!(matches!(
            state.screen_action,
            Some(ScreenAction::Settings(SettingsAsk::Change(..)))
        ));
    }

    #[test]
    fn a_policy_file_with_an_error_is_shown_with_its_line() {
        let mut state = on_the_settings_page("\n[network]\nalowed_hosts = []\n");
        assert_fixture("settings-broken", &drawn(&mut state, 100, 24, "00:50.000"));
        assert_fixture(
            "settings-broken-40",
            &drawn(&mut state, 40, 12, "00:50.000"),
        );
        press(&mut state, &[DOWN; 4]);
        let below = text(&drawn(&mut state, 40, 12, "00:50.000"));
        assert!(below.contains("alowed_hosts"), "{below}");
        press(&mut state, &[KeyCode::Up; 4]);
        assert_fixture(
            "settings-broken-40",
            &drawn(&mut state, 40, 12, "00:50.000"),
        );
    }

    #[test]
    fn a_change_on_the_settings_page_is_asked_for_and_a_paste_there_changes_nothing() {
        use crate::ui::settings_page::tests::choose_row;

        let mut state = on_the_settings_page("");
        choose_row(state.settings_page().unwrap(), "Approvals");
        press(&mut state, &[ENTER, DOWN]);
        state.take_paste("\ny\n");
        assert_eq!(state.screen_action, None);
        press(&mut state, &[ENTER]);
        assert!(matches!(
            state.screen_action.take(),
            Some(ScreenAction::Settings(SettingsAsk::Change(
                _,
                PolicyChange::WhenAsked(halter_core::when_asked::WhenAsked::Refuse)
            )))
        ));
        press(&mut state, &[KeyCode::Esc]);
        choose_row(state.settings_page().unwrap(), "Appearance");
        press(&mut state, &[ENTER, ENTER, DOWN, ENTER]);
        assert!(matches!(
            state.screen_action.take(),
            Some(ScreenAction::Remember(Setting::Theme(_)))
        ));
        let page = text(&drawn(&mut state, 100, 30, "00:50.000"));
        assert!(page.contains("This is the current setting."), "{page}");
        press(&mut state, &[KeyCode::Esc; 3]);
        let closed = text(&drawn(&mut state, 100, 30, "00:50.000"));
        assert!(!closed.contains("Appearance"), "{closed}");
        assert!(
            !closed.contains("   y"),
            "the paste went to the writing area:\n{closed}"
        );
    }

    #[test]
    fn the_step_display_sheet_shows_what_each_choice_looks_like() {
        use crate::ui::settings_page::tests::choose_row;
        for (width, height) in SIZES {
            let mut state = on_the_settings_page("");
            choose_row(state.settings_page().unwrap(), "Step display");
            press(&mut state, &[ENTER]);
            let opened = drawn(&mut state, width, height, "00:50.000");
            assert_fixture(&format!("settings-steps-{width}"), &opened);
            press(&mut state, &[DOWN]);
            let steps = drawn(&mut state, width, height, "00:50.000");
            assert_fixture(&format!("settings-steps-one-row-each-{width}"), &steps);
            press(&mut state, &[DOWN]);
            let full = drawn(&mut state, width, height, "00:50.000");
            assert_fixture(&format!("settings-steps-full-{width}"), &full);
            press(&mut state, &[DOWN; 2]);
            let titles = drawn(&mut state, width, height, "00:50.000");
            assert_fixture(&format!("settings-step-titles-{width}"), &titles);
        }
    }

    #[test]
    fn the_step_display_sheet_says_why_the_editor_did_not_open() {
        use crate::ui::settings_page::tests::choose_row;
        let mut state = on_the_settings_page("");
        choose_row(state.settings_page().unwrap(), "Step display");
        press(&mut state, &[ENTER, KeyCode::Char('e')]);
        let why = "Your editor could not start: no such file.";
        state.show_settings(policy_file(""), in_force(), Some(why.to_owned()));
        for (width, height) in SIZES {
            let page = text(&drawn(&mut state, width, height, "00:50.000"));
            assert!(page.contains("Your editor could not start"), "{page}");
        }
        press(&mut state, &[DOWN]);
        let page = text(&drawn(&mut state, 80, 24, "00:50.000"));
        assert!(!page.contains("Your editor could not start"), "{page}");
    }

    #[test]
    fn return_keeps_the_detail_level_that_a_key_chose_for_this_session() {
        use crate::ui::settings_page::tests::choose_row;
        let mut state = on_the_settings_page("");
        state.view = View::Steps;
        choose_row(state.settings_page().unwrap(), "Step display");
        press(&mut state, &[ENTER]);
        let page = text(&drawn(&mut state, 100, 30, "00:50.000"));
        assert!(page.contains("❯  Steps          current"), "{page}");
        press(&mut state, &[ENTER]);
        assert_eq!(
            state.screen_action.take(),
            Some(ScreenAction::Remember(Setting::View(View::Steps)))
        );
    }

    /// The page of the made-up models, opened with `command`.
    fn on_the_model_page(command: &str) -> State {
        on_the_page_of(made_up_choices(), command)
    }

    /// The page of `choices`, opened with `command`.
    fn on_the_page_of(choices: ModelChoices, command: &str) -> State {
        let mut state = finished();
        let mut settings = made_up_choices().used[0].profile.clone();
        settings.model.window_tokens = Some(1_000_000);
        state.take_event(changed_to(5, "00:51.000", &settings));
        typed(&mut state, command);
        state.take_key(KeyEvent::from(KeyCode::Enter));
        let Some(ScreenAction::Models(ModelsAsk::Show(name))) = state.screen_action.take() else {
            panic!("{command} asks for the models");
        };
        state.show_models(choices, name.as_deref());
        state
    }

    #[test]
    fn the_model_page_shows_the_used_models_and_the_providers() {
        let mut state = on_the_model_page("/model");
        for (name, columns, rows) in [
            ("model", 100, 30),
            ("model-80", 80, 24),
            ("model-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
        for _ in 0..4 {
            state.take_key(KeyEvent::from(KeyCode::Down));
        }
        assert_fixture("model-provider-40", &drawn(&mut state, 40, 12, "00:55.000"));
        for _ in 0..4 {
            state.take_key(KeyEvent::from(KeyCode::Up));
        }
        let back = text(&drawn(&mut state, 80, 24, "00:55.000"));
        assert!(back.contains("Choose a model"), "{back}");
        press(&mut state, &[KeyCode::Char('r')]);
        let again = Some(ScreenAction::Models(ModelsAsk::Show(None)));
        assert_eq!(state.screen_action.take(), again);
        for (columns, whole) in [(76, true), (75, false)] {
            let page = text(&drawn(&mut state, columns, 24, "00:55.000"));
            let says_all = page.contains("use this model, here and in new sessions");
            assert_eq!(says_all, whole, "{columns}: {page}");
        }
    }

    #[test]
    fn a_change_to_a_model_that_sees_less_says_so_and_waits_for_notes() {
        let mut choices = made_up_choices();
        let claude = &mut choices.used[2];
        claude.window_tokens = Some(50_000);
        claude.profile.model.window_tokens = Some(50_000);
        claude.profile.compaction = None;
        let mut state = State::new();
        let profile = &choices.used[0].profile;
        let events = [session_started(), changed_to(1, "00:00.000", profile)];
        for event in events.into_iter().chain(a_long_conversation()) {
            state.take_event(event);
        }
        typed(&mut state, "/model claude");
        state.take_key(KeyEvent::from(KeyCode::Enter));
        state.show_models(choices, Some("claude"));
        let Some(Action::PreviewRewind(to)) = state.due() else {
            panic!("the page asks what the rewind would do");
        };
        state.take_event(Event::RewindPreview {
            to,
            receipt: Box::default(),
        });
        for (size, columns, rows) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
            let name = format!("model-switch-digest{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
        state.take_key(KeyEvent::from(KeyCode::Enter));
        assert!(matches!(state.due(), Some(Action::WriteNotesFor(_))));
        let last_row = |state: &mut State, columns| {
            let rows = text(&drawn(state, columns, 24, "00:55.000"));
            rows.trim_end().lines().last().unwrap().trim().to_owned()
        };
        assert!(last_row(&mut state, 100).starts_with("This model is writing notes"));
        state.take_key(KeyEvent::from(KeyCode::Char('g')));
        for columns in [100, 80, 40] {
            let row = last_row(&mut state, columns);
            assert!(row.starts_with("esc stay with this model"), "{row}");
        }
    }

    #[test]
    fn another_model_asks_what_becomes_of_the_conversation() {
        let sizes = [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)];
        let mut state = on_the_page_of(made_up_choices(), "/model claude");
        let Some(Action::PreviewRewind(to)) = state.due() else {
            panic!("the page asks what the rewind would do");
        };
        state.take_event(Event::RewindPreview {
            to,
            receipt: Box::default(),
        });
        for (size, columns, rows) in sizes {
            let name = format!("model-switch{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
        // The lowest window that has room for all of the words.
        let whole = text(&drawn(&mut state, 100, ROOM_FOR_SENTENCES.1, "00:55.000"));
        let short = text(&drawn(
            &mut state,
            100,
            ROOM_FOR_SENTENCES.1 - 1,
            "00:55.000",
        ));
        assert!(whole.contains("Later requests"), "{whole}");
        assert!(!short.contains("Later requests"), "{short}");
        // The second choice is in sight in a small window once it is the chosen one.
        state.take_key(KeyEvent::from(KeyCode::Down));
        let second = drawn(&mut state, 40, 12, "00:55.000");
        assert_fixture("model-switch-again-40", &second);
    }

    #[test]
    fn a_model_the_conversation_does_not_fit_offers_a_new_session() {
        let mut choices = made_up_choices();
        let offered = choices.providers.iter_mut().flat_map(|of| &mut of.models);
        for choice in choices.used.iter_mut().chain(offered) {
            choice.window_tokens = Some(2_000);
        }
        let mut state = on_the_page_of(choices, "/model claude");
        for (size, columns, rows) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
            let name = format!("model-too-small{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
    }

    #[test]
    fn a_key_is_added_on_the_model_page() {
        let sizes = [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)];
        let mut state = on_the_page_of(made_up_choices_with_keys_to_add(), "/model");
        for _ in 0..20 {
            state.take_key(KeyEvent::from(KeyCode::Down));
        }
        let press = |state: &mut State, code| state.take_key(KeyEvent::from(code));
        for page in ["model-add", "model-add-key", "model-paste-key"] {
            for (size, columns, rows) in sizes {
                let name = format!("{page}{size}");
                assert_fixture(&name, &drawn(&mut state, columns, rows, "00:55.000"));
            }
            press(&mut state, KeyCode::Enter);
        }
        state.take_paste("a-made-up-key-that-is-as-long-as-real-ones-are");
        press(&mut state, KeyCode::Enter);
        let why = "OpenAI rejected this key, so it was not saved.";
        state.take_key_answer(&KNOWN_PROVIDERS[1], Err(why.to_owned()));
        for (size, columns, rows) in sizes {
            let name = format!("model-key-refused{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
        press(&mut state, KeyCode::Esc);
        for _ in 0..3 {
            press(&mut state, KeyCode::Down);
        }
        press(&mut state, KeyCode::Enter);
        for (size, columns, rows) in sizes {
            let name = format!("model-replace-key{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
    }

    /// The choices of a Mac that can run models.
    fn choices_with_downloads() -> ModelChoices {
        ModelChoices {
            downloads: Some(made_up_downloads()),
            ..made_up_choices_with_keys_to_add()
        }
    }

    /// The page that finds a model to download.
    fn on_the_page_of_downloads(choices: ModelChoices) -> State {
        let mut state = on_the_page_of(choices, "/model");
        for _ in 0..20 {
            state.take_key(KeyEvent::from(KeyCode::Down));
        }
        state.take_key(KeyEvent::from(KeyCode::Up));
        state.take_key(KeyEvent::from(KeyCode::Enter));
        state
    }

    fn assert_at_all_sizes(page: &str, state: &mut State) {
        for (size, columns, rows) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
            let name = format!("{page}{size}");
            assert_fixture(&name, &drawn(state, columns, rows, "00:55.000"));
        }
    }

    #[test]
    fn an_open_model_is_searched_for_on_the_model_page() {
        let mut choices = choices_with_downloads();
        assert_at_all_sizes(
            "model-get-row",
            &mut on_the_page_of(choices.clone(), "/model"),
        );
        let mut state = on_the_page_of_downloads(choices.clone());
        assert_at_all_sizes("model-get", &mut state);

        typed(&mut state, "/example coder");
        assert_at_all_sizes("model-get-typed", &mut state);
        state.take_key(KeyEvent::from(KeyCode::Enter));
        assert!(matches!(
            state.screen_action.take(),
            Some(ScreenAction::Models(ModelsAsk::Hub(HubAsk::Search(words)))) if words == "example coder"
        ));
        state.take_hub_answer(HubAnswer::Found(Ok(made_up_search())));
        assert_at_all_sizes("model-get-found", &mut state);

        let unfinished = made_up_offer().to_get(&ModelList::default());
        let mut here = made_up_downloads();
        here.unfinished = vec![(unfinished, 9_200_000_000)];
        choices.downloads = Some(here);
        assert_at_all_sizes(
            "model-get-unfinished",
            &mut on_the_page_of_downloads(choices),
        );
    }

    #[test]
    fn all_that_is_known_of_a_model_is_shown_before_its_download() {
        let offered = |offer| {
            let mut state = on_the_page_of_downloads(choices_with_downloads());
            state.take_hub_answer(HubAnswer::Looked(Ok(Box::new(offer))));
            state
        };
        let mut state = offered(made_up_offer());
        assert_at_all_sizes("model-offer", &mut state);
        state.take_key(KeyEvent::from(KeyCode::Char('z')));
        assert_at_all_sizes("model-offer-sizes", &mut state);

        for (name, offer) in [
            ("model-offer-changed", made_up_changed_offer()),
            ("model-offer-unknown", made_up_unknown_offer()),
        ] {
            let mut state = offered(offer);
            drawn(&mut state, 100, 30, "00:55.000");
            state.take_key(KeyEvent::from(KeyCode::Enter));
            assert_at_all_sizes(name, &mut state);
        }
    }

    #[test]
    fn a_refused_model_says_why() {
        let id = "someone/Example-Coder-30B-GGUF".to_owned();
        let trailing = NoOffer::File {
            id: id.clone(),
            made_from: Some("Qwen/Example-Coder-30B".to_owned()),
            problem: ModelFileError::MoreAfterTheEnd { extra: 114_000_000 },
        };
        let terms = NoOffer::NeedsTerms { id, had_key: false };
        for (name, why) in [("model-refused", trailing), ("model-terms", terms)] {
            let mut state = on_the_page_of_downloads(choices_with_downloads());
            state.take_hub_answer(HubAnswer::Looked(Err(why)));
            assert_at_all_sizes(name, &mut state);
        }
    }

    #[test]
    fn the_end_of_a_download_is_told_where_the_user_is() {
        let mut state = finished();
        assert_eq!(state.download_ended(Ok(made_up_came())), None);
        let screen = text(&drawn(&mut state, 100, 30, "00:55.000"));
        let ready = "Example-Coder-30B is ready. It processes 290 tokens/s";
        assert!(screen.contains(ready), "{screen}");

        let mut state = on_the_page_of_downloads(choices_with_downloads());
        let came = state.download_ended(Ok(made_up_came()));
        assert_eq!(came, Some(made_up_came()));
        assert_eq!(state.download_ended(Err("It stopped.".to_owned())), None);
        let screen = text(&drawn(&mut state, 100, 30, "00:55.000"));
        assert!(screen.contains("It stopped."), "{screen}");
        typed(&mut state, "/coder");
        assert_eq!(state.download_ended(Ok(made_up_came())), None);
        let screen = text(&drawn(&mut state, 100, 30, "00:55.000"));
        assert!(screen.contains(ready), "{screen}");
    }

    #[test]
    fn what_the_page_of_downloads_said_is_not_said_again_below_it() {
        let mut state = on_the_page_of_downloads(choices_with_downloads());
        state.download_ended(Err("It stopped.".to_owned()));
        for _ in 0..2 {
            state.take_key(KeyEvent::from(KeyCode::Esc));
        }
        let screen = text(&drawn(&mut state, 100, 30, "00:55.000"));
        assert!(!screen.contains("Choose a model"), "{screen}");
        assert!(!screen.contains("It stopped."), "{screen}");
    }

    #[test]
    fn a_download_goes_on_in_the_session_that_comes_next() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut state = on_the_page_of_downloads(choices_with_downloads());
        state.set_loading(Some(made_up_loading()));
        let answer = HubAnswer::Found(Ok(made_up_search()));
        state.hub = HubWork::that_is_done(&runtime, Some(answer), None);
        state.download_began();
        let screen = text(&drawn(&mut state, 100, 30, "00:55.000"));
        assert!(!screen.contains("Download an open model"), "{screen}");
        let mut next = state.for_the_next_session();
        assert!(!next.set_loading(Some(made_up_loading())), "it is there");
        assert!(next.hub.answer(runtime.handle()).is_some());
    }

    #[test]
    fn a_question_that_the_page_no_longer_waits_for_is_stopped() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut state = on_the_page_of_downloads(choices_with_downloads());
        state.take_key(KeyEvent::from(KeyCode::Enter));
        let answer = HubAnswer::Found(Ok(made_up_search()));
        state.hub = HubWork::that_is_done(&runtime, Some(answer.clone()), None);
        state.take_key(KeyEvent::from(KeyCode::Down));
        assert!(state.hub.answer(runtime.handle()).is_some());
        state.hub = HubWork::that_is_done(&runtime, Some(answer), None);
        state.take_key(KeyEvent::from(KeyCode::Esc));
        assert!(state.hub.answer(runtime.handle()).is_none());
    }

    #[test]
    fn a_running_download_shows_above_the_writing_area() {
        let mut state = finished();
        assert!(state.set_loading(Some(made_up_loading())));
        assert!(!state.set_loading(Some(made_up_loading())));
        assert_at_all_sizes("model-loading", &mut state);
        let mut state = on_the_page_of_downloads(choices_with_downloads());
        state.set_loading(Some(made_up_loading()));
        assert_at_all_sizes("model-get-loading", &mut state);
    }

    #[test]
    fn a_running_download_leaves_three_rows_for_the_conversation() {
        let mut state = finished();
        state.set_loading(Some(made_up_loading()));
        for (pad, enough) in [(0, HEADER_ROWS + 4), (1, HEADER_ROWS + 5)] {
            let mut buffer = Buffer::empty(Rect::new(0, 0, 80, enough));
            let theme = state.colours();
            let row = draw_loading(&mut buffer, &state, enough, pad, &theme);
            assert_eq!(row, HEADER_ROWS + 3);
            let below = enough - 1;
            let row = draw_loading(&mut buffer, &state, below, pad, &theme);
            assert_eq!(row, below, "it has no room");
        }
    }

    #[test]
    fn a_session_without_its_key_shows_the_models_and_why() {
        let mut state = on_the_page_of(made_up_choices(), "/model");
        state.hold_prompts(Some(HeldPrompts::NoKey(MissingKey {
            model: "deepseek-flash".to_owned(),
            variable: "EXAMPLE_API_KEY".to_owned(),
            why: "the profile's key variable EXAMPLE_API_KEY is not set".to_owned(),
            can_be_added: true,
        })));
        state.show_models(made_up_choices(), None);
        for (size, columns, rows) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
            let name = format!("model-no-key{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
    }

    #[test]
    fn a_project_that_allows_only_local_models_shows_no_hosted_one() {
        let only_local = halter_core::policy::OnlyLocal {
            by_user: false,
            by_project: true,
        };
        let choices = made_up_choices_with_servers().kept_to(only_local);
        let mut state = on_the_page_of(choices, "/model");
        for (size, columns, rows) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
            let name = format!("model-only-local{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
    }

    #[test]
    fn a_server_on_this_machine_has_its_list_and_question() {
        let sizes = [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)];
        let mut state = on_the_page_of(made_up_choices_with_servers(), "/model");
        for _ in 0..6 {
            state.take_key(KeyEvent::from(KeyCode::Down));
        }
        state.take_key(KeyEvent::from(KeyCode::Enter));
        for _ in 0..3 {
            state.take_key(KeyEvent::from(KeyCode::Down));
        }
        for (size, columns, rows) in sizes {
            let name = format!("model-server{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
        for _ in 0..2 {
            state.take_key(KeyEvent::from(KeyCode::Up));
        }
        state.take_key(KeyEvent::from(KeyCode::Enter));
        for (size, columns, rows) in sizes {
            let name = format!("model-question{size}");
            assert_fixture(&name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
    }

    #[test]
    fn a_search_for_a_model_shows_what_matches() {
        let mut state = on_the_model_page("/model deep");
        for (name, columns, rows) in [
            ("model-search", 100, 30),
            ("model-search-80", 80, 24),
            ("model-search-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, columns, rows, "00:55.000"));
        }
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
        state.take_key(KeyEvent::from(KeyCode::Down));
        let y = KeyEvent::from(KeyCode::Char('y'));
        let screen = text(&drawn(&mut state, SMALLEST.0, SMALLEST.1, "00:50.000"));
        assert!(screen.contains("Dates are stored"), "{screen}");
        state.take_key(y);
        assert_eq!(state.screen_action, None);
        let screen = text(&drawn(&mut state, SMALLEST.0, SMALLEST.1, "00:50.000"));
        assert!(screen.contains("Make the window bigger"), "{screen}");

        drawn(&mut state, 60, 18, "00:50.000");
        state.take_key(y);

        let second = made_up_notes().swap_remove(1).note;
        assert_eq!(
            state.screen_action,
            Some(ScreenAction::Notes(NotesAsk::Answer(
                second,
                NoteAnswer::Keep
            )))
        );
        assert_eq!(state.note, None);
    }

    /// A session with jobs that run and jobs that have ended.
    fn with_jobs() -> State {
        let mut state = finished();
        for event in [
            job_started(5, "01:00.000", 1, "npm run dev", &[5173]),
            job_started(6, "02:00.000", 2, "make test", &[]),
            job_started(7, "03:00.000", 3, "cargo watch -x check", &[]),
            job_started(
                8,
                "04:00.000",
                4,
                "cd api\npython -m http.server 8000",
                &[8000],
            ),
            job_ended(9, "05:12.000", 2, &job_exit(1), 192_000, 208_900),
            job_ended(
                10,
                "15:04.000",
                3,
                &JobEnding::StoppedByModel,
                724_000,
                1_150_000,
            ),
        ] {
            state.take_event(event);
        }
        state
    }

    /// A folder for the outputs of jobs that goes away with this.
    struct Outputs(PathBuf);

    impl Outputs {
        fn new(name: &str) -> Outputs {
            let folder =
                std::env::temp_dir().join(format!("halter-screen-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).expect("the folder is new");
            Outputs(folder)
        }

        fn print(&self, job: u32, lines: std::ops::Range<usize>) {
            let mut text = String::new();
            for number in lines {
                let _ = writeln!(text, "GET /page/{number} 200");
            }
            let file = self.0.join(format!("job-{job}.txt"));
            std::fs::write(file, text).expect("the file is writable");
        }
    }

    impl Drop for Outputs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_jobs_page_drops_columns_as_the_window_gets_narrow() {
        let outputs = Outputs::new("jobs");
        outputs.print(1, 1..1000);
        outputs.print(4, 1..3);
        let mut state = with_jobs();
        typed(&mut state, "/jobs");
        state.take_key(KeyEvent::from(KeyCode::Enter));
        assert!(state.look_at_jobs(&outputs.0, at("43:10.000")));
        for (name, width, height) in [
            ("jobs", 100, 30),
            ("jobs-80", 80, 24),
            ("jobs-60", 60, 24),
            ("jobs-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, width, height, "43:10.000"));
        }
    }

    #[test]
    fn the_helpers_page_drops_columns_as_the_window_gets_narrow() {
        let mut state = State::new();
        state.show_earlier(&a_record_with_helpers());
        typed(&mut state, "/helpers");
        state.take_key(KeyEvent::from(KeyCode::Enter));
        for (name, width, height) in [
            ("helpers", 100, 30),
            ("helpers-80", 80, 24),
            ("helpers-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, width, height, "43:10.000"));
        }
    }

    #[test]
    fn the_words_about_a_helper_are_in_sight_with_its_row_below_a_long_table() {
        let mut lines = a_record_with_helpers();
        let fourth =
            |line: &event::Line| matches!(line.entry, Entry::HelperStarted { helper: 4, .. });
        let last = lines.iter().position(fourth).unwrap();
        for number in (5..20).rev() {
            let mut started = lines[last].clone();
            if let Entry::HelperStarted { helper, .. } = &mut started.entry {
                *helper = number;
            }
            lines.insert(last + 1, started);
        }
        let mut state = State::new();
        state.show_earlier(&lines);
        typed(&mut state, "/helpers");
        state.take_key(KeyEvent::from(KeyCode::Enter));
        for _ in 5..20 {
            state.take_key(KeyEvent::from(KeyCode::Up));
        }

        let shown = text(&drawn(&mut state, 80, 24, "43:10.000"));

        let row = shown.find("❯  Is there").unwrap();
        let folded = row + shown[row..].find(marks::FOLDED).unwrap();
        let after = &shown[folded..];
        assert!(
            after.contains("Is there a faster way to count days?"),
            "{shown}"
        );
        assert!(
            after.contains("Halter was stopped while it ran."),
            "{shown}"
        );
    }

    #[test]
    fn the_status_line_counts_the_helpers_that_run() {
        let explorers = |count: usize| {
            let part = helpers_part(&vec![HelperRole::Explorer; count], &DARK);
            part.map(|part| Line::from(part.spans).to_string())
        };
        assert_eq!(explorers(0), None);
        assert_eq!(explorers(1).as_deref(), Some("1 explorer"));
        assert_eq!(explorers(4).as_deref(), Some("4 explorers"));

        let mut state = State::new();
        for line in a_record_with_helpers().into_iter().take(6) {
            state.take_event(Event::Recorded(line));
        }
        let shown = text(&drawn(&mut state, 100, 30, "00:05.000"));
        let last = shown.lines().last().unwrap();
        assert!(last.contains("1 explorer "), "{shown}");
        let question = "explore Which functions of src/dates.py take two dates?";
        assert!(shown.contains(question), "{shown}");
    }

    #[test]
    fn a_jobs_output_stays_at_its_end_until_the_user_scrolls_up() {
        let outputs = Outputs::new("output");
        outputs.print(1, 1..100);
        let mut state = with_jobs();
        typed(&mut state, "/jobs");
        state.take_key(KeyEvent::from(KeyCode::Enter));
        state.take_key(KeyEvent::from(KeyCode::Enter));
        state.look_at_jobs(&outputs.0, at("43:10.000"));
        for (name, width, height) in [
            ("job-output", 100, 30),
            ("job-output-80", 80, 24),
            ("job-output-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, width, height, "43:10.000"));
        }

        outputs.print(1, 1..120);
        state.look_at_jobs(&outputs.0, at("43:11.000"));
        let shown = text(&drawn(&mut state, 80, 24, "43:11.000"));
        assert!(shown.contains("/page/119 "), "{shown}");

        state.take_mouse(
            MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column: 5,
                row: 5,
                modifiers: KeyModifiers::NONE,
            },
            at("43:11.000"),
        );
        outputs.print(1, 1..140);
        state.look_at_jobs(&outputs.0, at("43:12.000"));
        let shown = text(&drawn(&mut state, 80, 24, "43:12.000"));
        assert!(!shown.contains("/page/119 "), "{shown}");
        assert!(shown.contains("/page/110 "), "{shown}");

        state.take_key(KeyEvent::from(KeyCode::End));
        state.look_at_jobs(&outputs.0, at("43:13.000"));
        let shown = text(&drawn(&mut state, 80, 24, "43:13.000"));
        assert!(shown.contains("/page/139 "), "{shown}");

        state.take_key(KeyEvent::from(KeyCode::Esc));
        let list = text(&drawn(&mut state, 80, 24, "43:13.000"));
        assert!(list.contains("make test"), "{list}");
    }

    #[test]
    fn the_question_before_closing_names_the_jobs_that_stop() {
        let mut state = with_jobs();
        typed(&mut state, "/quit");
        assert_eq!(state.take_key(KeyEvent::from(KeyCode::Enter)), None);
        for (name, width, height) in [
            ("closing", 100, 30),
            ("closing-80", 80, 24),
            ("closing-40", 40, 12),
        ] {
            assert_fixture(name, &drawn(&mut state, width, height, "43:10.000"));
        }
        let ending = job_exit(0);
        state.take_event(job_ended(11, "43:11.000", 1, &ending, 1, 1));
        let shown = text(&drawn(&mut state, 100, 30, "43:11.000"));
        assert!(shown.contains("1 job is running and will be stopped. Close?"));
        assert!(shown.contains("stop the job and close"), "{shown}");
        state.take_event(job_ended(12, "43:11.000", 4, &ending, 1, 1));
        let shown = text(&drawn(&mut state, 100, 30, "43:11.000"));
        assert!(
            shown.contains("No job is running any more. Close?"),
            "{shown}"
        );
        assert!(!shown.contains("stop the job"), "{shown}");
    }

    #[test]
    fn the_status_line_says_while_the_reviewer_answers_and_keeps_that_longer_than_the_context() {
        let last = |state: &mut State, width: u16| -> String {
            let shown = text(&drawn(state, width, 24, "43:10.000"));
            shown.lines().last().unwrap_or_default().to_owned()
        };
        let mut state = with_jobs();
        assert!(!last(&mut state, 100).contains("mode"));
        state.switch_who_answers(WhenAsked::Review);
        assert!(last(&mut state, 100).contains("   allow mode   cost "));
        for width in SMALLEST.0..100 {
            let line = last(&mut state, width);
            assert!(
                line.contains("allow mode") || !line.contains("context "),
                "{line}"
            );
        }
        state.switch_who_answers(WhenAsked::Ask);
        assert!(!last(&mut state, 100).contains("mode"));
    }

    #[test]
    fn the_status_line_says_bypass_mode_at_every_width() {
        let mut state = with_jobs();
        let mut facts = facts();
        facts.in_force.when_asked = WhenAsked::Bypass;
        for width in SMALLEST.0..120 {
            let shown = text(&drawn_by(&mut state, &facts, width, 24, "43:10.000"));
            let last = shown.lines().last().unwrap_or_default();
            assert!(last.contains("bypass mode"), "{last}");
        }
    }

    #[test]
    fn the_status_line_counts_the_jobs_and_drops_them_before_the_cost() {
        let last = |state: &mut State, width: u16| -> String {
            let shown = text(&drawn(state, width, 24, "43:10.000"));
            shown.lines().last().unwrap_or_default().to_owned()
        };
        let mut state = with_jobs();
        let whole = last(&mut state, 100);
        assert!(whole.contains("2 jobs   context "), "{whole}");
        let mut seen = Vec::new();
        for width in (SMALLEST.0..100).rev() {
            let line = last(&mut state, width);
            let has = ["cache ", "context ", "jobs", "cost "].map(|part| line.contains(part));
            if seen.last() != Some(&has) {
                seen.push(has);
            }
        }
        let order = [
            [true, true, true, true],
            [false, true, true, true],
            [false, false, true, true],
            [false, false, false, true],
        ];
        assert!(order.starts_with(&seen), "{seen:?}");
        assert!(seen.len() >= 2, "{seen:?}");

        let ending = job_exit(0);
        state.take_event(job_ended(11, "43:11.000", 1, &ending, 1, 1));
        assert!(last(&mut state, 100).contains("   1 job   "));
        state.take_event(job_ended(12, "43:11.000", 4, &ending, 1, 1));
        assert!(!last(&mut state, 100).contains("job"));
    }

    #[test]
    fn a_short_window_scrolls_the_status_page() {
        let mut state = finished();
        typed(&mut state, "/status");
        state.take_key(KeyEvent::from(KeyCode::Enter));
        let top = text(&drawn(&mut state, 80, 14, "00:50.000"));
        assert!(top.contains("Session 6b7c8d90"), "{top}");
        assert!(top.contains("esc close   ↑ ↓ scroll"), "{top}");

        for _ in 0..5 {
            state.take_key(KeyEvent::from(KeyCode::PageDown));
        }

        let end = text(&drawn(&mut state, 80, 14, "00:50.000"));
        assert!(!end.contains("Session 6b7c8d90"), "{end}");
        let rows: Vec<&str> = end.lines().collect();
        // The page's last line sits above an empty row and the status line.
        assert!(rows[9].contains("halter meter 0193f2a1"), "{end}");
        assert!(
            rows[11].contains("Click ⧉ or press ⌃Y to copy it."),
            "{end}"
        );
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
            Some("Sent the code block to the clipboard.")
        );
    }

    #[test]
    fn a_window_under_24_rows_has_no_empty_rows_in_the_writing_area() {
        let writing_rows = |height| {
            let buffer = drawn(&mut finished(), 100, height, "00:50.000");
            fills(&buffer)
                .lines()
                .filter(|row| row.contains('w'))
                .count()
        };
        assert_eq!(writing_rows(24), 3);
        assert_eq!(writing_rows(23), 1);
    }

    #[test]
    fn a_short_window_scrolls_the_key_list_to_its_end() {
        let mut state = finished();
        typed(&mut state, "?");
        let top = text(&drawn(&mut state, 80, 24, "00:50.000"));
        assert!(!top.contains("/quit"), "{top}");
        assert!(top.contains("esc close   ↑ ↓ scroll"), "{top}");

        for _ in 0..5 {
            state.take_key(KeyEvent::from(KeyCode::PageDown));
        }

        assert_fixture("key-list-short", &drawn(&mut state, 80, 24, "00:50.000"));
    }

    #[test]
    fn a_list_with_too_little_room_shows_the_rows_around_the_chosen_one() {
        let mut state = finished();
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

    #[test]
    fn a_reply_shows_its_table_lined_up_in_a_wide_and_a_narrow_window() {
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "list the chapters"));
        state.take_event(turn_started(2, "00:00.010"));
        state.take_event(reply(
            3,
            "00:04.000",
            "*A Made-Up Book* has 3 chapters:\n\n| Ch. | Title | Book pages | Page count |\n\
             |---:|---|---|---:|\n| | **Part I: Foundations** | | |\n| 1 | Introduction | 3–15 \
             | 13 |\n| 2 | Continuous Integration and Deployment | 17–35 | 19 |\n| | **Part II: \
             Practice** | | |\n| 10 | Interfaces for Review | 157–174 | 18 |\n| | **Total** | | \
             **50** |\n\n> The counts leave out blank pages.\n\n---\n\nSee [the \
             index](https://example.com/index).",
            3000,
        ));
        state.take_event(prompt_ended(4, "00:42.000"));

        assert_fixture("reply-table", &drawn(&mut state, 100, 38, "00:50.000"));
        assert_fixture(
            "reply-table-narrow",
            &drawn(&mut state, 40, 60, "00:50.000"),
        );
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

    /// The start of the row of keys once a command has been shown to its end, in a window without
    /// a row for each key.
    const ANSWER_KEYS: &str = "y run it this once   n don't run it";

    /// A question's lines as text.
    fn question_text(view: &QuestionView) -> Vec<String> {
        view.lines
            .iter()
            .map(|line| line.iter().map(|span| span.content.as_ref()).collect())
            .collect()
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
            first_line: STOPPED.to_owned(),
            short: "bash deploy.sh".to_owned(),
            command: "bash deploy.sh".to_owned(),
            hanging: 0,
            finding: "It matches an ask rule.".to_owned(),
            reach: "No sandbox holds it.".to_owned(),
            script_files: vec![
                "It runs deploy.sh (412 bytes).".to_owned(),
                "It runs project code that Halter can't show.".to_owned(),
            ],
            files: vec![file],
            opens: None,
            command_top: 0,
            shown_at: None,
            seen_all: false,
            scrolls: false,
        };
        let last = "It runs project code that Halter can't show.";
        for room in 4..16 {
            let view = question_lines(&question, 45, room, &DARK);
            let text = question_text(&view).join("\n");
            assert!(view.lines.len() <= room, "{room}: {text}");
            if view.shows_the_end {
                assert!(text.contains(last), "room {room}:\n{text}");
                assert!(text.contains("run it this once"), "room {room}:\n{text}");
            }
            assert!(text.contains("don't run it"), "room {room}:\n{text}");
            // Everything stands apart once there is a row for each key and each empty row.
            assert_eq!(
                text.contains("\n\ny   run it"),
                room >= 12,
                "{room}:\n{text}"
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
        for key in [
            "y   run it this once",
            "n   don't run it",
            "v   read the scripts first",
        ] {
            assert!(screen.contains(key), "{key:?} in {screen}");
        }
        let first = writing_rows(&buffer)[0];
        let rows: Vec<u16> = (0..38)
            .filter(|y| colour_at(&buffer, 3, *y) == (DARK.red, DARK.writing_fill))
            .collect();
        assert!(
            rows.contains(&first),
            "the bar rows {rows:?} miss row {first}"
        );
    }

    /// A session waiting on the question about a call to a server's tool.
    fn asked_about_a_call() -> State {
        asked_about_a_call_to("create_issue")
    }

    fn asked_about_a_call_to(tool: &str) -> State {
        let name = format!("github__{tool}");
        let mut state = waiting();
        let body = "The uploader sends the same part again after a 413 and never gives up, so the \
                    queue behind it stays full.\n\nrepo    acme/other";
        let input = json!({
            "repo": "acme/shop",
            "title": "Uploader retries forever on 413",
            "body": body,
            "labels": ["bug"],
        });
        let call = ("call_7", name.as_str(), input);
        state.take_event(reply_with_calls(3, "00:01.000", "", &[call]));
        state.take_event(line(
            4,
            "00:02.000",
            "approval_requested",
            json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {
                    "kind": "tool_call",
                    "name": name,
                    "server": {"name": "github", "tool": tool},
                    "findings": [{"finding": "tool_asks"}]
                }
            }),
        ));
        state
    }

    #[test]
    fn an_arguments_rows_end_with_words_and_lose_no_character() {
        for (text, width, rows) in [
            ("", 5, vec![""]),
            ("one two three", 7, vec!["one two ", "three"]),
            ("a  b", 2, vec!["a  ", "b"]),
            ("abcdefgh ij", 6, vec!["abcdef", "gh ij"]),
            ("x abcdefgh", 5, vec!["x ", "abcde", "fgh"]),
            ("宽", 1, vec!["宽"]),
            // One column where the terminal joins the two characters, and two where it doesn't.
            (
                "\u{644}\u{627}\u{644}\u{627}",
                3,
                vec!["\u{644}\u{627}\u{644}", "\u{627}"],
            ),
        ] {
            assert_eq!(pieces_of_words(text, width), rows, "{text:?}");
        }
    }

    #[test]
    fn a_question_about_a_call_shows_each_argument_with_its_rows_under_its_value() {
        let mut state = asked_about_a_call();

        let buffer = drawn(&mut state, 100, 38, "00:03.000");

        assert_fixture("tool-question", &buffer);
        let first = writing_rows(&buffer)[0];
        assert_eq!(colour_at(&buffer, 3, first), (DARK.red, DARK.writing_fill));

        let mut state = asked_about_a_call();
        let screen = text(&drawn(&mut state, 40, 12, "00:03.000"));
        assert!(screen.contains("don't run it"), "{screen}");
        assert!(!state.question.unwrap().seen_all);

        // A narrow window has the whole name of the tool too.
        let mut state = asked_about_a_call_to("create_an_issue_everywhere");
        let screen = text(&drawn(&mut state, 40, 70, "00:03.000"));
        assert!(screen.contains(" create_an_issue_everywhere:"), "{screen}");
        assert!(state.question.unwrap().seen_all);
    }

    /// A session that waits on the question about a call to Halter's own tool `name` with `input`,
    /// asked for `finding`.
    fn asked_about_halters_tool(
        name: &str,
        input: &serde_json::Value,
        finding: &serde_json::Value,
    ) -> State {
        let mut state = waiting();
        state.take_event(reply_with_calls(
            3,
            "00:01.000",
            "",
            &[("call_7", name, input.clone())],
        ));
        state.take_event(line(
            4,
            "00:02.000",
            "approval_requested",
            json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {
                    "kind": "tool_call", "name": name, "findings": [finding]
                }
            }),
        ));
        state
    }

    #[test]
    fn a_question_about_the_web_says_where_the_words_and_the_address_go() {
        let query = json!({"query": "rust 1.100 release notes"});
        let address = json!({
            "address": "https://docs.example/guides/dates?from=project&note=the%20parser%20fails"
        });
        for (fixture, name, input, finding, bar) in [
            (
                "search-question",
                "web_search",
                query,
                "search_not_chosen",
                DARK.green,
            ),
            (
                "address-question",
                "web_fetch",
                address,
                "address_not_given",
                DARK.red,
            ),
        ] {
            for (size, width, height) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
                let mut state =
                    asked_about_halters_tool(name, &input, &json!({"finding": finding}));
                let buffer = drawn(&mut state, width, height, "00:03.000");
                assert_fixture(&format!("{fixture}{size}"), &buffer);
                let first = writing_rows(&buffer)[0];
                assert_eq!(colour_at(&buffer, 3, first), (bar, DARK.writing_fill));
                // The smallest window has no room for the reasons, so it takes no yes.
                let fits = width > 40;
                assert_eq!(state.question.unwrap().seen_all, fits, "{fixture}{size}");
            }
        }
    }

    // The question says something else on a Mac, where no wall is around the install.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_question_about_an_install_shows_everything_it_brings() {
        let plan = [
            "Would install 1 formula:",
            "ripgrep 15.1.0",
            "Would install 1 dependency for ripgrep:",
            "pcre2 10.47",
        ];
        let finding = json!({"finding": "installs", "plan": plan});
        for (size, width, height) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
            let input = json!({"formula": "ripgrep"});
            let mut state = asked_about_halters_tool("brew_install", &input, &finding);
            let buffer = drawn(&mut state, width, height, "00:03.000");
            assert_fixture(&format!("install-question{size}"), &buffer);
            let first = writing_rows(&buffer)[0];
            assert_eq!(colour_at(&buffer, 3, first), (DARK.red, DARK.writing_fill));
        }
    }

    #[test]
    fn a_question_about_a_push_shows_what_is_sent_and_what_to_look_at() {
        for (fixture, facts, branch) in [
            ("push-question", plain_push(), "fix-dates"),
            ("push-question-risky", risky_push(), "main"),
        ] {
            let mut finding = serde_json::to_value(facts).unwrap();
            finding["finding"] = json!("pushes");
            for (size, width, height) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
                let input = json!({"branch": branch});
                let mut state = asked_about_halters_tool("push", &input, &finding);
                let buffer = drawn(&mut state, width, height, "00:03.000");
                assert_fixture(&format!("{fixture}{size}"), &buffer);
                let first = writing_rows(&buffer)[0];
                assert_eq!(colour_at(&buffer, 3, first), (DARK.red, DARK.writing_fill));
            }
        }
    }

    #[test]
    fn a_question_about_a_copy_shows_both_paths_whole_and_offers_the_folder_where_it_can() {
        let input = json!({"from": "out/report.pdf", "to": "~/Desktop/quarterly report.pdf"});
        let alone = json!({"finding": "copies_out"});
        let opens = json!({"finding": "copies_out", "opens": "/home/user/Desktop"});
        for (fixture, finding, offers) in [
            ("copy-question", alone, false),
            ("copy-question-with-folder", opens, true),
        ] {
            for (size, width, height) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
                let mut state = asked_about_halters_tool("copy_out", &input, &finding);
                let buffer = drawn(&mut state, width, height, "00:03.000");
                assert_fixture(&format!("{fixture}{size}"), &buffer);
                let screen = text(&buffer);
                assert!(screen.contains("don't copy it"), "{screen}");
                // The smallest window has no room for both paths, so it takes no yes.
                let fits = width > 40;
                let shows_the_key = screen.contains("let commands write");
                assert_eq!(shows_the_key, offers && fits, "{screen}");
                assert_eq!(screen.contains("~/Desktop/quarterly report.pdf"), fits);
                assert_eq!(state.question.unwrap().seen_all, fits, "{size}");
            }
        }
    }

    #[test]
    fn a_question_about_a_key_names_it_above_the_command_that_needs_it() {
        for (size, width, height) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
            let mut state = waiting();
            let command = "npm publish --access public";
            let input = json!({ "command": command, "grants": ["NPM_TOKEN"] });
            state.take_event(reply_with_calls(
                3,
                "00:01.000",
                "",
                &[("call_7", "shell", input)],
            ));
            state.take_event(line(
                4,
                "00:02.000",
                "approval_requested",
                json!({
                    "call_id": "call_7",
                    "input_sha256": "a".repeat(64),
                    "question": {"kind": "keys", "names": ["NPM_TOKEN"]}
                }),
            ));
            let buffer = drawn(&mut state, width, height, "00:03.000");
            assert_fixture(&format!("key-question{size}"), &buffer);
            for part in ["NPM_TOKEN", "npm publish", "keep it from them"] {
                assert!(text(&buffer).contains(part), "{part}");
            }
        }
    }

    #[test]
    fn a_folder_question_names_the_folder_and_what_commands_could_do_there() {
        for (size, width, height) in [("", 100, 30), ("-80", 80, 24), ("-40", 40, 12)] {
            let mut state = waiting();
            let command = "cp -r out /home/user/Desktop/report";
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
                    "question": {"kind": "folder", "folder": "/home/user/Desktop"}
                }),
            ));
            let buffer = drawn(&mut state, width, height, "00:03.000");
            assert_fixture(&format!("folder-question{size}"), &buffer);
            assert!(text(&buffer).contains("keep it closed"));
            let first = writing_rows(&buffer)[0];
            let bar = (DARK.green, DARK.writing_fill);
            assert_eq!(colour_at(&buffer, 3, first), bar);
        }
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
            screen.contains("add them under Allowed hosts in /settings."),
            "{screen}"
        );
        assert!(
            screen.contains("y   allow them for this session"),
            "{screen}"
        );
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

        // The longest key and its words take 31 columns, and 10 stay free beside them.
        let mut shows = |width, key: &str| {
            let screen = text(&drawn(&mut state, width, 80, "00:03.000"));
            screen.contains(key)
        };
        assert!(shows(41, "y   allow them for this session"));
        assert!(shows(40, "y allow them for this session"));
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
            "Halter stopped this command before it ran (rows 1 to 7 of 40):",
            "It would tear down",
            "It runs deploy.sh",
            "↓ to the last row, then y answers   n don't run it",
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
        assert!(screen.contains("(rows 34 to 40 of 40):"), "{screen}");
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
    fn the_question_says_what_stopped_in_bold_red_and_what_its_keys_do_quietly() {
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
        let keys = row_of("y   run it this once");
        let key = &buffer[(column, keys)];
        assert_eq!((key.fg, key.bg), (DARK.text, DARK.writing_fill));
        let words = &buffer[(column + 4, keys)];
        assert_eq!((words.fg, words.bg), (DARK.quiet, DARK.writing_fill));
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
            for wanted in ["y needs a bigger window", "n don't run"] {
                assert!(screen.contains(wanted), "{width}x{height}:\n{screen}");
            }
            assert!(screen.contains("halter"), "{width}x{height}:\n{screen}");
            // The command is all there, so there are no rows to count.
            assert!(!screen.contains("(rows"), "{width}x{height}:\n{screen}");
            let y = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE);
            assert_eq!(state.take_key(y), None);
        }
        let screen = text(&drawn(&mut state, 100, 38, "00:03.000"));
        assert!(screen.contains("y   run it this once"), "{screen}");
    }

    #[test]
    fn a_question_asks_for_a_bigger_window_only_where_its_last_row_is_out_of_sight() {
        let steps: Vec<String> = (1..=40).map(|n| format!("echo step {n}")).collect();
        for width in [SMALLEST.0, 60, 100] {
            let mut answered = 0;
            for height in SMALLEST.1..=40 {
                let mut state = questioned(&steps.join("\n"));
                drawn(&mut state, width, height, "00:03.000");
                for _ in 0..40 {
                    state.take_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
                }

                let screen = text(&drawn(&mut state, width, height, "00:03.000"));

                // The last line about the command ends with these words, however it wraps.
                let whole = screen.contains("step 40") && screen.contains("session).");
                let bigger = screen.contains("needs a bigger window");
                assert_eq!(bigger, !whole, "{width}x{height}:\n{screen}");
                answered += u32::from(whole);
            }
            assert!(answered > 0, "no height at {width} columns shows it all");
        }
    }

    #[test]
    fn the_lowest_window_with_empty_rows_still_shows_the_keys() {
        let steps: Vec<String> = (1..=40).map(|n| format!("echo step {n}")).collect();
        let mut state = questioned(&steps.join("\n"));
        let screen = text(&drawn(&mut state, 100, 24, "00:03.000"));

        assert!(
            screen.contains("↓ to the last row, then y answers   n don't run it"),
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
            assert!(screen.contains("y run it this once"), "{screen}");
        }
    }

    #[test]
    fn a_question_scrolls_only_when_one_row_is_missing() {
        let steps: Vec<String> = (1..=10).map(|n| format!("echo step {n}")).collect();
        let question = questioned(&steps.join("\n")).question.unwrap();
        let width = 60;
        let drawn_in = |room: usize| {
            let command = command_rows(&question, width);
            let after = wrap("It would tear down.", width);
            tight_question_lines(&question, command, after, width, room, &DARK)
        };
        let words = |view: &QuestionView| -> Vec<String> {
            view.lines
                .iter()
                .map(|row| row.iter().map(|span| span.content.as_ref()).collect())
                .collect()
        };
        // The heading, the ten steps, what follows them and the two rows set aside for the keys.
        let all = 1 + 10 + 1 + 2;

        let whole = drawn_in(all);
        assert!(!whole.scrolls && whole.shows_the_end);
        let rows = words(&whole);
        assert_eq!(rows[0], "Halter stopped this command before it ran:");
        assert_eq!(rows[11], "It would tear down.");

        // The heading counts the rows now, and takes a second row of its own for that.
        let short = drawn_in(all - 1);
        assert!(short.scrolls && !short.shows_the_end);
        let rows = words(&short);
        assert_eq!(rows.len(), all - 1);
        assert_eq!(
            rows[..2].join(" "),
            "Halter stopped this command before it ran (rows 1 to 8 of 10):"
        );
        assert_eq!(rows[9], "  echo step 8");
        assert_eq!(rows[10], "It would tear down.");
    }

    #[test]
    fn a_line_is_split_after_as_many_columns_as_fit() {
        assert_eq!(split_at_column("repo   acme", 7), ("repo   ", "acme"));
        assert_eq!(split_at_column("字字 a", 3), ("字", "字 a"));
        assert_eq!(split_at_column("ab", 9), ("ab", ""));
    }

    #[test]
    fn a_question_that_fits_can_be_answered_at_every_width() {
        let scripts = json!([
            {"path": "deploy.sh", "size": 412, "sha256": "ab", "changed_in_session": true}
        ]);
        let findings = json!([{"finding": "grant", "name": "DEPLOY_TOKEN"}]);
        for width in 60..120 {
            let mut state = asked_for("./deploy.sh", &findings, &scripts);
            let screen = text(&drawn(&mut state, width, 24, "00:30.000"));
            assert!(
                state.question.as_ref().unwrap().seen_all,
                "{width}:\n{screen}"
            );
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

    /// A session whose first prompt was cut off.
    fn cut_off() -> State {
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
        state
    }

    #[test]
    fn a_small_window_shows_each_key_of_the_cut_off_bar() {
        let (width, height) = SMALLEST;
        for (stop_armed, keys) in [
            (false, ["return carry on   s end it", "r rewind"]),
            (true, ["return carry on", "s again to end it   r rewind"]),
        ] {
            let mut state = cut_off();
            state.cut_off.as_mut().unwrap().stop_armed = stop_armed;
            let shown = text(&drawn(&mut state, width, height, "00:30.000"));
            for key in keys {
                assert!(shown.contains(key), "{key:?}\n{shown}");
            }
        }
    }

    #[test]
    fn the_cut_off_bar_explains_its_keys_only_where_they_fit() {
        let explained = |width, height| {
            let mut state = cut_off();
            let shown = text(&drawn(&mut state, width, height, "00:30.000"));
            shown.contains("return   carry on from here")
        };
        assert!(explained(100, 24));
        assert!(!explained(100, 23));
        assert!(explained(55, 24));
        assert!(!explained(54, 24));
    }

    #[test]
    fn a_compact_window_gives_the_cut_off_bar_its_two_rows_alone() {
        let mut state = cut_off();
        for (height, rows, key) in [
            (24, 7, "return   carry on from here"),
            (23, 2, "return carry on   s end it   r rewind"),
        ] {
            let buffer = drawn(&mut state, 100, height, "00:30.000");
            let filled = fills(&buffer);
            let bar_rows = filled.lines().filter(|row| row.contains('w')).count();
            assert_eq!(bar_rows, rows, "{height} rows");
            assert!(text(&buffer).contains(key), "{}", text(&buffer));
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

    /// The text of these rows, each without the spaces at its end.
    fn rows_of(buffer: &Buffer, rows: std::ops::Range<usize>) -> Vec<String> {
        rows.map(|row| row_text(buffer, row).trim_end().to_owned())
            .collect()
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
        assert_fixture("rewind-preview", &drawn(&mut state, 100, 38, "55:01.000"));

        let usual = drawn(&mut state, 80, 24, "55:02.000");
        assert_eq!(
            rows_of(&usual, 17..24),
            [
                "",
                "      return rewind the files and the conversation",
                "      c rewind only the conversation   f rewind only the files",
                "      d show the diff",
                "      i also restore the files that changed while a command was cut off",
                "",
                "   esc go back   ↑ ↓ scroll                          cache 97%   cost $0.0031",
            ]
        );
    }

    #[test]
    fn a_compacted_session_offers_its_digest_and_a_rewind_that_undoes_the_compaction() {
        let record: Vec<halter_core::event::Line> =
            include_str!("../../../halter-core/tests/fixtures/long_run_record.jsonl")
                .lines()
                .take(40)
                .map(|line| serde_json::from_str(line).expect("the fixture's lines are lines"))
                .collect();
        let mut state = State::new();
        state.show_earlier(&record);
        assert_fixture("compacted", &drawn(&mut state, 100, 30, "02:00.000"));
        for (width, height) in [(80, 24), (40, 12)] {
            let screen = text(&drawn(&mut state, width, height, "02:00.000"));
            let last = screen.lines().last().expect("the screen has rows");
            assert!(last.contains("return read the digest"), "{last:?}");
        }

        let mut state = choosing_a_rewind(&record);
        let Some(Action::PreviewRewind(to)) = state.take_key(key(KeyCode::Enter)) else {
            panic!("the send key asks what it would do");
        };
        let receipt = Box::default();
        state.take_event(Event::RewindPreview { to, receipt });
        assert_fixture("rewind-uncompacts", &drawn(&mut state, 80, 24, "02:01.000"));
    }

    #[test]
    fn the_smallest_window_shows_what_a_rewind_would_do_and_all_its_keys() {
        let (width, height) = SMALLEST;
        let mut state = choosing_a_rewind(&rewound_record());
        let menu = drawn(&mut state, width, height, "55:00.000");
        assert_eq!(
            rows_of(&menu, 9..11),
            ["      ↑ ↓ choose   return preview", ""]
        );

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
        let preview = drawn(&mut state, width, height, "55:01.000");
        assert_eq!(
            rows_of(&preview, 3..11),
            [
                "      Rewind to before prompt 4",
                "      Halter will delete these files",
                "         src/leap.py",
                "            it wasn't there before",
                "      return rewind   f only files",
                "      c only conversation   d diff",
                "      i also the cut-off files",
                "",
            ]
        );
    }

    #[test]
    fn the_rewind_page_names_the_jobs_it_stops_and_offers_the_files_beside_them() {
        let mut state = choosing_a_rewind(&rewound_record());
        let Some(Action::PreviewRewind(to)) = state.take_key(key(KeyCode::Enter)) else {
            panic!("the send key asks what it would do");
        };
        let left = |path: &str, reason| LeftAlonePath {
            path: path.to_owned(),
            reason,
        };
        let receipt = Receipt {
            stopped_jobs: vec![StoppedJob {
                job: 2,
                command: "npm run dev".to_owned(),
            }],
            restored: vec![RestoredPath {
                path: "src/dates.py".to_owned(),
                action: RestoreAction::ContentsPutBack,
                beside_jobs: vec![2],
            }],
            left_alone: vec![
                left(
                    "dev.log",
                    LeftAloneReason::ChangedBesideJobs { jobs: vec![2] },
                ),
                left("make.log", LeftAloneReason::CutOff),
            ],
            left_beside_jobs: 1,
            network_known: true,
            ..Receipt::default()
        };
        state.take_event(Event::RewindPreview {
            to,
            receipt: Box::new(receipt),
        });
        let usual = drawn(&mut state, 80, 24, "55:01.000");
        assert_eq!(
            rows_of(&usual, 7..13),
            [
                "",
                "      Halter will stop these background jobs",
                "",
                "         job 2   npm run dev",
                "",
                "",
            ]
        );
        assert_eq!(
            rows_of(&usual, 20..22),
            [
                "      i also restore the files that changed while a command was cut off",
                "      j also restore the files that changed while a job ran",
            ]
        );
        let (width, height) = SMALLEST;
        let smallest = drawn(&mut state, width, height, "55:02.000");
        assert_eq!(
            rows_of(&smallest, 3..11),
            [
                "      Rewind to before prompt 4",
                "      Halter will stop these",
                "      background jobs",
                "      return rewind   f only files",
                "      c only conversation   d diff",
                "      i also the cut-off files",
                "      j also the job files",
                "",
            ]
        );
    }

    #[test]
    fn keys_get_a_row_each_where_they_take_a_sixth_of_the_window_at_most() {
        let rows = |keys: usize, height: u16| {
            let keys: Vec<KeyHint> = (0..keys).map(|_| KeyHint::new("k", "go")).collect();
            foot_keys(&keys, Rect::new(0, 0, 80, height), &DARK).len()
        };
        assert_eq!((rows(5, 30), rows(5, 29)), (5, 1));
        // A low window saves its rows for the text.
        assert_eq!((rows(3, 20), rows(3, 19)), (3, 1));
    }

    #[test]
    fn the_rewind_page_has_empty_rows_and_sentences_only_where_there_is_room() {
        let title_and_words = |width, height| {
            let mut state = choosing_a_rewind(&rewound_record());
            let buffer = drawn(&mut state, width, height, "55:00.000");
            let title = if row_text(&buffer, 3).contains("Rewind the") {
                3
            } else {
                4
            };
            let sentence = text(&buffer).contains("see what the rewind would change");
            (title, sentence)
        };
        assert_eq!(title_and_words(76, 20), (4, true));
        assert_eq!(title_and_words(75, 20), (4, false));
        assert_eq!(title_and_words(76, 19), (3, false));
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
                attached: Vec::new(),
                pasted: Vec::new(),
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
        assert!(top.contains("Rewind the session") && top.contains("before prompt 29"));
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
            beside_jobs: Vec::new(),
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
            (View::Summary, "rewound"),
            (View::Steps, "rewound-steps"),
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
        for (view, fixture) in [(View::Summary, "cut-off"), (View::Steps, "cut-off-steps")] {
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

    /// A session where the list behind an `@` is open.
    fn picking_a_file() -> State {
        let mut state = finished();
        typed(&mut state, "make the bar like @sho");
        state.due();
        let files = [
            ("shots/bar at night.png", 1_204_224),
            ("shots/bar.png", 88_064),
            (
                "tests/fixtures/windows/a-very-long-name-of-a-test/another-one/shown.txt",
                312,
            ),
        ];
        let files = files.map(|(name, size)| ListedFile::new(name.to_owned(), Some(size)));
        state.files_listed(None, files.into());
        state
    }

    fn a_picture(name: &str, original: (u32, u32), size: (u32, u32)) -> Answer {
        let pixels = |(width, height)| PixelSize { width, height };
        let picture = WrittenPicture {
            format: PictureFormat::Png,
            size: pixels(size),
            original: pixels(original),
            is_flawed: false,
        };
        Answer::File(Box::new(NamedFile {
            name: name.to_owned(),
            leads_to: None,
            read: Ok(PickedFile::picture(name, Path::new(name), picture, vec![1])),
        }))
    }

    /// A session where the message being written names two pictures and a text file.
    fn naming_files() -> State {
        let mut state = finished();
        typed(&mut state, "compare @shots/bar.png @old.png @src/dates.py ");
        let text = Answer::File(Box::new(NamedFile {
            name: "src/dates.py".to_owned(),
            leads_to: None,
            read: Err(NotPicked::AnotherKind(FileKind::Text)),
        }));
        for (name, answer) in [
            (
                "shots/bar.png",
                a_picture("shots/bar.png", (3000, 1876), (1568, 981)),
            ),
            ("old.png", a_picture("old.png", (1385, 866), (1385, 866))),
            ("src/dates.py", text),
        ] {
            assert_eq!(state.due(), Some(Action::ReadFile(name.to_owned())));
            state.file_read(name, answer);
        }
        state
    }

    /// The sizes of window that a page is looked at in.
    const SIZES: [(u16, u16); 3] = [(100, 30), (80, 24), (40, 12)];

    #[test]
    fn the_list_of_files_is_above_the_writing_area() {
        for (width, height) in SIZES {
            let buffer = drawn(&mut picking_a_file(), width, height, "01:00.000");
            assert_fixture(&format!("file-list-{width}"), &buffer);
        }
    }

    #[test]
    fn what_goes_with_the_message_is_under_the_writing_area() {
        for (width, height) in SIZES {
            let buffer = drawn(&mut naming_files(), width, height, "01:00.000");
            assert_fixture(&format!("named-files-{width}"), &buffer);
        }
    }

    #[test]
    fn an_open_list_is_in_sight_whatever_goes_with_the_message() {
        for (width, height) in SIZES {
            let mut state = naming_files();
            typed(&mut state, "@bar");
            state.due();
            let file = ListedFile::new("bar.txt".to_owned(), Some(1));
            state.files_listed(None, vec![file]);

            let shown = text(&drawn(&mut state, width, height, "01:00.000"));

            assert!(shown.contains("      bar.txt "), "{shown}");
            assert!(shown.contains("3 files go with this message"), "{shown}");
        }
    }

    #[test]
    fn a_prompt_shows_its_files_in_its_band() {
        for (width, height) in SIZES {
            let mut state = State::new();
            state.take_event(session_started());
            let saved = json!({
                "file": "pictures/1.png", "sha256": "0".repeat(64), "bytes": 900,
                "format": "png", "size": {"width": 1385, "height": 866},
                "source_sha256": "0".repeat(64)
            });
            let files = json!([
                {
                    "path": "shots/bar at night.png", "bytes": 900, "sha256": "0".repeat(64),
                    "kind": "picture", "picture": saved
                },
                {
                    "path": "bill.pdf", "bytes": 900, "sha256": "0".repeat(64),
                    "kind": "pdf", "pages": 12
                },
                {
                    "path": "old.png", "bytes": 900, "sha256": "0".repeat(64), "kind": "picture"
                }
            ]);
            let prompt = json!({
                "prompt": 1, "attached": files,
                "text": "make the bar like @shots/bar at night.png"
            });
            state.take_event(line(1, "00:00.000", "prompt_started", prompt));
            state.take_event(turn_started(2, "00:00.010"));
            let buffer = drawn(&mut state, width, height, "00:01.000");
            assert_fixture(&format!("prompt-with-files-{width}"), &buffer);
        }
    }

    #[test]
    fn an_empty_writing_area_names_the_at_sign_only_where_the_cursor_fits_after_it() {
        for (state, whole, short) in [
            (State::new(), NEW_PROMPT, "Type what you want done"),
            (finished(), NEXT_PROMPT, "Type what you want done next"),
        ] {
            assert_eq!(placeholder(&state, whole.len() + 1), whole);
            assert_eq!(placeholder(&state, whole.len()), short);
        }
    }

    #[test]
    fn a_long_message_leaves_fewer_rows_for_its_files() {
        let files_shown = |lines: usize, height: u16| {
            let mut state = finished();
            for _ in 0..lines {
                state.take_paste("words\n");
            }
            typed(
                &mut state,
                "@a.png @b.png @c.png @d.png @e.png @f.png @g.png ",
            );
            while let Some(Action::ReadFile(name)) = state.due() {
                let answer = a_picture(&name, (10, 10), (10, 10));
                state.file_read(&name, answer);
            }
            let rows = drawn(&mut state, 100, height, "01:00.000");
            let rows = rows_of(&rows, 0..usize::from(height));
            rows.iter().filter(|row| row.contains("~1 token")).count()
        };

        assert_eq!(files_shown(0, 16), 7);
        assert_eq!(files_shown(4, 16), 3);
        // With empty rows around it, the conversation keeps those as well.
        assert_eq!(files_shown(4, 24), 4);
    }

    /// A session that has shown the model a picture by its `file`, after a prompt with another.
    fn with_pictures() -> State {
        let saved = |file: &str| {
            json!({
                "file": file, "sha256": "0".repeat(64), "bytes": 900,
                "format": "png", "size": {"width": 1385, "height": 866},
                "source_sha256": "0".repeat(64)
            })
        };
        let files = json!([
            {
                "path": "bill.pdf", "bytes": 900, "sha256": "0".repeat(64), "kind": "pdf",
                "pages": 12
            },
            {
                "path": "bar.png", "bytes": 900, "sha256": "0".repeat(64), "kind": "picture",
                "picture": saved("outputs/sent.png")
            }
        ]);
        let mut state = State::new();
        state.view = View::Steps;
        state.has_viewer = true;
        state.take_event(session_started());
        let prompt = json!({"prompt": 1, "attached": files, "text": "see @bar.png"});
        state.take_event(line(1, "00:00.000", "prompt_started", prompt));
        state.take_event(turn_started(2, "00:00.010"));
        for (seq, page) in [(3, 1), (5, 2)] {
            let input = json!({"path": "bill.pdf", "page": page});
            let call_id = format!("call-{page}");
            state.take_event(own_call_started(
                seq,
                "00:01.000",
                &call_id,
                ("view", &input),
            ));
            let end = json!({
                "call_id": call_id, "status": "completed", "duration_ms": 200, "bytes_left_out": 0,
                "output": format!("bill.pdf, page {page}: shown to you at 1385x866."),
                "pictures": [saved(&format!("outputs/page-{page}.png"))]
            });
            state.take_event(line(seq + 1, "00:02.000", "tool_call_finished", end));
        }
        state
    }

    /// The file of the picture that the screen asks to have opened.
    fn opened(state: &mut State) -> Option<String> {
        match state.due() {
            Some(Action::Open(ToOpen::Picture(picture))) => Some(picture.file),
            None => None,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_newest_picture_says_how_it_is_opened() {
        for (width, height) in SIZES {
            let buffer = drawn(&mut with_pictures(), width, height, "00:03.000");
            assert_fixture(&format!("picture-steps-{width}"), &buffer);
        }
    }

    #[test]
    fn a_picture_is_offered_to_a_click_only_where_a_viewer_and_the_mouse_are() {
        let shown = |state: &mut State| text(&drawn(state, 100, 30, "00:03.000"));
        let mut state = with_pictures();
        state.clicks = false;
        let without_the_mouse = shown(&mut state);
        assert!(!without_the_mouse.contains("Click it"));
        assert!(without_the_mouse.contains("Press ⌃S to open it in your viewer"));
        state.has_viewer = false;
        assert!(!shown(&mut state).contains("in your viewer"));

        // Another picture is the newest one now.
        let mut state = with_pictures();
        let message = json!({
            "prompt": 1, "text": "and @a.png", "attached": [{
                "path": "a.png", "bytes": 900, "sha256": "0".repeat(64), "kind": "picture",
                "picture": {
                    "file": "outputs/a.png", "sha256": "0".repeat(64), "bytes": 900,
                    "format": "png", "size": {"width": 1, "height": 1},
                    "source_sha256": "0".repeat(64)
                }
            }]
        });
        state.take_event(line(7, "00:03.000", "user_message", message));
        state.take_event(turn_started(8, "00:03.000"));
        assert!(!shown(&mut state).contains("in your viewer"));
    }

    #[test]
    fn a_click_on_a_step_or_a_sent_picture_opens_that_one_and_a_drag_opens_none() {
        let mut state = with_pictures();
        let buffer = drawn(&mut state, 100, 40, "00:03.000");
        let row_of = |words: &str| {
            (0..40_u16)
                .find(|row| row_text(&buffer, usize::from(*row)).contains(words))
                .unwrap_or_else(|| panic!("no row with {words}"))
        };
        let clicked = |state: &mut State, row| {
            click(state, 8, row);
            state.time_passed(at_ms(600));
            opened(state)
        };
        for (words, file) in [
            ("bar.png    sent at", Some("outputs/sent.png")),
            ("bill.pdf   12 pages", None),
            ("see @bar.png", None),
            ("view bill.pdf, page 1", Some("outputs/page-1.png")),
            ("page 2", Some("outputs/page-2.png")),
            ("Click it or press", Some("outputs/page-2.png")),
        ] {
            let opens = clicked(&mut state, row_of(words));
            assert_eq!(opens.as_deref(), file, "{words}");
        }
        let row = row_of("page 2");
        drag(&mut state, (10, row), (20, row));
        assert!(!state.time_passed(at_ms(600)));
        assert_eq!(opened(&mut state), None);

        state.has_viewer = false;
        state.note = None;
        assert_eq!(clicked(&mut state, row), None, "nothing can open it");
        assert_eq!(state.note, None);
    }

    #[test]
    fn a_picture_opens_once_no_second_click_can_follow_or_the_clock_was_set_back() {
        let left = MouseButton::Left;
        for (ms, opens) in [(3000, false), (3500, false), (3501, true), (2999, true)] {
            let mut state = with_pictures();
            let buffer = drawn(&mut state, 100, 40, "00:03.000");
            let row = (0..40_u16)
                .find(|row| row_text(&buffer, usize::from(*row)).contains("page 2"))
                .unwrap();
            for kind in [MouseEventKind::Down(left), MouseEventKind::Up(left)] {
                state.take_mouse(mouse(kind, 8, row), at_ms(3000));
            }
            assert_eq!(state.time_passed(at_ms(ms)), opens, "{ms}");
            assert_eq!(opened(&mut state).is_some(), opens, "{ms}");
        }
    }

    #[test]
    fn a_double_click_on_a_picture_picks_the_word_and_opens_nothing() {
        let mut state = with_pictures();
        let buffer = drawn(&mut state, 100, 40, "00:03.000");
        let row = (0..40_u16)
            .find(|row| row_text(&buffer, usize::from(*row)).contains("view bill.pdf, page 1"))
            .unwrap();
        let left = MouseButton::Left;
        for ms in [0, 400] {
            state.take_mouse(mouse(MouseEventKind::Down(left), 12, row), at_ms(ms));
            state.take_mouse(mouse(MouseEventKind::Up(left), 12, row), at_ms(ms + 50));
            assert!(!state.time_passed(at_ms(ms + 350)));
        }

        assert!(!state.time_passed(at_ms(2000)));

        assert_eq!(opened(&mut state), None);
        assert!(matches!(state.screen_action, Some(ScreenAction::Copy(_))));
    }

    /// A session that looked at a picture and then showed two versions of a page.
    fn with_a_page() -> State {
        let mut state = with_pictures();
        for (version, opening) in [(1, "opened"), (2, "on_key")] {
            let input = json!({"path": "report.md"});
            let call_id = format!("page-{version}");
            let at = format!("00:0{}.000", version + 2);
            let started = own_call_started(5 + 2 * version, &at, &call_id, ("show", &input));
            state.take_event(started);
            let end = json!({
                "call_id": call_id, "status": "completed", "duration_ms": 300, "bytes_left_out": 0,
                "output": "What the model was told.",
                "page": {
                    "page": "report-1a2b3c4d", "version": version, "title": "Three small models",
                    "opening": opening
                }
            });
            state.take_event(line(6 + 2 * version, &at, "tool_call_finished", end));
        }
        state
    }

    #[test]
    fn a_page_is_a_step_with_its_title_in_every_size() {
        for (width, height) in SIZES {
            let buffer = drawn(&mut with_a_page(), width, height, "00:05.000");
            assert_fixture(&format!("page-steps-{width}"), &buffer);
        }
    }

    /// A session that read a page of the web and made an app, in either order.
    fn with_an_app(read_at: u64, shown_at: u64) -> Vec<Event> {
        let at = |seq: u64| format!("00:0{seq}.000");
        let end = json!({
            "status": "completed", "duration_ms": 300, "bytes_left_out": 0,
            "output": "What the model was told."
        });
        let (mut read, mut shown) = (end.clone(), end);
        read["call_id"] = json!("read");
        read["outside_text"] = json!(true);
        shown["call_id"] = json!("shown");
        shown["page"] = json!({
            "page": "budget-1a2b3c4d", "version": 1, "title": "Retry budget calculator",
            "kind": "app", "opening": "on_key"
        });
        let address = json!({"address": "https://docs.example.com/retries"});
        let file = json!({"path": "budget.html"});
        let call = |seq, id: &str, asked| own_call_started(seq, &at(seq), id, asked);
        let ended = |seq, end| line(seq, &at(seq), "tool_call_finished", end);
        let mut events = vec![
            prompt_started(1, "00:00.000", "Make a retry calculator."),
            turn_started(2, "00:00.010"),
        ];
        let reading = [
            call(read_at, "read", ("web_fetch", &address)),
            ended(read_at + 1, read),
        ];
        let showing = [
            call(shown_at, "shown", ("show", &file)),
            ended(shown_at + 1, shown),
        ];
        if read_at < shown_at {
            events.extend(reading.into_iter().chain(showing));
        } else {
            events.extend(showing.into_iter().chain(reading));
        }
        events
    }

    #[test]
    fn an_app_that_waits_says_what_the_session_read_in_every_size() {
        for (width, height) in SIZES {
            let mut state = State::new();
            for event in with_an_app(3, 5) {
                state.take_event(event);
            }
            let buffer = drawn(&mut state, width, height, "00:09.000");
            assert_fixture(&format!("page-app-{width}"), &buffer);
        }
    }

    #[test]
    fn an_app_has_no_warning_of_what_was_read_after_it_was_made() {
        for (read_at, shown_at, warns) in [(3, 5, true), (5, 3, false)] {
            let events = with_an_app(read_at, shown_at).into_iter();
            let lines = std::iter::once(session_started())
                .chain(events)
                .map(|event| {
                    let Event::Recorded(line) = event else {
                        panic!("each is a line of the record");
                    };
                    line
                });
            let mut state = State::new();
            state.show_earlier(&lines.collect::<Vec<_>>());
            let shown = text(&drawn(&mut state, 100, 40, "00:09.000"));
            assert!(shown.contains("An app waits for you."), "{shown}");
            let warning = "This session has read docs.example.com.";
            assert_eq!(shown.contains(warning), warns, "{shown}");
        }
    }

    #[test]
    fn the_pages_of_the_project_fit_in_every_size() {
        for (width, height) in SIZES {
            let mut state = finished();
            typed(&mut state, "/pages");
            state.take_key(KeyEvent::from(KeyCode::Enter));
            let asked = state.screen_action.take();
            assert_eq!(asked, Some(ScreenAction::Pages(PagesAsk::Show)));
            state.show_pages(made_up_pages(), here(true));
            let look = |state: &mut State, name: &str| {
                let buffer = drawn(state, width, height, "00:50.000");
                assert_fixture(&format!("pages-{name}-{width}"), &buffer);
            };
            look(&mut state, "list");
            for (key, name) in [('v', "versions"), ('s', "save"), ('d', "delete")] {
                state.take_key(KeyEvent::from(KeyCode::Char(key)));
                look(&mut state, name);
                state.take_key(KeyEvent::from(KeyCode::Esc));
            }
            for code in [KeyCode::Down, KeyCode::Down, KeyCode::Char('s')] {
                state.take_key(KeyEvent::from(code));
            }
            look(&mut state, "save-app");
            for code in [KeyCode::Esc, KeyCode::Up, KeyCode::Up] {
                state.take_key(KeyEvent::from(code));
            }
            let source = PathBuf::from("/home/maya/shop/agents.md");
            let edited = Edited {
                page: "agents".to_owned(),
                source: source.clone(),
                text: "mine".to_owned(),
                kept: Ok(PathBuf::from(
                    "/home/maya/.halter/pages/shop-0a1b2c3d4e5f/unsaved/agents-1a2b3c4d5e6f-1.md",
                )),
            };
            state.ask_which_text(edited.clone());
            look(&mut state, "changed");
            let nowhere = Edited {
                kept: Err("the disk is full".to_owned()),
                ..edited
            };
            state.say_unwritten(
                "The file can't be written: the disk is full".to_owned(),
                nowhere,
            );
            look(&mut state, "unwritten");
            state.ask_about_copy(Copy {
                kind: PageKind::Document,
                page: "agents".to_owned(),
                version: 5,
                place: source,
                agreed: false,
                replaces: true,
            });
            look(&mut state, "replace");
            state.lead_to_page(WayIn {
                address: format!("http://127.0.0.1:41873/open/{}", "0a1b2c3d".repeat(4)),
                forward: Some("ssh -L 41873:127.0.0.1:41873 maya@203.0.113.9".to_owned()),
            });
            look(&mut state, "address");
            state.show_pages(made_up_pages(), here(true));
            state.not_opened(
                "No browser has come for the page yet. One that is installed as a snap can't read the \
                 file that leads it there. /pages saves a copy that it can."
                    .to_owned(),
            );
            look(&mut state, "not-opened");
            state.show_pages(PageList::default(), here(true));
            look(&mut state, "none");
        }
    }

    #[test]
    fn comments_on_a_page_stand_under_what_they_are_on_in_every_size() {
        let comments = |all: &[(Option<&str>, &str)]| {
            let comments = all.iter().map(|(quote, words)| PageComment {
                quote: quote.map(str::to_owned),
                words: (*words).to_owned(),
            });
            PageComments {
                title: "Three agents".to_owned(),
                version: 1,
                comments: comments.collect(),
            }
        };
        for (width, height) in SIZES {
            let mut state = State::new();
            let first = comments(&[
                (Some("After that the gap grew"), "Say which day."),
                (None, "Put the table before the chart, since I print this."),
            ]);
            state.take_event(prompt_started(1, "00:00.000", &first.prompt()));
            state.take_event(turn_started(2, "00:00.010"));
            let second = comments(&[(None, "Make it shorter.")]);
            state.comments_came(&second);
            let buffer = drawn(&mut state, width, height, "00:01.000");
            assert_fixture(&format!("page-comments-{width}"), &buffer);
        }
    }

    #[test]
    fn control_s_opens_a_page_that_is_newer_than_the_pictures() {
        let control_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        let mut state = with_a_page();
        let Some(Action::Open(ToOpen::Page(page))) = state.take_key(control_s) else {
            panic!("the key opens a page");
        };
        assert_eq!((page.page.as_str(), page.version), ("report-1a2b3c4d", 2));
        let note = "Opening the page in your browser.";
        assert_eq!(state.note.as_deref(), Some(note));
    }

    #[test]
    fn control_s_opens_the_newest_picture_and_says_when_there_is_none() {
        let control_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        let mut state = with_pictures();
        let Some(Action::Open(ToOpen::Picture(picture))) = state.take_key(control_s) else {
            panic!("the key opens a picture");
        };
        assert_eq!(picture.file, "outputs/page-2.png");
        let note = "Opening the picture in your viewer.";
        assert_eq!(state.note.as_deref(), Some(note));

        state.not_opened("The picture is at /made/up.png".to_owned());
        assert_eq!(state.note, None);
        assert!(text(&drawn(&mut state, 100, 40, "00:03.000")).contains("/made/up.png"));

        let mut state = finished();
        assert_eq!(state.take_key(control_s), None);
        assert_eq!(
            state.note.as_deref(),
            Some("There is no picture and no page to open yet.")
        );
    }

    /// Something that a user or the session does.
    type Step = (&'static str, Box<dyn Fn(&mut State)>);

    /// The steps that a session goes through all day.
    fn steps() -> Vec<Step> {
        fn press(code: KeyCode) -> Box<dyn Fn(&mut State)> {
            Box::new(move |state| {
                state.take_key(KeyEvent::from(code));
            })
        }
        fn turn(kind: MouseEventKind) -> Box<dyn Fn(&mut State)> {
            let wheel = MouseEvent {
                kind,
                column: 5,
                row: 5,
                modifiers: KeyModifiers::NONE,
            };
            Box::new(move |state| state.take_mouse(wheel, at("59:59.000")))
        }
        fn hear(event: fn() -> Event) -> Box<dyn Fn(&mut State)> {
            Box::new(move |state| state.take_event(event()))
        }
        let mut steps: Vec<Step> = vec![("a tick", Box::new(|_| {}))];
        steps.push(("a letter", press(KeyCode::Char('a'))));
        steps.extend((0..8).map(|_| ("the wheel up", turn(MouseEventKind::ScrollUp))));
        steps.push(("the wheel down", turn(MouseEventKind::ScrollDown)));
        steps.push(("a page up", press(KeyCode::PageUp)));
        steps.push(("the end", press(KeyCode::End)));
        steps.push((
            "a model call",
            hear(|| turn_started(1_000_000, "59:00.000")),
        ));
        steps.push(("the first words", hear(|| delta("Now "))));
        steps.push(("more words", hear(|| delta("I look."))));
        let command = || command_started(1_000_001, "59:01.000", "next", "make");
        steps.push(("a command", hear(command)));
        steps
    }

    /// How many items are laid out for the frame after each of the `steps`, in a session with `calls`
    /// model calls.
    fn laid_out_after_each_step(calls: u64, view: View) -> Vec<(&'static str, usize)> {
        let mut state = State::new();
        state.view = view;
        for event in session_of(calls) {
            state.take_event(event);
        }
        drawn(&mut state, 100, 38, "59:59.000");
        let steps = steps().into_iter();
        steps
            .map(|(what, step)| {
                step(&mut state);
                let before = LAID_OUT.get();
                drawn(&mut state, 100, 38, "59:59.000");
                (what, LAID_OUT.get() - before)
            })
            .collect()
    }

    #[test]
    fn a_frame_of_a_long_session_lays_out_no_more_than_one_of_a_short_session() {
        for view in [View::Summary, View::Steps, View::Full] {
            let long = laid_out_after_each_step(415, view);
            // Their numbers of calls are a multiple of 200 apart, so that both end in the same way.
            assert_eq!(long, laid_out_after_each_step(215, view), "{view:?}");
            for (what, laid_out) in long {
                // A key that jumps brings a whole window of items into sight.
                let most = match what {
                    "a page up" | "the end" => 20,
                    _ => 4,
                };
                assert!(
                    laid_out <= most,
                    "{laid_out} items are laid out for {what}, {view:?}"
                );
            }
        }
    }
}
