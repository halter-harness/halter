//! Shortens text for a place that has little room, and says so where something is gone.

/// What stands where the middle of a line is gone.
const MARK: &str = " … ";

/// `text` on one line of at most `most` characters. Every run of spaces, line breaks and control
/// characters becomes one space. A text that is too long keeps both its ends, with `…` between.
pub(crate) fn one_line(text: &str, most: usize) -> String {
    let line = text
        .split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    match ends(&line, most.saturating_sub(MARK.chars().count())) {
        Some((start, end)) if line.chars().count() > most => {
            format!("{}{MARK}{}", start.trim_end(), end.trim_start())
        }
        _ => line,
    }
}

/// `text` with at most `most` of its characters, from both its ends. Where something is gone, a line
/// of its own says how much, and `rest_is_in` says where to find it.
pub(crate) fn both_ends(text: &str, most: usize, rest_is_in: &str) -> String {
    let Some((start, end)) = ends(text, most) else {
        return text.to_owned();
    };
    let gone = text.chars().count() - start.chars().count() - end.chars().count();
    format!("{start}\n[{gone} characters left out{rest_is_in}]\n{end}")
}

/// The first and the last characters of `text`, `most` in all, or none when it has no more.
fn ends(text: &str, most: usize) -> Option<(&str, &str)> {
    let count = text.chars().count();
    if count <= most {
        return None;
    }
    let at = |character: usize| {
        text.char_indices()
            .nth(character)
            .map_or(text.len(), |(byte, _)| byte)
    };
    let end = most / 2;
    Some((&text[..at(most - end)], &text[at(count - end)..]))
}

/// The last `lines` lines of `text` that hold something, each on one line, with at most `most`
/// characters in all. The newest one has room first.
pub(crate) fn last_lines(text: &str, lines: usize, most: usize) -> Vec<String> {
    let mut left = most;
    let mut last: Vec<String> = text
        .lines()
        .rev()
        .filter(|line| !line.trim().is_empty())
        .take(lines)
        .map_while(|line| {
            // Less room than this holds no letter beside the mark.
            if left <= MARK.chars().count() {
                return None;
            }
            let line = one_line(line, left);
            left -= line.chars().count();
            Some(line)
        })
        .collect();
    last.reverse();
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_of_many_lines_becomes_one_and_keeps_both_ends() {
        assert_eq!(
            one_line("cat <<'E'\n\tone\u{1b}two\nE\n", 40),
            "cat <<'E' one two E"
        );
        assert_eq!(one_line("abcdefghij", 10), "abcdefghij");
        assert_eq!(one_line("abcdefghijk", 10), "abcd … ijk");
        assert_eq!(one_line("äöüäöüäöüäö", 10), "äöüä … üäö");
    }

    #[test]
    fn a_long_text_says_how_much_of_its_middle_is_gone() {
        assert_eq!(both_ends("0123456789", 10, ""), "0123456789");
        assert_eq!(
            both_ends("0123456789a", 5, ", and are in a.txt"),
            "012\n[6 characters left out, and are in a.txt]\n9a"
        );
    }

    #[test]
    fn the_last_lines_that_hold_something_share_the_room_from_the_end() {
        assert_eq!(
            last_lines("one\ntwo\n\nthree\n \n", 2, 100),
            ["two", "three"]
        );
        assert_eq!(
            last_lines("one\nabcdefghijkl\nthree\n", 3, 13),
            ["abc … kl", "three"]
        );
        assert_eq!(last_lines("one\ntwo\nthree\n", 3, 9), ["two", "three"]);
        assert_eq!(last_lines("\n\n", 3, 8), Vec::<String>::new());
    }
}
