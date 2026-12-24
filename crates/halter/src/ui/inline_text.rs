//! The formatting inside a line of a reply: bold, italic, struck out, inline code and links.

use std::collections::HashMap;

use ratatui::style::{Modifier, Style};

use crate::ui::theme::Theme;
use crate::ui::wrapped_runs::Run;

/// The characters that a backslash before them makes plain. Others keep their backslash, as in
/// a regular expression or a formula, and so do all of them in a path such as `C:\$Recycle.Bin`.
const ESCAPABLE: &str = "*_`~#<>$";

/// The characters that may start some formatting.
const SPECIAL: &str = "\\`*_~[<!";

/// The characters that stand around a quoted word.
const QUOTES: &str = "\"'“”‘’";

/// Text of one style, or a row of marks that may turn out to format the text beside it.
struct Piece {
    text: String,
    style: Style,
    marks: Option<Marks>,
}

/// A row of one to three `*`, one `_` or two `~`.
#[derive(Clone, Copy)]
struct Marks {
    marker: char,
    // How many were written. The piece's text holds those not used yet.
    written: usize,
    opens: bool,
    closes: bool,
}

/// A link whose words are being read.
struct Link<'text> {
    // Where its words end.
    words_end: usize,
    // Where the text goes on after it.
    end: usize,
    // Where it leads, unless its words say that already.
    address: Option<&'text str>,
}

/// `words` as runs of one style, without the marks that format them. The rest has the style
/// `plain`. A link shows where it leads after its words. A mark with no partner is shown as
/// written, and so is one that looks like code, as in `2*x`, `*.rs` or `__init__`. The runs hold
/// a line break where the words have a `<br>`.
pub(crate) fn inline(words: &str, plain: Style, theme: &Theme) -> Vec<Run> {
    let mut pieces = split(words, plain, theme);
    pair_marks(&mut pieces);
    let mut runs: Vec<Run> = Vec::new();
    for piece in pieces.into_iter().filter(|piece| !piece.text.is_empty()) {
        match runs.last_mut() {
            Some((text, style)) if *style == piece.style => text.push_str(&piece.text),
            _ => runs.push((piece.text, piece.style)),
        }
    }
    runs
}

/// `words` in pieces, with links and inline code already resolved.
fn split(words: &str, plain: Style, theme: &Theme) -> Vec<Piece> {
    let address_style = plain.fg(theme.quiet);
    let mut pieces = Vec::new();
    let mut add = |text: String, style: Style, marks: Option<Marks>| {
        pieces.push(Piece { text, style, marks });
    };
    let brackets = brackets(words);
    let mut link: Option<Link> = None;
    // Whether the text stands in a path that starts with a drive, as `C:\` does.
    let mut in_path = false;
    let mut at = 0;
    loop {
        let end = link.as_ref().map_or(words.len(), |link| link.words_end);
        let rest = &words[at..end];
        let Some(first) = rest.chars().next() else {
            let Some(link) = link.take() else {
                return pieces;
            };
            if let Some(address) = link.address {
                add(format!(" ({address})"), address_style, None);
            }
            at = link.end;
            continue;
        };
        let before = words[..at].chars().next_back();
        let same = rest.len() - rest.trim_start_matches(first).len();
        match first {
            '`' => {
                if let Some((code, length)) = code_span(rest) {
                    add(code.to_owned(), plain.fg(theme.sand), None);
                    at += length;
                } else {
                    add(rest[..same].to_owned(), plain, None);
                    at += same;
                }
            }
            '*' | '_' | '~' => {
                let after = words[at + same..].chars().next();
                let marks = marks(first, same, before, after);
                add(rest[..same].to_owned(), plain, marks);
                at += same;
            }
            '\\' if rest[1..].starts_with(|next| ESCAPABLE.contains(next))
                && !in_path
                && before != Some(':') =>
            {
                add(rest[1..2].to_owned(), plain, None);
                at += 2;
            }
            '<' if bare_address(rest).is_some() => {
                let address = bare_address(rest).unwrap_or_default();
                add(address.to_owned(), plain, None);
                at += address.len() + 2;
            }
            '<' if line_break(rest).is_some() => {
                add("\n".to_owned(), plain, None);
                at += line_break(rest).unwrap_or_default();
            }
            // A bracket straight after a name is an index, as in `handlers[name](event)`.
            '[' | '!'
                if link.is_none()
                    && !before.is_some_and(|before| before.is_ascii_alphanumeric())
                    && link_at(words, at, &brackets).is_some() =>
            {
                link = link_at(words, at, &brackets);
                at += if first == '!' { 2 } else { 1 };
            }
            _ => {
                let more = &rest[first.len_utf8()..];
                let length = more.find(|next| SPECIAL.contains(next));
                let length = first.len_utf8() + length.unwrap_or(more.len());
                in_path = (in_path || (first == '\\' && before == Some(':')))
                    && !rest[..length].contains(char::is_whitespace);
                add(rest[..length].to_owned(), plain, None);
                at += length;
            }
        }
    }
}

/// What a row of `count` of the character `marker` between two others may do, or none when it
/// is only text.
fn marks(marker: char, count: usize, before: Option<char>, after: Option<char>) -> Option<Marks> {
    let formats = match marker {
        '*' => (1..=3).contains(&count),
        '_' => count == 1,
        _ => count == 2,
    };
    if !formats {
        return None;
    }
    let in_name = |beside: Option<char>| {
        beside.is_some_and(|beside| match marker {
            '_' => beside.is_alphanumeric(),
            // Text without spaces between its words, such as Chinese, has marks between letters.
            _ => beside.is_ascii_alphanumeric(),
        })
    };
    let beside =
        |beside: Option<char>, any: &str| beside.is_some_and(|beside| any.contains(beside));
    // A star alone in quotes is a wildcard, and so are two between slashes.
    let wildcard = (beside(before, QUOTES) && beside(after, QUOTES))
        || (beside(before, "/") && beside(after, "/"));
    if wildcard {
        return None;
    }
    // So is one star at an end of a name, as in `*.rs` and `src/*`.
    let in_pattern =
        marker == '*' && count == 1 && (beside(after, ".,;:/)]}=") || beside(before, "/.\\"));
    let opens =
        after.is_some_and(|after| !after.is_whitespace()) && !in_name(before) && !in_pattern;
    let closes = before.is_some_and(|before| !before.is_whitespace() && !"([{".contains(before))
        && (count > 1 || !in_name(after));
    Some(Marks {
        marker,
        written: count,
        opens,
        closes,
    })
}

/// Gives the text between two rows of marks that belong together its format, and takes the
/// marks it used out.
fn pair_marks(pieces: &mut [Piece]) {
    let mut open: Vec<(usize, Marks)> = Vec::new();
    for index in 0..pieces.len() {
        let Some(marks) = pieces[index].marks else {
            continue;
        };
        while marks.closes && !pieces[index].text.is_empty() {
            let Some(place) = open.iter().rposition(|(_, other)| pairs(*other, marks)) else {
                break;
            };
            let (start, _) = open[place];
            let left = pieces[start].text.len().min(pieces[index].text.len());
            let used = left.min(2);
            let format = match (marks.marker, used) {
                ('~', _) => Modifier::CROSSED_OUT,
                (_, 2) => Modifier::BOLD,
                _ => Modifier::ITALIC,
            };
            for piece in &mut pieces[start + 1..index] {
                piece.style = piece.style.add_modifier(format);
            }
            for marks in [start, index] {
                let left = pieces[marks].text.len() - used;
                pieces[marks].text.truncate(left);
            }
            // What opened between the two has no partner any more.
            let kept = usize::from(!pieces[start].text.is_empty());
            open.truncate(place + kept);
        }
        if marks.opens && !pieces[index].text.is_empty() {
            open.push((index, marks));
        }
    }
}

/// Whether two rows of marks can belong together: as many of the same, or three that hold both
/// bold and italic.
fn pairs(one: Marks, other: Marks) -> bool {
    one.marker == other.marker
        && (one.written == other.written || one.written == 3 || other.written == 3)
}

/// The link or picture at `at` in `words`: `[words](address)`, with a `!` before it for a picture.
fn link_at<'text>(
    words: &'text str,
    at: usize,
    brackets: &HashMap<usize, usize>,
) -> Option<Link<'text>> {
    let start = at + usize::from(words[at..].starts_with('!'));
    if !words[start..].starts_with('[') {
        return None;
    }
    let words_end = *brackets.get(&start)?;
    let inside = &words[start + 1..words_end];
    if !words[words_end + 1..].starts_with('(') {
        return None;
    }
    let target_end = *brackets.get(&(words_end + 1))?;
    let target = words[words_end + 2..target_end].trim();
    // A title may follow the address, in quotes.
    let address = match target.split_once(' ') {
        Some((address, title)) if title.trim_start().starts_with(['"', '\'']) => address,
        Some(_) => return None,
        None => target,
    };
    let address = address.trim_start_matches('<').trim_end_matches('>');
    if inside.trim().is_empty() || address.is_empty() {
        return None;
    }
    Some(Link {
        words_end,
        end: target_end + 1,
        address: (inside.trim_matches('`') != address).then_some(address),
    })
}

/// Where each `[` and `(` of `words` closes. All are found in one pass, so that a long line of
/// brackets that never close is drawn as fast as any other.
fn brackets(words: &str) -> HashMap<usize, usize> {
    let (mut square, mut round) = (Vec::new(), Vec::new());
    let mut closed = HashMap::new();
    for (index, character) in words.char_indices() {
        let opened = match character {
            '[' => {
                square.push(index);
                None
            }
            '(' => {
                round.push(index);
                None
            }
            ']' => square.pop(),
            ')' => round.pop(),
            _ => None,
        };
        if let Some(opened) = opened {
            closed.insert(opened, index);
        }
    }
    closed
}

/// The web address that `text` starts with between `<` and `>`.
fn bare_address(text: &str) -> Option<&str> {
    let address = text.strip_prefix('<')?;
    if !address.starts_with("https://") && !address.starts_with("http://") {
        return None;
    }
    let (address, _) = address.split_once('>')?;
    (!address.contains(char::is_whitespace)).then_some(address)
}

/// The length of the line break that `text` starts with.
fn line_break(text: &str) -> Option<usize> {
    let tags = ["<br>", "<br/>", "<br />"];
    tags.iter()
        .find(|tag| text.starts_with(**tag))
        .map(|tag| tag.len())
}

/// The inside of the inline code that `text` starts with, and the length of the whole with its
/// backticks. The code opens with a run of backticks and closes at the next run of the same
/// length, so code that holds a backtick can be written between two. One space just inside each
/// end is dropped when both are there.
fn code_span(text: &str) -> Option<(&str, usize)> {
    let run_at = |start: usize| text[start..].len() - text[start..].trim_start_matches('`').len();
    let ticks = run_at(0);
    let mut searched = ticks;
    while let Some(start) = text[searched..].find('`') {
        let start = searched + start;
        let run = run_at(start);
        if run == ticks {
            let inside = &text[ticks..start];
            let inside = inside
                .strip_prefix(' ')
                .and_then(|trimmed| trimmed.strip_suffix(' '))
                .filter(|trimmed| !trimmed.is_empty())
                .unwrap_or(inside);
            return Some((inside, start + run));
        }
        searched = start + run;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    /// The runs of `words`, each with letters for its format: `b` bold, `i` italic, `s` struck
    /// out, `c` code and `q` quiet, as the address of a link is.
    fn shown(words: &str) -> Vec<(String, String)> {
        inline(words, Style::new().fg(DARK.text), &DARK)
            .into_iter()
            .map(|(text, style)| {
                let formats = [
                    ('b', style.add_modifier.contains(Modifier::BOLD)),
                    ('i', style.add_modifier.contains(Modifier::ITALIC)),
                    ('s', style.add_modifier.contains(Modifier::CROSSED_OUT)),
                    ('c', style.fg == Some(DARK.sand)),
                    ('q', style.fg == Some(DARK.quiet)),
                ];
                let letters = formats.iter().filter(|(_, on)| *on);
                (letters.map(|(letter, _)| *letter).collect(), text)
            })
            .collect()
    }

    #[track_caller]
    fn assert_shown(words: &str, expected: &[(&str, &str)]) {
        let shown = shown(words);
        let shown: Vec<(&str, &str)> = shown
            .iter()
            .map(|(formats, text)| (formats.as_str(), text.as_str()))
            .collect();
        assert_eq!(shown, expected, "{words}");
    }

    #[test]
    fn one_mark_is_italic_two_are_bold_and_three_are_both() {
        assert_shown(
            "*Evals* and _more_, **bold**, ***both***",
            &[
                ("i", "Evals"),
                ("", " and "),
                ("i", "more"),
                ("", ", "),
                ("b", "bold"),
                ("", ", "),
                ("bi", "both"),
            ],
        );
    }

    #[test]
    fn italic_words_can_end_before_a_comma_and_after_a_dot() {
        assert_shown(
            "*one*, *etc.* (*two*)",
            &[
                ("i", "one"),
                ("", ", "),
                ("i", "etc."),
                ("", " ("),
                ("i", "two"),
                ("", ")"),
            ],
        );
    }

    #[test]
    fn two_tildes_strike_out_and_one_is_text() {
        assert_shown(
            "~~old~~ ~5 in ~/notes~",
            &[("s", "old"), ("", " ~5 in ~/notes~")],
        );
    }

    #[test]
    fn formats_nest() {
        assert_shown(
            "**run `make` *now***",
            &[("b", "run "), ("bc", "make"), ("b", " "), ("bi", "now")],
        );
        assert_shown(
            "*see **this** too*",
            &[("i", "see "), ("bi", "this"), ("i", " too")],
        );
        assert_shown("\"*a*\"", &[("", "\""), ("i", "a"), ("", "\"")]);
        assert_shown("***a* b", &[("", "**"), ("i", "a"), ("", " b")]);
        assert_shown("***a** b*", &[("bi", "a"), ("i", " b")]);
    }

    #[test]
    fn marks_beside_other_letters_and_after_a_colon_still_format() {
        assert_shown("**Note:**text", &[("b", "Note:"), ("", "text")]);
        assert_shown("这是*重要*的", &[("", "这是"), ("i", "重要"), ("", "的")]);
    }

    #[test]
    fn marks_that_look_like_code_are_shown_as_written() {
        for words in [
            "2*x + 3*y",
            "int *p = a*b",
            "2 * 3 * 4",
            "2**3 and 4**5",
            "*.rs,*.py",
            "src/*.rs, lib/*.rs*",
            "**/*.rs and **/*.py",
            "f(*args, **kwargs)",
            "SELECT *, count(*)",
            "a *= 2*",
            r#"Use "*" for any host and '*' for any port"#,
            "src/**/*.rs and lib/**",
            "__init__.py and snake_case_name",
            "_a_b",
            "naïveté_a_",
            "a **** b",
            "**a*",
            "a ` b ** c",
            "``x` y",
            r"C:\temp and \d+",
            r"C:\$Recycle.Bin and D:\a\_b",
        ] {
            assert_shown(words, &[("", words)]);
        }
    }

    #[test]
    fn a_backslash_makes_a_mark_plain_and_goes() {
        assert_shown(r"\*not italic\* for \$5", &[("", "*not italic* for $5")]);
    }

    #[test]
    fn a_backslash_after_a_path_is_an_escape_again() {
        assert_shown(r"C:\_a snake\_case", &[("", r"C:\_a snake_case")]);
        assert_shown(r"\d\_x", &[("", r"\d_x")]);
    }

    #[test]
    fn a_name_that_starts_with_a_dot_a_slash_or_a_colon_can_be_bold() {
        assert_shown(
            "**.env** **/api/users** **:8080** a/**b**",
            &[
                ("b", ".env"),
                ("", " "),
                ("b", "/api/users"),
                ("", " "),
                ("b", ":8080"),
                ("", " a/"),
                ("b", "b"),
            ],
        );
    }

    #[test]
    fn a_line_break_goes_on_with_the_format_and_is_text_inside_code() {
        assert_shown(
            "**a<br>b**<br/>c<br />`<br>`",
            &[("b", "a\nb"), ("", "\nc\n"), ("c", "<br>")],
        );
    }

    #[test]
    fn marks_inside_code_are_code() {
        assert_shown("`*a*` ``x`y``", &[("c", "*a*"), ("", " "), ("c", "x`y")]);
        assert_shown("`` `z` `` `  `", &[("c", "`z`"), ("", " "), ("c", "  ")]);
    }

    #[test]
    fn a_link_shows_where_it_leads_after_its_words() {
        assert_shown(
            "See [the **docs**](https://example.com/a_(b)) now",
            &[
                ("", "See the "),
                ("b", "docs"),
                ("q", " (https://example.com/a_(b))"),
                ("", " now"),
            ],
        );
        assert_shown(
            "![a chart](chart.png \"Costs\")",
            &[("", "a chart"), ("q", " (chart.png)")],
        );
        assert_shown(
            "**[docs](<x y>)** [`a`](b)",
            &[("b", "[docs](<x y>)"), ("", " "), ("c", "a"), ("q", " (b)")],
        );
    }

    #[test]
    fn a_link_whose_words_are_its_address_shows_it_once() {
        assert_shown(
            "[`src/main.rs`](src/main.rs).",
            &[("c", "src/main.rs"), ("", ".")],
        );
        assert_shown("<https://example.com>.", &[("", "https://example.com.")]);
    }

    #[test]
    fn brackets_that_make_no_link_are_shown_as_written() {
        for words in [
            "handlers[name](event)",
            "[x] done!",
            "if !(admin)(user)",
            "[a] (b)",
            "[a]()",
            "[](b)",
            "[a](b c)",
            "[a](b",
            "[a",
            "Vec<String> and <b>",
            "<https://a b>",
        ] {
            assert_shown(words, &[("", words)]);
        }
    }
}
