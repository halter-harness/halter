//! Reads the list of what the work must do from the inspector's first reply.

use crate::inspection::TaskPoint;

/// What the line starts with that holds the user's words.
const WORDS: &str = "words:";

/// The points in `reply`: each is a line that says what the work must do and below it the line with
/// the words it comes from. Whatever is in no such pair is passed over, so a reply in another form
/// gives fewer points and no failure.
pub(crate) fn points_in(reply: &str) -> Vec<TaskPoint> {
    let mut points = Vec::new();
    let mut point = None;
    for line in reply.lines() {
        let line = without_marks(line);
        match words_of(line) {
            Some(words) => points.extend(point.take().map(|point| TaskPoint {
                point,
                words: words.to_owned(),
            })),
            None if line.is_empty() => {}
            None => point = Some(line.to_owned()),
        }
    }
    points
}

/// `line` without the bullet or the number in front of it.
fn without_marks(line: &str) -> &str {
    let line = line.trim();
    let after_number = line.trim_start_matches(|character: char| character.is_ascii_digit());
    let line = match after_number.strip_prefix(['.', ')']) {
        Some(rest) if after_number.len() < line.len() => rest,
        Some(_) | None => line,
    };
    let bullet = ["- ", "* ", "• "]
        .iter()
        .find_map(|mark| line.strip_prefix(mark));
    bullet.unwrap_or(line).trim()
}

/// The words on a line that holds them, without the quotation marks around them.
fn words_of(line: &str) -> Option<&str> {
    let start = line.get(..WORDS.len())?;
    if !start.eq_ignore_ascii_case(WORDS) {
        return None;
    }
    let words = line[WORDS.len()..].trim();
    let inner = words
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'));
    Some(inner.unwrap_or(words))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(point: &str, words: &str) -> TaskPoint {
        TaskPoint {
            point: point.to_owned(),
            words: words.to_owned(),
        }
    }

    #[test]
    fn each_point_is_a_line_with_the_users_words_below_it() {
        let reply = "Here is my list.\n\n\
            - GET /list returns the snapshots\n  words: list(GET, returns {snapshots})\n\n\
            2. The exit code is 3\n\n   Words: \"exits with 3\"\n\
            * 404 for an unknown id\n* words: a 404\n\
            .gitignore names build\nwords: ignore the build\n\
            words: words with no point\n\
            - a point with no words\n";
        let expected = [
            point(
                "GET /list returns the snapshots",
                "list(GET, returns {snapshots})",
            ),
            point("The exit code is 3", "exits with 3"),
            point("404 for an unknown id", "a 404"),
            point(".gitignore names build", "ignore the build"),
        ];
        assert_eq!(points_in(reply), expected);
    }

    #[test]
    fn a_reply_in_another_form_has_no_points() {
        assert_eq!(points_in(""), []);
        assert_eq!(points_in("Everything looks fine.\n§§§§§§"), []);
    }
}
