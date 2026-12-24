//! What the model is told after a rewind: where the disk is not as the conversation says.
//!
//! Each kind of rewind has a prompt file. A paragraph of it that names something in braces is
//! left out when there is nothing to name, and with no such paragraph left there is no message.

use std::fmt::Display;

use crate::receipt::{
    CallOutcome, FilesUntouched, LeftAlonePath, LeftAloneReason, NotTracked, OutsideAction,
    OutsideCall, Receipt, RepositoryChange, RepositoryPlace,
};
use crate::rewind::untouched_text;
use crate::rewind_plan::ChangedBySession;

pub(crate) const FILES_AND_CONVERSATION_TEXT: &str =
    include_str!("../prompt/rewind_files_and_conversation.md");
pub(crate) const CONVERSATION_TEXT: &str = include_str!("../prompt/rewind_conversation.md");
pub(crate) const FILES_TEXT: &str = include_str!("../prompt/rewind_files.md");
pub(crate) const UNFINISHED_TEXT: &str = include_str!("../prompt/rewind_unfinished.md");

/// How many names each list of a message holds. The rest are counted.
const NAMES_IN_A_MESSAGE: usize = 50;

/// How many characters of a command a message holds.
const COMMAND_CHARACTERS: usize = 200;

/// What stands for the names that no snapshot could tell.
const NOT_COVERED_UNREAD: &str = "files in ignored folders, large files, other repositories and \
    the git repository itself, none of which can be listed now";

/// What a message can name, by its name in the prompt files.
type Named = Vec<(&'static str, Option<String>)>;

/// The message after a rewind that put back files and took back the conversation. `commands` is
/// how many commands ran after its target, and `jobs` names the background jobs that were running
/// there.
pub(super) fn after_files_and_conversation(
    receipt: &Receipt,
    commands: u32,
    jobs: &[String],
) -> Option<String> {
    let (beside_jobs, left): (Vec<_>, Vec<_>) = receipt
        .left_alone
        .iter()
        .partition(|left| matches!(left.reason, LeftAloneReason::ChangedBesideJobs { .. }));
    let more_beside_jobs = receipt.left_beside_jobs - beside_jobs.len() as u64;
    let more_left = receipt.more_left_alone - more_beside_jobs;
    let paths_named = |paths: Vec<&LeftAlonePath>, more| {
        list(paths.into_iter().map(|left| quoted(&left.path)), more)
    };
    let mut named = vec![
        ("jobs", job_names(jobs)),
        ("left_alone", paths_named(left, more_left)),
        (
            "changed_beside_jobs",
            paths_named(beside_jobs, more_beside_jobs),
        ),
        ("not_tracked", not_tracked(&receipt.not_tracked)),
        ("repository", receipt.repository.as_ref().map(moved)),
        (
            "calls_without_checkpoint",
            count(receipt.calls_without_checkpoint, "call"),
        ),
    ];
    named.extend(done_outside(receipt, commands));
    filled(FILES_AND_CONVERSATION_TEXT, &named)
}

/// The message after a rewind that took back the conversation and put back no file.
pub(super) fn after_conversation(
    changed: &ChangedBySession,
    receipt: &Receipt,
    commands: u32,
    jobs: &[String],
) -> Option<String> {
    let paths = changed.paths.iter().map(quoted);
    let beside_jobs = changed.beside_jobs.iter().map(quoted);
    let unread = changed.not_covered_unread;
    let unread = unread.then(|| NOT_COVERED_UNREAD.to_owned());
    let not_covered = not_tracked(&changed.not_tracked).into_iter().chain(unread);
    let mut named = vec![
        ("jobs", job_names(jobs)),
        ("changed", list(paths, 0)),
        ("changed_beside_jobs", list(beside_jobs, 0)),
        ("not_tracked", list(not_covered, 0)),
        ("repository", changed.repository.as_ref().map(moved)),
        (
            "calls_without_checkpoint",
            count(changed.calls_without_checkpoint, "call"),
        ),
    ];
    named.extend(done_outside(receipt, commands));
    filled(CONVERSATION_TEXT, &named)
}

/// The message after a rewind that put back files and left the conversation as it is.
pub(super) fn after_files(receipt: &Receipt) -> Option<String> {
    let restored = receipt.restored.iter().map(|path| quoted(&path.path));
    let restored = list(restored, receipt.more_restored);
    filled(FILES_TEXT, &[("restored", restored)])
}

/// The message after a rewind whose files could not be finished for this `reason`.
pub(super) fn after_unfinished_files(
    reason: &FilesUntouched,
    receipt: &Receipt,
    commands: u32,
    jobs: &[String],
) -> Option<String> {
    let mut named = vec![
        ("reason", Some(quoted(untouched_text(reason)))),
        ("jobs", job_names(jobs)),
    ];
    named.extend(done_outside(receipt, commands));
    filled(UNFINISHED_TEXT, &named)
}

fn job_names(jobs: &[String]) -> Option<String> {
    list(jobs.iter().map(quoted), 0)
}

fn done_outside(receipt: &Receipt, commands: u32) -> Named {
    let unwatched = if receipt.network_known { 0 } else { commands };
    vec![
        ("outside", list(receipt.outside.iter().map(action), 0)),
        (
            "outside_calls",
            list(receipt.outside_calls.iter().map(outside_call), 0),
        ),
        ("unwatched_commands", count(unwatched, "command")),
    ]
}

/// The paragraphs of `template` with what `named` holds in the place of its name.
fn filled(template: &str, named: &[(&str, Option<String>)]) -> Option<String> {
    let mut names_something = false;
    let paragraphs: Vec<String> = template
        .trim_end()
        .split("\n\n")
        .filter_map(|paragraph| {
            let found = named
                .iter()
                .map(|(name, text)| (format!("{{{name}}}"), text))
                .find(|(slot, _)| paragraph.contains(slot));
            let Some((slot, text)) = found else {
                return Some(paragraph.to_owned());
            };
            let text = text.as_ref()?;
            names_something = true;
            Some(paragraph.replace(&slot, text))
        })
        .collect();
    names_something.then(|| paragraphs.join("\n\n"))
}

/// The first names of a list with commas between them, or none when it is empty. `more` is how
/// many the list has left out already.
fn list(names: impl Iterator<Item = String>, more: u64) -> Option<String> {
    let mut names: Vec<String> = names.collect();
    let more = more + names.len().saturating_sub(NAMES_IN_A_MESSAGE) as u64;
    names.truncate(NAMES_IN_A_MESSAGE);
    if more > 0 {
        names.push(format!("and {more} more"));
    }
    (!names.is_empty()).then(|| names.join(", "))
}

/// A name as a JSON string. Someone else may have chosen it, so a line break or a quote in it
/// must not pass for Halter's own text.
pub(crate) fn quoted(name: impl Display) -> String {
    line_ends_written_out(&serde_json::Value::from(name.to_string()).to_string())
}

/// `text` that holds JSON strings, with the line ends that JSON lets stand in one written out. It
/// still reads as the same JSON.
pub(crate) fn line_ends_written_out(text: &str) -> String {
    text.replace('\u{85}', "\\u0085")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn count(count: impl Into<u64>, noun: &str) -> Option<String> {
    match count.into() {
        0 => None,
        1 => Some(format!("1 {noun}")),
        count => Some(format!("{count} {noun}s")),
    }
}

fn not_tracked(not_tracked: &NotTracked) -> Option<String> {
    let NotTracked {
        ignored_folders,
        changed_large_files,
        unreadable_files,
        nested_repositories,
        outside_folders,
        not_known,
        more_paths,
    } = not_tracked;
    let names = changed_large_files
        .iter()
        .chain(unreadable_files)
        .chain(nested_repositories)
        .chain(not_known)
        .chain(ignored_folders)
        .chain(outside_folders);
    list(names.map(quoted), *more_paths)
}

fn moved(repository: &RepositoryChange) -> String {
    let place = |place: &RepositoryPlace| {
        let branch = place.branch.as_ref().map_or_else(
            || "no branch".to_owned(),
            |branch| format!("branch {}", quoted(branch)),
        );
        let commit = place.commit.as_deref().unwrap_or("no commit");
        format!("{branch} at {commit}")
    };
    let (before, now) = (place(&repository.before), place(&repository.now));
    let mut text = if before == now {
        format!("it is on {now} as before")
    } else {
        format!("it was on {before} and is on {now}")
    };
    if repository.other_references_changed {
        text.push_str(", and other branches, tags or stashes changed");
    }
    text
}

fn action(action: &OutsideAction) -> String {
    let mut command: String = action.command.chars().take(COMMAND_CHARACTERS).collect();
    if command.len() < action.command.len() {
        command.push_str("...");
    }
    let mut facts = Vec::new();
    if let Some(hosts) = list(action.hosts.iter().cloned(), 0) {
        facts.push(format!("reached {hosts}"));
    }
    if let Some(requests) = count(action.requests_unnamed, "request") {
        facts.push(format!(
            "sent up to {requests} to hosts that aren't named here"
        ));
    }
    if action.cut_off {
        facts.push("was cut off, so the hosts it reached aren't known".to_owned());
    }
    if facts.is_empty() {
        return quoted(command);
    }
    format!("{} ({})", quoted(command), facts.join(", "))
}

fn outside_call(call: &OutsideCall) -> String {
    let named = quoted(format!("{} on {}", call.server.tool, call.server.name));
    match call.outcome {
        CallOutcome::NoAnswer => {
            format!("{named} (got no answer, so it may or may not have been done)")
        }
        CallOutcome::Failed => format!("{named} (failed)"),
        CallOutcome::Done => named,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::CalledServer;
    use crate::receipt::{RestoreAction, RestoredPath};
    use crate::workspace_path::WorkspacePath;

    fn quiet() -> Receipt {
        Receipt {
            network_known: true,
            ..Receipt::default()
        }
    }

    fn left(path: &str) -> LeftAlonePath {
        LeftAlonePath {
            path: path.to_owned(),
            reason: LeftAloneReason::ChangedOutsideHalter,
        }
    }

    fn changed_beside_a_job(path: &str) -> LeftAlonePath {
        LeftAlonePath {
            path: path.to_owned(),
            reason: LeftAloneReason::ChangedBesideJobs { jobs: vec![1] },
        }
    }

    fn place(branch: Option<&str>, commit: Option<&str>) -> RepositoryPlace {
        RepositoryPlace {
            branch: branch.map(str::to_owned),
            commit: commit.map(str::to_owned),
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

    fn call(tool: &str, outcome: CallOutcome) -> OutsideCall {
        OutsideCall {
            call_seq: 1,
            server: CalledServer {
                name: "github".to_owned(),
                tool: tool.to_owned(),
                host: None,
            },
            allowed_when_asked: false,
            outcome,
        }
    }

    #[test]
    fn a_rewind_that_leaves_the_disk_as_the_conversation_says_has_no_message() {
        let put_back = Receipt {
            restored: vec![RestoredPath {
                path: "a".to_owned(),
                action: RestoreAction::Removed,
                beside_jobs: Vec::new(),
            }],
            ..quiet()
        };
        assert_eq!(after_files_and_conversation(&put_back, 3, &[]), None);
        let nothing_changed = ChangedBySession::default();
        assert_eq!(after_conversation(&nothing_changed, &quiet(), 3, &[]), None);
        assert_eq!(after_files(&quiet()), None);
    }

    #[test]
    fn the_message_names_all_that_is_not_as_the_conversation_says() {
        let receipt = Receipt {
            left_alone: vec![
                left("a.py"),
                changed_beside_a_job("log.txt"),
                left("b\n\"c"),
            ],
            more_left_alone: 9,
            left_beside_jobs: 5,
            not_tracked: NotTracked {
                ignored_folders: vec!["build".to_owned()],
                changed_large_files: vec!["big.bin".to_owned()],
                unreadable_files: vec!["key".to_owned()],
                nested_repositories: vec!["vendor".to_owned()],
                outside_folders: vec!["/var/cache".to_owned()],
                not_known: vec!["src".to_owned()],
                more_paths: 3,
            },
            repository: Some(RepositoryChange {
                before: place(Some("main"), Some("1111")),
                now: place(None, Some("2222")),
                other_references_changed: true,
            }),
            outside: vec![
                OutsideAction {
                    hosts: vec!["pypi.org".to_owned(), "files.example".to_owned()],
                    requests_unnamed: 4,
                    ..command("pip install x")
                },
                OutsideAction {
                    cut_off: true,
                    ..command("./deploy")
                },
                command("npm publish"),
            ],
            outside_calls: vec![
                call("create_issue", CallOutcome::Done),
                call("add_comment", CallOutcome::NoAnswer),
                call("close_issue", CallOutcome::Failed),
            ],
            calls_without_checkpoint: 2,
            network_known: false,
            ..Receipt::default()
        };
        let jobs = ["job 1 (npm run dev)".to_owned(), "job 2 (make)".to_owned()];
        assert_eq!(
            after_files_and_conversation(&receipt, 1, &jobs).unwrap(),
            r#"The user took this session back to this point. The conversation that came after it is gone, and the files that Halter had changed since then are as they were here. Not everything is, though:

These background jobs were running at this point, and Halter has stopped them or they have ended since: "job 1 (npm run dev)", "job 2 (make)"

These files stay as they are now, because someone else changed them too or they could not be put back: "a.py", "b\n\"c", and 5 more

These files stay as they are now, because they changed while a background job ran and Halter can't tell who changed them: "log.txt", and 4 more

No checkpoint holds these, so they may have changed: "big.bin", "key", "vendor", "src", "build", "/var/cache", and 3 more

The git repository was not taken back: it was on branch "main" at 1111 and is on no branch at 2222, and other branches, tags or stashes changed

2 calls ran after this point without a checkpoint, so anything changed then is still there.

These commands ran after this point, and what they did outside the workspace is still done: "pip install x" (reached pypi.org, files.example, sent up to 4 requests to hosts that aren't named here), "./deploy" (was cut off, so the hosts it reached aren't known), "npm publish"

These calls went to MCP servers after this point, and what they did outside the workspace is still done: "create_issue on github", "add_comment on github" (got no answer, so it may or may not have been done), "close_issue on github" (failed)

1 command ran after this point with no sandbox, so what was done outside the workspace isn't known.

Look at a file again before you rely on what this conversation says about it."#
        );
    }

    #[test]
    fn a_conversation_that_went_back_alone_hears_which_files_changed() {
        let changed = ChangedBySession {
            paths: vec![WorkspacePath::new("a.py").unwrap()],
            beside_jobs: vec![WorkspacePath::new("log.txt").unwrap()],
            calls_without_checkpoint: 1,
            not_tracked: NotTracked {
                ignored_folders: vec!["build".to_owned()],
                ..NotTracked::default()
            },
            repository: Some(RepositoryChange {
                before: place(Some("main"), Some("1111")),
                now: place(Some("main"), Some("2222")),
                other_references_changed: false,
            }),
            not_covered_unread: false,
        };
        let jobs = ["job 1 (make)".to_owned()];
        assert_eq!(
            after_conversation(&changed, &quiet(), 1, &jobs).unwrap(),
            r#"The user took this session back to this point. The conversation that came after it is gone, but the files were not put back.

These background jobs were running at this point, and Halter has stopped them or they have ended since: "job 1 (make)"

Halter changed these files after this point, and they still hold those changes: "a.py"

These files changed after this point while a background job ran, and Halter can't tell who changed them: "log.txt"

No checkpoint holds these, so they may have changed: "build"

The git repository was not taken back. This is how it had moved when the last call ended: it was on branch "main" at 1111 and is on branch "main" at 2222

1 call ran after this point without a checkpoint, so anything changed then is still there and isn't named here.

Look at a file again before you rely on what this conversation says about it."#
        );
    }

    #[test]
    fn what_the_snapshots_could_not_tell_is_told_as_not_known() {
        let changed = ChangedBySession {
            not_tracked: NotTracked {
                outside_folders: vec!["/srv/data".to_owned()],
                ..NotTracked::default()
            },
            not_covered_unread: true,
            ..ChangedBySession::default()
        };
        let message = after_conversation(&changed, &quiet(), 1, &[]).unwrap();
        let told = format!("may have changed: \"/srv/data\", {NOT_COVERED_UNREAD}\n");
        assert!(message.contains(&told), "{message}");
    }

    #[test]
    fn a_rewind_that_could_not_be_finished_is_told_as_one() {
        let reason = FilesUntouched::SnapshotGone;
        let jobs = ["job 1 (make)".to_owned()];
        assert_eq!(
            after_unfinished_files(&reason, &quiet(), 1, &jobs).unwrap(),
            r#"The user put files in the workspace back to how they were at an earlier point of this session. Halter was cut off before it was done and could not finish, so some files may be as they were then and others are not.

It could not finish for this reason: "the checkpoint store no longer has the snapshots"

These background jobs were running at that point, and Halter has stopped them or they have ended since: "job 1 (make)"

Look at a file again before you rely on what this conversation says about it."#
        );
    }

    #[test]
    fn a_list_names_50_and_counts_the_rest() {
        let receipt = Receipt {
            restored: (0..52)
                .map(|number| RestoredPath {
                    beside_jobs: Vec::new(),
                    path: format!("file-{number}"),
                    action: RestoreAction::Removed,
                })
                .collect(),
            more_restored: 3,
            ..quiet()
        };
        let message = after_files(&receipt).unwrap();
        assert!(message.contains(r#""file-49", and 5 more"#), "{message}");
        let receipt = Receipt {
            restored: receipt.restored[..50].to_vec(),
            ..quiet()
        };
        let message = after_files(&receipt).unwrap();
        assert!(message.contains("\"file-49\"\n"), "{message}");
    }

    #[test]
    fn a_repository_that_only_moved_elsewhere_is_said_to_be_where_it_was() {
        let here = || place(Some("main"), None);
        let change = RepositoryChange {
            before: here(),
            now: here(),
            other_references_changed: true,
        };
        assert_eq!(
            moved(&change),
            "it is on branch \"main\" at no commit as before, and other branches, tags or \
             stashes changed"
        );
    }

    #[test]
    fn a_long_command_is_cut() {
        assert_eq!(action(&command(&"é".repeat(200))), quoted("é".repeat(200)));
        let cut = format!("{}...", "é".repeat(200));
        assert_eq!(action(&command(&"é".repeat(201))), quoted(cut));
    }
}
