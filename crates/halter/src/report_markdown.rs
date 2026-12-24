//! Writes a session's report as Markdown.

use std::fmt::Write as _;

use halter_core::unseen_characters::with_unseen_written_out;

use crate::report_text::{ReportRow, ReportText};
use crate::text_log::in_one_row;

/// The most characters of a quoted text that stand in the row itself.
const MOST_IN_A_ROW: usize = 100;

/// `report` as a Markdown document.
///
/// What the user, the model and commands wrote stands in it as code, so none of it can add a heading, a
/// link or a picture that a viewer would load.
pub(crate) fn report_markdown(report: &ReportText) -> String {
    let mut out = format!(
        "# Session {}\n\n{}\n",
        escaped(&report.session_id),
        escaped(&report.summary)
    );
    for block in &report.blocks {
        // Writing to a String cannot fail.
        let _ = write!(out, "\n## {}\n\n", block.heading);
        for row in &block.rows {
            out.push_str(&item(row));
        }
    }
    out
}

/// A row as an item of a list.
fn item(row: &ReportRow) -> String {
    let quoted = &row.quoted;
    let is_long = quoted.contains('\n') || quoted.chars().count() > MOST_IN_A_ROW;
    let seq = row.seq.map(|seq| format!("`#{seq}`"));
    let short = (!quoted.is_empty() && !is_long).then(|| code(quoted));
    let words = (!row.words.is_empty()).then(|| escaped(&row.words));
    let parts: Vec<String> = [seq, short, words].into_iter().flatten().collect();
    let mut item = format!("- {}\n", parts.join(" "));
    if is_long {
        let quoted = with_unseen_written_out(quoted);
        let fence = "`".repeat(longest_run_of_backticks(&quoted).max(2) + 1);
        // Writing to a String cannot fail.
        let _ = write!(item, "\n  {fence}text\n");
        for line in quoted.lines() {
            let _ = writeln!(item, "  {line}");
        }
        let _ = write!(item, "  {fence}\n\n");
    }
    item
}

/// `text` as code within a line.
fn code(text: &str) -> String {
    let text = in_one_row(text);
    let fence = "`".repeat(longest_run_of_backticks(&text) + 1);
    // Markdown takes one space off each end, and a backtick there would join the fence.
    let space = if text.starts_with(['`', ' ']) || text.ends_with(['`', ' ']) {
        " "
    } else {
        ""
    };
    format!("{fence}{space}{text}{space}{fence}")
}

fn longest_run_of_backticks(text: &str) -> usize {
    text.split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or_default()
}

/// `text` with a backslash before each character that means something to Markdown.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    for character in in_one_row(text).chars() {
        if matches!(
            character,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '&' | '~' | '|'
        ) {
            out.push('\\');
        }
        out.push(character);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report_text::ReportBlock;

    fn row(quoted: &str, words: &str) -> String {
        item(&ReportRow {
            seq: Some(7),
            quoted: quoted.to_owned(),
            words: words.to_owned(),
            is_only_here: false,
        })
    }

    #[test]
    fn nothing_that_is_quoted_gets_out_of_its_code() {
        assert_eq!(
            row("ls `pwd`", "Exit 1."),
            "- `#7` `` ls `pwd` `` Exit 1.\n"
        );
        assert_eq!(row("a`b", ""), "- `#7` ``a`b``\n");
        assert_eq!(row(" a", ""), "- `#7` `  a `\n");
        assert_eq!(
            row("Read this:\n```\n![x](http://a.example)", "Done."),
            "- `#7` Done.\n\n  ````text\n  Read this:\n  ```\n  ![x](http://a.example)\n  ````\n\n"
        );
        assert_eq!(
            row("# Title\ntext", ""),
            "- `#7`\n\n  ```text\n  # Title\n  text\n  ```\n\n"
        );
    }

    #[test]
    fn a_long_text_gets_lines_of_its_own() {
        assert_eq!(row(&"a".repeat(100), "").lines().count(), 1);
        assert_eq!(row(&"é".repeat(100), "").lines().count(), 1);
        assert_eq!(row(&"a".repeat(101), "").lines().count(), 6);
    }

    #[test]
    fn a_character_nobody_can_see_is_written_out() {
        let long = format!("{}\u{202e}", "a".repeat(101));
        for quoted in ["a\u{202e}b", "a\u{1b}[2J\nb", &long] {
            let row = row(quoted, "x\u{202e}");
            assert!(!row.contains(['\u{202e}', '\u{1b}']), "{row:?}");
        }
    }

    #[test]
    fn a_word_of_halters_own_is_no_markdown() {
        let report = ReportText {
            session_id: "s_1".to_owned(),
            summary: "1m, 2 turns".to_owned(),
            blocks: vec![ReportBlock {
                heading: "Check",
                rows: vec![
                    ReportRow {
                        words: "It *asks* for [CI_TOKEN](x) \\ <b>.".to_owned(),
                        ..ReportRow::default()
                    },
                    ReportRow {
                        quoted: "make".to_owned(),
                        ..ReportRow::default()
                    },
                ],
            }],
        };
        assert_eq!(
            report_markdown(&report),
            "# Session s\\_1\n\n1m, 2 turns\n\n## Check\n\n\
             - It \\*asks\\* for \\[CI\\_TOKEN\\](x) \\\\ \\<b\\>.\n- `make`\n"
        );
    }
}
