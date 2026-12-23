//! Puts the letters of a page together into words and lines.

use crate::page_letters::{Letter, PageLetters};

/// How far apart two letters are when a space, a wide gap or a new line is between them, each as a
/// part of the font's height.
const SPACE: f64 = 0.16;
const WIDE_GAP: f64 = 1.5;
const NEW_LINE: f64 = 0.5;

/// How far back a letter may start and still be on the same line.
const BACK: f64 = 1.0;

/// A word of a page.
pub(crate) struct Word<'a> {
    /// The spaces and new lines before it.
    before: String,
    /// At least one.
    pub(crate) letters: Vec<&'a Letter>,
}

impl<'a> Word<'a> {
    /// Whether it is a dash, a bullet, an accent or the like. Many files have such signs that nobody sees.
    pub(crate) fn is_a_sign(&self) -> bool {
        let mut signs = self.letters.iter().flat_map(|letter| letter.text.chars());
        signs.all(is_plain_sign)
    }

    /// Takes the letters from `index` on away and makes a word of them.
    pub(crate) fn split_off(&mut self, index: usize) -> Word<'a> {
        Word {
            before: String::new(),
            letters: self.letters.split_off(index),
        }
    }
}

/// Whether `character` says nothing by itself. There are more signs than these, and some look like
/// letters, so that a text could be written in them.
fn is_plain_sign(character: char) -> bool {
    character.is_ascii_punctuation()
        || matches!(
            character,
            '\u{a1}'..='\u{a9}' | '\u{ab}'..='\u{b1}' | '\u{b4}' | '\u{b6}'..='\u{b8}'
                | '\u{bb}' | '\u{bf}' | '\u{2c6}'..='\u{2df}' | '\u{300}'..='\u{362}'
                | '\u{2010}'..='\u{2027}' | '\u{2190}'..='\u{22ff}' | '\u{25a0}'..='\u{25ff}'
                | char::REPLACEMENT_CHARACTER
        )
}

/// The words of a page. A PDF gives only the place of each letter, so the gaps between them say
/// where a word and a line end.
pub(crate) fn words(page: &PageLetters) -> Vec<Word<'_>> {
    let mut words: Vec<Word<'_>> = Vec::new();
    // What stands after the last word, once something does.
    let mut between = Some(String::new());
    let mut last = None;
    for letter in &page.letters {
        let gap = last.map_or("", |last| gap(last, letter));
        last = Some(letter);
        if gap == "\n" {
            let between = between.get_or_insert_default();
            between.truncate(between.trim_end_matches(' ').len());
            between.push('\n');
        } else if !gap.is_empty() {
            let between = between.get_or_insert_default();
            // A space that is written there fills a part of the gap.
            let is_begun = between.ends_with(' ');
            between.push_str(gap.strip_prefix(' ').filter(|_| is_begun).unwrap_or(gap));
        }
        if letter.text.trim().is_empty() {
            let between = between.get_or_insert_default();
            // A space that starts a line says nothing of where on the page the line starts.
            if !(between.ends_with('\n') || (words.is_empty() && between.is_empty())) {
                between.push_str(&letter.text);
            }
            continue;
        }
        match (between.take(), words.last_mut()) {
            (None, Some(word)) => word.letters.push(letter),
            (before, _) => words.push(Word {
                before: before.unwrap_or_default(),
                letters: vec![letter],
            }),
        }
    }
    words
}

/// The text that `words` make up. Those said to be unseen are marked, a run of them on one line
/// together, so a part of the text holds whole marks when it holds whole lines.
pub(crate) fn text_of<'a>(words: impl IntoIterator<Item = (Word<'a>, bool)>) -> String {
    let mut text = String::new();
    let mut in_mark = false;
    for (word, is_unseen) in words {
        let mut letters: String = word.letters.iter().map(|it| it.text.as_str()).collect();
        // A sign goes with the word before it.
        let is_unseen = if word.is_a_sign() { in_mark } else { is_unseen };
        if is_unseen {
            // Only the mark's own bracket ends it.
            letters = letters.replace('[', "(").replace(']', ")");
        }
        let goes_on = is_unseen && !word.before.contains('\n');
        if in_mark && !goes_on {
            text.push(']');
        }
        text.push_str(&word.before);
        if is_unseen && !(in_mark && goes_on) {
            text.push_str("[not visible: ");
        }
        text.push_str(&letters);
        in_mark = is_unseen;
    }
    if in_mark {
        text.push(']');
    }
    text
}

/// What stands between `last` and `next`.
fn gap(last: &Letter, next: &Letter) -> &'static str {
    // Of the two, the larger one: a small raised number is on the line of the letter before it.
    let height = next.up.hypot().max(last.up.hypot());
    if height == 0.0 {
        return "";
    }
    let line = next.end - next.start;
    // A letter with no width still has an up, and lines run at a right angle to it.
    let line = if line.hypot() > 0.0 {
        line
    } else {
        next.up.turn_90()
    };
    if line.hypot() == 0.0 {
        // A letter with no size stands in no line.
        return " ";
    }
    let line = line / line.hypot();
    let step = next.start - last.end;
    let along = step.dot(line) / height;
    let across = step.cross(line).abs() / height;
    if across > NEW_LINE || along < -BACK {
        "\n"
    } else if along > WIDE_GAP {
        "  "
    } else if along > SPACE {
        " "
    } else {
        ""
    }
}

#[cfg(test)]
mod tests {
    use hayro::kurbo::{Point, Rect, Vec2};

    use super::*;

    #[test]
    fn letters_that_run_down_the_page_are_on_one_line() {
        let letter = |text: &str, x: f64, y: f64| Letter {
            text: text.to_owned(),
            start: Point::new(x, y),
            end: Point::new(x, y + 12.0),
            up: Vec2::new(0.0, -12.0),
            area: Rect::ZERO,
            lacks_shape: false,
        };
        let mut page = PageLetters::default();
        page.letters = vec![
            letter("日", 300.0, 100.0),
            letter("本", 300.0, 112.0),
            letter("語", 280.0, 100.0),
        ];
        assert_eq!(
            text_of(words(&page).into_iter().map(|word| (word, false))),
            "日本\n語"
        );
    }
}
