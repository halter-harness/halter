//! What Halter prints into the normal terminal once the screen has closed: the conversation as
//! it was on screen, then the session's totals and the command that carries it on.

use std::fmt::Write as _;

use halter_core::event::Totals;
use halter_core::model::Usage;
use jiff::Timestamp;
use ratatui::backend::IntoCrossterm;
use ratatui::crossterm::style::{Attribute, SetAttribute, SetBackgroundColor, SetForegroundColor};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::ui::item_lines::{MARGIN, conversation_lines, dollars, duration};
use crate::ui::state::{Activity, Item, State};
use crate::ui::theme::Theme;

/// The characters of a session id the summary shows, enough to tell sessions apart by eye.
const SHORT_ID: usize = 8;

/// What the exit print needs to know about the session beyond what the screen showed.
pub(crate) struct Session<'a> {
    /// The session's id.
    pub(crate) id: &'a str,
    /// The command that gives the session its next prompt, ready to paste into a shell.
    pub(crate) resume_command: &'a str,
}

/// The text to print after the screen closed on a session that had at least one prompt, ending
/// in a line break.
///
/// The conversation is drawn as on screen at `width`, with the same folding, colours and fills,
/// but on the terminal's own background and with ordinary text in the terminal's own colour.
/// Escape codes from the model or a command were made harmless when the lines were built, so
/// the text is safe to write to the terminal.
pub(crate) fn exit_print(
    state: &State,
    session: &Session,
    now: Timestamp,
    width: usize,
    theme: &Theme,
) -> String {
    let mut lines = conversation_lines(&state.items, Activity::Idle, now, width, theme);
    lines.push(Line::default());
    lines.extend(summary_lines(state, session, theme));
    lines
        .iter()
        .map(|line| ansi_line(line, theme) + "\n")
        .collect()
}

/// The session's totals in two lines, then the command that carries it on.
fn summary_lines(state: &State, session: &Session, theme: &Theme) -> Vec<Line<'static>> {
    let indent = || Span::raw(" ".repeat(MARGIN));
    let faint = Style::new().fg(theme.faint);
    let prompts = state
        .items
        .iter()
        .filter(|item| matches!(item, Item::Prompt { .. }))
        .count();
    let seconds: u64 = state
        .items
        .iter()
        .map(|item| match item {
            Item::End { seconds, .. } => *seconds,
            Item::Prompt { .. }
            | Item::Reply { .. }
            | Item::Command { .. }
            | Item::Edit { .. }
            | Item::NotRun { .. }
            | Item::Notice { .. } => 0,
        })
        .sum();
    let short_id: String = session.id.chars().take(SHORT_ID).collect();
    // Every prompt ends with its totals, a cancelled one too, so none means nothing was used.
    let totals = state.session_totals.unwrap_or(Totals {
        turns: 0,
        usage: Usage::default(),
        cost_usd: None,
    });
    vec![
        Line::from(vec![
            indent(),
            Span::raw(format!(
                "Session {short_id} · {} · {} · {}",
                counted(prompts as u64, "prompt"),
                counted(u64::from(totals.turns), "turn"),
                duration(seconds),
            )),
        ]),
        Line::from(vec![indent(), Span::styled(tokens_words(&totals), faint)]),
        Line::from(vec![
            indent(),
            Span::styled("Carry on with  ", faint),
            Span::raw(session.resume_command.to_owned()),
        ]),
    ]
}

/// The tokens a session used, such as `48,210 tokens in, 96% from the cache · 1,204 out ·
/// $0.0041`. The cost is left out when it is not known.
fn tokens_words(totals: &Totals) -> String {
    let usage = &totals.usage;
    let tokens_in = usage.input_tokens + usage.cache_read_tokens + usage.cache_write_tokens;
    let mut words = format!("{} tokens in", grouped(tokens_in));
    // Writing to a String cannot fail, here and below.
    if tokens_in > 0 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a token count is far below 2^52, where a float stops being exact"
        )]
        let share = usage.cache_read_tokens as f64 / tokens_in as f64;
        let _ = write!(words, ", {:.0}% from the cache", share * 100.0);
    }
    let _ = write!(words, " · {} out", grouped(usage.output_tokens));
    if let Some(cost) = totals.cost_usd {
        let _ = write!(words, " · {}", dollars(cost));
    }
    words
}

/// A count with its noun, such as `1 prompt` or `3 prompts`.
fn counted(count: u64, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{} {noun}s", grouped(count))
    }
}

/// A number with a comma between each group of three digits, such as `48,210`.
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// One line as text with the terminal's escape codes for its colours, fills and weights. Spaces
/// at its end with no fill behind them are left out.
///
/// Text in the theme's ordinary colour with no fill behind it takes the terminal's own colour,
/// which can be read on its background whether that is dark or light.
fn ansi_line(line: &Line, theme: &Theme) -> String {
    let mut spans: Vec<(Style, &str)> = line
        .spans
        .iter()
        .map(|span| {
            let mut style = line.style.patch(span.style);
            if style.bg.is_none() && style.fg == Some(theme.text) {
                style.fg = None;
            }
            (style, span.content.as_ref())
        })
        .collect();
    while let Some((style, text)) = spans.last_mut() {
        if style.bg.is_some() {
            break;
        }
        *text = text.trim_end_matches(' ');
        if !text.is_empty() {
            break;
        }
        spans.pop();
    }
    spans
        .into_iter()
        .map(|(style, text)| styled(style, text))
        .collect()
}

/// Text wrapped in the escape codes for its style, and a reset after it.
fn styled(style: Style, text: &str) -> String {
    let mut codes = String::new();
    // Writing to a String cannot fail.
    if let Some(color) = style.fg {
        let _ = write!(codes, "{}", SetForegroundColor(color.into_crossterm()));
    }
    if let Some(color) = style.bg {
        let _ = write!(codes, "{}", SetBackgroundColor(color.into_crossterm()));
    }
    for (modifier, attribute) in [
        (Modifier::BOLD, Attribute::Bold),
        (Modifier::DIM, Attribute::Dim),
        (Modifier::ITALIC, Attribute::Italic),
        (Modifier::UNDERLINED, Attribute::Underlined),
        (Modifier::CROSSED_OUT, Attribute::CrossedOut),
    ] {
        if style.add_modifier.contains(modifier) {
            let _ = write!(codes, "{}", SetAttribute(attribute));
        }
    }
    if codes.is_empty() {
        return text.to_owned();
    }
    format!("{codes}{text}{}", SetAttribute(Attribute::Reset))
}

#[cfg(test)]
mod tests {
    use halter_core::event::EndReason;
    use ratatui::style::Color;

    use super::*;
    use crate::ui::theme::DARK;

    fn nothing_used() -> Totals {
        Totals {
            turns: 0,
            usage: Usage::default(),
            cost_usd: None,
        }
    }

    fn ended_session() -> State {
        let mut state = State::new();
        state.items = vec![
            Item::Prompt {
                text: "fix the failing date test".to_owned(),
            },
            Item::End {
                end: EndReason::Completed,
                totals: nothing_used(),
                seconds: 42,
            },
            Item::Prompt {
                text: "now add a test for leap years".to_owned(),
            },
            Item::End {
                end: EndReason::Completed,
                totals: nothing_used(),
                seconds: 80,
            },
        ];
        state.session_totals = Some(Totals {
            turns: 6,
            usage: Usage {
                input_tokens: 1_210,
                cache_read_tokens: 46_000,
                cache_write_tokens: 1_000,
                output_tokens: 1_204,
            },
            cost_usd: Some(0.0041),
        });
        state
    }

    fn without_escapes(text: &str) -> String {
        let mut out = String::new();
        let mut in_escape = false;
        for character in text.chars() {
            match (in_escape, character) {
                (false, '\u{1b}') => in_escape = true,
                (false, other) => out.push(other),
                (true, 'm') => in_escape = false,
                (true, _) => {}
            }
        }
        out
    }

    #[test]
    fn the_summary_adds_up_the_whole_session_and_names_the_command_to_carry_on() {
        let print = exit_print(
            &ended_session(),
            &Session {
                id: "0193f2a1-7c4e-7000-8000-000000000000",
                resume_command: "halter resume 0193f2a1-7c4e-7000-8000-000000000000 \"...\"",
            },
            Timestamp::UNIX_EPOCH,
            100,
            &DARK,
        );

        let text = without_escapes(&print);
        let last: Vec<&str> = text.lines().rev().take(3).collect();
        assert_eq!(
            last,
            [
                "   Carry on with  halter resume 0193f2a1-7c4e-7000-8000-000000000000 \"...\"",
                "   48,210 tokens in, 95% from the cache · 1,204 out · $0.0041",
                "   Session 0193f2a1 · 2 prompts · 6 turns · 2 min 2 s",
            ]
        );
        assert!(print.ends_with('\n'));
    }

    #[test]
    fn the_conversation_comes_first_as_it_was_on_screen() {
        let state = ended_session();

        let session = Session {
            id: "0193f2a1",
            resume_command: "halter resume 0193f2a1 \"...\"",
        };

        let print = exit_print(&state, &session, Timestamp::UNIX_EPOCH, 100, &DARK);

        let on_screen: Vec<String> = conversation_lines(
            &state.items,
            Activity::Idle,
            Timestamp::UNIX_EPOCH,
            100,
            &DARK,
        )
        .iter()
        .map(|line| line.to_string().trim_end().to_owned())
        .collect();
        let printed: Vec<String> = without_escapes(&print)
            .lines()
            .take(on_screen.len())
            .map(|line| line.trim_end().to_owned())
            .collect();
        assert_eq!(printed, on_screen);
        assert!(
            printed
                .iter()
                .any(|line| line.contains("fix the failing date test"))
        );
    }

    #[test]
    fn an_unknown_cost_and_no_tokens_leave_their_words_out() {
        assert_eq!(tokens_words(&nothing_used()), "0 tokens in · 0 out");
    }

    #[test]
    fn counts_are_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1,000");
        assert_eq!(grouped(48_210), "48,210");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(counted(1, "turn"), "1 turn");
        assert_eq!(counted(1_000, "turn"), "1,000 turns");
    }

    #[test]
    fn a_style_becomes_escape_codes_with_a_reset_after_the_text() {
        let line = Line::from(vec![
            Span::styled(
                "fix",
                Style::new()
                    .fg(Color::Rgb(1, 2, 3))
                    .bg(Color::Rgb(4, 5, 6))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" plain   "),
        ]);

        assert_eq!(
            ansi_line(&line, &DARK),
            "\u{1b}[38;2;1;2;3m\u{1b}[48;2;4;5;6m\u{1b}[1mfix\u{1b}[0m plain"
        );
    }

    #[test]
    fn spaces_with_a_fill_behind_them_are_kept_at_the_end() {
        let line = Line::from(vec![
            Span::raw("   "),
            Span::styled("    ", Style::new().bg(Color::Rgb(4, 5, 6))),
            Span::raw("   "),
        ]);

        assert_eq!(
            ansi_line(&line, &DARK),
            "   \u{1b}[48;2;4;5;6m    \u{1b}[0m"
        );
    }

    #[test]
    fn ordinary_text_takes_the_terminal_colour_unless_it_sits_on_a_fill() {
        let ordinary = Style::new().fg(DARK.text);
        let line = Line::from(vec![
            Span::styled("reply ", ordinary),
            Span::styled("band", ordinary.bg(DARK.band_fill)),
        ]);

        let printed = ansi_line(&line, &DARK);

        assert!(printed.starts_with("reply "), "{printed:?}");
        assert!(printed.contains("\u{1b}[38;2;"), "{printed:?}");
    }
}
