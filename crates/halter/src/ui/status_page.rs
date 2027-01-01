//! The page /status shows in place of the conversation: the meter's row for every model call
//! in the session, their totals, and whether the cache held.

use halter_core::helper_run::HelperRole;
use halter_core::meter::{CallOutcome, MeterRow};
use halter_core::web_tools::MOST_CALLS_IN_A_SESSION;
use std::collections::BTreeMap;
use std::ops::Range;

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, dollars, token_count, wrap};
use crate::ui::listed_helpers::role_name;
use crate::ui::reply_text::COPY_ICON;
use crate::ui::screen::{percent, window_percent};
use crate::ui::short_id::short_id;
use crate::ui::theme::{Theme, marks};

/// The table's columns after the turn's number: each heading and the columns it takes, its
/// gap included. The numbers sit at the right of their columns.
const COLUMNS: [(&str, usize); 5] = [
    ("Input tokens", 15),
    ("Cache hits", 13),
    ("Output tokens", 16),
    ("Cost", 11),
    ("Context", 10),
];

/// The columns the turn's number takes.
const TURN_WIDTH: usize = 5;

/// What the session is, for the page's first line and its last.
pub(crate) struct Session<'a> {
    /// The session's id.
    pub(crate) id: &'a str,
    /// How many prompts the session has had.
    pub(crate) prompts: usize,
    /// The command that prints the same table for this session.
    pub(crate) meter_command: &'a str,
    /// The key that copies the command.
    pub(crate) copy_key: &'a str,
    /// Whether a click reaches Halter, so the command can be clicked to copy it.
    pub(crate) clicks: bool,
    /// Whether the profile in force gives prices, without which no call has a cost.
    pub(crate) prices_known: bool,
    /// The searches the model made on the web.
    pub(crate) searches: usize,
    /// The times the model asked for a web page, those that could not be read too.
    pub(crate) pages_asked_for: usize,
    /// What there is to say about the session's checkpoints, a paragraph each.
    pub(crate) checkpoints: &'a [String],
    /// Each helper that has ended, by the `seq` of its row.
    pub(crate) helpers: &'a BTreeMap<u64, HelperRole>,
    /// What there is to say about how long the cache lasts.
    pub(crate) cache_time: Option<String>,
}

/// The status page for a window `width` columns wide, and the lines a click copies the
/// command from. Columns that don't fit are left out from the right, so every number shown is
/// whole.
pub(crate) fn status_page_lines(
    session: &Session,
    rows: &[MeterRow],
    width: usize,
    theme: &Theme,
) -> (Vec<Line<'static>>, Range<usize>) {
    let numbers = turn_numbers(rows);
    let turns = numbers.last().copied().unwrap_or(0);
    let shown_id = short_id(session.id);
    let room = width.saturating_sub(TEXT_START + MARGIN + TURN_WIDTH);
    let shown = COLUMNS
        .iter()
        .scan(0, |used, (_, columns)| {
            *used += columns;
            Some(*used)
        })
        .take_while(|used| *used <= room)
        .count();
    let faint = Style::new().fg(theme.faint);
    let words = width.saturating_sub(TEXT_START + MARGIN).max(1);
    let mut lines = vec![
        indented(vec![Span::styled(
            format!("Session {shown_id}"),
            Style::new().add_modifier(Modifier::BOLD),
        )]),
        Line::default(),
    ];
    let so_far = format!(
        "{} and {} so far. A turn is one reply from the model with its tool calls.",
        counted(session.prompts, "prompt"),
        counted(turns, "turn")
    );
    for text in wrap(&so_far, words) {
        lines.push(indented(vec![Span::styled(
            text,
            Style::new().fg(theme.quiet),
        )]));
    }
    lines.push(Line::default());
    lines.extend(table_lines(rows, &numbers, session.helpers, shown, theme));
    lines.push(Line::default());
    lines.push(Line::default());
    lines.extend(cache_note(rows, width, theme));
    lines.extend(own_paragraph(session.cache_time.as_deref(), words, faint));
    let without_a_cost = missing_cost(session.prices_known, rows);
    lines.extend(own_paragraph(without_a_cost, words, faint));
    lines.extend(own_paragraph(web_calls(session).as_deref(), words, faint));
    if !session.helpers.is_empty() {
        let text = "A helper's row adds up all its model calls. /helpers has its model and what it \
                    was asked.";
        lines.push(Line::default());
        lines.extend(paragraph(text, words, faint));
    }
    lines.push(Line::default());
    for told in session.checkpoints {
        lines.extend(paragraph(told, words, faint));
    }
    lines.push(Line::default());
    lines.push(Line::default());
    for text in wrap(
        "To see this table again once the session is closed, run:",
        words,
    ) {
        lines.push(indented(vec![Span::styled(text, faint)]));
    }
    let command_start = lines.len();
    // The copy icon follows the command, on its last line or below it when that is full.
    let mut command: Vec<String> = wrap(session.meter_command, words);
    if session.clicks {
        match command.last_mut() {
            Some(last) if display_width(last) + 2 <= words => {
                last.push_str("  ");
                last.push_str(COPY_ICON);
            }
            _ => command.push(COPY_ICON.to_owned()),
        }
    }
    for text in command {
        lines.push(indented(vec![Span::styled(
            text,
            Style::new().fg(theme.text),
        )]));
    }
    let command_end = lines.len();
    lines.push(Line::default());
    let mut how = Vec::new();
    if session.clicks {
        how.push(Span::styled("Click ", faint));
        how.push(Span::styled(COPY_ICON, Style::new().fg(theme.quiet)));
        how.push(Span::styled(" or press ", faint));
    } else {
        how.push(Span::styled("Press ", faint));
    }
    how.push(Span::styled(
        session.copy_key.to_owned(),
        Style::new().fg(theme.quiet),
    ));
    how.push(Span::styled(" to copy it.", faint));
    lines.push(indented(how));
    (lines, command_start..command_end)
}

/// `text` in lines of at most `words` columns.
fn paragraph(text: &str, words: usize, style: Style) -> impl Iterator<Item = Line<'static>> {
    let pieces = wrap(text, words).into_iter();
    pieces.map(move |piece| indented(vec![Span::styled(piece, style)]))
}

/// `text` in lines of at most `words` columns under an empty one, or no line without a text.
fn own_paragraph(text: Option<&str>, words: usize, style: Style) -> Vec<Line<'static>> {
    let Some(text) = text else {
        return Vec::new();
    };
    std::iter::once(Line::default())
        .chain(paragraph(text, words, style))
        .collect()
}

/// Why the calls in `rows` or their total show no cost, for a session whose model has a price when
/// `prices_known`. None when nothing is missing.
fn missing_cost(prices_known: bool, rows: &[MeterRow]) -> Option<&'static str> {
    let is_unpriced = |row: &MeterRow| row.usage.is_some() && row.cost_usd.is_none();
    if prices_known {
        return rows.iter().any(is_unpriced).then_some(
            "The session's cost is not known, because it had a call to a model without prices.",
        );
    }
    Some(if rows.iter().any(|row| row.cost_usd.is_some()) {
        "The model's calls have no cost from here on, because its profile has no prices. Add a \
         [price_usd_per_million_tokens] table to it for the next session."
    } else {
        "No cost is shown, because the profile has no prices. Add a \
         [price_usd_per_million_tokens] table to it for the next session."
    })
}

/// What to say about the calls to the web, which are in no row of the table. None when there were
/// none.
fn web_calls(session: &Session) -> Option<String> {
    let (searches, pages_asked_for) = (session.searches, session.pages_asked_for);
    let looked_up = format!(
        "made {}",
        counted_as(searches, "web search", "web searches")
    );
    let read = format!("asked for {}", counted(pages_asked_for, "web page"));
    let did = match (searches, pages_asked_for) {
        (0, 0) => return None,
        (_, 0) => looked_up,
        (0, _) => read,
        (_, _) => format!("{looked_up} and {read}"),
    };
    let calls = searches + pages_asked_for;
    let cost = if session.prices_known {
        " The cost shown is the model's alone."
    } else {
        ""
    };
    Some(format!(
        "The model {did} so far, {calls} of the {MOST_CALLS_IN_A_SESSION} web calls a session can \
         make.{cost}"
    ))
}

/// The table of the calls in `rows`, whose turns have these `numbers`, with its first `shown`
/// columns. A helper goes by the role that `helpers` has for it.
fn table_lines(
    rows: &[MeterRow],
    numbers: &[usize],
    helpers: &BTreeMap<u64, HelperRole>,
    shown: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let faint = Style::new().fg(theme.faint);
    let mut lines = Vec::new();
    let headings: Vec<(String, Style)> = COLUMNS
        .iter()
        .map(|(heading, _)| ((*heading).to_owned(), faint))
        .collect();
    lines.push(table_row(&("Turn".to_owned(), faint), &headings, shown));
    for (index, (row, number)) in rows.iter().zip(numbers).enumerate() {
        // The reviewer's cache is its own, so its reads say nothing about the session's.
        let cache_read_before = rows[..index].iter().any(|earlier| {
            earlier.outcome != CallOutcome::Review
                && earlier.cache_read_share.is_some_and(|share| share > 0.0)
        });
        let cells = cells(row, helpers, cache_read_before, theme);
        lines.push(table_row(
            &(number.to_string(), Style::new().fg(theme.quiet)),
            &cells,
            shown,
        ));
    }
    if !rows.is_empty() {
        lines.push(Line::default());
        lines.push(table_row(
            &("Total".to_owned(), Style::new().fg(theme.quiet)),
            &totals(rows, theme),
            shown,
        ));
    }
    lines
}

/// Each row's turn, counted from 1 across the whole session. A call retried after a failed
/// or stopped one shares its turn's number, and a call after a reply always starts a turn. A
/// review shares the number of the turn whose call it answered about, and a call for notes or a title
/// the number of the turn before it. So does a helper.
fn turn_numbers(rows: &[MeterRow]) -> Vec<usize> {
    let mut numbers = Vec::with_capacity(rows.len());
    let mut last: Option<&MeterRow> = None;
    let mut number = 0;
    for row in rows {
        if matches!(
            row.outcome,
            CallOutcome::Review | CallOutcome::Notes | CallOutcome::Title | CallOutcome::Helper
        ) {
            numbers.push(number);
            continue;
        }
        let retry = last.is_some_and(|last| {
            last.outcome != CallOutcome::Reply && (last.prompt, last.turn) == (row.prompt, row.turn)
        });
        if !retry {
            number += 1;
        }
        numbers.push(number);
        last = Some(row);
    }
    numbers
}

/// A row's cells, in the order of `COLUMNS`. What the record doesn't have stays empty.
fn cells(
    row: &MeterRow,
    helpers: &BTreeMap<u64, HelperRole>,
    cache_read_before: bool,
    theme: &Theme,
) -> Vec<(String, Style)> {
    let quiet = Style::new().fg(theme.quiet);
    let empty = || (String::new(), quiet);
    // A call that didn't end in a reply says so in place of its cache share, so a retried
    // turn never reads as two replies.
    let from_cache = match (row.outcome, row.cache_read_share) {
        (CallOutcome::Failed, _) => ("failed".to_owned(), Style::new().fg(theme.red)),
        (CallOutcome::Stopped, _) => ("stopped".to_owned(), quiet),
        (CallOutcome::Review, _) => ("review".to_owned(), quiet),
        (CallOutcome::Notes, _) => ("notes".to_owned(), quiet),
        (CallOutcome::Title, _) => ("title".to_owned(), quiet),
        (CallOutcome::Helper, _) => {
            let role = helpers
                .get(&row.seq)
                .map_or("helper", |role| role_name(*role));
            (role.to_owned(), quiet)
        }
        (CallOutcome::Reply, None) => empty(),
        (CallOutcome::Reply, Some(share)) => match row.cold {
            Some(_) => (
                format!("{} cold", percent(share)),
                Style::new().fg(theme.red),
            ),
            None if share <= 0.0 && !cache_read_before => ("none yet".to_owned(), quiet),
            None => (percent(share), Style::new().fg(theme.green)),
        },
    };
    vec![
        row.request_tokens
            .map_or_else(empty, |tokens| (token_count(tokens), quiet)),
        from_cache,
        row.usage
            .map_or_else(empty, |usage| (token_count(usage.output_tokens), quiet)),
        row.cost_usd
            .map_or_else(empty, |cost| (dollars(cost), quiet)),
        row.window_share
            .map_or_else(empty, |share| (window_percent(share), quiet)),
    ]
}

/// The totals row: every call's request and output added up, and the session's cost.
fn totals(rows: &[MeterRow], theme: &Theme) -> Vec<(String, Style)> {
    let style = Style::new().fg(theme.text);
    // The counts come from a provider, so wild ones saturate rather than panic.
    let request = rows
        .iter()
        .filter_map(|row| row.request_tokens)
        .fold(0, u64::saturating_add);
    let output = rows
        .iter()
        .filter_map(|row| row.usage.map(|usage| usage.output_tokens))
        .fold(0, u64::saturating_add);
    let cost = rows
        .last()
        .and_then(|row| row.session_cost_usd)
        .map_or_else(String::new, dollars);
    vec![
        (token_count(request), style),
        (String::new(), style),
        (token_count(output), style),
        (cost, style),
        (String::new(), style),
    ]
}

/// Whether the cache held over the session, with a mark in the colour that says so.
fn cache_note(rows: &[MeterRow], width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let cold = rows.iter().filter(|row| row.cold.is_some()).count();
    let read = rows
        .iter()
        .any(|row| row.cache_read_share.is_some_and(|share| share > 0.0));
    let (colour, text) = if rows.is_empty() {
        (
            theme.faint,
            "Halter has not called the model yet.".to_owned(),
        )
    } else if cold > 0 {
        (
            theme.red,
            format!(
                "{} had a cold cache, with far fewer cache hits than the call before.",
                counted(cold, "call")
            ),
        )
    } else if read {
        (
            theme.green,
            "The prompt cache is working, so repeated input tokens cost less.".to_owned(),
        )
    } else {
        (theme.faint, "There are no cache hits yet.".to_owned())
    };
    let words = width.saturating_sub(TEXT_START + 2 + MARGIN).max(1);
    wrap(&text, words)
        .into_iter()
        .enumerate()
        .map(|(index, piece)| {
            let mark = if index == 0 { marks::REPLY } else { " " };
            indented(vec![
                Span::styled(mark, Style::new().fg(colour)),
                Span::raw(" "),
                Span::styled(piece, Style::new().fg(theme.text)),
            ])
        })
        .collect()
}

/// A table row: the turn's cell at the left, then the first `shown` of `cells`, each at the right
/// of its column.
fn table_row(turn: &(String, Style), cells: &[(String, Style)], shown: usize) -> Line<'static> {
    let mut spans = vec![Span::styled(format!("{:<TURN_WIDTH$}", turn.0), turn.1)];
    for ((text, style), (_, columns)) in cells.iter().zip(COLUMNS).take(shown) {
        spans.push(Span::styled(right_aligned(text, columns), *style));
    }
    indented(spans)
}

fn right_aligned(text: &str, columns: usize) -> String {
    format!("{text:>columns$}")
}

fn indented(spans: Vec<Span<'static>>) -> Line<'static> {
    let mut line = vec![Span::raw(" ".repeat(TEXT_START))];
    line.extend(spans);
    Line::from(line)
}

/// A count with its noun, such as `1 prompt` or `3 turns`.
fn counted(count: usize, noun: &str) -> String {
    counted_as(count, noun, &format!("{noun}s"))
}

/// A count with the noun for `one` or for `many`.
fn counted_as(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use halter_core::meter::ColdCache;
    use halter_core::model::Usage;

    use super::*;
    use crate::ui::theme::DARK;

    const SESSION: Session = Session {
        id: "0193f2a1-6c1e-7b3a-9d2f-4e5a6b7c8d90",
        prompts: 2,
        meter_command: "halter meter 0193f2a1-6c1e-7b3a-9d2f-4e5a6b7c8d90",
        copy_key: "⌃Y",
        clicks: true,
        prices_known: true,
        searches: 0,
        pages_asked_for: 0,
        checkpoints: &[],
        helpers: &BTreeMap::new(),
        cache_time: None,
    };

    fn row(prompt: u32, turn: u32, request: u32, cache_read: u32) -> MeterRow {
        let share = f64::from(cache_read) / f64::from(request);
        MeterRow {
            seq: 0,
            prompt,
            turn,
            outcome: CallOutcome::Reply,
            usage: Some(Usage {
                input_tokens: u64::from(request - cache_read),
                cache_read_tokens: u64::from(cache_read),
                cache_write_tokens: 0,
                output_tokens: 150,
            }),
            request_tokens: Some(u64::from(request)),
            cache_read_share: Some(share),
            cost_usd: Some(0.0004),
            session_cost_usd: Some(0.0004 * f64::from(turn)),
            window_share: Some(f64::from(request) / 1_000_000.0),
            cold: None,
        }
    }

    fn failed(prompt: u32, turn: u32) -> MeterRow {
        MeterRow {
            outcome: CallOutcome::Failed,
            usage: None,
            request_tokens: None,
            cache_read_share: None,
            cost_usd: None,
            session_cost_usd: None,
            window_share: None,
            ..row(prompt, turn, 1, 0)
        }
    }

    fn text(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|line| line.to_string().trim_end().to_owned())
            .collect()
    }

    fn style_of(lines: &[Line], piece: &str) -> Style {
        lines
            .iter()
            .flat_map(|line| &line.spans)
            .find(|span| span.content.trim() == piece)
            .unwrap_or_else(|| panic!("{piece:?} is on the page"))
            .style
    }

    fn session_rows() -> Vec<MeterRow> {
        let mut cold = row(2, 1, 12_000, 1_560);
        cold.cold = Some(ColdCache {
            pause: Duration::from_secs(400),
            after_clear: false,
        });
        vec![
            row(1, 1, 2_140, 0),
            failed(1, 2),
            row(1, 2, 2_611, 2_140),
            cold,
        ]
    }

    #[test]
    fn each_call_is_a_row_numbered_by_its_turn_across_the_session() {
        let lines = status_page_lines(&SESSION, &session_rows(), 100, &DARK).0;

        assert_eq!(
            text(&lines)[..11],
            [
                "      Session 6b7c8d90",
                "",
                "      2 prompts and 3 turns so far. A turn is one reply from the model with its tool calls.",
                "",
                "      Turn    Input tokens   Cache hits   Output tokens       Cost   Context",
                "      1               2.1K     none yet             150    $0.0004      0.2%",
                "      2                          failed",
                "      2               2.6K          82%             150    $0.0004      0.3%",
                "      3                12K     13% cold             150    $0.0004        1%",
                "",
                "      Total          16.8K                          450    $0.0004",
            ]
        );
        assert_eq!(style_of(&lines, "13% cold").fg, Some(DARK.red));
        assert_eq!(style_of(&lines, "failed").fg, Some(DARK.red));
        assert_eq!(style_of(&lines, "82%").fg, Some(DARK.green));
    }

    #[test]
    fn a_failed_or_stopped_call_with_tokens_says_so_and_keeps_its_numbers() {
        let failed_with_tokens = MeterRow {
            outcome: CallOutcome::Failed,
            ..row(1, 1, 2_000, 1_000)
        };
        let stopped_with_tokens = MeterRow {
            outcome: CallOutcome::Stopped,
            ..row(1, 2, 2_000, 1_000)
        };
        let lines = text(
            &status_page_lines(
                &SESSION,
                &[failed_with_tokens, stopped_with_tokens],
                100,
                &DARK,
            )
            .0,
        );

        assert_eq!(
            lines[5..7],
            [
                "      1                 2K       failed             150    $0.0004      0.2%",
                "      2                 2K      stopped             150    $0.0004      0.2%",
            ]
        );
    }

    #[test]
    fn a_call_for_notes_or_a_helper_is_named_and_shares_the_number_of_the_turn_before_it() {
        let notes = MeterRow {
            outcome: CallOutcome::Notes,
            ..row(1, 1, 2_000, 1_900)
        };
        let rows = [row(1, 1, 2_000, 1_000), notes, row(1, 2, 2_000, 1_000)];
        let lines = text(&status_page_lines(&SESSION, &rows, 100, &DARK).0);

        assert_eq!(turn_numbers(&rows), [1, 1, 2]);
        assert_eq!(
            lines[6],
            "      1                 2K        notes             150    $0.0004      0.2%"
        );

        let mut rows = rows;
        rows[1].outcome = CallOutcome::Helper;
        rows[1].seq = 7;
        let session = Session {
            helpers: &[(7, HelperRole::Explorer)].into(),
            ..SESSION
        };
        let lines = text(&status_page_lines(&session, &rows, 100, &DARK).0);
        assert_eq!(turn_numbers(&rows), [1, 1, 2]);
        assert!(lines[6].contains(" explorer "), "{}", lines[6]);
        let tells = |line: &String| line.contains("/helpers has its model");
        assert!(lines.iter().any(tells), "{lines:?}");
    }

    #[test]
    fn a_cache_that_read_nothing_after_an_earlier_read_shows_none_as_a_share() {
        let lines = status_page_lines(
            &SESSION,
            &[row(1, 1, 2_000, 1_000), row(1, 2, 2_000, 0)],
            100,
            &DARK,
        )
        .0;

        assert!(text(&lines)[6].contains(" 0% "), "{:?}", text(&lines));
    }

    #[test]
    fn a_call_after_a_reply_starts_a_turn_even_with_the_same_numbers() {
        let rows = [row(1, 1, 2_000, 0), row(1, 1, 2_100, 2_000)];

        assert_eq!(turn_numbers(&rows), [1, 2]);
        assert_eq!(turn_numbers(&[failed(1, 1), row(1, 1, 2_000, 0)]), [1, 1]);
        assert_eq!(turn_numbers(&[failed(1, 1), row(1, 2, 2_000, 0)]), [1, 2]);
    }

    #[test]
    fn a_narrow_window_leaves_out_whole_columns_from_the_right() {
        let lines = status_page_lines(&SESSION, &session_rows(), 60, &DARK).0;

        assert!(
            text(&lines)
                .contains(&"      Turn    Input tokens   Cache hits   Output tokens".to_owned()),
            "{:?}",
            text(&lines)
        );
        assert!(text(&lines).iter().all(|line| line.chars().count() <= 60));
    }

    #[test]
    fn the_note_says_how_many_calls_went_cold() {
        let lines = text(&status_page_lines(&SESSION, &session_rows(), 100, &DARK).0);
        let note = lines.iter().position(|line| line.contains('●')).unwrap();
        assert_eq!(
            lines[note],
            "      ● 1 call had a cold cache, with far fewer cache hits than the call before."
        );

        let warm = status_page_lines(&SESSION, &session_rows()[..3], 100, &DARK).0;
        assert!(text(&warm).contains(
            &"      ● The prompt cache is working, so repeated input tokens cost less.".to_owned()
        ));
        assert_eq!(style_of(&warm, "●").fg, Some(DARK.green));

        let never = text(&status_page_lines(&SESSION, &session_rows()[..1], 100, &DARK).0);
        assert!(never.contains(&"      ● There are no cache hits yet.".to_owned()));

        let unused = text(&status_page_lines(&SESSION, &[], 100, &DARK).0);
        assert!(unused.contains(&"      ● Halter has not called the model yet.".to_owned()));
        assert!(
            !unused
                .iter()
                .any(|line| line.trim_start().starts_with("Total")),
            "{unused:?}"
        );
    }

    #[test]
    fn a_column_shows_only_when_all_of_it_fits() {
        let headings = |width| {
            let lines = text(&status_page_lines(&SESSION, &session_rows(), width, &DARK).0);
            let headings = |line: &String| line.trim_start().starts_with("Turn ");
            lines.into_iter().find(headings).unwrap()
        };

        assert!(headings(79).ends_with("Context"), "{}", headings(79));
        assert!(headings(78).ends_with("Cost"), "{}", headings(78));
        assert!(headings(58).ends_with("Output tokens"), "{}", headings(58));
        assert!(headings(57).ends_with("Cache hits"), "{}", headings(57));
    }

    #[test]
    fn calls_that_read_nothing_before_any_read_all_show_none_yet() {
        let lines = text(
            &status_page_lines(
                &SESSION,
                &[row(1, 1, 2_000, 0), row(1, 2, 2_100, 0)],
                100,
                &DARK,
            )
            .0,
        );

        assert!(
            lines[5].contains("none yet") && lines[6].contains("none yet"),
            "{lines:?}"
        );
    }

    #[test]
    fn the_note_and_the_command_wrap_inside_the_margins_of_a_narrow_window() {
        let lines = text(&status_page_lines(&SESSION, &session_rows(), 40, &DARK).0);
        let lines = &lines[..lines.len() - 2];

        let from_note = lines.iter().position(|line| line.contains('●')).unwrap();
        assert_eq!(
            lines[from_note..from_note + 4],
            [
                "      ● 1 call had a cold cache, with",
                "        far fewer cache hits than the",
                "        call before.",
                "",
            ]
        );
        assert_eq!(
            lines[lines.len() - 5..],
            [
                "      To see this table again once",
                "      the session is closed, run:",
                "      halter meter",
                "      0193f2a1-6c1e-7b3a-9d2f-4e5a6b7",
                "      c8d90  ⧉",
            ]
        );
    }

    #[test]
    fn the_copy_icon_goes_below_a_command_that_fills_its_line() {
        let command_lines = |width| {
            let (lines, command) = status_page_lines(&SESSION, &session_rows(), width, &DARK);
            text(&lines)[command].to_vec()
        };

        assert_eq!(
            command_lines(60),
            ["      halter meter 0193f2a1-6c1e-7b3a-9d2f-4e5a6b7c8d90  ⧉"]
        );
        assert_eq!(
            command_lines(59),
            [
                "      halter meter 0193f2a1-6c1e-7b3a-9d2f-4e5a6b7c8d90",
                "      ⧉"
            ]
        );
    }

    #[test]
    fn the_page_ends_with_the_command_that_prints_the_same_table_and_how_to_copy_it() {
        let (lines, command) = status_page_lines(&SESSION, &session_rows(), 100, &DARK);
        let lines = text(&lines);

        assert_eq!(
            lines[lines.len() - 4..],
            [
                "      To see this table again once the session is closed, run:",
                "      halter meter 0193f2a1-6c1e-7b3a-9d2f-4e5a6b7c8d90  ⧉",
                "",
                "      Click ⧉ or press ⌃Y to copy it.",
            ]
        );
        assert_eq!(command, lines.len() - 3..lines.len() - 2);
    }

    #[test]
    fn without_the_mouse_only_the_key_is_offered() {
        let keys_only = Session {
            clicks: false,
            ..SESSION
        };
        let lines = text(&status_page_lines(&keys_only, &session_rows(), 100, &DARK).0);

        assert_eq!(lines[lines.len() - 1], "      Press ⌃Y to copy it.");
    }

    #[test]
    fn a_wrapped_command_can_be_clicked_on_every_line() {
        let (lines, command) = status_page_lines(&SESSION, &session_rows(), 40, &DARK);

        assert_eq!(command, lines.len() - 5..lines.len() - 2);
    }

    #[test]
    fn a_profile_without_prices_says_why_no_cost_shows() {
        let unpriced = Session {
            prices_known: false,
            checkpoints: &[],
            helpers: &BTreeMap::new(),
            ..SESSION
        };
        let priced = text(&status_page_lines(&SESSION, &session_rows(), 100, &DARK).0);
        let without_cost = |mut row: MeterRow| {
            (row.cost_usd, row.session_cost_usd) = (None, None);
            row
        };
        let rows: Vec<MeterRow> = session_rows().into_iter().map(without_cost).collect();
        let lines = text(&status_page_lines(&unpriced, &rows, 100, &DARK).0);

        assert!(!priced.iter().any(|line| line.contains("prices")));
        assert!(
            lines
                .iter()
                .any(|line| line
                    .contains("No cost is shown, because the profile has no prices. Add a")),
            "{lines:?}"
        );
    }

    #[test]
    fn after_a_change_of_model_the_page_says_which_cost_is_missing() {
        let first = row(1, 1, 2_000, 0);
        let now_unpriced = missing_cost(false, std::slice::from_ref(&first)).unwrap();
        assert!(
            now_unpriced.starts_with("The model's calls have no cost from here on, because its"),
            "{now_unpriced}"
        );
        let unpriced = MeterRow {
            cost_usd: None,
            ..first.clone()
        };
        assert_eq!(
            missing_cost(true, &[first.clone(), unpriced.clone()]),
            Some(
                "The session's cost is not known, because it had a call to a model without prices."
            )
        );
        // A refused call used nothing, so no price is missing.
        let refused = MeterRow {
            usage: None,
            ..unpriced
        };
        assert_eq!(missing_cost(true, &[first, refused]), None);
    }

    #[test]
    fn the_calls_to_the_web_are_counted_only_when_there_are_some() {
        let shown = |searches, pages_asked_for, prices_known| {
            let session = Session {
                prices_known,
                searches,
                pages_asked_for,
                ..SESSION
            };
            let lines = text(&status_page_lines(&session, &session_rows(), 200, &DARK).0);
            lines.into_iter().find(|line| line.contains("web"))
        };
        let told =
            |did: &str| format!("      The model {did} of the 100 web calls a session can make.");

        assert_eq!(shown(0, 0, true), None);
        assert_eq!(
            shown(1, 0, false),
            Some(told("made 1 web search so far, 1"))
        );
        for (searches, pages_asked_for, did) in [
            (0, 1, "asked for 1 web page so far, 1"),
            (
                3,
                2,
                "made 3 web searches and asked for 2 web pages so far, 5",
            ),
        ] {
            assert_eq!(
                shown(searches, pages_asked_for, true),
                Some(told(did) + " The cost shown is the model's alone.")
            );
        }
    }
}
