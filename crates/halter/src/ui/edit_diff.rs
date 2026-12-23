//! The line diff of a file edit, with the file's own line numbers when the file still holds
//! what the edit wrote.

use std::path::Path;

use halter_core::sha256::sha256_hex;
use similar::{ChangeTag, TextDiff};

use super::small_file::read_small_file;

/// Lines of unchanged text shown around each change.
const CONTEXT_LINES: usize = 3;

/// The most places the new text is tried at to find where the edit went.
const MOST_PLACES: usize = 64;

/// One row of a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiffRow {
    /// What the row is.
    pub(crate) kind: RowKind,
    /// The row's line number in the file, counted from 1, when it is known. A removed line
    /// has its number before the edit, every other line its number after it.
    pub(crate) number: Option<usize>,
    /// The line's text, without its line break.
    pub(crate) text: String,
}

/// What a row of a diff is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowKind {
    /// A line the edit left as it was.
    Same,
    /// A line the edit took out.
    Removed,
    /// A line the edit put in.
    Added,
    /// Unchanged lines left out between two changes.
    Gap,
}

/// The diff of one edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditDiff {
    /// How many lines the edit put in.
    pub(crate) added: usize,
    /// How many lines the edit took out.
    pub(crate) removed: usize,
    /// The rows to show, in order.
    pub(crate) rows: Vec<DiffRow>,
}

/// The hashes the record holds for an edit: the file before it, if there was one, and after.
pub(crate) struct EditHashes<'a> {
    /// The file's SHA-256 before the edit, or none when the edit created it.
    pub(crate) before: Option<&'a str>,
    /// The file's SHA-256 after the edit.
    pub(crate) after: &'a str,
}

/// The diff of an edit that replaced `old_text` with `new_text` in the file at `path`.
///
/// When the file still hashes to what the edit wrote, the diff is of the whole file, with line
/// numbers and three lines of context. Otherwise, such as when a hook changed the file, it is the
/// `early` one, or the diff of the two pieces of text alone, without numbers.
pub(crate) fn edit_diff(
    path: &Path,
    old_text: &str,
    new_text: &str,
    hashes: &EditHashes<'_>,
    early: Option<EditDiff>,
) -> EditDiff {
    file_before_and_after(path, old_text, new_text, hashes)
        .map(|(before, after)| whole_file_diff(&before, &after))
        .or(early)
        .unwrap_or_else(|| unnumbered(old_text, new_text))
}

/// The numbered diff of an edit that has just started, for when something else changes the file
/// before the edit's end is told, as a formatter that runs after each edit does. None when the file
/// holds neither what it did before the edit nor what it will after it.
pub(crate) fn early_diff(
    path: &Path,
    old_text: &str,
    new_text: &str,
    hashes: &EditHashes<'_>,
) -> Option<EditDiff> {
    let made = file_before_and_after(path, old_text, new_text, hashes);
    let (before, after) = made.or_else(|| {
        let before = match hashes.before {
            Some(hash) => {
                read_small_file(path).filter(|text| sha256_hex(text.as_bytes()) == hash)?
            }
            None => String::new(),
        };
        let after = if old_text.is_empty() {
            new_text.to_owned()
        } else {
            before.replacen(old_text, new_text, 1)
        };
        (sha256_hex(after.as_bytes()) == hashes.after).then_some((before, after))
    })?;
    Some(whole_file_diff(&before, &after))
}

/// The file's text before and after the edit, or none when it can no longer be told.
fn file_before_and_after(
    path: &Path,
    old_text: &str,
    new_text: &str,
    hashes: &EditHashes<'_>,
) -> Option<(String, String)> {
    let after = read_small_file(path)?;
    if sha256_hex(after.as_bytes()) != hashes.after {
        return None;
    }
    let Some(before_hash) = hashes.before else {
        return Some((String::new(), after));
    };
    // Every place the new text could have gone is tried, and the one whose undoing gives the
    // file's old hash is where it went. An edit that only took text out leaves no mark to
    // search for, so its lines go unnumbered.
    if new_text.is_empty() {
        return None;
    }
    let before = after
        .match_indices(new_text)
        .take(MOST_PLACES)
        .map(|(start, _)| [&after[..start], old_text, &after[start + new_text.len()..]].concat())
        .find(|before| sha256_hex(before.as_bytes()) == before_hash)?;
    Some((before, after))
}

/// The diff of a whole file, with line numbers and three lines of context around each change.
pub(crate) fn whole_file_diff(before: &str, after: &str) -> EditDiff {
    let diff = TextDiff::from_lines(before, after);
    let mut result = EditDiff {
        added: 0,
        removed: 0,
        rows: Vec::new(),
    };
    for (index, group) in diff.grouped_ops(CONTEXT_LINES).iter().enumerate() {
        if index > 0 {
            result.rows.push(DiffRow {
                kind: RowKind::Gap,
                number: None,
                text: String::new(),
            });
        }
        for change in group.iter().flat_map(|op| diff.iter_changes(op)) {
            let (kind, index) = match change.tag() {
                ChangeTag::Equal => (RowKind::Same, change.new_index()),
                ChangeTag::Delete => (RowKind::Removed, change.old_index()),
                ChangeTag::Insert => (RowKind::Added, change.new_index()),
            };
            result.push(kind, index.map(|index| index + 1), change.value());
        }
    }
    result
}

/// The diff of the two pieces of text, every line shown and none numbered.
fn unnumbered(old_text: &str, new_text: &str) -> EditDiff {
    let diff = TextDiff::from_lines(old_text, new_text);
    let mut result = EditDiff {
        added: 0,
        removed: 0,
        rows: Vec::new(),
    };
    for change in diff.iter_all_changes() {
        let kind = match change.tag() {
            ChangeTag::Equal => RowKind::Same,
            ChangeTag::Delete => RowKind::Removed,
            ChangeTag::Insert => RowKind::Added,
        };
        result.push(kind, None, change.value());
    }
    result
}

impl EditDiff {
    fn push(&mut self, kind: RowKind, number: Option<usize>, line: &str) {
        match kind {
            RowKind::Added => self.added += 1,
            RowKind::Removed => self.removed += 1,
            RowKind::Same | RowKind::Gap => {}
        }
        self.rows.push(DiffRow {
            kind,
            number,
            text: line.trim_end_matches(['\n', '\r']).to_owned(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::small_file::LARGEST_FILE;

    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn with(name: &str, text: &str) -> Scratch {
            let folder = std::env::temp_dir()
                .join(format!("halter-edit-diff-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let path = folder.join("dates.py");
            std::fs::write(&path, text).unwrap();
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            if let Some(folder) = self.0.parent() {
                std::fs::remove_dir_all(folder).ok();
            }
        }
    }

    #[test]
    fn an_edited_file_that_is_now_a_named_pipe_does_not_hold_the_screen_up() {
        let scratch = Scratch::with("pipe", "");
        std::fs::remove_file(&scratch.0).unwrap();
        nix::unistd::mkfifo(&scratch.0, nix::sys::stat::Mode::S_IRWXU).unwrap();
        let hashes = EditHashes {
            before: None,
            after: &sha256_hex(b"line 1\n"),
        };

        let diff = edit_diff(&scratch.0, "", "line 1\n", &hashes, None);

        assert_eq!(diff.rows, [row(RowKind::Added, None, "line 1")]);
    }

    fn file(lines: std::ops::RangeInclusive<u32>, changed: Option<(u32, &str)>) -> String {
        lines
            .map(|number| match changed {
                Some((at, text)) if at == number => format!("{text}\n"),
                _ => format!("line {number}\n"),
            })
            .collect()
    }

    fn row(kind: RowKind, number: Option<usize>, text: &str) -> DiffRow {
        DiffRow {
            kind,
            number,
            text: text.to_owned(),
        }
    }

    #[test]
    fn an_edit_the_file_still_holds_is_numbered_with_three_lines_around_it() {
        let before = file(1..=20, None);
        let after = file(1..=20, Some((10, "line ten")));
        let scratch = Scratch::with("numbered", &after);
        let hashes = EditHashes {
            before: Some(&sha256_hex(before.as_bytes())),
            after: &sha256_hex(after.as_bytes()),
        };

        let diff = edit_diff(&scratch.0, "line 10\n", "line ten\n", &hashes, None);

        assert_eq!((diff.added, diff.removed), (1, 1));
        let same = |number: usize| row(RowKind::Same, Some(number), &format!("line {number}"));
        assert_eq!(
            diff.rows,
            [
                same(7),
                same(8),
                same(9),
                row(RowKind::Removed, Some(10), "line 10"),
                row(RowKind::Added, Some(10), "line ten"),
                same(11),
                same(12),
                same(13),
            ]
        );
    }

    #[test]
    fn a_diff_from_before_the_edit_is_given_only_for_the_text_the_edit_was_planned_on() {
        let (before, after) = ("x\nold\n", "x\nnew\n");
        let hash = |text: &str| sha256_hex(text.as_bytes());
        let (old_hash, new_hash) = (hash(before), hash(after));
        let hashes = EditHashes {
            before: Some(&old_hash),
            after: &new_hash,
        };
        let scratch = Scratch::with("early", before);
        let early = early_diff(&scratch.0, "old", "new", &hashes);
        assert_eq!(early, Some(whole_file_diff(before, after)));

        std::fs::write(&scratch.0, "x\nold\nmore\n").unwrap();
        assert_eq!(early_diff(&scratch.0, "old", "new", &hashes), None);
        let made = edit_diff(&scratch.0, "old", "new", &hashes, early.clone());
        assert_eq!(Some(made), early);

        let created = EditHashes {
            before: None,
            after: &new_hash,
        };
        std::fs::remove_file(&scratch.0).unwrap();
        let early = early_diff(&scratch.0, "", after, &created);
        assert_eq!(early, Some(whole_file_diff("", after)));
    }

    #[test]
    fn the_place_whose_undoing_gives_the_old_hash_is_the_one_numbered() {
        // The new text is on lines 2 and 5 after the edit, and only line 5 was edited.
        let before = "x\nsame\nx\nx\nold\nx\n";
        let after = "x\nsame\nx\nx\nsame\nx\n";
        let scratch = Scratch::with("place", after);
        let hashes = EditHashes {
            before: Some(&sha256_hex(before.as_bytes())),
            after: &sha256_hex(after.as_bytes()),
        };

        let diff = edit_diff(&scratch.0, "old\n", "same\n", &hashes, None);

        assert!(diff.rows.contains(&row(RowKind::Removed, Some(5), "old")));
        assert!(diff.rows.contains(&row(RowKind::Added, Some(5), "same")));
    }

    #[test]
    fn two_changes_far_apart_have_a_gap_between_them() {
        let before = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let after = "A\nb\nc\nd\ne\nf\ng\nh\ni\nJ\n";
        let scratch = Scratch::with("gap", after);
        let hashes = EditHashes {
            before: Some(&sha256_hex(before.as_bytes())),
            after: &sha256_hex(after.as_bytes()),
        };

        let diff = edit_diff(&scratch.0, before, after, &hashes, None);

        let gaps = diff.rows.iter().filter(|row| row.kind == RowKind::Gap);
        assert_eq!(gaps.count(), 1);
        assert_eq!((diff.added, diff.removed), (2, 2));
    }

    #[test]
    fn a_created_file_is_all_added_lines() {
        let after = "one\ntwo\n";
        let scratch = Scratch::with("created", after);
        let hashes = EditHashes {
            before: None,
            after: &sha256_hex(after.as_bytes()),
        };

        let diff = edit_diff(&scratch.0, "", after, &hashes, None);

        assert_eq!(
            diff.rows,
            [
                row(RowKind::Added, Some(1), "one"),
                row(RowKind::Added, Some(2), "two")
            ]
        );
    }

    #[test]
    fn a_file_changed_since_the_edit_gets_the_pieces_without_numbers() {
        let scratch = Scratch::with("changed", "changed later\n");
        let hashes = EditHashes {
            before: Some("0"),
            after: "1",
        };

        let diff = edit_diff(&scratch.0, "keep\nold\n", "keep\nnew\n", &hashes, None);

        assert_eq!(
            diff.rows,
            [
                row(RowKind::Same, None, "keep"),
                row(RowKind::Removed, None, "old"),
                row(RowKind::Added, None, "new"),
            ]
        );
    }

    #[test]
    fn a_missing_file_and_a_pure_removal_get_the_pieces_without_numbers() {
        let missing = Path::new("/nonexistent/halter/dates.py");
        let hashes = EditHashes {
            before: Some("0"),
            after: "1",
        };
        assert!(
            edit_diff(missing, "a\n", "b\n", &hashes, None)
                .rows
                .iter()
                .all(|row| row.number.is_none())
        );

        let after = "kept\n";
        let scratch = Scratch::with("removal", after);
        let hashes = EditHashes {
            before: Some(&sha256_hex(b"kept\ngone\n")),
            after: &sha256_hex(after.as_bytes()),
        };
        let diff = edit_diff(&scratch.0, "gone\n", "", &hashes, None);
        assert_eq!(diff.rows, [row(RowKind::Removed, None, "gone")]);
    }

    #[test]
    fn a_file_at_the_size_limit_is_numbered_and_one_past_it_is_not() {
        let filler = "x".repeat(usize::try_from(LARGEST_FILE).unwrap() - "edited\n".len());
        let at_limit = format!("edited\n{filler}");
        let past_limit = format!("{at_limit}y");
        for (name, after, numbered) in [("at", at_limit, true), ("past", past_limit, false)] {
            let scratch = Scratch::with(name, &after);
            let before = after.replacen("edited", "old", 1);
            let hashes = EditHashes {
                before: Some(&sha256_hex(before.as_bytes())),
                after: &sha256_hex(after.as_bytes()),
            };

            let diff = edit_diff(&scratch.0, "old\n", "edited\n", &hashes, None);

            assert_eq!(diff.rows[0].number.is_some(), numbered, "{name} the limit");
        }
    }
}
