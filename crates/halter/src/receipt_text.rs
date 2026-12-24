//! The receipt of a rewind as text for the terminal.

use std::fmt::Write;

use halter_core::receipt::{
    CallOutcome, LeftAloneReason, NotTracked, OutsideAction, Receipt, RepositoryChange,
    RepositoryPlace, RestoreAction, RestoredPath,
};
use halter_core::rewind::untouched_text;

use crate::job_numbers::job_numbers;
use crate::text_log;

/// How wide the column of headings is.
const HEADING_WIDTH: usize = 13;

/// How many folders a row names. The rest are counted.
const FOLDERS_IN_A_ROW: usize = 10;

/// How many characters of a command a row holds.
const COMMAND_CHARACTERS: usize = 100;

/// How many characters of a commit's id a row holds.
const COMMIT_CHARACTERS: usize = 7;

/// The words of a receipt that differ between a rewind that was done and one that was not yet.
struct Words {
    restored: &'static str,
    left_alone: &'static str,
    contents_put_back: &'static str,
    brought_back: &'static str,
    removed: &'static str,
    untouched: &'static str,
    stopped: &'static str,
}

/// What a rewind did, and what it could not do.
pub(crate) fn receipt_text(receipt: &Receipt) -> String {
    let words = Words {
        restored: "restored",
        left_alone: "left alone",
        contents_put_back: "contents put back",
        brought_back: "brought back",
        removed: "removed, created since",
        untouched: "no file was touched",
        stopped: "stopped",
    };
    text(receipt, &words)
}

/// What a rewind would do, and what it could not do.
pub(crate) fn preview_text(receipt: &Receipt) -> String {
    let words = Words {
        restored: "restore",
        left_alone: "leave alone",
        contents_put_back: "contents will be put back",
        brought_back: "deleted since, comes back",
        removed: "created since, will be removed",
        untouched: "no file would be touched",
        stopped: "stop",
    };
    text(receipt, &words)
}

fn text(receipt: &Receipt, words: &Words) -> String {
    let mut out = String::new();
    let jobs: Vec<String> = receipt
        .stopped_jobs
        .iter()
        .map(|stopped| format!("job {}  {}", stopped.job, first_line(&stopped.command)))
        .collect();
    section(&mut out, words.stopped, &jobs);
    if let Some(reason) = &receipt.files_untouched {
        let why = shown(&untouched_text(reason));
        heading(&mut out, "files", &format!("{}: {why}", words.untouched));
    }
    let restored = receipt.restored.len() as u64 + receipt.more_restored;
    if restored > 0 {
        heading(&mut out, words.restored, &files(restored));
        let paths: Vec<String> = receipt
            .restored
            .iter()
            .map(|path| shown(&path.path))
            .collect();
        let widest = paths.iter().map(|path| path.chars().count()).max();
        let width = widest.unwrap_or_default();
        for (path, restored) in paths.iter().zip(&receipt.restored) {
            let done = action_words(restored, words);
            heading(&mut out, "", &format!("{path:<width$}  {done}"));
        }
        more(&mut out, receipt.more_restored);
    }
    let mut named = words.left_alone;
    for (reason, paths) in left_alone_groups(receipt) {
        let count = files(paths.len() as u64);
        heading(&mut out, named, &format!("{count} {reason}"));
        named = "";
        for path in paths {
            heading(&mut out, "", &path);
        }
    }
    more(&mut out, receipt.more_left_alone);
    section(
        &mut out,
        "not tracked",
        &not_tracked_rows(&receipt.not_tracked),
    );
    let moved = receipt.repository.as_ref().map(repository_row);
    section(&mut out, "repository", moved.as_slice());
    let outside = [outside_rows(receipt), outside_call_rows(receipt)].concat();
    section(&mut out, "outside", &outside);
    if receipt.calls_without_checkpoint > 0 {
        let calls = counted(receipt.calls_without_checkpoint.into(), "call");
        let row = format!("{calls} ran without one, so anything changed then stays");
        heading(&mut out, "checkpoints", &row);
    }
    out
}

/// `text` made safe to print in one row. A line break in a name could pass for a row of
/// Halter's own.
fn shown(text: &str) -> String {
    text_log::shown(text)
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

/// Rows of which the first has `name` in the column of headings.
fn section(out: &mut String, name: &str, rows: &[String]) {
    let names = std::iter::once(name).chain(std::iter::repeat(""));
    for (row, name) in rows.iter().zip(names) {
        heading(out, name, row);
    }
}

fn not_tracked_rows(not_tracked: &NotTracked) -> Vec<String> {
    let NotTracked {
        ignored_folders,
        changed_large_files,
        unreadable_files,
        nested_repositories,
        outside_folders,
        not_known,
        more_paths,
    } = not_tracked;
    let mut rows = Vec::new();
    if !ignored_folders.is_empty() {
        let mut named: Vec<String> = ignored_folders
            .iter()
            .take(FOLDERS_IN_A_ROW)
            .map(|folder| format!("{}/", shown(folder)))
            .collect();
        let more = ignored_folders.len() - named.len();
        if more > 0 {
            named.push(format!("and {more} more"));
        }
        rows.push(named.join("   "));
    }
    for (paths, end, why) in [
        (
            changed_large_files,
            "",
            "changed, and is over the size limit",
        ),
        (unreadable_files, "", "can't be read"),
        (nested_repositories, "/", "is a repository of its own"),
        (not_known, "", "wasn't saved yet when a command ran"),
        (outside_folders, "/", "is outside the workspace"),
    ] {
        rows.extend(
            paths
                .iter()
                .map(|path| format!("{}{end}  {why}", shown(path))),
        );
    }
    if *more_paths > 0 {
        rows.push(format!(
            "{more_paths} more that a snapshot had no room for or did not name"
        ));
    }
    rows
}

fn repository_row(repository: &RepositoryChange) -> String {
    let (before, now) = (&repository.before, &repository.now);
    let moved = if before == now {
        "other branches, tags or stashes changed".to_owned()
    } else if before.branch == now.branch {
        let (from, to) = (commit(before), commit(now));
        format!("{} moved from {from} to {to}", branch(now))
    } else {
        let at = |place| format!("{} at {}", branch(place), commit(place));
        format!("{} is now {}", at(before), at(now))
    };
    let others = if before != now && repository.other_references_changed {
        ", other branches, tags or stashes changed"
    } else {
        ""
    };
    format!("{moved}{others}, and Halter leaves .git alone")
}

fn branch(place: &RepositoryPlace) -> String {
    place
        .branch
        .as_deref()
        .map_or_else(|| "no branch".to_owned(), shown)
}

fn commit(place: &RepositoryPlace) -> String {
    let id = place.commit.as_deref().unwrap_or("no commit");
    match place.commit {
        Some(_) => id.chars().take(COMMIT_CHARACTERS).collect(),
        None => id.to_owned(),
    }
}

/// The commands that may have changed something outside the workspace, those with the same facts
/// together, in the order in which each fact first comes.
fn outside_rows(receipt: &Receipt) -> Vec<String> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for action in &receipt.outside {
        let (facts, command) = (outside_facts(action), first_line(&action.command));
        match groups.iter_mut().find(|(known, _)| *known == facts) {
            Some((_, commands)) => commands.push(command),
            None => groups.push((facts, vec![command])),
        }
    }
    let mut rows: Vec<String> = groups
        .into_iter()
        .flat_map(|(facts, commands)| {
            let head = format!("{} {facts}", counted(commands.len() as u64, "command"));
            std::iter::once(head).chain(commands)
        })
        .collect();
    if !receipt.network_known {
        rows.push("commands ran with no sandbox, so what they reached is not known".to_owned());
    }
    rows
}

/// The calls to MCP servers that no rewind takes back, those that ended the same way together, in
/// the order in which each ending first comes.
fn outside_call_rows(receipt: &Receipt) -> Vec<String> {
    let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
    for call in &receipt.outside_calls {
        let ending = match call.outcome {
            CallOutcome::NoAnswer => " that got no answer, so it may or may not have been done",
            CallOutcome::Failed => " that failed",
            CallOutcome::Done => "",
        };
        let tool = shown(&format!("{} {}", call.server.name, call.server.tool));
        match groups.iter_mut().find(|(known, _)| *known == ending) {
            Some((_, calls)) => calls.push(tool),
            None => groups.push((ending, vec![tool])),
        }
    }
    groups
        .into_iter()
        .flat_map(|(ending, calls)| {
            let count = counted(calls.len() as u64, "call");
            std::iter::once(format!("{count} to an MCP server{ending}")).chain(calls)
        })
        .collect()
}

/// What is known of a command, in words that go on after a count.
fn outside_facts(action: &OutsideAction) -> String {
    let mut facts = Vec::new();
    if let Some(job) = action.job {
        facts.push(format!("ran as job {job}"));
    }
    if !action.hosts.is_empty() {
        let hosts: Vec<String> = action.hosts.iter().map(|host| shown(host)).collect();
        facts.push(format!("reached the network: {}", hosts.join(", ")));
    }
    if action.requests_unnamed > 0 {
        let requests = counted(action.requests_unnamed, "request");
        facts.push(format!("sent up to {requests} to hosts not named here"));
    }
    if !action.credentials.is_empty() {
        let names: Vec<String> = action.credentials.iter().map(|name| shown(name)).collect();
        facts.push(format!("held {}", names.join(", ")));
    }
    if action.allowed_when_asked {
        facts.push("allowed when asked".to_owned());
    }
    if action.cut_off {
        facts.push("cut off, so what it reached is not known".to_owned());
    }
    facts.join("; ")
}

/// The first line of a command, as far as it fits a row.
fn first_line(command: &str) -> String {
    let line = command.trim_start().lines().next().unwrap_or_default();
    let mut start: String = line.chars().take(COMMAND_CHARACTERS).collect();
    if start.len() < command.trim().len() {
        start.push_str(" ...");
    }
    shown(&start)
}

pub(crate) fn counted(count: u64, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

/// One line, with `name` in the column of headings.
fn heading(out: &mut String, name: &str, text: &str) {
    // Writing to a string never fails.
    let _ = writeln!(out, "{name:<HEADING_WIDTH$}{text}");
}

fn more(out: &mut String, count: u64) {
    if count > 0 {
        heading(out, "", &format!("and {} more", files(count)));
    }
}

fn files(count: u64) -> String {
    counted(count, "file")
}

fn action_words(path: &RestoredPath, words: &Words) -> String {
    let done = match path.action {
        RestoreAction::ContentsPutBack => words.contents_put_back,
        RestoreAction::BroughtBack => words.brought_back,
        RestoreAction::Removed => words.removed,
    };
    match path.beside_jobs.as_slice() {
        [] => done.to_owned(),
        jobs => format!("{done}, {} ran while it changed", job_numbers(jobs)),
    }
}

/// The paths a rewind leaves alone, those with the same reason together, in the order in which
/// each reason first comes.
fn left_alone_groups(receipt: &Receipt) -> Vec<(String, Vec<String>)> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for left in &receipt.left_alone {
        let reason = reason_words(&left.reason);
        let path = shown(&left.path);
        match groups.iter_mut().find(|(known, _)| *known == reason) {
            Some((_, paths)) => paths.push(path),
            None => groups.push((reason, vec![path])),
        }
    }
    groups
}

/// Why paths are left alone, in words that go on after their count.
fn reason_words(reason: &LeftAloneReason) -> String {
    match reason {
        LeftAloneReason::ChangedOutsideHalter => "changed outside Halter".to_owned(),
        LeftAloneReason::CoverageChanged => {
            "moved in or out of what a checkpoint covers".to_owned()
        }
        LeftAloneReason::CutOff => {
            "changed while a command was cut off (--include-interrupted puts them back)".to_owned()
        }
        LeftAloneReason::ChangedBesideJobs { jobs } => {
            let jobs = job_numbers(jobs);
            format!("changed while {jobs} ran (--with-job-changes puts them back)")
        }
        LeftAloneReason::OtherSession { session_id } => {
            format!("changed while session {session_id} was at work")
        }
        LeftAloneReason::Blocked { by } => format!("blocked by {}", shown(by)),
        LeftAloneReason::RefusedByBoundary => "protected by the boundary".to_owned(),
        LeftAloneReason::ChangedDuringRewind => "changed while the rewind ran".to_owned(),
        LeftAloneReason::WriteFailed { problem } => {
            format!("not written: {}", shown(problem))
        }
    }
}

#[cfg(test)]
mod tests {
    use halter_core::receipt::{FilesUntouched, LeftAlonePath, StoppedJob};

    use halter_core::event::CalledServer;
    use halter_core::receipt::OutsideCall;

    use super::*;

    fn quiet() -> Receipt {
        Receipt {
            network_known: true,
            ..Receipt::default()
        }
    }

    fn place(branch: Option<&str>, commit: Option<&str>) -> RepositoryPlace {
        RepositoryPlace {
            branch: branch.map(str::to_owned),
            commit: commit.map(str::to_owned),
        }
    }

    fn call(tool: &str, outcome: CallOutcome) -> OutsideCall {
        OutsideCall {
            call_seq: 2,
            server: CalledServer {
                name: "github".to_owned(),
                tool: tool.to_owned(),
                host: None,
            },
            allowed_when_asked: true,
            outcome,
        }
    }

    fn command(command: &str) -> OutsideAction {
        OutsideAction {
            call_seq: 1,
            command: command.to_owned(),
            job: None,
            hosts: Vec::new(),
            requests_unnamed: 0,
            credentials: Vec::new(),
            allowed_when_asked: false,
            cut_off: false,
        }
    }

    #[test]
    fn a_receipt_shows_every_part_that_has_something_to_say() {
        let restored = |path: &str, action| RestoredPath {
            path: path.to_owned(),
            action,
            beside_jobs: Vec::new(),
        };
        let left = |path: &str, reason| LeftAlonePath {
            path: path.to_owned(),
            reason,
        };
        let pip = || OutsideAction {
            hosts: vec!["pypi.org".to_owned()],
            ..command("pip install python-dateutil")
        };
        let receipt = Receipt {
            restored: vec![
                restored("src/dates.py", RestoreAction::ContentsPutBack),
                restored("src/leap.py", RestoreAction::Removed),
            ],
            more_restored: 1,
            left_alone: vec![
                left("README.md", LeftAloneReason::ChangedOutsideHalter),
                left("key\u{1b}[2J", LeftAloneReason::RefusedByBoundary),
                left("notes.md", LeftAloneReason::ChangedOutsideHalter),
            ],
            more_left_alone: 2,
            not_tracked: NotTracked {
                ignored_folders: vec!["node_modules".to_owned(), ".pytest_cache".to_owned()],
                changed_large_files: vec!["data.bin".to_owned()],
                unreadable_files: vec!["key".to_owned()],
                nested_repositories: vec!["vendor\nrestored\t9 files".to_owned()],
                outside_folders: vec!["/var/cache".to_owned()],
                not_known: vec!["src".to_owned()],
                more_paths: 3,
            },
            repository: Some(RepositoryChange {
                before: place(Some("main"), Some("3f2a91c4d5e6")),
                now: place(Some("main"), Some("9c1d0e4a5b6c")),
                other_references_changed: true,
            }),
            outside: vec![
                pip(),
                OutsideAction {
                    credentials: vec!["DEPLOY_TOKEN".to_owned()],
                    requests_unnamed: 2,
                    allowed_when_asked: true,
                    cut_off: true,
                    ..command("./deploy.sh <<END\nnow\nEND")
                },
                pip(),
            ],
            outside_calls: vec![
                call("create_issue", CallOutcome::Done),
                call("add_comment", CallOutcome::NoAnswer),
                call("create_issue", CallOutcome::Done),
                call("close_issue", CallOutcome::Failed),
            ],
            calls_without_checkpoint: 1,
            ..quiet()
        };
        assert_eq!(
            receipt_text(&receipt),
            "\
restored     3 files
             src/dates.py  contents put back
             src/leap.py   removed, created since
             and 1 file more
left alone   2 files changed outside Halter
             README.md
             notes.md
             1 file protected by the boundary
             key\\u{1b}[2J
             and 2 files more
not tracked  node_modules/   .pytest_cache/
             data.bin  changed, and is over the size limit
             key  can't be read
             vendor\\nrestored\\t9 files/  is a repository of its own
             src  wasn't saved yet when a command ran
             /var/cache/  is outside the workspace
             3 more that a snapshot had no room for or did not name
repository   main moved from 3f2a91c to 9c1d0e4, other branches, tags or stashes changed, and Halter leaves .git alone
outside      2 commands reached the network: pypi.org
             pip install python-dateutil
             pip install python-dateutil
             1 command sent up to 2 requests to hosts not named here; held DEPLOY_TOKEN; allowed when asked; cut off, so what it reached is not known
             ./deploy.sh <<END ...
             2 calls to an MCP server
             github create_issue
             github create_issue
             1 call to an MCP server that got no answer, so it may or may not have been done
             github add_comment
             1 call to an MCP server that failed
             github close_issue
checkpoints  1 call ran without one, so anything changed then stays
"
        );
    }

    #[test]
    fn a_receipt_names_the_jobs_that_stopped_and_what_changed_beside_them() {
        let receipt = Receipt {
            stopped_jobs: vec![StoppedJob {
                job: 2,
                command: "npm run dev\n--port 5173".to_owned(),
            }],
            restored: vec![RestoredPath {
                path: "src/dates.py".to_owned(),
                action: RestoreAction::Removed,
                beside_jobs: vec![1, 2],
            }],
            left_alone: vec![LeftAlonePath {
                path: "dev.log".to_owned(),
                reason: LeftAloneReason::ChangedBesideJobs { jobs: vec![2] },
            }],
            left_beside_jobs: 1,
            outside: vec![OutsideAction {
                job: Some(2),
                hosts: vec!["pypi.org".to_owned()],
                ..command("npm run dev")
            }],
            ..quiet()
        };
        assert_eq!(
            receipt_text(&receipt),
            "\
stopped      job 2  npm run dev ...
restored     1 file
             src/dates.py  removed, created since, jobs 1 and 2 ran while it changed
left alone   1 file changed while job 2 ran (--with-job-changes puts them back)
             dev.log
outside      1 command ran as job 2; reached the network: pypi.org
             npm run dev
"
        );
        assert!(preview_text(&receipt).starts_with("stop         job 2  npm run dev ...\n"));
    }

    #[test]
    fn a_receipt_with_nothing_to_say_is_empty() {
        assert_eq!(receipt_text(&quiet()), "");
        assert_eq!(preview_text(&quiet()), "");
    }

    #[test]
    fn what_reached_the_network_is_told_also_when_no_file_was_touched() {
        let receipt = Receipt {
            files_untouched: Some(FilesUntouched::CheckpointsOff),
            network_known: false,
            ..Receipt::default()
        };
        assert_eq!(
            preview_text(&receipt),
            "files        no file would be touched: the session takes no checkpoints\n\
             outside      commands ran with no sandbox, so what they reached is not known\n"
        );
    }

    #[test]
    fn a_repository_row_says_how_it_moved() {
        let row = |before, now| {
            repository_row(&RepositoryChange {
                before,
                now,
                other_references_changed: true,
            })
        };
        let main = || place(Some("main"), Some("1111111222"));
        assert_eq!(
            row(main(), main()),
            "other branches, tags or stashes changed, and Halter leaves .git alone"
        );
        assert_eq!(
            row(place(Some("new"), None), place(None, Some("2222222333"))),
            "new at no commit is now no branch at 2222222, other branches, tags or stashes changed, and \
             Halter leaves .git alone"
        );
    }

    #[test]
    fn a_row_names_ten_folders_and_counts_the_rest() {
        let folders = |count: usize| NotTracked {
            ignored_folders: (0..count).map(|number| number.to_string()).collect(),
            ..NotTracked::default()
        };
        let ten = "0/   1/   2/   3/   4/   5/   6/   7/   8/   9/";
        assert_eq!(not_tracked_rows(&folders(10)), [ten]);
        let row = format!("{ten}   and 2 more");
        assert_eq!(not_tracked_rows(&folders(12)), [row]);
    }

    #[test]
    fn a_long_command_is_cut_at_its_first_line_or_100_characters() {
        let long = "x".repeat(100);
        assert_eq!(first_line(&format!("  {long}\n")), long);
        assert_eq!(first_line(&format!("{long}y")), format!("{long} ..."));
        assert_eq!(first_line("\nmake\nmake test"), "make ...");
    }
}
