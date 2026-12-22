//! Draws what a rewind did or would do: one line that sums it up, and every part of its receipt.

use halter_core::active_path::active_path;
use halter_core::event::{Entry, Line as RecordLine};
use halter_core::receipt::{
    FilesUntouched, LeftAlonePath, LeftAloneReason, NotTracked, OutsideAction, Receipt,
    RepositoryChange, RepositoryPlace, RestoreAction, RewindKind,
};
use halter_core::rewind::untouched_text;
use ratatui::style::{Color, Style};
use ratatui::text::Span;

use crate::text_log::shown;
use crate::ui::item_lines::{plain, wrap};
use crate::ui::short_id::short_id;
use crate::ui::theme::{Theme, marks};

/// The columns the name of a part takes, its gap included.
const NAME_WIDTH: usize = 15;

/// How many characters of a commit's id are shown, as Git's own short form.
const COMMIT_SHOWN: usize = 7;

/// Whether a receipt says what was done or what would be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tense {
    /// The rewind ran.
    Past,
    /// The rewind has not run.
    Future,
}

/// Where in the session `record` the line `target` stands, as a user would say it: `before
/// prompt 2`, or `after prompt 4` for the end of a branch that a rewind left.
pub(crate) fn place(record: &[RecordLine], target: u64) -> String {
    let started = |line: &RecordLine| match line.entry {
        Entry::PromptStarted { prompt, .. } => Some(prompt),
        _ => None,
    };
    let next = record
        .iter()
        .filter(|line| line.parent == Some(target))
        .find_map(started);
    if let Some(prompt) = next {
        return format!("before prompt {prompt}");
    }
    let end = record.partition_point(|line| line.seq <= target);
    let last = active_path(&record[..end])
        .into_iter()
        .rev()
        .find_map(started);
    match last {
        Some(prompt) => format!("after prompt {prompt}"),
        None => "the start".to_owned(),
    }
}

/// The rewind to `place` in one line.
pub(crate) fn summary(place: &str, kind: RewindKind, receipt: &Receipt) -> String {
    let start = match kind {
        RewindKind::FilesAndConversation => format!("rewound to {place}"),
        RewindKind::Conversation => {
            return format!("rewound the conversation to {place} · files left as they are");
        }
        RewindKind::Files => format!("rewound the files to {place}"),
    };
    if let Some(why) = &receipt.files_untouched {
        return format!("{start} · no file restored: {}", untouched_words(why));
    }
    if let Some(why) = &receipt.files_unfinished {
        return format!(
            "{start} · it was cut off, and some files may not be restored: {}",
            untouched_words(why)
        );
    }
    let restored = receipt.restored.len() as u64 + receipt.more_restored;
    let left = receipt.left_alone.len() as u64 + receipt.more_left_alone;
    let restored = match restored {
        0 => "no file restored".to_owned(),
        1 => "1 file restored".to_owned(),
        more => format!("{more} files restored"),
    };
    match left {
        0 => format!("{start} · {restored}"),
        left => format!("{start} · {restored} · {left} left alone"),
    }
}

/// Every part of `receipt` in rows of at most `width` columns, each part's name beside its first
/// row. A part with nothing in it is left out.
pub(crate) fn rows(
    receipt: &Receipt,
    tense: Tense,
    width: usize,
    theme: &Theme,
) -> Vec<Vec<Span<'static>>> {
    let (restored, left_alone) = match tense {
        Tense::Past => ("restored", "left alone"),
        Tense::Future => ("restore", "leave alone"),
    };
    let mut parts = vec![
        (
            restored,
            with_more(
                receipt
                    .restored
                    .iter()
                    .map(|restored| restored_words(&restored.path, restored.action, tense)),
                receipt.more_restored,
            ),
            theme.text,
        ),
        (
            left_alone,
            with_more(
                receipt.left_alone.iter().map(left_words),
                receipt.more_left_alone,
            ),
            theme.amber,
        ),
        (
            "not tracked",
            not_tracked_words(&receipt.not_tracked),
            theme.quiet,
        ),
        (
            "repository",
            receipt
                .repository
                .iter()
                .flat_map(repository_words)
                .collect(),
            theme.text,
        ),
        (
            "outside",
            receipt.outside.iter().map(outside_words).collect(),
            theme.text,
        ),
    ];
    if let (Tense::Future, Some(why)) = (tense, &receipt.files_untouched) {
        let stay = format!("stay as they are: {}", untouched_words(why));
        parts.insert(0, ("files", vec![stay], theme.amber));
    }
    if !receipt.network_known {
        let unknown = "the hosts that commands reached are not known".to_owned();
        parts.push(("network", vec![unknown], theme.quiet));
    }
    match receipt.calls_without_checkpoint {
        0 => {}
        1 => parts.push((
            "no checkpoint",
            vec!["1 call ran without one, so what it changed stays".to_owned()],
            theme.amber,
        )),
        more => parts.push((
            "no checkpoint",
            vec![format!(
                "{more} calls ran without one, so what they changed stays"
            )],
            theme.amber,
        )),
    }
    parts
        .into_iter()
        .flat_map(|(name, texts, colour)| part_rows(name, &texts, colour, width, theme))
        .collect()
}

/// One part's rows: its name, and its texts below each other.
fn part_rows(
    name: &'static str,
    texts: &[String],
    colour: Color,
    width: usize,
    theme: &Theme,
) -> Vec<Vec<Span<'static>>> {
    let room = width.saturating_sub(NAME_WIDTH).max(1);
    texts
        .iter()
        // A line break in a name could pass for a row of Halter's own.
        .flat_map(|text| wrap(&plain(&text.replace('\n', "\\n")), room))
        .enumerate()
        .map(|(index, row)| {
            let name = if index == 0 { name } else { "" };
            vec![
                Span::styled(format!("{name:NAME_WIDTH$}"), Style::new().fg(theme.quiet)),
                Span::styled(row, Style::new().fg(colour)),
            ]
        })
        .collect()
}

/// `texts`, and one that counts how many `more` there are.
fn with_more(texts: impl Iterator<Item = String>, more: u64) -> Vec<String> {
    texts
        .chain((more > 0).then(|| format!("and {more} more")))
        .collect()
}

/// What became, or would become, of the file at `path`.
pub(crate) fn restored_words(path: &str, action: RestoreAction, tense: Tense) -> String {
    let (removed, brought_back) = match tense {
        Tense::Past => ("removed", "brought back"),
        Tense::Future => ("will be removed", "comes back"),
    };
    match action {
        RestoreAction::ContentsPutBack => format!("~ {path}"),
        RestoreAction::Removed => {
            format!("{} {path}   created since, {removed}", marks::REMOVED)
        }
        RestoreAction::BroughtBack => {
            format!("{} {path}   deleted since, {brought_back}", marks::ADDED)
        }
    }
}

fn left_words(left: &LeftAlonePath) -> String {
    let why = match &left.reason {
        LeftAloneReason::ChangedOutsideHalter => "changed outside Halter".to_owned(),
        LeftAloneReason::CoverageChanged => "not tracked all the way".to_owned(),
        LeftAloneReason::CutOff => "changed while a command was cut off".to_owned(),
        LeftAloneReason::OtherSession { session_id } => {
            format!("session {} changed it too", short_id(session_id))
        }
        LeftAloneReason::Blocked { by } => format!("{by} is in its way"),
        LeftAloneReason::RefusedByBoundary => "the sandbox refused the write".to_owned(),
        LeftAloneReason::ChangedDuringRewind => "changed while the rewind ran".to_owned(),
        LeftAloneReason::WriteFailed { problem } => format!("could not be written: {problem}"),
    };
    format!("{} {}   {why}", marks::NOTICE, left.path)
}

fn not_tracked_words(not_tracked: &NotTracked) -> Vec<String> {
    let NotTracked {
        ignored_folders,
        changed_large_files,
        unreadable_files,
        nested_repositories,
        outside_folders,
        more_paths,
    } = not_tracked;
    let named = [
        (ignored_folders, ""),
        (changed_large_files, "   too large, and changed since"),
        (unreadable_files, "   could not be read"),
        (nested_repositories, "   a repository of its own"),
        (outside_folders, "   outside the workspace"),
    ]
    .into_iter()
    .flat_map(|(paths, why)| paths.iter().map(move |path| format!("{path}{why}")));
    with_more(named, *more_paths)
}

fn repository_words(change: &RepositoryChange) -> Vec<String> {
    let RepositoryChange {
        before,
        now,
        other_references_changed,
    } = change;
    let mut said = Vec::new();
    if before.branch == now.branch && before.commit != now.commit {
        let moved = now.branch.as_deref().unwrap_or("the checked-out commit");
        said.push(format!(
            "{moved} moved from {} to {}",
            commit_words(before),
            commit_words(now)
        ));
    } else if before != now {
        said.push(format!(
            "was on {} at {}, now on {} at {}",
            branch_words(before),
            commit_words(before),
            branch_words(now),
            commit_words(now)
        ));
    }
    if *other_references_changed {
        said.push("another branch, a tag or a stash changed".to_owned());
    }
    said
}

fn branch_words(place: &RepositoryPlace) -> &str {
    place.branch.as_deref().unwrap_or("no branch")
}

fn commit_words(place: &RepositoryPlace) -> String {
    match &place.commit {
        Some(commit) => commit.chars().take(COMMIT_SHOWN).collect(),
        None => "no commit".to_owned(),
    }
}

fn outside_words(action: &OutsideAction) -> String {
    let mut facts = Vec::new();
    if !action.hosts.is_empty() {
        facts.push(format!("reached {}", action.hosts.join(", ")));
    }
    match action.requests_unnamed {
        0 => {}
        1 => facts.push("sent up to 1 request to a host not named here".to_owned()),
        more => facts.push(format!(
            "sent up to {more} requests to hosts not named here"
        )),
    }
    if !action.credentials.is_empty() {
        facts.push(format!("held {}", action.credentials.join(", ")));
    }
    if action.allowed_when_asked {
        facts.push("was asked about and allowed".to_owned());
    }
    if action.cut_off {
        facts.push("was cut off, so what it reached is not known".to_owned());
    }
    let command = action.command.trim();
    let command = match command.split_once('\n') {
        Some((first, _)) => format!("{first} {}", marks::FOLDED),
        None => command.to_owned(),
    };
    format!("`{command}`   {}", facts.join(", "))
}

/// Why no file was touched. The reason may hold what another program said.
fn untouched_words(why: &FilesUntouched) -> String {
    shown(&untouched_text(why))
}

#[cfg(test)]
mod tests {
    use halter_core::checkpoints::CheckpointFailure;
    use halter_core::receipt::RestoredPath;

    use super::*;
    use crate::ui::theme::DARK;

    fn record() -> Vec<RecordLine> {
        include_str!("../../../halter-core/tests/fixtures/rewound_record.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).expect("the fixture's lines are record lines"))
            .collect()
    }

    /// The receipt's rows as text.
    fn text(receipt: &Receipt, width: usize) -> Vec<String> {
        rows(receipt, Tense::Past, width, &DARK)
            .into_iter()
            .map(|row| row.iter().map(|span| span.content.as_ref()).collect())
            .collect()
    }

    /// A receipt with nothing in it to show.
    fn empty() -> Receipt {
        Receipt {
            network_known: true,
            ..Receipt::default()
        }
    }

    #[test]
    fn a_place_is_named_by_the_prompt_after_it_or_before_it() {
        let record = record();
        assert_eq!(place(&record, 8), "before prompt 2");
        // The end of the branch that the rewind left.
        assert_eq!(place(&record, 17), "after prompt 2");
        assert_eq!(place(&record, 19), "before prompt 3");
        assert_eq!(place(&record[..1], 0), "the start");
    }

    #[test]
    fn a_rewind_is_summed_up_in_one_line() {
        let path = |path: &str| RestoredPath {
            path: path.to_owned(),
            action: RestoreAction::Removed,
        };
        let mut receipt = empty();
        let both = RewindKind::FilesAndConversation;
        let said = |receipt: &Receipt, kind| summary("before prompt 2", kind, receipt);
        assert_eq!(
            said(&receipt, both),
            "rewound to before prompt 2 · no file restored"
        );
        receipt.restored = vec![path("a")];
        assert_eq!(
            said(&receipt, RewindKind::Files),
            "rewound the files to before prompt 2 · 1 file restored"
        );
        receipt.more_restored = 4;
        receipt.more_left_alone = 2;
        assert_eq!(
            said(&receipt, both),
            "rewound to before prompt 2 · 5 files restored · 2 left alone"
        );
        assert_eq!(
            said(&receipt, RewindKind::Conversation),
            "rewound the conversation to before prompt 2 · files left as they are"
        );
        for (why, words) in [
            (
                FilesUntouched::CheckpointsOff,
                "the session takes no checkpoints",
            ),
            (
                FilesUntouched::SnapshotFailed {
                    failure: CheckpointFailure::DiskFull,
                },
                "the snapshot a rewind takes first failed: the disk is full",
            ),
            (
                FilesUntouched::SnapshotGone,
                "the checkpoint store no longer has the snapshots",
            ),
            (
                FilesUntouched::StoreFailed {
                    failure: CheckpointFailure::TimedOut,
                },
                "the checkpoint store can't be read: it took too long",
            ),
            (
                FilesUntouched::RecordsUnread {
                    problem: "permission\u{1b}denied".to_owned(),
                },
                "the other sessions' records can't be listed: permission\\u{1b}denied",
            ),
        ] {
            receipt.files_untouched = Some(why);
            assert_eq!(
                said(&receipt, both),
                format!("rewound to before prompt 2 · no file restored: {words}")
            );
        }
    }

    #[test]
    fn a_preview_says_what_would_be_done_and_why_no_file_would_change() {
        let path = |path: &str, action| RestoredPath {
            path: path.to_owned(),
            action,
        };
        let receipt = Receipt {
            restored: vec![
                path("changed", RestoreAction::ContentsPutBack),
                path("new", RestoreAction::Removed),
                path("old", RestoreAction::BroughtBack),
            ],
            left_alone: vec![LeftAlonePath {
                path: "mine".to_owned(),
                reason: LeftAloneReason::ChangedOutsideHalter,
            }],
            ..empty()
        };
        let said = |receipt: &Receipt| -> Vec<String> {
            rows(receipt, Tense::Future, 80, &DARK)
                .iter()
                .map(|row| row.iter().map(|span| span.content.as_ref()).collect())
                .collect()
        };
        assert_eq!(
            said(&receipt),
            [
                "restore        ~ changed",
                "               − new   created since, will be removed",
                "               + old   deleted since, comes back",
                "leave alone    ! mine   changed outside Halter",
            ]
        );
        let off = Receipt {
            files_untouched: Some(FilesUntouched::CheckpointsOff),
            ..empty()
        };
        assert_eq!(
            said(&off),
            ["files          stay as they are: the session takes no checkpoints"]
        );
    }

    #[test]
    fn a_receipt_with_nothing_in_it_has_no_rows() {
        assert_eq!(text(&empty(), 80), [] as [String; 0]);
    }

    #[test]
    fn each_path_says_what_was_done_to_it_or_why_it_was_left() {
        let restored = [
            ("src/dates.py", RestoreAction::ContentsPutBack),
            ("src/leap.py", RestoreAction::Removed),
            ("tests/old.py", RestoreAction::BroughtBack),
        ];
        let left = [
            LeftAloneReason::ChangedOutsideHalter,
            LeftAloneReason::CoverageChanged,
            LeftAloneReason::CutOff,
            LeftAloneReason::OtherSession {
                session_id: "019b2a6e-5c1d-7a3f-8e21-4b6c9d0e1f2a".to_owned(),
            },
            LeftAloneReason::Blocked { by: "b".to_owned() },
            LeftAloneReason::RefusedByBoundary,
            LeftAloneReason::ChangedDuringRewind,
            LeftAloneReason::WriteFailed {
                problem: "the disk is full".to_owned(),
            },
        ];
        let receipt = Receipt {
            restored: restored
                .map(|(path, action)| RestoredPath {
                    path: path.to_owned(),
                    action,
                })
                .to_vec(),
            more_restored: 5,
            left_alone: left
                .map(|reason| LeftAlonePath {
                    path: "a".to_owned(),
                    reason,
                })
                .to_vec(),
            more_left_alone: 1,
            ..empty()
        };
        assert_eq!(
            text(&receipt, 80),
            [
                "restored       ~ src/dates.py",
                "               − src/leap.py   created since, removed",
                "               + tests/old.py   deleted since, brought back",
                "               and 5 more",
                "left alone     ! a   changed outside Halter",
                "               ! a   not tracked all the way",
                "               ! a   changed while a command was cut off",
                "               ! a   session 9d0e1f2a changed it too",
                "               ! a   b is in its way",
                "               ! a   the sandbox refused the write",
                "               ! a   changed while the rewind ran",
                "               ! a   could not be written: the disk is full",
                "               and 1 more",
            ]
        );
    }

    #[test]
    fn what_a_rewind_cannot_reach_is_named() {
        let action = |command: &str| OutsideAction {
            call_seq: 4,
            command: command.to_owned(),
            hosts: Vec::new(),
            requests_unnamed: 0,
            credentials: Vec::new(),
            allowed_when_asked: false,
            cut_off: false,
        };
        let receipt = Receipt {
            not_tracked: NotTracked {
                ignored_folders: vec!["node_modules/".to_owned()],
                changed_large_files: vec!["video\n.mp4".to_owned()],
                unreadable_files: vec!["secret".to_owned()],
                nested_repositories: vec!["vendor/lib/".to_owned()],
                outside_folders: vec!["/tmp/made-up".to_owned()],
                more_paths: 3,
            },
            outside: vec![
                OutsideAction {
                    hosts: vec!["pypi.org".to_owned(), "example.com".to_owned()],
                    requests_unnamed: 7,
                    credentials: vec!["EXAMPLE_TOKEN".to_owned()],
                    ..action("pip install example")
                },
                OutsideAction {
                    allowed_when_asked: true,
                    cut_off: true,
                    ..action("make \\\n  release\n")
                },
            ],
            network_known: false,
            calls_without_checkpoint: 2,
            ..empty()
        };
        assert_eq!(
            text(&receipt, 200),
            [
                "not tracked    node_modules/",
                "               video\\n.mp4   too large, and changed since",
                "               secret   could not be read",
                "               vendor/lib/   a repository of its own",
                "               /tmp/made-up   outside the workspace",
                "               and 3 more",
                "outside        `pip install example`   reached pypi.org, example.com, sent up to 7 requests to hosts not named here, held EXAMPLE_TOKEN",
                "               `make \\ …`   was asked about and allowed, was cut off, so what it reached is not known",
                "network        the hosts that commands reached are not known",
                "no checkpoint  2 calls ran without one, so what they changed stays",
            ]
        );
        let one = Receipt {
            calls_without_checkpoint: 1,
            ..empty()
        };
        assert_eq!(
            text(&one, 80),
            ["no checkpoint  1 call ran without one, so what it changed stays"]
        );
    }

    #[test]
    fn a_repository_that_moved_says_from_where_to_where() {
        let place = |branch: Option<&str>, commit: Option<char>| RepositoryPlace {
            branch: branch.map(str::to_owned),
            commit: commit.map(|digit| digit.to_string().repeat(40)),
        };
        let main = place(Some("main"), Some('1'));
        for (before, now, other_references_changed, said) in [
            (
                main.clone(),
                place(Some("main"), Some('2')),
                false,
                vec!["repository     main moved from 1111111 to 2222222"],
            ),
            (
                main.clone(),
                place(None, Some('1')),
                true,
                vec![
                    "repository     was on main at 1111111, now on no branch at 1111111",
                    "               another branch, a tag or a stash changed",
                ],
            ),
            (
                place(Some("main"), None),
                main.clone(),
                false,
                vec!["repository     main moved from no commit to 1111111"],
            ),
            (
                place(None, Some('1')),
                place(None, Some('2')),
                false,
                vec!["repository     the checked-out commit moved from 1111111 to 2222222"],
            ),
            (
                main.clone(),
                main.clone(),
                true,
                vec!["repository     another branch, a tag or a stash changed"],
            ),
        ] {
            let receipt = Receipt {
                repository: Some(RepositoryChange {
                    before,
                    now,
                    other_references_changed,
                }),
                ..empty()
            };
            assert_eq!(text(&receipt, 80), said);
        }
    }

    #[test]
    fn a_long_row_goes_on_beside_its_parts_name() {
        let receipt = Receipt {
            left_alone: vec![LeftAlonePath {
                path: "README.md".to_owned(),
                reason: LeftAloneReason::CutOff,
            }],
            ..empty()
        };
        assert_eq!(
            text(&receipt, 40),
            [
                "left alone     ! README.md   changed",
                "               while a command was cut",
                "               off",
            ]
        );
    }
}
