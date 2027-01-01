//! Draws what a rewind would change in each file, for the pager.

use halter_core::rewind::differences::{FileContents, FileDifference, FileDifferences, HeldFile};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::meter_line::grouped;
use crate::ui::checkpoint_words::size;
use crate::ui::edit_diff::{EditDiff, whole_file_diff};
use crate::ui::item_lines::{MARGIN, TEXT_START, plain, wrap};
use crate::ui::rewind_receipt::BROUGHT_BACK;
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
    let mut lines = said(&format!("Diff of a rewind to {place}"), width, bold);
    let signs = format!(
        "The rewind removes the lines marked {} and adds the lines marked {}.",
        marks::REMOVED,
        marks::ADDED
    );
    lines.extend(said(&signs, width, quiet));
    for file in &differences.files {
        lines.push(Line::default());
        lines.extend(said(&heading(file), width, bold));
        let sides = (file.now.as_ref(), file.then.as_ref());
        lines.extend(change_rows(sides, &REWIND, width, theme).lines);
    }
    if differences.more > 0 {
        let more = format!("and {} more, not shown here", grouped(differences.more));
        lines.push(Line::default());
        lines.extend(said(&more, width, quiet));
    }
    lines
}

const REWIND: Sides = Sides {
    before: "now",
    after: "after the rewind",
};

/// The file's name and what becomes of it, where it is there on one side only.
fn heading(file: &FileDifference) -> String {
    let path = one_row(&file.path);
    match (&file.now, &file.then) {
        (_, None) => format!("{path}   deleted, because it wasn't there then"),
        (None, Some(_)) => format!("{path}   {BROUGHT_BACK}"),
        (Some(_), Some(_)) => path,
    }
}

/// What a row calls each side of a change, in words that go before a colon.
pub(crate) struct Sides {
    /// The side whose lines are marked as removed.
    pub(crate) before: &'static str,
    /// The side whose lines are marked as added.
    pub(crate) after: &'static str,
}

/// How many lines the files that have text on both sides gained and lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LinesChanged {
    pub(crate) added: usize,
    pub(crate) removed: usize,
    /// How many files that counts.
    pub(crate) files: usize,
}

/// What `files` gained and lost from `then` to `now`, or none when none of them has text on both sides.
pub(crate) fn lines_changed(files: &[FileDifference]) -> Option<LinesChanged> {
    let counted = files.iter().filter_map(|file| {
        let then = text_of(file.then.as_ref())?;
        let now = text_of(file.now.as_ref())?;
        let diff = whole_file_diff(then, now);
        Some(LinesChanged {
            added: diff.added,
            removed: diff.removed,
            files: 1,
        })
    });
    counted.reduce(|all, one| LinesChanged {
        added: all.added + one.added,
        removed: all.removed + one.removed,
        files: all.files + one.files,
    })
}

/// What changed in one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileChange {
    /// What there is to say besides the lines of its text, each in a row of its own.
    pub(crate) notes: Vec<String>,
    /// The change of its text, where both sides are text and differ.
    pub(crate) diff: Option<EditDiff>,
}

/// What changed in a file that goes from `before` to `after`.
pub(crate) fn file_change(
    (before, after): (Option<&HeldFile>, Option<&HeldFile>),
    sides: &Sides,
) -> FileChange {
    let mut change = FileChange::default();
    if let (Some(HeldFile::File { mode: old, .. }), Some(HeldFile::File { mode: new, .. })) =
        (before, after)
        && old != new
    {
        change.notes.push(format!(
            "permissions {:o} {}, {:o} {}",
            old & 0o7777,
            sides.before,
            new & 0o7777,
            sides.after
        ));
    }
    match (text_of(before), text_of(after)) {
        (Some(old), Some(new)) if old == new => {
            if old.is_empty() {
                change.notes.push("an empty file".to_owned());
            } else if change.notes.is_empty() {
                let hidden = "only a credential that is hidden here changes";
                change.notes.push(hidden.to_owned());
            }
        }
        (Some(old), Some(new)) => change.diff = Some(whole_file_diff(old, new)),
        _ => {
            for (when, held) in [(sides.before, before), (sides.after, after)] {
                let held = held.map_or("nothing".to_owned(), about);
                change.notes.push(format!("{when}: {held}"));
            }
        }
    }
    change
}

/// The rows for the change of one file.
pub(crate) struct ChangeRows {
    pub(crate) lines: Vec<Line<'static>>,
    /// How many lines of text were added and removed, where both sides are text.
    pub(crate) counted: Option<(usize, usize)>,
}

/// The rows for a file that changes from `before` to `after`, below its name.
pub(crate) fn change_rows(
    (before, after): (Option<&HeldFile>, Option<&HeldFile>),
    sides: &Sides,
    width: usize,
    theme: &Theme,
) -> ChangeRows {
    let quiet = Style::new().fg(theme.quiet);
    let change = file_change((before, after), sides);
    let notes = change.notes.iter();
    let mut lines: Vec<_> = notes.flat_map(|note| said(note, width, quiet)).collect();
    let diff = change.diff.as_ref();
    lines.extend(diff.map_or_else(Vec::new, |diff| diff_lines(diff, width, theme)));
    ChangeRows {
        lines,
        counted: diff.map(|diff| (diff.added, diff.removed)),
    }
}

/// `path` with no line break in it, which could pass for a row of Halter's own.
pub(crate) fn one_row(path: &str) -> String {
    path.replace('\n', "\\n")
}

/// The text to compare, where no file counts as an empty one. None when there is no text.
pub(crate) fn text_of(held: Option<&HeldFile>) -> Option<&str> {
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
                format!("a link to {}", one_row(target))
            });
        }
        HeldFile::File { contents, .. } => contents,
    };
    let size = |bytes: usize| size(bytes as u64);
    match contents {
        FileContents::Text(text) => format!("{} of text", size(text.len())),
        FileContents::NotText { bytes } => format!("{} that isn't text", size(*bytes)),
        FileContents::TooLong { bytes } => format!("{}, too long to show", size(*bytes)),
        FileContents::Gone => GONE.to_owned(),
    }
}

const GONE: &str = "the checkpoint store no longer has it";

/// `text` in rows below the start of the conversation's text.
pub(crate) fn said(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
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
            ["old   recreated, because it was deleted since", "1 + back"]
        );
    }

    #[test]
    fn the_lines_are_counted_with_how_many_files_have_text() {
        let changed = |now: Option<HeldFile>, then: Option<HeldFile>| FileDifference {
            path: "made-up".to_owned(),
            now,
            then,
        };
        let link = || {
            Some(HeldFile::Link {
                target: Some("elsewhere".to_owned()),
            })
        };
        let files = [
            changed(Some(text("one\nnew\n")), Some(text("one\ntwo\nthree\n"))),
            changed(link(), None),
            changed(Some(text("made\n")), None),
            changed(None, Some(text("gone\n"))),
        ];
        let counted = LinesChanged {
            added: 2,
            removed: 3,
            files: 3,
        };
        assert_eq!(lines_changed(&files), Some(counted));
        assert_eq!(lines_changed(&files[1..2]), None);
    }

    #[test]
    fn a_change_of_permissions_alone_is_told() {
        let with = |mode| file(mode, FileContents::Text("x\n".to_owned()));
        assert_eq!(
            shown("run.sh", with(0o100_755), with(0o100_644)),
            ["run.sh", "permissions 755 now, 644 after the rewind"]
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
            [
                "a",
                "now: 4 bytes of text",
                "after the rewind: a link to ../a\\nb"
            ]
        );
        let picture = file(0o644, FileContents::NotText { bytes: 1_200 });
        let long = file(0o644, FileContents::TooLong { bytes: 2_000_000 });
        assert_eq!(
            shown("b", picture, long)[1..],
            [
                "now: 1.1 KB that isn't text",
                "after the rewind: 1.9 MB, too long to show"
            ]
        );
        assert_eq!(
            shown("c", None, file(0o644, FileContents::Gone))[1..],
            [
                "now: nothing",
                "after the rewind: the checkpoint store no longer has it"
            ]
        );
        assert_eq!(
            shown("d", None, HeldFile::Link { target: None })[2],
            "after the rewind: the checkpoint store no longer has it"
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
        assert_eq!(all[0], "Diff of a rewind to before prompt 2");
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
