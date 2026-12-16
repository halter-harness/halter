//! Styled lines as plain text with the terminal's own escape codes for colour, for text that
//! leaves the screen: the print on exit and the pager.

use std::fmt::Write as _;

use ratatui::backend::IntoCrossterm;
use ratatui::crossterm::style::{Attribute, SetAttribute, SetBackgroundColor, SetForegroundColor};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;

use crate::ui::theme::Theme;

/// The lines as text with escape codes, each ending in a line break.
///
/// The lines' text was made harmless when they were built, so only the codes added here reach
/// the terminal.
pub(crate) fn ansi_text(lines: &[Line], theme: &Theme) -> String {
    lines
        .iter()
        .map(|line| ansi_line(line, theme) + "\n")
        .collect()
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
            // The terminal's own colours print as no colour at all.
            if style.bg == Some(Color::Reset) {
                style.bg = None;
            }
            if style.fg == Some(Color::Reset)
                || (style.bg.is_none() && style.fg == Some(theme.text))
            {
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
    use ratatui::style::Color;
    use ratatui::text::Span;

    use super::*;
    use crate::ui::theme::{DARK, PLAIN};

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
    fn the_terminals_own_colour_prints_no_code_and_its_padding_is_dropped() {
        let reset = Style::new().fg(Color::Reset).bg(Color::Reset);
        let line = Line::from(vec![
            Span::styled("band", reset.add_modifier(Modifier::BOLD)),
            Span::styled("    ", reset),
        ]);

        assert_eq!(ansi_line(&line, &PLAIN), "\u{1b}[1mband\u{1b}[0m");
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
