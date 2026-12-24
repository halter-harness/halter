//! The page /diff shows in place of the conversation: every file Halter changed in the session,
//! first as a list and then line by line.

use std::sync::Arc;

use halter_core::receipt::{FilesUntouched, LeftAlonePath, LeftAloneReason, NotTracked};
use halter_core::rewind::differences::FileDifference;
use halter_core::rewind::session_changes::SessionChanges;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::meter_line::grouped;
use crate::ui::file_differences::{ChangeRows, Sides, change_rows, one_row, said};
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, plain};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::rewind_receipt::not_covered_rows;
use crate::ui::step_lines::cut;
use crate::ui::theme::{Theme, marks};

/// The empty columns between two columns of the table.
const GAP: usize = 3;

/// The columns the longest status takes.
const STATUS_WIDTH: usize = "modified".len();

/// The columns a path needs beside the other columns to be worth reading.
const PATH_WIDTH: usize = 8;

const SIDES: Sides = Sides {
    before: "at the start of this session",
    after: "now",
};

/// What the session changed, as far as it has said.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ChangesPage {
    /// None until the session has compared the files.
    changes: Option<Result<Box<SessionChanges>, FilesUntouched>>,
    /// The rows as they were last drawn, since working them out for a long diff takes a moment.
    drawn: Option<Drawn>,
}

/// What the page has to know about the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Project {
    /// Whether it is in a git repository.
    pub(crate) in_git: bool,
    /// After how many days Halter deletes checkpoints.
    pub(crate) keep_days: u32,
}

#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    width: usize,
    theme: Theme,
    lines: Arc<[Line<'static>]>,
}

impl ChangesPage {
    /// Takes in what the session said.
    pub(crate) fn told(&mut self, changes: Result<Box<SessionChanges>, FilesUntouched>) {
        self.changes = Some(changes);
        self.drawn = None;
    }

    /// The page's keys, for its foot.
    pub(crate) fn keys(keys: &KeyNames) -> [KeyHint; 2] {
        [
            KeyHint::new("↑ ↓", "scroll"),
            KeyHint::new(keys.escape, "go back"),
        ]
    }

    /// The page's rows for a window `width` columns wide.
    pub(crate) fn lines(
        &mut self,
        project: Project,
        width: usize,
        theme: &Theme,
    ) -> Arc<[Line<'static>]> {
        if let Some(drawn) = &self.drawn
            && drawn.width == width
            && drawn.theme == *theme
        {
            return Arc::clone(&drawn.lines);
        }
        let lines: Arc<[Line<'static>]> = self.worked_out(project, width, theme).into();
        self.drawn = Some(Drawn {
            width,
            theme: *theme,
            lines: Arc::clone(&lines),
        });
        lines
    }

    fn worked_out(&self, project: Project, width: usize, theme: &Theme) -> Vec<Line<'static>> {
        let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
        let quiet = Style::new().fg(theme.quiet);
        let mut lines = said("What Halter changed in this session", width, bold);
        lines.push(Line::default());
        match &self.changes {
            None => lines.extend(said("Halter is comparing the files.", width, quiet)),
            Some(Ok(changes)) => lines.extend(change_lines(changes, width, theme)),
            Some(Err(reason)) => {
                for paragraph in not_known(reason, project) {
                    lines.extend(said(&paragraph, width, quiet));
                }
            }
        }
        lines
    }
}

/// Why Halter can't say what it changed, a sentence or two to a paragraph.
fn not_known(reason: &FilesUntouched, project: Project) -> Vec<String> {
    let mut paragraphs = vec![match reason {
        FilesUntouched::CheckpointsOff => {
            "This session has no checkpoints, so Halter can't show what it changed.".to_owned()
        }
        FilesUntouched::SnapshotGone => format!(
            "Halter can't show what it changed, because the checkpoints from the start of \
             this session are gone. It deletes them after {}.",
            days(project.keep_days)
        ),
        FilesUntouched::SnapshotFailed { failure } => format!(
            "Halter can't show what it changed, because the checkpoint of your files as \
             they are now failed: {failure}."
        ),
        FilesUntouched::RecordsUnread { problem } => format!(
            "Halter can't tell its changes from those of your other sessions, because their \
             records can't be listed: {problem}."
        ),
        FilesUntouched::StoreFailed { failure } => format!(
            "Halter can't show what it changed, because the checkpoints can't be read: \
             {failure}."
        ),
    }];
    if project.in_git {
        paragraphs.push(
            "git status names every file that changed since your last commit, whoever changed it, \
             and git diff HEAD shows the lines in all but the new ones."
                .to_owned(),
        );
    }
    paragraphs
}

fn days(count: u32) -> String {
    match count {
        1 => "1 day".to_owned(),
        count => format!("{count} days"),
    }
}

/// The list of the files, what is missing from it, and then the lines of each file.
fn change_lines(changes: &SessionChanges, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
    let quiet = Style::new().fg(theme.quiet);
    let files = &changes.files.files;
    let rows: Vec<ChangeRows> = files
        .iter()
        .map(|file| {
            change_rows(
                (file.then.as_ref(), file.now.as_ref()),
                &SIDES,
                width,
                theme,
            )
        })
        .collect();

    let mut groups = Vec::new();
    if files.is_empty() {
        let nothing = if !changes.no_difference.is_empty() {
            "Halter has changed no file that nothing else changed too."
        } else if changes.not_tracked != NotTracked::default() {
            "Halter has changed no file that its checkpoints cover."
        } else {
            "Halter has changed no file so far."
        };
        groups.push(said(nothing, width, quiet));
    } else {
        groups.push(table(files, &rows, changes.files.more, width, theme));
    }
    groups.extend(no_difference_groups(changes, width, theme));
    let missing = match changes.calls_without_checkpoint {
        0 => None,
        1 => Some(
            "1 command or edit ran without a checkpoint. What it changed may be missing here, \
             also in the files above."
                .to_owned(),
        ),
        more => Some(format!(
            "{} commands or edits ran without a checkpoint. What they changed may be missing \
             here, also in the files above.",
            grouped(more.into())
        )),
    };
    groups.extend(missing.map(|missing| said(&missing, width, quiet)));
    for (file, rows) in files.iter().zip(rows) {
        let mut group = said(&one_row(&file.path), width, bold);
        group.push(Line::default());
        group.extend(rows.lines);
        groups.push(group);
    }

    let two_empty_rows = [Line::default(), Line::default()];
    groups.join(&two_empty_rows[..])
}

/// The table of the files, with how many lines changed in each.
fn table(
    files: &[FileDifference],
    rows: &[ChangeRows],
    more: u64,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let faint = Style::new().fg(theme.faint);
    let counts: Vec<Vec<Span>> = rows
        .iter()
        .map(|rows| counted(rows.counted, theme))
        .collect();
    let count_width = counts
        .iter()
        .map(|spans| spans.iter().map(Span::width).sum())
        .chain(["Lines".len()])
        .max()
        .unwrap_or(0);
    let beside = TEXT_START + GAP + count_width + MARGIN;
    // Where the window has no room for every column, the counts say more than the status.
    let has_status = width >= beside + STATUS_WIDTH + GAP + PATH_WIDTH;
    let taken = if has_status {
        beside + STATUS_WIDTH + GAP
    } else {
        beside
    };
    let paths: Vec<String> = files
        .iter()
        .map(|file| {
            cut(
                &plain(&one_row(&file.path)),
                width.saturating_sub(taken).max("File".len()),
            )
        })
        .collect();
    let path_width = paths
        .iter()
        .map(|path| display_width(path))
        .chain(["File".len()])
        .max()
        .unwrap_or(0);
    let row = |path: Span<'static>, status: Span<'static>, count: Vec<Span<'static>>| {
        let after_path = path_width.saturating_sub(path.width()) + GAP;
        let after_status = STATUS_WIDTH.saturating_sub(status.width()) + GAP;
        let mut spans = vec![
            Span::raw(" ".repeat(TEXT_START)),
            path,
            Span::raw(" ".repeat(after_path)),
        ];
        if has_status {
            spans.extend([status, Span::raw(" ".repeat(after_status))]);
        }
        spans.extend(count);
        Line::from(spans)
    };
    let head = |text: &'static str| Span::styled(text, faint);
    let mut lines = vec![row(head("File"), head("Status"), vec![head("Lines")])];
    for ((path, file), count) in paths.into_iter().zip(files).zip(counts) {
        lines.push(row(
            Span::styled(path, Style::new().fg(theme.text)),
            Span::styled(status(file), Style::new().fg(theme.quiet)),
            count,
        ));
    }
    if more > 0 {
        let more = format!("and {} more, not shown here", grouped(more));
        lines.extend(said(&more, width, Style::new().fg(theme.quiet)));
    }
    lines
}

fn status(file: &FileDifference) -> &'static str {
    match (&file.then, &file.now) {
        (None, _) => "added",
        (Some(_), None) => "deleted",
        (Some(_), Some(_)) => "modified",
    }
}

/// How many lines were added and removed, as in `+2 −1`. Nothing for a file that has no lines to
/// count.
fn counted(counted: Option<(usize, usize)>, theme: &Theme) -> Vec<Span<'static>> {
    let (added, removed) = counted.unwrap_or_default();
    let side = |mark: &str, count: usize, colour| {
        (count > 0).then(|| {
            let count = grouped(count as u64);
            Span::styled(format!("{mark}{count}"), Style::new().fg(colour))
        })
    };
    let added = side(marks::ADDED, added, theme.green);
    let removed = side(marks::REMOVED, removed, theme.red);
    match (added, removed) {
        (Some(added), Some(removed)) => vec![added, Span::raw(" "), removed],
        (added, removed) => added.or(removed).into_iter().collect(),
    }
}

/// The paths that Halter changed and has no separate diff of, each group with the reason above
/// it.
fn no_difference_groups(
    changes: &SessionChanges,
    width: usize,
    theme: &Theme,
) -> Vec<Vec<Line<'static>>> {
    let left_for = |why: NoDifference| -> Vec<&LeftAlonePath> {
        let paths = changes.no_difference.iter();
        paths.filter(|path| why_none(&path.reason) == why).collect()
    };
    let text = Style::new().fg(theme.text);
    let group = |heading: &str, paths: &[&LeftAlonePath]| {
        (!paths.is_empty()).then(|| {
            let mut lines = said(heading, width, text.add_modifier(Modifier::BOLD));
            lines.push(Line::default());
            for path in paths {
                lines.extend(said(&one_row(&path.path), width, text));
            }
            lines
        })
    };
    let mut groups: Vec<_> = [
        group(
            "Also changed outside Halter, so there is no separate diff",
            &left_for(NoDifference::ChangedByOthers),
        ),
        group(
            "Changed while a command was cut off, maybe not by Halter alone",
            &left_for(NoDifference::CutOff),
        ),
        group(
            "Changed while a background job ran, maybe not by the job",
            &left_for(NoDifference::BesideJobs),
        ),
        group(
            "Not in every checkpoint, so there is no diff",
            &left_for(NoDifference::NotCovered),
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    if let (Some(last), more @ 1..) = (groups.last_mut(), changes.more_no_difference) {
        let more = format!("and {} more", grouped(more));
        last.extend(said(&more, width, Style::new().fg(theme.quiet)));
    }
    let beside = 2 * MARGIN;
    let rows = not_covered_rows(&changes.not_tracked, width.saturating_sub(beside), theme);
    if !rows.is_empty() {
        let heading = "Checkpoints don't cover these, so what changed in them doesn't show here";
        let mut lines = said(heading, width, text.add_modifier(Modifier::BOLD));
        lines.push(Line::default());
        lines.extend(rows.into_iter().map(|mut row| {
            // Each row already stands in from the page's margin.
            row.insert(0, Span::raw(" ".repeat(MARGIN)));
            Line::from(row)
        }));
        groups.push(lines);
    }
    groups
}

/// Why the page has no diff of a path that the session changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoDifference {
    /// Someone else changed it too.
    ChangedByOthers,
    /// It changed while a command was cut off, before the session was opened again.
    CutOff,
    /// It changed while no call but a background job ran.
    BesideJobs,
    /// One of the two checkpoints doesn't hold it.
    NotCovered,
}

fn why_none(reason: &LeftAloneReason) -> NoDifference {
    match reason {
        LeftAloneReason::CoverageChanged => NoDifference::NotCovered,
        LeftAloneReason::CutOff => NoDifference::CutOff,
        LeftAloneReason::ChangedBesideJobs { .. } => NoDifference::BesideJobs,
        LeftAloneReason::ChangedOutsideHalter
        | LeftAloneReason::OtherSession { .. }
        | LeftAloneReason::Blocked { .. }
        | LeftAloneReason::RefusedByBoundary
        | LeftAloneReason::ChangedDuringRewind
        | LeftAloneReason::WriteFailed { .. } => NoDifference::ChangedByOthers,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_core::checkpoints::CheckpointFailure;
    use halter_core::rewind::differences::{FileContents, FileDifferences, HeldFile};

    use super::*;
    use crate::ui::theme::{DARK, LIGHT};

    const PROJECT: Project = Project {
        in_git: false,
        keep_days: 30,
    };

    fn text(text: &str) -> HeldFile {
        HeldFile::File {
            mode: 0o644,
            contents: FileContents::Text(text.to_owned()),
        }
    }

    fn file(path: &str, then: Option<HeldFile>, now: Option<HeldFile>) -> FileDifference {
        let path = path.to_owned();
        FileDifference { path, now, then }
    }

    fn left(path: &str, reason: LeftAloneReason) -> LeftAlonePath {
        let path = path.to_owned();
        LeftAlonePath { path, reason }
    }

    /// A session that changed, added and deleted a file, and one more that the user changed too.
    pub(crate) fn some_changes() -> SessionChanges {
        let picture = HeldFile::File {
            mode: 0o644,
            contents: FileContents::NotText { bytes: 2048 },
        };
        SessionChanges {
            files: FileDifferences {
                files: vec![
                    file("docs/plums.png", None, Some(picture)),
                    file(
                        "list.txt",
                        Some(text("apples\npears\nfigs\n")),
                        Some(text("apples\nplums\ndates\nfigs\n")),
                    ),
                    file("new.txt", None, Some(text("one\n"))),
                    file("old.txt", Some(text("gone\n")), None),
                ],
                more: 0,
            },
            no_difference: vec![left("notes.md", LeftAloneReason::ChangedOutsideHalter)],
            more_no_difference: 0,
            not_tracked: NotTracked {
                ignored_folders: vec!["build".to_owned()],
                changed_large_files: vec!["data/measures.csv".to_owned()],
                ..NotTracked::default()
            },
            calls_without_checkpoint: 1,
        }
    }

    fn rows(changes: SessionChanges, width: usize) -> Vec<String> {
        shown(Ok(Box::new(changes)), PROJECT, width)
    }

    /// The page's rows below its title, without the columns in front of its text.
    fn shown(
        changes: Result<Box<SessionChanges>, FilesUntouched>,
        project: Project,
        width: usize,
    ) -> Vec<String> {
        let mut page = ChangesPage::default();
        page.told(changes);
        let lines = page.lines(project, width, &DARK);
        assert!(lines.iter().all(|line| line.width() <= width), "{lines:?}");
        let indent = " ".repeat(TEXT_START);
        let text = |line: &Line| {
            let text = line.to_string();
            let text = text.strip_prefix(&indent).unwrap_or(&text);
            text.trim_end().to_owned()
        };
        lines.iter().skip(2).map(text).collect()
    }

    fn only(files: Vec<FileDifference>) -> SessionChanges {
        SessionChanges {
            files: FileDifferences { files, more: 0 },
            ..SessionChanges::default()
        }
    }

    #[test]
    fn the_table_says_what_became_of_each_file_and_counts_its_lines() {
        assert_eq!(
            rows(some_changes(), 80)[..5],
            [
                "File             Status     Lines",
                "docs/plums.png   added",
                "list.txt         modified   +2 −1",
                "new.txt          added      +1",
                "old.txt          deleted    −1",
            ]
        );
    }

    #[test]
    fn the_lines_of_each_file_come_below_the_list_from_the_start_to_now() {
        let shown = rows(some_changes(), 80);
        let from = shown.iter().rposition(|row| row == "list.txt").unwrap();
        let marked: Vec<&str> = shown[from..]
            .iter()
            .map(|row| row.trim_start_matches([' ', '│']))
            .collect();
        assert_eq!(
            marked[..8],
            [
                "list.txt",
                "",
                "1   apples",
                "2 − pears",
                "2 + plums",
                "3 + dates",
                "4   figs",
                ""
            ]
        );
        assert_eq!(marked.last(), Some(&"1 − gone"));
        let picture = shown.iter().position(|row| row == "docs/plums.png");
        assert_eq!(
            shown[picture.unwrap() + 2..][..2],
            [
                "at the start of this session: nothing",
                "now: 2.0 KB that isn't text"
            ]
        );
    }

    #[test]
    fn paths_without_a_diff_are_grouped_by_why() {
        let changes = SessionChanges {
            no_difference: vec![
                left("big.csv", LeftAloneReason::CoverageChanged),
                left("half.txt", LeftAloneReason::CutOff),
                left(
                    "log.txt",
                    LeftAloneReason::ChangedBesideJobs { jobs: vec![1] },
                ),
                left("notes.md", LeftAloneReason::ChangedOutsideHalter),
                left(
                    "todo\n.md",
                    LeftAloneReason::OtherSession {
                        session_id: "019b2a6e-5c1d-7a3f-8e21-4b6c9d0e1f2a".to_owned(),
                    },
                ),
            ],
            more_no_difference: 1_200,
            ..SessionChanges::default()
        };
        assert_eq!(
            rows(changes, 80),
            [
                "Halter has changed no file that nothing else changed too.",
                "",
                "",
                "Also changed outside Halter, so there is no separate diff",
                "",
                "notes.md",
                "todo\\n.md",
                "",
                "",
                "Changed while a command was cut off, maybe not by Halter alone",
                "",
                "half.txt",
                "",
                "",
                "Changed while a background job ran, maybe not by the job",
                "",
                "log.txt",
                "",
                "",
                "Not in every checkpoint, so there is no diff",
                "",
                "big.csv",
                "and 1,200 more",
            ]
        );
    }

    #[test]
    fn what_may_be_missing_is_said() {
        let none = rows(SessionChanges::default(), 80);
        assert_eq!(none, ["Halter has changed no file so far."]);
        let missing = |calls_without_checkpoint| {
            let changes = SessionChanges {
                calls_without_checkpoint,
                ..SessionChanges::default()
            };
            rows(changes, 200)[3..].join("")
        };
        assert_eq!(
            missing(1),
            "1 command or edit ran without a checkpoint. What it changed may be missing here, \
             also in the files above."
        );
        assert_eq!(
            missing(2),
            "2 commands or edits ran without a checkpoint. What they changed may be missing \
             here, also in the files above."
        );
        let mut many = only(vec![file("a", None, Some(text("x\n")))]);
        many.files.more = 3;
        assert_eq!(rows(many, 80)[2], "and 3 more, not shown here");
    }

    #[test]
    fn a_long_path_is_cut_and_the_columns_beside_it_stay_whole() {
        let path = "src/a/long/way/down/in/the/project/dates.py";
        let shown = rows(only(vec![file(path, None, Some(text("x\n")))]), 40);
        // The title takes two rows here.
        assert_eq!(shown[1], "File           Status     Lines");
        assert!(shown[2].ends_with("…   added      +1"), "{shown:?}");
    }

    #[test]
    fn the_status_makes_room_for_long_counts_in_a_narrow_window() {
        let lines = |line: &str, count| Some(text(&line.repeat(count)));
        let counts = |count| {
            let changed = file("src/dates.py", lines("old\n", count), lines("new\n", count));
            rows(only(vec![changed]), 40)[1..3].to_vec()
        };
        assert_eq!(
            counts(999),
            [
                "File       Status     Lines",
                "src/dat…   modified   +999 −999"
            ]
        );
        assert_eq!(
            counts(1234),
            ["File           Lines", "src/dates.py   +1,234 −1,234"]
        );
    }

    #[test]
    fn places_that_checkpoints_leave_out_are_named() {
        let changes = SessionChanges {
            not_tracked: some_changes().not_tracked,
            ..SessionChanges::default()
        };
        assert_eq!(
            rows(changes, 100),
            [
                "Halter has changed no file that its checkpoints cover.",
                "",
                "",
                "Checkpoints don't cover these, so what changed in them doesn't show here",
                "",
                "build               ignored by Git",
                "data/measures.csv   over the size limit, and changed since",
            ]
        );
    }

    #[test]
    fn a_long_place_that_checkpoints_leave_out_fills_a_narrow_window_and_no_more() {
        let changes = SessionChanges {
            not_tracked: NotTracked {
                ignored_folders: vec!["b".repeat(40)],
                ..NotTracked::default()
            },
            ..SessionChanges::default()
        };
        let rows = rows(changes, 40);
        let name: Vec<_> = rows.iter().filter(|row| row.starts_with("bb")).collect();
        let widest = 40 - TEXT_START - MARGIN;
        assert_eq!(name, [&"b".repeat(widest), &"b".repeat(40 - widest)]);
    }

    #[test]
    fn why_nothing_is_known_is_said_and_git_diff_named_in_a_repository() {
        let say = |reason, in_git| {
            let project = Project { in_git, ..PROJECT };
            shown(Err(reason), project, 200).join("\n")
        };
        let failure = CheckpointFailure::DiskFull;
        let git = "\ngit status names every file that changed since your last commit, whoever \
                   changed it, and git diff HEAD shows the lines in all but the new ones.";
        assert_eq!(
            say(FilesUntouched::CheckpointsOff, true),
            format!("This session has no checkpoints, so Halter can't show what it changed.{git}")
        );
        assert_eq!(
            say(FilesUntouched::SnapshotGone, false),
            "Halter can't show what it changed, because the checkpoints from the start of this \
             session are gone. It deletes them after 30 days."
        );
        for reason in [
            FilesUntouched::SnapshotFailed {
                failure: failure.clone(),
            },
            FilesUntouched::StoreFailed { failure },
            FilesUntouched::RecordsUnread {
                problem: "the disk is full".to_owned(),
            },
        ] {
            let said = say(reason, false);
            assert!(said.ends_with(": the disk is full."), "{said}");
        }
        assert_eq!(days(1), "1 day");
    }

    #[test]
    fn the_rows_follow_the_width_the_theme_and_what_the_session_says_next() {
        let mut page = ChangesPage::default();
        let waiting = page.lines(PROJECT, 80, &DARK);
        assert!(waiting[2].to_string().contains("comparing the files"));
        page.told(Ok(Box::new(some_changes())));
        let first = page.lines(PROJECT, 80, &DARK);
        assert_ne!(first, waiting);
        assert!(Arc::ptr_eq(&first, &page.lines(PROJECT, 80, &DARK)));
        assert_ne!(page.lines(PROJECT, 40, &DARK), first);
        assert_ne!(page.lines(PROJECT, 80, &LIGHT), first);
    }
}
