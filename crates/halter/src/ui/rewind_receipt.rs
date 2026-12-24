//! Draws what a rewind did or would do: one line that sums it up, and every part of its receipt.

use halter_core::active_path::active_path;
use halter_core::event::{Entry, Line as RecordLine};
use halter_core::receipt::{
    CallOutcome, FilesUntouched, LeftAlonePath, LeftAloneReason, NotTracked, OutsideAction,
    OutsideCall, Receipt, RepositoryChange, RepositoryPlace, RestoreAction, RestoredPath,
    RewindKind, StoppedJob,
};
use halter_core::rewind::untouched_text;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::job_numbers::job_numbers;
use crate::text_log::{in_one_row, shown};
use crate::ui::item_lines::{display_width, wrap};
use crate::ui::short_id::short_id;
use crate::ui::theme::{Theme, marks};

/// The columns an item stands in from its part's heading.
const ITEM_INDENT: usize = 3;

/// The columns between an item's name and what is said of it.
const GAP: usize = 3;

/// The empty rows between two parts.
const ROWS_BETWEEN_PARTS: usize = 2;

/// How many characters of a commit's id are shown, as Git's own short form.
const COMMIT_SHOWN: usize = 7;

/// What becomes of a file that is there again after the rewind.
pub(crate) const BROUGHT_BACK: &str = "recreated, because it was deleted since";

/// The place before a session's first prompt, when no prompt names it.
const THE_START: &str = "the start";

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
        None => THE_START.to_owned(),
    }
}

/// The rewind to `place` in a few sentences.
pub(crate) fn summary(place: &str, kind: RewindKind, receipt: &Receipt) -> String {
    let taken_back = summary_without_jobs(place, kind, receipt);
    let stopped: Vec<u32> = receipt.stopped_jobs.iter().map(|job| job.job).collect();
    match stopped.as_slice() {
        [] => taken_back,
        stopped => format!(
            "{taken_back} Halter stopped {} first.",
            job_numbers(stopped)
        ),
    }
}

fn summary_without_jobs(place: &str, kind: RewindKind, receipt: &Receipt) -> String {
    let start = match kind {
        RewindKind::FilesAndConversation => format!("Rewound to {place}."),
        RewindKind::Conversation => {
            return format!("Rewound the conversation to {place}. The files stay as they are.");
        }
        RewindKind::Files => format!("Rewound the files to {place}."),
    };
    if let Some(why) = &receipt.files_untouched {
        return format!(
            "{start} Halter restored no files, because {}.",
            untouched_words(why)
        );
    }
    if let Some(why) = &receipt.files_unfinished {
        return format!(
            "{start} It was cut off, so some files may not be restored: {}.",
            untouched_words(why)
        );
    }
    let named = receipt.restored.len() as u64;
    let deleted = receipt.restored.iter().filter(|path| is_deleted(path));
    let deleted = deleted.count() as u64;
    let left = receipt.left_alone.len() as u64 + receipt.more_left_alone;
    let files = |count: u64| match count {
        0 => "no files".to_owned(),
        1 => "1 file".to_owned(),
        more => format!("{more} files"),
    };
    let mut did = Vec::new();
    if receipt.more_restored > 0 {
        // What became of the ones the receipt only counts is not known.
        let all = files(named + receipt.more_restored);
        did.push(format!("restored or deleted {all}"));
    } else {
        if named > deleted || deleted == 0 {
            did.push(format!("restored {}", files(named - deleted)));
        }
        if deleted > 0 {
            did.push(format!("deleted {}", files(deleted)));
        }
    }
    if left > 0 {
        did.push(format!("left {left} alone"));
    }
    let last = did.pop().unwrap_or_default();
    let did = match did.join(", ") {
        first if first.is_empty() => last,
        first => format!("{first} and {last}"),
    };
    format!("{start} Halter {did}.")
}

/// Whether the rewind deletes the file, since it wasn't there at the place it goes back to.
fn is_deleted(path: &RestoredPath) -> bool {
    match path.action {
        RestoreAction::Removed => true,
        RestoreAction::ContentsPutBack | RestoreAction::BroughtBack => false,
    }
}

/// One thing a receipt names, and what it says of it.
struct Item {
    /// What it is about, or nothing when `said` is about no single thing.
    name: String,
    said: String,
}

impl Item {
    fn new(name: &str, said: impl Into<String>) -> Item {
        Item {
            name: in_one_row(name),
            said: in_one_row(&said.into()),
        }
    }

    /// How many `more` there are than the receipt names, if any.
    fn more(more: u64) -> Option<Item> {
        (more > 0).then(|| Item::new("", format!("and {more} more")))
    }
}

/// Every part of the receipt of a rewind to `place`, in rows of at most `width` columns: what
/// happens to a group of things as a heading, and then each of them. A part with nothing in it
/// is left out.
pub(crate) fn rows(
    receipt: &Receipt,
    place: &str,
    tense: Tense,
    width: usize,
    theme: &Theme,
) -> Vec<Vec<Span<'static>>> {
    let said = |future, past| match tense {
        Tense::Future => future,
        Tense::Past => past,
    };
    let untouched = match (tense, &receipt.files_untouched) {
        (Tense::Future, Some(why)) => vec![Item::new("", untouched_words(why))],
        // The line that sums the rewind up has said it.
        (Tense::Past, _) | (_, None) => Vec::new(),
    };
    let (deleted, put_back) = restored_items(receipt, place);
    let (beside_jobs, left_alone): (Vec<&LeftAlonePath>, Vec<&LeftAlonePath>) = receipt
        .left_alone
        .iter()
        .partition(|left| jobs_beside(left).is_some());
    let left_alone = left_alone.into_iter().map(left_item);
    let stopped = receipt.stopped_jobs.iter().map(stopped_item).collect();
    let mut parts = vec![
        (
            said(
                "Halter will stop these background jobs",
                "Halter stopped these background jobs",
            )
            .to_owned(),
            stopped,
        ),
        ("Halter can't restore the files".to_owned(), untouched),
        (
            said(
                "Halter will restore these files",
                "Halter restored these files",
            )
            .to_owned(),
            put_back,
        ),
        (
            said(
                "Halter will delete these files",
                "Halter deleted these files",
            )
            .to_owned(),
            deleted,
        ),
    ];
    parts.extend(changed_beside_jobs(&beside_jobs));
    parts.extend([
        (
            said(
                "Halter will leave these files alone",
                "Halter left these files alone",
            )
            .to_owned(),
            left_alone
                .chain(Item::more(receipt.more_left_alone))
                .collect(),
        ),
        (
            said("Halter can't undo these", "Halter couldn't undo these").to_owned(),
            not_undone(receipt),
        ),
        (
            said(
                "Checkpoints don't cover these, so changes in them will stay",
                "Checkpoints don't cover these, so changes in them stayed",
            )
            .to_owned(),
            not_covered(&receipt.not_tracked),
        ),
    ]);
    let mut rows = Vec::new();
    for (heading, items) in parts {
        if items.is_empty() {
            continue;
        }
        if !rows.is_empty() {
            rows.extend(vec![Vec::new(); ROWS_BETWEEN_PARTS]);
        }
        let style = Style::new().fg(theme.amber).add_modifier(Modifier::BOLD);
        rows.extend(
            wrap(&heading, width)
                .into_iter()
                .map(|row| vec![Span::styled(row, style)]),
        );
        rows.push(Vec::new());
        rows.extend(item_rows(&items, width, theme));
    }
    rows
}

/// What the receipt says of each file deleted, and of each file put back.
fn restored_items(receipt: &Receipt, place: &str) -> (Vec<Item>, Vec<Item>) {
    let (deleted, put_back): (Vec<&RestoredPath>, Vec<&RestoredPath>) =
        receipt.restored.iter().partition(|path| is_deleted(path));
    let place_words = when(place);
    let item = |path: &RestoredPath| {
        let words = match path.action {
            RestoreAction::ContentsPutBack => format!("to how it was {place_words}"),
            RestoreAction::Removed => format!("it wasn't there {place_words}"),
            RestoreAction::BroughtBack => BROUGHT_BACK.to_owned(),
        };
        match path.beside_jobs.as_slice() {
            [] => Item::new(&path.path, words),
            jobs => {
                let jobs = job_numbers(jobs);
                Item::new(&path.path, format!("{words}; {jobs} ran while it changed"))
            }
        }
    };
    let mut deleted: Vec<Item> = deleted.into_iter().map(item).collect();
    let mut put_back: Vec<Item> = put_back.into_iter().map(item).collect();
    if receipt.more_restored > 0 {
        let more = format!("and {} more restored or deleted", receipt.more_restored);
        let last = if deleted.is_empty() {
            &mut put_back
        } else {
            &mut deleted
        };
        last.push(Item::new("", more));
    }
    (deleted, put_back)
}

/// The jobs that ran while a path left alone changed, when that is why it is left alone.
fn jobs_beside(left: &LeftAlonePath) -> Option<&[u32]> {
    match &left.reason {
        LeftAloneReason::ChangedBesideJobs { jobs } => Some(jobs),
        _ => None,
    }
}

/// The parts of the `left` paths that changed while background jobs ran, one for each group of
/// jobs that ran together.
fn changed_beside_jobs(left: &[&LeftAlonePath]) -> Vec<(String, Vec<Item>)> {
    let mut parts: Vec<(String, Vec<Item>)> = Vec::new();
    for left in left {
        let jobs = job_numbers(jobs_beside(left).unwrap_or_default());
        let heading = format!("Changed while {jobs} ran, so left alone");
        let item = left_item(left);
        match parts.iter_mut().find(|(known, _)| *known == heading) {
            Some((_, items)) => items.push(item),
            None => parts.push((heading, vec![item])),
        }
    }
    parts
}

/// The rows of one part's items: the names below each other, and beside them what is said of
/// each. A name too long to leave it room has rows of its own, and what is said of it below.
fn item_rows(items: &[Item], width: usize, theme: &Theme) -> Vec<Vec<Span<'static>>> {
    let room = width.saturating_sub(ITEM_INDENT).max(1);
    let widths = items.iter().map(|item| display_width(&item.name));
    let names = widths.filter(|width| *width <= room / 3).max().unwrap_or(0);
    let indent = |columns: usize| Span::raw(" ".repeat(columns));
    let name = Style::new().fg(theme.text);
    let said = Style::new().fg(theme.quiet);
    let mut rows = Vec::new();
    for item in items {
        let row = |text| vec![indent(ITEM_INDENT), Span::styled(text, said)];
        if item.name.is_empty() {
            rows.extend(wrap(&item.said, room).into_iter().map(row));
            continue;
        }
        let taken = display_width(&item.name);
        let column = if taken <= names {
            ITEM_INDENT + names + GAP
        } else {
            2 * ITEM_INDENT
        };
        let mut words = wrap(&item.said, width.saturating_sub(column).max(1)).into_iter();
        if taken <= names {
            rows.push(vec![
                indent(ITEM_INDENT),
                Span::styled(item.name.clone(), name),
                indent(names - taken + GAP),
                Span::styled(words.next().unwrap_or_default(), said),
            ]);
        } else {
            rows.extend(
                wrap(&item.name, room)
                    .into_iter()
                    .map(|text| vec![indent(ITEM_INDENT), Span::styled(text, name)]),
            );
        }
        rows.extend(words.map(|text| vec![indent(column), Span::styled(text, said)]));
    }
    rows
}

/// `place` in words that go on after "how it was".
fn when(place: &str) -> String {
    match place {
        THE_START => format!("at {THE_START}"),
        place => place.to_owned(),
    }
}

fn left_item(left: &LeftAlonePath) -> Item {
    let why = match &left.reason {
        LeftAloneReason::ChangedOutsideHalter => "you or another program changed it".to_owned(),
        LeftAloneReason::CoverageChanged => "not every checkpoint covers it".to_owned(),
        LeftAloneReason::CutOff => {
            "it changed while a command was cut off, so the change may not be Halter's".to_owned()
        }
        LeftAloneReason::ChangedBesideJobs { jobs } => {
            let job = if jobs.len() == 1 { "the job" } else { "a job" };
            format!("{job}, you or another program changed it")
        }
        LeftAloneReason::OtherSession { session_id } => {
            format!("session {} changed it too", short_id(session_id))
        }
        LeftAloneReason::Blocked { by } => {
            format!("{by} is in its way, and Halter didn't write that")
        }
        LeftAloneReason::RefusedByBoundary => "the sandbox doesn't let Halter write it".to_owned(),
        LeftAloneReason::ChangedDuringRewind => "it changed during the rewind".to_owned(),
        LeftAloneReason::WriteFailed { problem } => format!("it couldn't be written: {problem}"),
    };
    Item::new(&left.path, why)
}

/// What commands did that no rewind takes back, as far as it is known.
fn not_undone(receipt: &Receipt) -> Vec<Item> {
    let mut items: Vec<Item> = receipt.outside.iter().map(outside_item).collect();
    items.extend(receipt.outside_calls.iter().map(outside_call_item));
    items.extend(receipt.repository.as_ref().map(repository_item));
    if !receipt.network_known {
        items.push(Item::new(
            "",
            "Commands ran without a sandbox, so Halter doesn't know what they reached.",
        ));
    }
    match receipt.calls_without_checkpoint {
        0 => {}
        1 => items.push(Item::new(
            "",
            "1 command or edit ran without a checkpoint, so what it changed stays.",
        )),
        more => items.push(Item::new(
            "",
            format!(
                "{more} commands or edits ran without a checkpoint, so what they changed stays."
            ),
        )),
    }
    items
}

/// The places that checkpoints leave out, in rows of at most `width` columns.
pub(crate) fn not_covered_rows(
    not_tracked: &NotTracked,
    width: usize,
    theme: &Theme,
) -> Vec<Vec<Span<'static>>> {
    item_rows(&not_covered(not_tracked), width, theme)
}

fn not_covered(not_tracked: &NotTracked) -> Vec<Item> {
    let NotTracked {
        ignored_folders,
        changed_large_files,
        unreadable_files,
        nested_repositories,
        outside_folders,
        not_known,
        more_paths,
    } = not_tracked;
    [
        (ignored_folders, "ignored by Git"),
        (
            changed_large_files,
            "over the size limit, and changed since",
        ),
        (unreadable_files, "can't be read"),
        (nested_repositories, "a Git repository of its own"),
        (not_known, "not saved yet when a command ran"),
        (outside_folders, "outside the project"),
    ]
    .into_iter()
    .flat_map(|(paths, why)| paths.iter().map(move |path| Item::new(path, why)))
    .chain(Item::more(*more_paths))
    .collect()
}

fn repository_item(change: &RepositoryChange) -> Item {
    let RepositoryChange {
        before,
        now,
        other_references_changed,
    } = change;
    let mut said = Vec::new();
    if before.branch == now.branch && before.commit != now.commit {
        let moved = now.branch.as_ref().map_or_else(
            || "the checked-out commit".to_owned(),
            |branch| format!("branch {branch}"),
        );
        said.push(format!(
            "{moved} moved from {} to {}",
            commit_words(before),
            commit_words(now)
        ));
    } else if before != now {
        said.push(format!(
            "was on {} at {}, and is now on {} at {}",
            branch_words(before),
            commit_words(before),
            branch_words(now),
            commit_words(now)
        ));
    }
    if *other_references_changed {
        said.push("another branch, a tag or a stash changed".to_owned());
    }
    Item::new(".git", said.join("; "))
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

fn outside_item(action: &OutsideAction) -> Item {
    let mut facts = Vec::new();
    if let Some(job) = action.job {
        facts.push(format!("ran as job {job}"));
    }
    if !action.hosts.is_empty() {
        facts.push(format!("reached {}", action.hosts.join(", ")));
    }
    match action.requests_unnamed {
        0 => {}
        1 => facts.push("may have sent 1 request to another host".to_owned()),
        more => facts.push(format!(
            "may have sent up to {more} requests to other hosts"
        )),
    }
    if !action.credentials.is_empty() {
        facts.push(format!("could use {}", action.credentials.join(", ")));
    }
    if action.allowed_when_asked {
        facts.push("was allowed when asked".to_owned());
    }
    if action.cut_off {
        facts.push("was cut off, so it may have changed something outside the project".to_owned());
    }
    Item::new(&folded(&action.command), facts.join("; "))
}

/// A background job that the rewind stops, by its number.
fn stopped_item(stopped: &StoppedJob) -> Item {
    Item::new(&format!("job {}", stopped.job), folded(&stopped.command))
}

/// The first line of a command, with a mark when there are more.
fn folded(command: &str) -> String {
    let command = command.trim();
    match command.split_once('\n') {
        Some((first, _)) => format!("{first} {}", marks::FOLDED),
        None => command.to_owned(),
    }
}

/// A call to an MCP server, by the server's name and the tool's.
fn outside_call_item(call: &OutsideCall) -> Item {
    let done = match call.outcome {
        CallOutcome::NoAnswer => "got no answer, so it may or may not have been done",
        CallOutcome::Failed => "was sent and failed",
        CallOutcome::Done => "was done",
    };
    let asked = if call.allowed_when_asked {
        "was allowed when asked; "
    } else {
        ""
    };
    let called = format!("{} {}", call.server.name, call.server.tool);
    Item::new(&called, format!("{asked}{done}"))
}

/// Why no file was touched. The reason may hold what another program said.
fn untouched_words(why: &FilesUntouched) -> String {
    shown(&untouched_text(why))
}

#[cfg(test)]
mod tests {
    use halter_core::checkpoints::CheckpointFailure;
    use halter_core::event::CalledServer;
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
        told(receipt, "before prompt 2", Tense::Past, width)
    }

    fn told(receipt: &Receipt, place: &str, tense: Tense, width: usize) -> Vec<String> {
        rows(receipt, place, tense, width, &DARK)
            .into_iter()
            .map(|row| {
                let text: String = row.iter().map(|span| span.content.as_ref()).collect();
                text.trim_end().to_owned()
            })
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
    fn a_rewind_is_summed_up_in_a_sentence_or_two() {
        let path = |path: &str| RestoredPath {
            beside_jobs: Vec::new(),
            path: path.to_owned(),
            action: RestoreAction::Removed,
        };
        let mut receipt = empty();
        let both = RewindKind::FilesAndConversation;
        let said = |receipt: &Receipt, kind| summary("before prompt 2", kind, receipt);
        assert_eq!(
            said(&receipt, both),
            "Rewound to before prompt 2. Halter restored no files."
        );
        receipt.restored = vec![path("a")];
        assert_eq!(
            said(&receipt, RewindKind::Files),
            "Rewound the files to before prompt 2. Halter deleted 1 file."
        );
        for action in [RestoreAction::ContentsPutBack, RestoreAction::BroughtBack] {
            let path = "b".to_owned();
            receipt.restored.push(RestoredPath {
                path,
                action,
                beside_jobs: Vec::new(),
            });
        }
        assert_eq!(
            said(&receipt, both),
            "Rewound to before prompt 2. Halter restored 2 files and deleted 1 file."
        );
        receipt.more_left_alone = 2;
        assert_eq!(
            said(&receipt, both),
            "Rewound to before prompt 2. Halter restored 2 files, deleted 1 file and left 2 alone."
        );
        receipt.more_restored = 4;
        assert_eq!(
            said(&receipt, both),
            "Rewound to before prompt 2. Halter restored or deleted 7 files and left 2 alone."
        );
        assert_eq!(
            said(&receipt, RewindKind::Conversation),
            "Rewound the conversation to before prompt 2. The files stay as they are."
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
                format!("Rewound to before prompt 2. Halter restored no files, because {words}.")
            );
        }
        receipt.files_untouched = None;
        receipt.files_unfinished = Some(FilesUntouched::SnapshotGone);
        assert_eq!(
            said(&receipt, both),
            "Rewound to before prompt 2. It was cut off, so some files may not be restored: the \
             checkpoint store no longer has the snapshots."
        );
    }

    #[test]
    fn a_preview_says_what_would_be_done_and_why_no_file_would_change() {
        let path = |path: &str, action| RestoredPath {
            beside_jobs: Vec::new(),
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
        assert_eq!(
            told(&receipt, "before prompt 1", Tense::Future, 80),
            [
                "Halter will restore these files",
                "",
                "   changed   to how it was before prompt 1",
                "   old       recreated, because it was deleted since",
                "",
                "",
                "Halter will delete these files",
                "",
                "   new   it wasn't there before prompt 1",
                "",
                "",
                "Halter will leave these files alone",
                "",
                "   mine   you or another program changed it",
            ]
        );
        assert_eq!(
            told(&receipt, THE_START, Tense::Future, 80)[2],
            "   changed   to how it was at the start"
        );
        let off = Receipt {
            files_untouched: Some(FilesUntouched::CheckpointsOff),
            ..empty()
        };
        assert_eq!(
            told(&off, "before prompt 1", Tense::Future, 80),
            [
                "Halter can't restore the files",
                "",
                "   the session takes no checkpoints",
            ]
        );
        assert_eq!(text(&off, 80), [] as [String; 0], "the summary says it");
    }

    /// A receipt of a rewind that stopped two jobs, beside which files changed.
    fn with_jobs() -> Receipt {
        let stopped = |job, command: &str| StoppedJob {
            job,
            command: command.to_owned(),
        };
        let left = |path: &str, jobs: &[u32]| LeftAlonePath {
            path: path.to_owned(),
            reason: LeftAloneReason::ChangedBesideJobs {
                jobs: jobs.to_vec(),
            },
        };
        Receipt {
            stopped_jobs: vec![stopped(1, "npm run dev"), stopped(3, "make \\\n  watch")],
            restored: vec![RestoredPath {
                path: "src/dates.py".to_owned(),
                action: RestoreAction::ContentsPutBack,
                beside_jobs: vec![1],
            }],
            left_alone: vec![
                left("a.log", &[1]),
                left("b.log", &[1, 3]),
                left("c.log", &[1]),
                LeftAlonePath {
                    path: "mine".to_owned(),
                    reason: LeftAloneReason::ChangedOutsideHalter,
                },
            ],
            left_beside_jobs: 3,
            ..empty()
        }
    }

    #[test]
    fn the_jobs_a_rewind_stops_come_first_and_the_files_beside_them_have_their_own_part() {
        assert_eq!(
            told(&with_jobs(), "before prompt 2", Tense::Future, 100),
            [
                "Halter will stop these background jobs",
                "",
                "   job 1   npm run dev",
                "   job 3   make \\ …",
                "",
                "",
                "Halter will restore these files",
                "",
                "   src/dates.py   to how it was before prompt 2; job 1 ran while it changed",
                "",
                "",
                "Changed while job 1 ran, so left alone",
                "",
                "   a.log   the job, you or another program changed it",
                "   c.log   the job, you or another program changed it",
                "",
                "",
                "Changed while jobs 1 and 3 ran, so left alone",
                "",
                "   b.log   a job, you or another program changed it",
                "",
                "",
                "Halter will leave these files alone",
                "",
                "   mine   you or another program changed it",
            ]
        );
        assert_eq!(
            text(&with_jobs(), 100)[0],
            "Halter stopped these background jobs"
        );
    }

    #[test]
    fn the_sentence_about_a_rewind_ends_with_the_jobs_it_stopped() {
        assert_eq!(
            summary("before prompt 2", RewindKind::Conversation, &with_jobs()),
            "Rewound the conversation to before prompt 2. The files stay as they are. Halter \
             stopped jobs 1 and 3 first."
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
                    beside_jobs: Vec::new(),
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
                "Halter restored these files",
                "",
                "   src/dates.py   to how it was before prompt 2",
                "   tests/old.py   recreated, because it was deleted since",
                "",
                "",
                "Halter deleted these files",
                "",
                "   src/leap.py   it wasn't there before prompt 2",
                "   and 5 more restored or deleted",
                "",
                "",
                "Halter left these files alone",
                "",
                "   a   you or another program changed it",
                "   a   not every checkpoint covers it",
                "   a   it changed while a command was cut off, so the change may not be Halter's",
                "   a   session 9d0e1f2a changed it too",
                "   a   b is in its way, and Halter didn't write that",
                "   a   the sandbox doesn't let Halter write it",
                "   a   it changed during the rewind",
                "   a   it couldn't be written: the disk is full",
                "   and 1 more",
            ]
        );
    }

    #[test]
    fn what_a_rewind_cannot_reach_is_named() {
        let call = |tool: &str, allowed_when_asked, outcome| OutsideCall {
            call_seq: 5,
            server: CalledServer {
                name: "github".to_owned(),
                tool: tool.to_owned(),
                host: None,
            },
            allowed_when_asked,
            outcome,
        };
        let action = |command: &str| OutsideAction {
            job: None,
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
                changed_large_files: vec!["vid\u{202e}\n.mp4".to_owned()],
                unreadable_files: vec!["secret".to_owned()],
                nested_repositories: vec!["vendor/lib/".to_owned()],
                outside_folders: vec!["/tmp/made-up".to_owned()],
                not_known: vec!["src".to_owned()],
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
            outside_calls: vec![
                call("create_issue", true, CallOutcome::Done),
                call("add_comment", false, CallOutcome::NoAnswer),
                call("close_issue", false, CallOutcome::Failed),
            ],
            network_known: false,
            calls_without_checkpoint: 2,
            ..empty()
        };
        assert_eq!(
            text(&receipt, 200),
            [
                "Halter couldn't undo these",
                "",
                "   pip install example   reached pypi.org, example.com; may have sent up to 7 requests to other hosts; could use EXAMPLE_TOKEN",
                "   make \\ …              was allowed when asked; was cut off, so it may have changed something outside the project",
                "   github create_issue   was allowed when asked; was done",
                "   github add_comment    got no answer, so it may or may not have been done",
                "   github close_issue    was sent and failed",
                "   Commands ran without a sandbox, so Halter doesn't know what they reached.",
                "   2 commands or edits ran without a checkpoint, so what they changed stays.",
                "",
                "",
                "Checkpoints don't cover these, so changes in them stayed",
                "",
                "   node_modules/       ignored by Git",
                "   vid\\u{202e}\\n.mp4   over the size limit, and changed since",
                "   secret              can't be read",
                "   vendor/lib/         a Git repository of its own",
                "   src                 not saved yet when a command ran",
                "   /tmp/made-up        outside the project",
                "   and 3 more",
            ]
        );
        let one = Receipt {
            calls_without_checkpoint: 1,
            outside: vec![OutsideAction {
                requests_unnamed: 1,
                ..action("make")
            }],
            ..empty()
        };
        assert_eq!(
            text(&one, 80)[2..],
            [
                "   make   may have sent 1 request to another host",
                "   1 command or edit ran without a checkpoint, so what it changed stays.",
            ]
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
                "branch main moved from 1111111 to 2222222",
            ),
            (
                main.clone(),
                place(None, Some('1')),
                true,
                "was on main at 1111111, and is now on no branch at 1111111; another branch, a tag or a stash changed",
            ),
            (
                place(Some("main"), None),
                main.clone(),
                false,
                "branch main moved from no commit to 1111111",
            ),
            (
                place(None, Some('1')),
                place(None, Some('2')),
                false,
                "the checked-out commit moved from 1111111 to 2222222",
            ),
            (
                main.clone(),
                main.clone(),
                true,
                "another branch, a tag or a stash changed",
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
            let rows = text(&receipt, 200);
            assert_eq!(rows[2..], [format!("   .git   {said}")]);
        }
    }

    #[test]
    fn a_long_reason_goes_on_in_its_own_column_and_a_long_name_has_its_own_rows() {
        let left = |path: &str| LeftAlonePath {
            path: path.to_owned(),
            reason: LeftAloneReason::ChangedOutsideHalter,
        };
        let receipt = Receipt {
            left_alone: vec![left("README.md"), left("src/a/long/way/down/dates.py")],
            ..empty()
        };
        assert_eq!(
            text(&receipt, 40)[2..],
            [
                "   README.md   you or another program",
                "               changed it",
                "   src/a/long/way/down/dates.py",
                "      you or another program changed it",
            ]
        );
    }
}
