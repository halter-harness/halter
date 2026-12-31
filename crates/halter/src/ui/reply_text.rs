//! Formats Halter's replies, which models write in Markdown: headings, lists, quotes, tables,
//! rules and fenced code blocks. A line that is none of them is words.

use std::iter;
use std::ops::Range;

use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::ui::code_colours::{colour_of, coloured_lines};
use crate::ui::inline_text::inline;
use crate::ui::item_lines::display_width;
use crate::ui::reply_table::{table_at, table_rows};
use crate::ui::theme::{Theme, marks};
use crate::ui::wrapped_runs::{Row, wrapped};

/// The narrowest a quote's words get. Quotes inside quotes stop there, and the rest of their
/// marks are shown as written.
const QUOTE_KEEPS: usize = 12;

/// A fenced code block that has opened and not closed yet.
struct Fence<'text> {
    // The character the fence is made of, a backtick or a tilde.
    marker: char,
    // How many of it opened the block. A closing fence needs at least as many.
    length: usize,
    // The language the fence names, which may be empty.
    language: &'text str,
    // The block's lines so far.
    lines: Vec<&'text str>,
}

/// A code block's text, and the row of its label, which a click copies it from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CodeCopy {
    /// The row of the block's label, counted from the reply's first row.
    pub(crate) row: usize,
    /// The column where the screen draws the copy icon on that row, or none when the row has
    /// no room for it.
    pub(crate) column: Option<usize>,
    /// The block's code: these lines of the text, counted from 0. The caller copies them from
    /// the text as written, since the rows show tabs as spaces.
    pub(crate) lines: Range<usize>,
}

/// The icon the screen draws where a click copies text, such as at the right of a code
/// block's label row. Only the screen shows it, since a click there is what it offers. It is
/// one column wide.
pub(crate) const COPY_ICON: &str = "⧉";

/// The rows of a reply's text, which has already been made harmless, at `width` columns,
/// with the copy of each closed code block. A code block that is still open, as while a
/// reply streams, runs to the end.
pub(crate) fn reply_rows(text: &str, width: usize, theme: &Theme) -> (Vec<Row>, Vec<CodeCopy>) {
    let lines: Vec<&str> = text.split('\n').collect();
    block_rows(&lines, width.max(1), theme)
}

/// The rows of `lines` and the copies of the code blocks in them, whose lines are counted from
/// the first of these.
fn block_rows(lines: &[&str], width: usize, theme: &Theme) -> (Vec<Row>, Vec<CodeCopy>) {
    let mut rows = Vec::new();
    let mut copies = Vec::new();
    let mut index = 0;
    while let Some(line) = lines.get(index) {
        if let Some(mut open) = opens(line) {
            index += 1;
            let rest = &lines[index..];
            let end = rest.iter().position(|line| closes(line, &open));
            open.lines = rest[..end.unwrap_or(rest.len())].to_vec();
            let colours = if end.is_some() {
                // The label row is a lead space, the language and the fill, so the icon sits in
                // the fill's last column but one when it fits after the language.
                let room = width.saturating_sub(2 + display_width(open.language));
                copies.push(CodeCopy {
                    row: rows.len(),
                    column: (room > 1).then(|| width - 2),
                    lines: index..index + open.lines.len(),
                });
                Colours::ByLanguage
            } else {
                Colours::NotYet
            };
            rows.extend(code_block_rows(&open, colours, width, theme));
            index += open.lines.len() + usize::from(end.is_some());
        } else if let Some((table, taken)) = table_at(&lines[index..], starts_a_block) {
            rows.extend(table_rows(&table, width, theme));
            index += taken;
        } else if width >= QUOTE_KEEPS + 2 && quoted(line).is_some() {
            let quote: Vec<&str> = lines[index..]
                .iter()
                .map_while(|line| quoted(line))
                .collect();
            // Its code has no copy, since the lines as written hold the quote's marks.
            let (inside, _) = block_rows(&quote, width - 2, theme);
            rows.extend(inside.into_iter().map(|row| {
                let bar = Span::styled(format!("{} ", marks::RAIL), Style::new().fg(theme.rail));
                iter::once(bar).chain(row).collect()
            }));
            index += quote.len();
        } else {
            rows.extend(text_rows(line, width, theme));
            index += 1;
        }
    }
    (rows, copies)
}

/// Whether the line starts something of its own, and so ends a table above it.
fn starts_a_block(line: &str) -> bool {
    opens(line).is_some()
        || heading(line).is_some()
        || quoted(line).is_some()
        || list_item(line.trim_start()).is_some()
}

/// The words of a quote's line, which starts with `>`.
fn quoted(line: &str) -> Option<&str> {
    let words = line.trim_start().strip_prefix('>')?;
    Some(words.strip_prefix(' ').unwrap_or(words))
}

/// A reply's line without the marks that format it, for a place that shows only one line.
pub(crate) fn unmarked(line: &str, theme: &Theme) -> String {
    let runs = inline(heading(line).unwrap_or(line), Style::new(), theme);
    let words: String = runs.into_iter().map(|(text, _)| text).collect();
    words.replace('\n', " ")
}

/// Whether a code block is coloured. One still streaming waits for its closing fence, so
/// its growing text isn't coloured again on every draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Colours {
    ByLanguage,
    NotYet,
}

/// A code block on its fill: the language at the top, the code coloured by it where Halter
/// knows it, and an empty row at the foot.
fn code_block_rows(fence: &Fence, colours: Colours, width: usize, theme: &Theme) -> Vec<Row> {
    let label = Style::new().fg(theme.faint);
    let mut rows = vec![code_row(
        vec![(fence.language.to_owned(), label)],
        width,
        theme,
    )];
    let coloured = match colours {
        Colours::ByLanguage => coloured_lines(fence.language, &fence.lines),
        Colours::NotYet => None,
    };
    for (index, line) in fence.lines.iter().enumerate() {
        let runs: Vec<(String, Style)> = match coloured.as_ref().and_then(|lines| lines.get(index))
        {
            Some(runs) => runs
                .iter()
                .map(|(role, text)| (text.clone(), Style::new().fg(colour_of(*role, theme))))
                .collect(),
            None => vec![((*line).to_owned(), Style::new().fg(theme.text))],
        };
        rows.extend(code_rows(&runs, width, theme));
    }
    rows.push(code_row(Vec::new(), width, theme));
    rows
}

/// The fence that opens a code block, three or more backticks or tildes, and the language
/// named after it.
fn opens(line: &str) -> Option<Fence<'_>> {
    let line = line.trim_start();
    let marker = line
        .chars()
        .next()
        .filter(|first| matches!(first, '`' | '~'))?;
    let length = line
        .chars()
        .take_while(|character| *character == marker)
        .count();
    let language = line[length..].trim();
    // A backtick fence's language can't hold a backtick, or it is inline code.
    (length >= 3 && !(marker == '`' && language.contains('`'))).then(|| Fence {
        marker,
        length,
        language,
        lines: Vec::new(),
    })
}

/// Whether the line closes the open code block: only its fence character, at least as many.
fn closes(line: &str, open: &Fence) -> bool {
    let line = line.trim();
    line.chars().count() >= open.length && line.chars().all(|character| character == open.marker)
}

/// One line of code as coloured runs, broken into rows where it is too wide, on the code
/// block's fill.
fn code_rows(runs: &[(String, Style)], width: usize, theme: &Theme) -> Vec<Row> {
    let room = width.saturating_sub(2).max(1);
    let mut rows = Vec::new();
    let mut row: Vec<(String, Style)> = Vec::new();
    let mut used = 0;
    for (text, style) in runs {
        for character in text.chars() {
            let wide = display_width(character.encode_utf8(&mut [0; 4]));
            if used > 0 && used + wide > room {
                rows.push(code_row(std::mem::take(&mut row), width, theme));
                used = 0;
            }
            match row.last_mut() {
                Some((same, last_style)) if last_style == style => same.push(character),
                _ => row.push((character.to_string(), *style)),
            }
            used += wide;
        }
    }
    rows.push(code_row(row, width, theme));
    rows
}

/// A row of the code block's fill, with its runs one column in.
fn code_row(runs: Vec<(String, Style)>, width: usize, theme: &Theme) -> Row {
    let fill = Style::new().bg(theme.writing_fill);
    let used: usize = runs.iter().map(|(text, _)| display_width(text)).sum();
    let mut row = vec![Span::styled(" ", fill)];
    row.extend(
        runs.into_iter()
            .map(|(text, style)| Span::styled(text, style.bg(theme.writing_fill))),
    );
    row.push(Span::styled(
        " ".repeat(width.saturating_sub(1 + used)),
        fill,
    ));
    row
}

/// A line that needs none of the others: a rule, a heading in bold, a list item with its mark
/// and the rest hanging under its words, or words.
fn text_rows(line: &str, width: usize, theme: &Theme) -> Vec<Row> {
    let plain = Style::new().fg(theme.text);
    if is_rule(line) {
        let rule = Span::styled(marks::RULE.repeat(width), Style::new().fg(theme.rail));
        return vec![vec![rule]];
    }
    if let Some(words) = heading(line) {
        let bold = plain.add_modifier(Modifier::BOLD);
        return wrapped(&inline(words, bold, theme), width, "", "");
    }
    let words = line.trim_start_matches(' ');
    // Indentation is capped below half the width, so a long line still has room. A list's
    // mark always follows it, and the rows after hang under the item's words up to the cap.
    let most = width.saturating_sub(1) / 2;
    let indent = &line[..(line.len() - words.len()).min(most)];
    if let Some((mark, rest)) = list_item(words) {
        let first = format!("{indent}{mark}");
        let hanging = " ".repeat(display_width(&first).min(most));
        return wrapped(&inline(rest, plain, theme), width, &first, &hanging);
    }
    wrapped(&inline(words, plain, theme), width, indent, indent)
}

/// Whether the line is a rule across the reply: three or more `-`, `*` or `_` and nothing else.
fn is_rule(line: &str) -> bool {
    let mut characters = line.chars().filter(|character| *character != ' ');
    let Some(first) = characters.next().filter(|first| "-*_".contains(*first)) else {
        return false;
    };
    let more = characters.clone().count();
    more >= 2 && characters.all(|character| character == first)
}

/// The words of a heading, which starts with one to six `#` and a space.
fn heading(line: &str) -> Option<&str> {
    let hashes = line
        .chars()
        .take_while(|character| *character == '#')
        .count();
    let words = line[hashes..].strip_prefix(' ')?;
    (1..=6).contains(&hashes).then_some(words.trim())
}

/// A list item's mark as shown, a bullet or its number, and its words.
fn list_item(line: &str) -> Option<(String, &str)> {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            return Some(("• ".to_owned(), rest));
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    let after = &line[digits..];
    let rest = after
        .strip_prefix(". ")
        .or_else(|| after.strip_prefix(") "))?;
    (1..=9)
        .contains(&digits)
        .then(|| (format!("{}. ", &line[..digits]), rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    fn text(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| {
                row.iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .map(|row| row.trim_end().to_owned())
            .collect()
    }

    fn style_of(rows: &[Row], piece: &str) -> Style {
        rows.iter()
            .flatten()
            .find(|span| span.content == piece)
            .unwrap_or_else(|| panic!("{piece:?} is in {:?}", text(rows)))
            .style
    }

    #[test]
    fn a_code_block_drops_its_fences_keeps_its_indentation_and_sits_on_a_fill() {
        let reply = "Like this:\n\n```python\ndef dfs(graph):\n    visited = set()\n```\nDone.";
        let rows = reply_rows(reply, 40, &DARK).0;

        assert_eq!(
            text(&rows),
            [
                "Like this:",
                "",
                " python",
                " def dfs(graph):",
                "     visited = set()",
                "",
                "Done."
            ]
        );
        for row in &rows[2..6] {
            let width: usize = row.iter().map(Span::width).sum();
            assert_eq!(width, 40);
            assert!(
                row.iter()
                    .all(|span| span.style.bg == Some(DARK.writing_fill))
            );
        }
        assert_eq!(style_of(&rows, "python").fg, Some(DARK.faint));
        assert_eq!(rows[6][0].style.bg, None);
    }

    #[test]
    fn a_code_block_still_streaming_runs_to_the_end_of_the_reply() {
        let rows = reply_rows("```\nlet a = 1;", 20, &DARK).0;

        assert_eq!(text(&rows), ["", " let a = 1;", ""]);
        assert!(
            rows.iter()
                .all(|row| row[0].style.bg == Some(DARK.writing_fill))
        );
    }

    #[test]
    fn a_closing_fence_needs_the_same_character_and_at_least_as_many() {
        let rows = reply_rows("````\n```\n~~~~\n````", 20, &DARK).0;

        assert_eq!(text(&rows), ["", " ```", " ~~~~", ""]);
    }

    #[test]
    fn a_long_line_of_code_breaks_across_rows_within_the_fill() {
        let rows = reply_rows("```\nabcdefghij\n```", 7, &DARK).0;

        assert_eq!(text(&rows), ["", " abcde", " fghij", ""]);
    }

    #[test]
    fn each_closed_code_block_gives_its_code_and_the_row_of_its_label() {
        let reply = "One:\n```sh\ncargo test\n```\nTwo:\n~~~\na\n  b\n~~~\nThree:\n```\nopen";
        let (rows, copies) = reply_rows(reply, 40, &DARK);

        assert_eq!(
            copies,
            [
                CodeCopy {
                    row: 1,
                    column: Some(38),
                    lines: 2..3,
                },
                CodeCopy {
                    row: 5,
                    column: Some(38),
                    lines: 6..8,
                },
            ]
        );
        // The block still streaming has no copy yet.
        assert_eq!(text(&rows)[10], "");
    }

    #[test]
    fn a_block_too_narrow_for_the_label_still_copies_from_its_row() {
        let (_, copies) = reply_rows("```python\nx\n```", 9, &DARK);
        assert_eq!(copies[0].column, None);

        let (_, copies) = reply_rows("```python\nx\n```", 10, &DARK);
        assert_eq!(copies[0].column, Some(8));
    }

    #[test]
    fn code_in_a_known_language_is_coloured_by_the_theme() {
        let rows = reply_rows(
            "```python\ndef visit(node):\n    return \"x\"\n```",
            40,
            &DARK,
        )
        .0;

        assert_eq!(style_of(&rows, "def").fg, Some(DARK.teal));
        assert_eq!(style_of(&rows, "visit").fg, Some(DARK.sand));
        assert_eq!(style_of(&rows, "\"x\"").fg, Some(DARK.green));
        assert!(
            rows[1..3]
                .iter()
                .flatten()
                .all(|span| span.style.bg == Some(DARK.writing_fill))
        );
    }

    #[test]
    fn code_still_streaming_is_coloured_once_its_fence_closes() {
        let open = reply_rows("```python\ndef visit():", 40, &DARK).0;
        assert_eq!(style_of(&open, "def visit():").fg, Some(DARK.text));

        let closed = reply_rows("```python\ndef visit():\n```", 40, &DARK).0;
        assert_eq!(style_of(&closed, "def").fg, Some(DARK.teal));
    }

    #[test]
    fn a_character_wider_than_a_code_row_takes_a_row_of_its_own() {
        let rows = reply_rows("```\n一\n```", 3, &DARK).0;

        assert_eq!(text(&rows), ["", " 一", ""]);
    }

    #[test]
    fn code_in_an_unknown_language_is_one_colour() {
        let rows = reply_rows("```nothing-known\ndef visit():\n```", 40, &DARK).0;

        assert_eq!(style_of(&rows, "def visit():").fg, Some(DARK.text));
    }

    #[test]
    fn a_coloured_line_too_wide_breaks_and_keeps_its_colours() {
        let rows = reply_rows("```python\nreturn value\n```", 9, &DARK).0;

        assert_eq!(text(&rows), [" python", " return", " value", ""]);
        assert_eq!(style_of(&rows, "return").fg, Some(DARK.teal));
        assert!(
            rows.iter()
                .all(|row| row.iter().map(Span::width).sum::<usize>() == 9)
        );
    }

    #[test]
    fn a_heading_drops_its_hashes_and_is_bold() {
        let rows = reply_rows("## 2. Iterative with a stack", 40, &DARK).0;

        assert_eq!(text(&rows), ["2. Iterative with a stack"]);
        assert!(
            style_of(&rows, "Iterative")
                .add_modifier
                .contains(Modifier::BOLD)
        );
    }

    #[test]
    fn hashes_with_no_space_or_more_than_six_are_words() {
        assert_eq!(text(&reply_rows("#hashtag", 40, &DARK).0), ["#hashtag"]);
        assert_eq!(
            text(&reply_rows("####### seven", 40, &DARK).0),
            ["####### seven"]
        );
    }

    #[test]
    fn inline_code_is_sand_and_bold_is_bold_without_their_marks() {
        let rows = reply_rows("Use `graph` and **mark on push** here.", 80, &DARK).0;

        assert_eq!(text(&rows), ["Use graph and mark on push here."]);
        assert_eq!(style_of(&rows, "graph").fg, Some(DARK.sand));
        assert!(
            style_of(&rows, "push")
                .add_modifier
                .contains(Modifier::BOLD)
        );
        assert_eq!(style_of(&rows, "here.").fg, Some(DARK.text));
    }

    #[test]
    fn inline_code_between_double_backticks_can_hold_a_backtick() {
        let rows = reply_rows("Use ``x`y`` or `` `z` `` here", 40, &DARK).0;

        assert_eq!(text(&rows), ["Use x`y or `z` here"]);
        assert_eq!(style_of(&rows, "x`y").fg, Some(DARK.sand));
        assert_eq!(style_of(&rows, "`z`").fg, Some(DARK.sand));
    }

    #[test]
    fn a_list_keeps_its_mark_in_a_narrow_row() {
        assert_eq!(
            text(&reply_rows("   1. step\n      - x", 11, &DARK).0),
            ["   1. step", "     • x"]
        );
    }

    #[test]
    fn two_backticks_or_a_backtick_after_a_backtick_fence_make_no_code_block() {
        assert_eq!(text(&reply_rows("``\nnext", 20, &DARK).0), ["``", "next"]);
        let words = reply_rows("``` a`b\nnext", 20, &DARK).0;
        assert_eq!(words.len(), 2);
        assert!(words.iter().flatten().all(|span| span.style.bg.is_none()));
        assert_eq!(
            text(&reply_rows("~~~ a`b\nnext", 20, &DARK).0),
            [" a`b", " next", ""]
        );
    }

    #[test]
    fn four_stars_with_nothing_between_are_shown_as_written() {
        assert_eq!(text(&reply_rows("a **** b", 20, &DARK).0), ["a **** b"]);
    }

    #[test]
    fn a_mark_with_no_partner_is_shown_as_written() {
        assert_eq!(text(&reply_rows("a ` b ** c", 40, &DARK).0), ["a ` b ** c"]);
    }

    #[test]
    fn list_items_get_a_bullet_or_their_number_and_hang_under_their_words() {
        let rows = reply_rows("- one two three\n  * inner\n3. four five six", 12, &DARK).0;

        assert_eq!(
            text(&rows),
            [
                "• one two",
                "  three",
                "  • inner",
                "3. four five",
                "   six"
            ]
        );
    }

    #[test]
    fn words_wrap_at_spaces_and_keep_their_styles_across_rows() {
        let rows = reply_rows("see **the bold words** go", 10, &DARK).0;

        assert_eq!(text(&rows), ["see the", "bold words", "go"]);
        assert!(
            style_of(&rows, "words")
                .add_modifier
                .contains(Modifier::BOLD)
        );
        assert!(
            rows.iter()
                .all(|row| row.iter().map(Span::width).sum::<usize>() <= 10)
        );
    }

    #[test]
    fn a_word_that_some_terminals_draw_wider_starts_a_row_and_stays_whole() {
        // Two columns where the terminal joins the letters, and four where it doesn't.
        let word = "\u{644}\u{627}\u{644}\u{627}";

        let rows = reply_rows(&format!("ab {word} c"), 5, &DARK).0;

        assert_eq!(text(&rows), ["ab", word, "c"]);
    }

    #[test]
    fn a_word_longer_than_a_row_is_cut() {
        let rows = reply_rows("abcdefghij k", 4, &DARK).0;

        assert_eq!(text(&rows), ["abcd", "efgh", "ij k"]);
    }

    #[test]
    fn indentation_outside_code_is_kept_and_capped_below_half_the_width() {
        assert_eq!(
            text(&reply_rows("   a\n        b", 10, &DARK).0),
            ["   a", "    b"]
        );
    }

    #[test]
    fn the_marks_inside_a_heading_go() {
        let rows = reply_rows("## **Total** for `make`", 40, &DARK).0;

        assert_eq!(text(&rows), ["Total for make"]);
        assert_eq!(style_of(&rows, "make").fg, Some(DARK.sand));
        assert!(style_of(&rows, "for").add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn a_word_that_changes_style_part_way_stays_whole() {
        let rows = reply_rows("one (`two`), three", 9, &DARK).0;

        assert_eq!(text(&rows), ["one", "(two),", "three"]);
    }

    #[test]
    fn a_line_break_goes_on_under_the_words_of_its_item() {
        let rows = reply_rows("- one<br> two\n<br>", 20, &DARK).0;

        assert_eq!(text(&rows), ["• one", "  two", "", ""]);
    }

    #[test]
    fn a_long_line_of_brackets_that_never_close_is_drawn_as_written() {
        let line = "![".repeat(50_000);
        let rows = reply_rows(&line, 80, &DARK).0;

        assert_eq!(text(&rows).concat(), line);
    }

    #[test]
    fn a_long_word_after_a_short_one_fills_whole_rows() {
        let rows = reply_rows("- `ab`cdefghijkl", 6, &DARK).0;

        assert_eq!(text(&rows), ["• abcd", "  efgh", "  ijkl"]);
    }

    #[test]
    fn a_long_word_breaks_after_a_hyphen_where_the_rest_fits_the_next_row() {
        assert_eq!(
            text(&reply_rows("abc-defghi", 7, &DARK).0),
            ["abc-", "defghi"]
        );
        assert_eq!(
            text(&reply_rows("- a-bcdef", 6, &DARK).0),
            ["• a-", "  bcde", "  f"]
        );
        assert_eq!(text(&reply_rows("abc-", 3, &DARK).0), ["abc", "-"]);
    }

    #[test]
    fn a_table_stands_between_the_words_around_it() {
        let reply = "Here:\n| a | b |\n|---|---|\n| 1 | 2 |\n- after | it";
        let rows = reply_rows(reply, 40, &DARK).0;

        assert_eq!(
            text(&rows),
            [
                "Here:",
                "┌───┬───┐",
                "│ a │ b │",
                "├───┼───┤",
                "│ 1 │ 2 │",
                "└───┴───┘",
                "• after | it"
            ]
        );
    }

    #[test]
    fn a_heading_a_quote_or_code_ends_a_table() {
        for (line, shown) in [
            ("# c | d", "c | d"),
            ("> c | d", "│ c | d"),
            ("~~~ c | d", " c | d"),
        ] {
            let reply = format!("| a | b |\n|---|---|\n{line}");
            let rows = reply_rows(&reply, 40, &DARK).0;
            assert_eq!(text(&rows)[3], shown);
        }
    }

    #[test]
    fn code_after_a_table_copies_its_own_lines() {
        let reply = "| a | b |\n|---|---|\n| 1 | 2 |\n```\nx | y\n```";
        let (rows, copies) = reply_rows(reply, 40, &DARK);

        assert_eq!(copies[0].row, 5);
        assert_eq!(copies[0].lines, 4..5);
        assert_eq!(text(&rows)[6], " x | y");
    }

    #[test]
    fn a_quote_has_a_bar_beside_every_row_and_formats_what_it_holds() {
        let reply = "> **Note** the words go on\n>\n> - one\n> > two\nafter";
        let rows = reply_rows(reply, 16, &DARK).0;

        assert_eq!(
            text(&rows),
            [
                "│ Note the words",
                "│ go on",
                "│",
                "│ • one",
                "│ │ two",
                "after"
            ]
        );
        assert_eq!(rows[0][0].style.fg, Some(DARK.rail));
    }

    #[test]
    fn code_in_a_quote_is_drawn_and_has_no_copy() {
        let (rows, copies) = reply_rows("> ```\n> x\n> ```", 20, &DARK);

        assert_eq!(text(&rows), ["│", "│  x", "│"]);
        assert_eq!(copies, []);
    }

    #[test]
    fn quotes_inside_quotes_stop_where_their_words_get_too_narrow() {
        let rows = reply_rows(&">".repeat(10_000), 16, &DARK).0;

        assert!(text(&rows)[0].starts_with("│ │ >>"), "{:?}", text(&rows)[0]);
    }

    #[test]
    fn three_dashes_stars_or_underscores_alone_draw_a_rule() {
        for line in ["---", "* * *", "_____"] {
            let rows = reply_rows(line, 8, &DARK).0;
            assert_eq!(text(&rows), ["────────"], "{line}");
            assert_eq!(rows[0][0].style.fg, Some(DARK.rail));
        }
        for line in ["--", "--*", "--- a"] {
            assert_eq!(text(&reply_rows(line, 8, &DARK).0), [line]);
        }
    }
}
