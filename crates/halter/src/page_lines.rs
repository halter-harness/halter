//! The lines of a page that shows the user an extension to approve, as text of a given width.
//!
//! Names, descriptions and scripts can be somebody else's words, so all of it is escaped here.

use halter_core::unseen_characters::with_unseen_written_out;

use crate::ui::item_lines::wrap;

/// The columns of a label with the empty ones after it.
pub(crate) const LABEL: usize = 14;

/// The empty columns between two columns of a table.
pub(crate) const GAP: &str = "   ";

/// How many entries a list on a page has room for.
pub(crate) const MOST_LISTED: usize = 40;

/// The lines of a page, in the order they are added.
pub(crate) struct Lines {
    width: usize,
    lines: Vec<String>,
}

impl Lines {
    /// A page of `width` columns with nothing on it.
    pub(crate) fn new(width: usize) -> Lines {
        Lines {
            width,
            lines: Vec::new(),
        }
    }

    /// Adds `words`, wrapped, with an empty line after them.
    pub(crate) fn paragraph(&mut self, words: &str) {
        self.wrapped(words);
        self.end_group();
    }

    /// Adds `words`, wrapped.
    pub(crate) fn wrapped(&mut self, words: &str) {
        let wrapped = wrap(&safe(words), self.width);
        self.lines
            .extend(wrapped.iter().map(|line| line.trim_end().to_owned()));
    }

    /// Adds a line of somebody else's text to the right of `mark`. Each row that it wraps to has the mark
    /// too, so that no part of it can pass for a line with another mark or for Halter's own words.
    pub(crate) fn beside(&mut self, mark: &str, line: &str) {
        let mark = if mark.is_empty() {
            "  ".to_owned()
        } else {
            format!("  {mark} ")
        };
        let room = self.width.saturating_sub(mark.len()).max(1);
        for row in wrap(&safe(line), room) {
            self.lines
                .push(format!("{mark}{row}").trim_end().to_owned());
        }
    }

    /// Adds the first of `entries`, each on a line of its own, with an empty line after them.
    pub(crate) fn list(&mut self, entries: &[String]) {
        let room = self.width.saturating_sub(2).max(1);
        for entry in entries.iter().take(MOST_LISTED) {
            let wrapped = wrap(&safe(entry), room);
            let marks = std::iter::once("- ").chain(std::iter::repeat("  "));
            let marked = marks
                .zip(&wrapped)
                .map(|(mark, line)| format!("{mark}{line}"));
            self.lines.extend(marked);
        }
        if entries.len() > MOST_LISTED {
            let more = entries.len() - MOST_LISTED;
            self.lines.push(format!("  and {more} more"));
        }
        self.end_group();
    }

    /// Adds each label with its value beside it, and an empty line after them.
    pub(crate) fn fields(&mut self, fields: &[(&'static str, String)]) {
        let room = self.width.saturating_sub(LABEL).max(1);
        for (label, value) in fields {
            let wrapped = wrap(&safe(value), room);
            let labels = std::iter::once(*label).chain(std::iter::repeat(""));
            let labelled = labels
                .zip(&wrapped)
                .map(|(label, line)| format!("{label:<LABEL$}{line}").trim_end().to_owned());
            self.lines.extend(labelled);
        }
        self.end_group();
    }

    /// Adds `row` as it is, for what has to stay on one line. Its maker escapes it.
    pub(crate) fn row(&mut self, row: &str) {
        self.lines.push(row.trim_end().to_owned());
    }

    /// The columns that are left beside the first `taken` ones, one at least.
    pub(crate) fn room_beside(&self, taken: usize) -> usize {
        self.width.saturating_sub(taken).max(1)
    }

    /// Adds an empty line.
    pub(crate) fn end_group(&mut self) {
        self.lines.push(String::new());
    }

    /// The page.
    pub(crate) fn text(self) -> String {
        self.lines.join("\n") + "\n"
    }
}

/// The foot of a page: each key on a row with what it does, and the start of the line that takes
/// the answer.
pub(crate) fn keys(keys: &[(&str, &str)], width: usize) -> String {
    let mut foot = Lines::new(width);
    for (key, does) in keys {
        let wrapped = wrap(does, width.saturating_sub(key.len() + GAP.len()).max(1));
        let starts = std::iter::once(*key).chain(std::iter::repeat(" "));
        let rows = starts.zip(&wrapped);
        foot.lines
            .extend(rows.map(|(start, line)| format!("{start}{GAP}{line}")));
    }
    foot.end_group();
    foot.text() + "Your answer: "
}

/// `words`, wrapped, with an empty line after them.
pub(crate) fn paragraph(words: &str, width: usize) -> String {
    let mut lines = Lines::new(width);
    lines.paragraph(words);
    lines.text()
}

/// `title`, and a group for each of `groups`: its name and a few facts about it.
pub(crate) fn groups_text(
    title: &str,
    groups: &[(String, Vec<(&'static str, String)>)],
    width: usize,
) -> String {
    let mut page = Lines::new(width);
    page.paragraph(title);
    for (index, (name, fields)) in groups.iter().enumerate() {
        if index > 0 {
            page.end_group();
        }
        page.paragraph(name);
        page.fields(fields);
    }
    page.text()
}

/// `names` with commas between them, and how many more there are past the first few.
pub(crate) fn listed(names: &[String]) -> String {
    let first: Vec<&str> = names.iter().take(MOST_LISTED).map(String::as_str).collect();
    match names.len() - first.len() {
        0 => first.join(", "),
        more => format!("{} and {more} more", first.join(", ")),
    }
}

/// A word of a command as a shell would take it.
pub(crate) fn quoted(word: &str) -> String {
    let is_plain = |c: char| c.is_alphanumeric() || "/._-=:,@%+~".contains(c);
    if !word.is_empty() && word.chars().all(is_plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// How large something is, such as `18.4 MB`.
#[expect(
    clippy::cast_precision_loss,
    reason = "a size of more than 2^52 bytes is never shown"
)]
pub(crate) fn size_words(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{:.1} KB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

/// `text` with all that could move the cursor taken out but its line breaks. A tab is four spaces,
/// since a terminal gives it more columns than a line is counted to have, and the rest of the line
/// would then start at the left edge, where Halter's own words are.
pub(crate) fn safe(text: &str) -> String {
    with_unseen_written_out(text).replace('\t', "    ")
}

/// Each of `entries` on a line of its own.
pub(crate) fn or_none(entries: &[String]) -> String {
    match entries {
        [] => "none".to_owned(),
        entries => entries.join("\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_empty_rows_stand_between_one_group_and_the_next() {
        let server = |name: &str| (name.to_owned(), vec![("State", "off".to_owned())]);
        let page = groups_text("The servers", &[server("one"), server("two")], 80);
        let expected = "The servers\n\none\n\nState         off\n\n\ntwo\n\nState         off\n";
        assert_eq!(page.trim_end(), expected.trim_end());
    }

    #[test]
    fn keys_wrap_beside_themselves() {
        let foot = |width| keys(&[("y", "run it")], width);
        assert!(foot(10).starts_with("y   run it\n"));
        assert!(foot(9).starts_with("y   run\n    it\n"));
        assert_eq!(
            keys(&[("y", "start it now"), ("n", "leave it")], 13),
            "y   start it\n    now\nn   leave it\n\nYour answer: "
        );
    }

    #[test]
    fn sizes_are_short_and_a_word_with_a_space_is_quoted() {
        let sizes = [999, 1_000, 999_949, 1_000_000, 2_500_000_000].map(size_words);
        assert_eq!(
            sizes,
            ["999 bytes", "1.0 KB", "999.9 KB", "1.0 MB", "2.5 GB"]
        );
        let words = ["/opt/serve", "--port=1", "a b", "it's", ""].map(quoted);
        assert_eq!(
            words,
            ["/opt/serve", "--port=1", "'a b'", r"'it'\''s'", "''"]
        );
    }
}
