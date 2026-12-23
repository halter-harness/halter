//! Draws what a rewind would change in each file, for the pager.

use halter_core::receipt::RestoreAction;
use halter_core::rewind::differences::{FileContents, FileDifference, FileDifferences, HeldFile};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::meter_line::grouped;
use crate::ui::edit_diff::whole_file_diff;
use crate::ui::item_lines::{MARGIN, TEXT_START, plain, wrap};
use crate::ui::layout::View;
use crate::ui::rewind_receipt::restored_words;
use crate::ui::step_lines::diff_lines;
use crate::ui::theme::{Theme, marks};

/// Every line of `differences`, which a rewind to `place` would make, for a window `width`
/// columns wide.
pub(crate) fn difference_lines(
    place: &str,
    differences: &FileDifferences,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
    let quiet = Style::new().fg(theme.quiet);
    let mut lines = said(
        &format!("What a rewind to {place} would change"),
        width,
        bold,
    );
    let signs = format!(
        "Lines marked {} will go away, and lines marked {} will come back.",
        marks::REMOVED,
        marks::ADDED
    );
    lines.extend(said(&signs, width, quiet));
    for file in &differences.files {
        lines.push(Line::default());
        lines.extend(said(&heading(file), width, bold));
        lines.extend(file_lines(file, width, theme));
    }
    if differences.more > 0 {
        let more = format!("and {} more, not shown here", grouped(differences.more));
        lines.push(Line::default());
        lines.extend(said(&more, width, quiet));
    }
    lines
}

/// The file's name and what becomes of it, as the preview has it.
fn heading(file: &FileDifference) -> String {
    let action = match (&file.now, &file.then) {
        (_, None) => RestoreAction::Removed,
        (None, Some(_)) => RestoreAction::BroughtBack,
        (Some(_), Some(_)) => RestoreAction::ContentsPutBack,
    };
    // A line break in a name could pass for a row of Halter's own.
    let path = file.path.replace('\n', "\\n");
    match restored_words(action) {
        Some(words) => format!("{path}   {words}"),
        None => path,
    }
}

fn file_lines(file: &FileDifference, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let quiet = Style::new().fg(theme.quiet);
    let mut lines = Vec::new();
    if let (Some(HeldFile::File { mode: now, .. }), Some(HeldFile::File { mode: then, .. })) =
        (&file.now, &file.then)
        && now != then
    {
        let modes = format!("permissions {:o}, then {:o}", now & 0o7777, then & 0o7777);
        lines.extend(said(&modes, width, quiet));
    }
    match (text_of(file.now.as_ref()), text_of(file.then.as_ref())) {
        (Some(now), Some(then)) if now == then => {
            if now.is_empty() {
                lines.extend(said("an empty file", width, quiet));
            } else if lines.is_empty() {
                let hidden = "only a credential that is hidden here changes";
                lines.extend(said(hidden, width, quiet));
            }
        }
        (Some(now), Some(then)) => {
            lines.extend(diff_lines(
                &whole_file_diff(now, then),
                View::Full,
                width,
                theme,
            ));
        }
        _ => {
            for (when, held) in [("now", &file.now), ("then", &file.then)] {
                let held = held.as_ref().map_or("nothing".to_owned(), about);
                lines.extend(said(&format!("{when}: {held}"), width, quiet));
            }
        }
    }
    lines
}

/// The text to compare, where no file counts as an empty one. None when there is no text.
fn text_of(held: Option<&HeldFile>) -> Option<&str> {
    match held {
        None => Some(""),
        Some(HeldFile::File {
            contents: FileContents::Text(text),
            ..
        }) => Some(text),
        Some(HeldFile::File { .. } | HeldFile::Link { .. }) => None,
    }
}

/// What `held` is, in a few words.
fn about(held: &HeldFile) -> String {
    let contents = match held {
        HeldFile::Link { target } => {
            return target.as_ref().map_or(GONE.to_owned(), |target| {
                format!("a link to {}", target.replace('\n', "\\n"))
            });
        }
        HeldFile::File { contents, .. } => contents,
    };
    let count = |bytes: usize| grouped(bytes as u64);
    match contents {
        FileContents::Text(text) => format!("{} bytes of text", count(text.len())),
        FileContents::NotText { bytes } => format!("{} bytes that are not text", count(*bytes)),
        FileContents::TooLong { bytes } => format!("{} bytes, too long to show", count(*bytes)),
        FileContents::Gone => GONE.to_owned(),
    }
}

const GONE: &str = "the checkpoint store no longer has it";

/// `text` in rows below the start of the conversation's text.
fn said(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    wrap(
        &plain(text),
        width.saturating_sub(TEXT_START + MARGIN).max(1),
    )
    .into_iter()
    .map(|row| {
        Line::from(vec![
            Span::raw(" ".repeat(TEXT_START)),
            Span::styled(row, style),
        ])
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    fn file(mode: u32, contents: FileContents) -> HeldFile {
        HeldFile::File { mode, contents }
    }

    fn text(text: &str) -> HeldFile {
        file(0o100_644, FileContents::Text(text.to_owned()))
    }

    /// The rows for one file, without the lines above it.
    fn shown(
        path: &str,
        now: impl Into<Option<HeldFile>>,
        then: impl Into<Option<HeldFile>>,
    ) -> Vec<String> {
        let (path, now, then) = (path.to_owned(), now.into(), then.into());
        let files = vec![FileDifference { path, now, then }];
        rows(&FileDifferences { files, more: 0 }).split_off(3)
    }

    fn rows(differences: &FileDifferences) -> Vec<String> {
        difference_lines("before prompt 2", differences, 80, &DARK)
            .iter()
            .map(|line| {
                let text: String = line.iter().map(|span| span.content.as_ref()).collect();
                text.trim_end().trim_start_matches([' ', '│']).to_owned()
            })
            .collect()
    }

    #[test]
    fn lines_that_go_and_come_back_are_told_apart_and_numbered() {
        assert_eq!(
            shown(
                "src/a.py",
                text("one\nnew\nthree\n"),
                text("one\ntwo\nthree\n")
            ),
            ["src/a.py", "1   one", "2 − new", "2 + two", "3   three"]
        );
        assert_eq!(
            shown("made", text("new\n"), None),
            ["made   deleted, because it wasn't there then", "1 − new"]
        );
        assert_eq!(
            shown("old", None, text("back\n")),
            [
                "old   brought back, because it was deleted since",
                "1 + back"
            ]
        );
    }

    #[test]
    fn a_change_of_permissions_alone_is_told() {
        let with = |mode| file(mode, FileContents::Text("x\n".to_owned()));
        assert_eq!(
            shown("run.sh", with(0o100_755), with(0o100_644)),
            ["run.sh", "permissions 755, then 644"]
        );
        assert_eq!(shown("empty", text(""), None)[1..], ["an empty file"]);
    }

    #[test]
    fn a_change_that_the_mask_hides_is_told() {
        assert_eq!(
            shown("key", text("[hidden]\n"), text("[hidden]\n")),
            ["key", "only a credential that is hidden here changes"]
        );
    }

    #[test]
    fn what_is_no_text_is_described_on_both_sides() {
        let link = HeldFile::Link {
            target: Some("../a\nb".to_owned()),
        };
        assert_eq!(
            shown("a", text("1234"), link),
            ["a", "now: 4 bytes of text", "then: a link to ../a\\nb"]
        );
        let picture = file(0o644, FileContents::NotText { bytes: 1_200 });
        let long = file(0o644, FileContents::TooLong { bytes: 2_000_000 });
        assert_eq!(
            shown("b", picture, long)[1..],
            [
                "now: 1,200 bytes that are not text",
                "then: 2,000,000 bytes, too long to show"
            ]
        );
        assert_eq!(
            shown("c", None, file(0o644, FileContents::Gone))[1..],
            [
                "now: nothing",
                "then: the checkpoint store no longer has it"
            ]
        );
        assert_eq!(
            shown("d", None, HeldFile::Link { target: None })[2],
            "then: the checkpoint store no longer has it"
        );
    }

    #[test]
    fn a_long_description_leaves_a_margin_on_both_sides() {
        let link = HeldFile::Link {
            target: Some("a".repeat(200)),
        };
        let file = FileDifference {
            path: "a".to_owned(),
            now: Some(link),
            then: None,
        };
        let differences = FileDifferences {
            files: vec![file],
            more: 0,
        };
        let rows = difference_lines("before prompt 2", &differences, 40, &DARK);
        let widest = rows.iter().map(Line::width).max().unwrap();
        assert_eq!(widest, 40 - MARGIN);
    }

    #[test]
    fn files_that_are_not_shown_are_counted_at_the_end() {
        let differences = FileDifferences {
            files: Vec::new(),
            more: 1_200,
        };
        let all = rows(&differences);
        assert_eq!(all[0], "What a rewind to before prompt 2 would change");
        assert_eq!(all.last().unwrap(), "and 1,200 more, not shown here");
    }

    #[test]
    fn neither_a_name_nor_a_text_puts_an_escape_on_the_terminal() {
        let odd = "\u{1b}[31mred\u{7}";
        let all = shown(odd, text(odd), None).join("\n");
        assert!(all.contains("red"));
        assert!(!all.contains(['\u{1b}', '\u{7}']), "{all:?}");
    }
}
