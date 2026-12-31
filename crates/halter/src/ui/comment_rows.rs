//! The words of a prompt in rows. One that is made of comments on a page says what each is on.

use halter_core::page_comments::{PageComment, PageComments, page_comments};

use crate::ui::item_lines::{plain, wrap};

/// Who wrote what is in a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Writer {
    /// The user.
    User,
    /// Halter or the page, which stands out less.
    Other,
}

/// The rows of the prompt or message `text` in `width` columns.
pub(crate) fn prompt_rows(text: &str, width: usize) -> Vec<(Writer, String)> {
    let Some(all) = page_comments(text) else {
        return rows(Writer::User, text, width);
    };
    let mut found = rows(Writer::Other, &comments_on(&all), width);
    for PageComment { quote, words } in &all.comments {
        let about = match quote {
            Some(quote) => format!("On “{quote}”"),
            None => "On the whole page".to_owned(),
        };
        found.push((Writer::Other, String::new()));
        found.extend(rows(Writer::Other, &about, width));
        found.extend(rows(Writer::User, words, width));
    }
    found
}

/// The prompt or message `text` in one line: its first one, or how many comments on what it holds.
pub(crate) fn in_one_line(text: &str) -> String {
    if let Some(all) = page_comments(text) {
        return plain(&comments_on(&all));
    }
    let first = plain(text.trim()).lines().next().map(str::to_owned);
    first.unwrap_or_default()
}

fn rows(writer: Writer, text: &str, width: usize) -> Vec<(Writer, String)> {
    let rows = wrap(&plain(text), width).into_iter();
    rows.map(|row| (writer, row)).collect()
}

fn comments_on(all: &PageComments) -> String {
    let count = match all.comments.len() {
        1 => "1 comment".to_owned(),
        count => format!("{count} comments"),
    };
    format!("{count} on {}, version {}", all.title, all.version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent() -> String {
        let on = |quote: Option<&str>, words: &str| PageComment {
            quote: quote.map(str::to_owned),
            words: words.to_owned(),
        };
        let all = PageComments {
            title: "Three agents".to_owned(),
            version: 1,
            comments: vec![
                on(Some("After that the gap grew"), "Say which day."),
                on(None, "Put the table first."),
            ],
        };
        all.cleaned().expect("they can be sent").prompt()
    }

    #[test]
    fn each_comment_stands_under_what_it_is_on() {
        let rows = prompt_rows(&sent(), 20);
        let rows: Vec<(Writer, &str)> = rows.iter().map(|(by, row)| (*by, row.as_str())).collect();
        assert_eq!(
            rows,
            [
                (Writer::Other, "2 comments on Three"),
                (Writer::Other, "agents, version 1"),
                (Writer::Other, ""),
                (Writer::Other, "On “After that the"),
                (Writer::Other, "gap grew”"),
                (Writer::User, "Say which day."),
                (Writer::Other, ""),
                (Writer::Other, "On the whole page"),
                (Writer::User, "Put the table first."),
            ]
        );
    }

    #[test]
    fn a_prompt_has_one_line_that_says_what_it_is() {
        assert_eq!(
            in_one_line(&sent()),
            "2 comments on Three agents, version 1"
        );
        let one = sent().replace("[2] Put the table first.\n\n", "");
        let one = one.replace("[2] is on the whole page\n", "");
        assert_eq!(in_one_line(&one), "1 comment on Three agents, version 1");
        assert_eq!(in_one_line("\n Fix it.\nThen test it."), "Fix it.");
    }

    #[test]
    fn a_typed_prompt_is_all_the_users() {
        let rows = prompt_rows("Fix it.\nThen test it.", 20);
        let row = |words: &str| (Writer::User, words.to_owned());
        assert_eq!(rows, [row("Fix it."), row("Then test it.")]);
    }
}
