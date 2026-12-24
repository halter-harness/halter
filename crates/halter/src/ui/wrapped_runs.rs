//! Breaks text of several styles into rows, at spaces where it can.

use ratatui::style::Style;
use ratatui::text::Span;

use crate::ui::item_lines::most_columns;

/// One row, as styled pieces.
pub(crate) type Row = Vec<Span<'static>>;

/// Words of one style. A line break in them starts a row.
pub(crate) type Run = (String, Style);

/// A word, which may change style part way, as `**bold**,` does.
struct Word<'runs> {
    // Whether a line break comes before it.
    starts_a_row: bool,
    // The style of the space before it, or none for the first word.
    gap: Option<Style>,
    parts: Vec<(&'runs str, Style)>,
}

impl Word<'_> {
    fn columns(&self) -> usize {
        self.parts.iter().map(|(text, _)| most_columns(text)).sum()
    }
}

/// The words of `runs`. Two spaces in a row have an empty word between them.
fn words(runs: &[Run]) -> Vec<Word<'_>> {
    let mut words = vec![Word {
        starts_a_row: false,
        gap: None,
        parts: Vec::new(),
    }];
    for (text, style) in runs {
        for part in text.split_inclusive([' ', '\n']) {
            let word = part.trim_end_matches([' ', '\n']);
            if !word.is_empty() {
                let last = words.last_mut().expect("words always holds one word");
                last.parts.push((word, *style));
            }
            if part.len() > word.len() {
                words.push(Word {
                    starts_a_row: part.ends_with('\n'),
                    gap: Some(*style),
                    parts: Vec::new(),
                });
            }
        }
    }
    words
}

/// The columns that `runs` take when only their line breaks start a row.
pub(crate) fn natural_width(runs: &[Run]) -> usize {
    let rows = wrapped(runs, usize::MAX, "", "");
    let columns = |row: &Row| row.iter().map(|span| most_columns(&span.content)).sum();
    rows.iter().map(columns).max().unwrap_or(0)
}

/// The columns that the widest word of `runs` takes.
pub(crate) fn widest_word(runs: &[Run]) -> usize {
    words(runs).iter().map(Word::columns).max().unwrap_or(0)
}

/// `runs` broken into rows no wider than `width` columns. The first row starts with `first` and
/// the rest with `hanging`. Only a word wider than a row is broken itself, after a hyphen where it can.
pub(crate) fn wrapped(runs: &[Run], width: usize, first: &str, hanging: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut row: Row = vec![Span::raw(first.to_owned())];
    let mut used = most_columns(first);
    // Whether the row holds nothing but its start.
    let mut at_start = true;
    for word in words(runs) {
        let columns = word.columns();
        if word.starts_a_row || (!at_start && used + 1 + columns > width) {
            rows.push(std::mem::replace(
                &mut row,
                vec![Span::raw(hanging.to_owned())],
            ));
            used = most_columns(hanging);
            at_start = true;
        } else if let Some(style) = word.gap.filter(|_| !at_start) {
            row.push(Span::styled(" ", style));
            used += 1;
        }
        for (text, style) in word.parts {
            let mut fits = String::new();
            for character in text.chars() {
                let wide = most_columns(character.encode_utf8(&mut [0; 4]));
                if !at_start && used + wide > width {
                    let hyphen = fits.rfind('-').map_or(fits.len(), |hyphen| hyphen + 1);
                    let mut rest = fits.split_off(hyphen);
                    if most_columns(hanging) + most_columns(&rest) + wide > width {
                        fits.push_str(&std::mem::take(&mut rest));
                    }
                    row.push(Span::styled(std::mem::replace(&mut fits, rest), style));
                    rows.push(std::mem::replace(
                        &mut row,
                        vec![Span::raw(hanging.to_owned())],
                    ));
                    used = most_columns(hanging) + most_columns(&fits);
                }
                fits.push(character);
                used += wide;
                at_start = false;
            }
            row.push(Span::styled(fits, style));
        }
    }
    rows.push(row);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(words: &str, width: usize) -> Vec<String> {
        let rows = wrapped(&[(words.to_owned(), Style::new())], width, "", "  ");
        let text = |row: &Row| row.iter().map(|span| span.content.as_ref()).collect();
        rows.iter().map(text).collect()
    }

    #[test]
    fn the_spaces_between_words_count_towards_the_width() {
        assert_eq!(rows("aa bb cc", 8), ["aa bb cc"]);
        assert_eq!(rows("aa bb cc", 7), ["aa bb", "  cc"]);
    }

    #[test]
    fn a_word_breaks_after_its_hyphen_only_where_the_rest_fits_beside_the_hanging_start() {
        assert_eq!(rows("ab-cdefg", 7), ["ab-", "  cdefg"]);
        assert_eq!(rows("a-bcdefg", 7), ["a-bcdef", "  g"]);
    }
}
