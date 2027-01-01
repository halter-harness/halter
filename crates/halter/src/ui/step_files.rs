//! The files that one command changed: what its row says of them, and their diffs when it is open.

use std::collections::BTreeMap;

use halter_core::rewind::differences::FileDifference;
use halter_core::rewind::part_changes::{ChangedFile, PartDifferences};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::receipt_text::counted;
use crate::ui::edit_diff::EditDiff;
use crate::ui::file_differences::{FileChange, Sides, file_change, one_row, text_of};
use crate::ui::item_lines::{plain, rail_row};
use crate::ui::part_title::{at_least, line_counts};
use crate::ui::step_lines::{detail_lines, diff_lines};
use crate::ui::theme::{Theme, marks};

/// The most rows of diffs that are kept of one command, since each open session keeps them all. The
/// page of all changes shows the rest.
const MOST_ROWS: usize = 1_000;

/// The most bytes of text in those rows, since one row can be as long as a whole file.
const MOST_BYTES: usize = 256 * 1024;

/// What a command changed in the files of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepFiles {
    /// The files, sorted by path. There is at least one.
    files: Vec<StepFile>,
    /// How many more there are.
    more: u64,
    /// Whether there can be others, or other lines, that nobody counted.
    may_be_more: bool,
}

/// A file that a command changed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StepFile {
    path: String,
    /// The lines added and removed, or none when nobody can tell.
    lines: Option<(usize, usize)>,
    change: FileChange,
    /// How many rows of its diff are left out.
    left_out: usize,
}

/// What can still be kept of the diffs of one command.
struct Room {
    rows: usize,
    bytes: usize,
}

/// What a note calls each side of a change.
const COMMAND: Sides = Sides {
    before: "before the command",
    after: "after it",
};

impl StepFiles {
    /// What a command changed that `read` tells of, or none when that is no file.
    pub(crate) fn of(read: PartDifferences) -> Option<StepFiles> {
        let held = read.held.into_iter();
        let held: BTreeMap<_, _> = held.map(|file| (file.path.clone(), file)).collect();
        let mut room = Room {
            rows: MOST_ROWS,
            bytes: MOST_BYTES,
        };
        let files = read.changes.files.into_iter().map(|file| {
            let change = held.get(&file.path);
            StepFile::new(file, change, &mut room)
        });
        let files: Vec<_> = files.collect();
        (!files.is_empty()).then_some(StepFiles {
            files,
            more: read.changes.more,
            may_be_more: read.changes.may_be_more,
        })
    }

    /// What the row of the command can say of them, from the most words to the fewest: the name of the
    /// only file or how many there are, and the lines that changed.
    pub(crate) fn words(&self, theme: &Theme) -> Vec<Vec<Span<'static>>> {
        let sum = self.files.iter().filter_map(|file| file.lines);
        let sum = sum.reduce(|sum, lines| (sum.0 + lines.0, sum.1 + lines.1));
        let counts = sum.map(|(added, removed)| {
            let is_part_of_it = self.may_be_more || self.more > 0;
            let least = is_part_of_it.then(|| at_least(theme));
            let counts = line_counts(added, removed, theme);
            least.into_iter().chain(counts).collect::<Vec<_>>()
        });
        let names = match self.files.as_slice() {
            [only] if self.more == 0 => {
                let path = plain(&one_row(&only.path));
                let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
                vec![path, name]
            }
            files => vec![counted(files.len() as u64 + self.more, "file")],
        };
        let with_names = names.into_iter().map(|name| {
            let words = format!("changed {name}");
            let mut spans = vec![Span::styled(words, Style::new().fg(theme.quiet))];
            if let Some(counts) = &counts {
                spans.push(Span::raw(" "));
                spans.extend(counts.iter().cloned());
            }
            spans
        });
        with_names.chain(counts.clone()).collect()
    }

    /// Each file with its diff, for the open command.
    pub(crate) fn lines(&self, width: usize, theme: &Theme) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let quiet = |text: &str| detail_lines(text, theme.quiet, width, theme);
        for file in &self.files {
            if !lines.is_empty() {
                lines.push(rail_row(theme));
            }
            let path = one_row(&file.path);
            lines.extend(detail_lines(&path, theme.text, width, theme));
            lines.extend(file.change.notes.iter().flat_map(|note| quiet(note)));
            let diff = file.change.diff.as_ref();
            lines.extend(diff.map_or_else(Vec::new, |diff| diff_lines(diff, width, theme)));
            if file.left_out > 0 {
                let rows = counted(file.left_out as u64, "more line");
                lines.extend(quiet(&format!("{} {rows}", marks::GAP)));
            }
        }
        if self.more > 0 {
            let more = counted(self.more, "more file");
            lines.push(rail_row(theme));
            lines.extend(quiet(&format!("and {more}, not shown here")));
        }
        lines
    }
}

impl StepFile {
    /// What is kept of `file`, which `held` this, with as much of its diff as there is `room` for. That
    /// is taken from the room.
    fn new(file: ChangedFile, held: Option<&FileDifference>, room: &mut Room) -> StepFile {
        let lines = file.lines.map(|lines| (lines.added, lines.removed));
        let only = |note: &str| FileChange {
            notes: vec![note.to_owned()],
            diff: None,
        };
        if let Some((added, removed)) = lines
            && added + removed > 0
            && (room.rows == 0 || room.bytes == 0)
        {
            // Nothing of the diff would be kept, and working it out can take a while.
            return StepFile {
                path: file.path,
                lines,
                change: FileChange::default(),
                left_out: added + removed,
            };
        }
        let mut change = match held.map(|held| (held.then.as_ref(), held.now.as_ref())) {
            None => only("no snapshot holds what changed in it"),
            Some((then, now))
                if lines.is_none() && text_of(then).is_some() && text_of(now).is_some() =>
            {
                only("too many changed lines to compare")
            }
            Some(sides) => file_change(sides, &COMMAND),
        };
        let left_out = change.diff.as_mut().map_or(0, |diff| cut_to(diff, room));
        StepFile {
            path: file.path,
            lines,
            change,
            left_out,
        }
    }
}

/// Cuts the rows of `diff` to the `room` there is, takes them from it, and returns how many went.
fn cut_to(diff: &mut EditDiff, room: &mut Room) -> usize {
    let mut kept = 0;
    for row in diff.rows.iter().take(room.rows) {
        let Some(left) = room.bytes.checked_sub(row.text.len()) else {
            break;
        };
        room.bytes = left;
        kept += 1;
    }
    room.rows -= kept;
    let left_out = diff.rows.len() - kept;
    diff.rows.truncate(kept);
    diff.rows.shrink_to_fit();
    left_out
}

#[cfg(test)]
mod tests {
    use halter_core::rewind::differences::{FileContents, HeldFile};
    use halter_core::rewind::part_changes::{ChangedLines, PartChanges};

    use super::*;
    use crate::ui::sample::changed_files;
    use crate::ui::theme::DARK;

    fn words(files: &StepFiles) -> Vec<String> {
        let says = files.words(&DARK);
        says.into_iter()
            .map(|spans| Line::from(spans).to_string())
            .collect()
    }

    /// The rows of an open command below its output, without the rail.
    fn rows(files: &StepFiles) -> Vec<String> {
        let lines = files.lines(80, &DARK);
        let row = |line: Line<'_>| line.to_string().trim_matches([' ', '│']).to_owned();
        lines.into_iter().map(row).collect()
    }

    fn text(text: &str) -> HeldFile {
        HeldFile::File {
            mode: 0o644,
            contents: FileContents::Text(text.to_owned()),
        }
    }

    fn named(path: &str, lines: Option<(usize, usize)>) -> ChangedFile {
        ChangedFile {
            path: path.to_owned(),
            lines: lines.map(|(added, removed)| ChangedLines { added, removed }),
        }
    }

    #[test]
    fn one_file_is_named_and_more_are_counted() {
        let one = changed_files(&[("src/dates.py", Some("a\nb\n"), Some("a\nc\nd\n"))]);
        assert_eq!(
            words(&one),
            [
                "changed src/dates.py +2 −1",
                "changed dates.py +2 −1",
                "+2 −1"
            ]
        );
        let two = [
            ("made.py", None, Some("a\nb\n")),
            ("old.py", Some("c\n"), None),
        ];
        assert_eq!(
            words(&changed_files(&two)),
            ["changed 2 files +2 −1", "+2 −1"]
        );
    }

    #[test]
    fn files_that_nobody_counted_are_named_without_a_count() {
        let changes = |files, more| PartDifferences {
            changes: PartChanges {
                files,
                more,
                may_be_more: false,
            },
            held: Vec::new(),
        };
        let picture = StepFiles::of(changes(vec![named("logo.png", None)], 0)).unwrap();
        assert_eq!(words(&picture), ["changed logo.png", "changed logo.png"]);
        assert_eq!(
            rows(&picture),
            ["logo.png", "no snapshot holds what changed in it"]
        );
        let many = StepFiles::of(changes(vec![named("a.txt", Some((1, 0)))], 1_200)).unwrap();
        assert_eq!(
            words(&many),
            ["changed 1201 files at least +1 −0", "at least +1 −0"]
        );
        assert_eq!(
            rows(&many)[2..],
            ["", "and 1200 more files, not shown here"]
        );
        assert_eq!(StepFiles::of(changes(Vec::new(), 0)), None);

        let mut with_others = changes(vec![named("a.txt", Some((1, 0)))], 0);
        with_others.changes.may_be_more = true;
        let with_others = StepFiles::of(with_others).unwrap();
        assert_eq!(words(&with_others)[0], "changed a.txt at least +1 −0");
    }

    #[test]
    fn an_open_command_shows_the_diff_of_each_file_under_its_path() {
        let files = changed_files(&[
            ("src/dates.py", Some("a\nb\n"), Some("a\nc\n")),
            ("src/new.py", None, Some("d\n")),
        ]);
        assert_eq!(
            rows(&files),
            [
                "src/dates.py",
                "1   a",
                "2 − b",
                "2 + c",
                "",
                "src/new.py",
                "1 + d"
            ]
        );
    }

    #[test]
    fn a_file_with_too_many_changed_lines_is_not_compared_again() {
        let read = PartDifferences {
            changes: PartChanges {
                files: vec![named("data.csv", None)],
                more: 0,
                may_be_more: false,
            },
            held: vec![FileDifference {
                path: "data.csv".to_owned(),
                now: Some(text("a\n")),
                then: Some(text("b\n")),
            }],
        };
        assert_eq!(
            rows(&StepFiles::of(read).unwrap()),
            ["data.csv", "too many changed lines to compare"]
        );
    }

    #[test]
    fn what_is_no_text_is_told_on_both_sides() {
        let read = PartDifferences {
            changes: PartChanges {
                files: vec![named("logo", None)],
                more: 0,
                may_be_more: false,
            },
            held: vec![FileDifference {
                path: "logo".to_owned(),
                now: Some(HeldFile::File {
                    mode: 0o644,
                    contents: FileContents::NotText { bytes: 12 },
                }),
                then: Some(text("b\n")),
            }],
        };
        assert_eq!(
            rows(&StepFiles::of(read).unwrap()),
            [
                "logo",
                "before the command: 2 bytes of text",
                "after it: 12 bytes that isn't text"
            ]
        );
    }

    #[test]
    fn the_rows_of_all_the_diffs_together_have_a_limit() {
        let lines = |count: usize| "a\n".repeat(count);
        let (first, second) = (lines(MOST_ROWS - 2), lines(5));
        let files = changed_files(&[
            ("first", None, Some(first.as_str())),
            ("second", None, Some(second.as_str())),
            ("third", None, Some("b\n")),
        ]);
        let shown = rows(&files);
        let tail = [
            "second",
            "1 + a",
            "2 + a",
            "⋯ 3 more lines",
            "",
            "third",
            "⋯ 1 more line",
        ];
        assert_eq!(shown[shown.len() - tail.len()..], tail);
    }

    #[test]
    fn rows_as_long_as_a_file_are_left_out_past_a_limit() {
        let long = |letter: &str| format!("{}\n", letter.repeat(MOST_BYTES / 2));
        let files = changed_files(&[("data.json", Some(&long("a")), Some(&long("b")))]);
        let kept: usize = files.files[0].change.diff.as_ref().map_or(0, |diff| {
            let rows = diff.rows.iter();
            rows.map(|row| row.text.len()).sum()
        });
        assert!(kept <= MOST_BYTES, "{kept}");
        assert_eq!(files.files[0].left_out, 0, "both just fit");

        let second = ("more.json", Some("a\n"), Some("b\n"));
        let files = changed_files(&[
            ("data.json", None, Some(&"c".repeat(MOST_BYTES + 1))),
            second,
        ]);
        assert_eq!(rows(&files)[..3], ["data.json", "⋯ 1 more line", ""]);
        assert_eq!(rows(&files)[3..], ["more.json", "1 − a", "1 + b"]);
    }
}
