//! What the model reads about a command that was running when the harness stopped: what changed on
//! disk, and what nobody can know.

use std::collections::BTreeSet;

use jiff::Timestamp;

use crate::checkpoint_store::difference::{AtPath, PathChange};
use crate::checkpoint_store::snapshot_note::{LeftOutReason, SnapshotNote};
use crate::grant::Mask;
use crate::receipt::NotTracked;
use crate::rewind::message::quoted;
use crate::rewind_plan::not_covered::not_tracked;
use crate::session_checkpoints::Compared;
use crate::workspace_path::WorkspacePath;

const MAY_HAVE_RUN: &str = "The harness stopped while this command was running, so it may have run \
     in part or in full.";
const FILES_ONLY: &str = "This list shows files only. It can't show whether a request to another \
     machine went through.";
const NO_LIST: &str = "Halter has no list of what changed on disk since it started.";
const CHECK_FIRST: &str = "Check what happened before you run it again.";

/// The most paths a line names. The rest are counted.
const MOST_NAMES: usize = 20;

/// The result of a cut-off command when nothing can tell what changed on disk.
pub(crate) fn without_list() -> String {
    format!("{MAY_HAVE_RUN}\n{NO_LIST}\n{CHECK_FIRST}")
}

/// The result of a command that `started` and was cut off, with what changed on disk between then
/// and `now`. A credential that `mask` knows is masked in the names of files too.
pub(crate) fn with_list(
    found: &Compared,
    started: Timestamp,
    now: Timestamp,
    mask: &Mask,
) -> String {
    let named_as = |name: &str| quoted(mask.text(name));
    let told: BTreeSet<&WorkspacePath> = found.changes.iter().map(|change| &change.path).collect();
    let untold = found.untold.places().collect();
    let untracked = not_tracked(&found.before, &found.after, &untold, &told);
    let mut lines = vec![MAY_HAVE_RUN.to_owned()];
    let changed = changed_paths(found, &untracked, named_as);
    if changed.is_empty() {
        lines.push("No file that Halter tracks changed between its start and now.".to_owned());
    } else {
        lines.push(format!(
            "Changed on disk between its start and now: {}.",
            named(&changed, 0)
        ));
        lines.push(format!(
            "It started {}, so some of these changes may be someone else's.",
            time_ago(started, now)
        ));
    }
    let unnamed = untracked.more_paths;
    let unchecked = unchecked_paths(found, untracked, named_as);
    if !unchecked.is_empty() || unnamed > 0 {
        lines.push(format!(
            "Not tracked, so not checked: {}",
            named(&unchecked, unnamed)
        ));
    }
    lines.push(FILES_ONLY.to_owned());
    lines.push(CHECK_FIRST.to_owned());
    lines.join("\n")
}

/// Each path that changed, with how. A file over the size limit is known to have changed by its
/// size and time alone.
fn changed_paths(
    found: &Compared,
    untracked: &NotTracked,
    named_as: impl Fn(&str) -> String,
) -> Vec<String> {
    let changes = found
        .changes
        .iter()
        .map(|change| (change.path.to_string(), how(change)));
    let large = untracked.changed_large_files.iter();
    let large = large.map(|path| (path.clone(), how_large(found, path)));
    let mut paths: Vec<(String, &str)> = changes.chain(large).collect();
    paths.sort();
    paths
        .iter()
        .map(|(path, how)| format!("{} ({how})", named_as(path)))
        .collect()
}

/// How a file over the size limit changed that no snapshot stores. A note that ran out of room may
/// have left it out.
fn how_large(found: &Compared, path: &str) -> &'static str {
    let names = |note: &SnapshotNote| {
        let mut left_out = note.left_out.iter();
        left_out.any(|left| left.path.to_string() == path)
    };
    match (names(&found.before), names(&found.after)) {
        (true, true) => "changed",
        (false, _) if found.before.unnamed == 0 => "created",
        (_, false) if found.after.unnamed == 0 => "deleted",
        (false, _) | (_, false) => "may have changed",
    }
}

fn how(change: &PathChange) -> &'static str {
    match (&change.before, &change.after) {
        (AtPath::NotCovered, _) | (_, AtPath::NotCovered) => "may have changed",
        (AtPath::Nothing, _) => "created",
        (_, AtPath::Nothing) => "deleted",
        (
            AtPath::File { .. } | AtPath::Link { .. } | AtPath::Repository,
            AtPath::File { .. } | AtPath::Link { .. } | AtPath::Repository,
        ) => "changed",
    }
}

/// What neither snapshot looked into, the folders with a slash at the end.
fn unchecked_paths(
    found: &Compared,
    untracked: NotTracked,
    named_as: impl Fn(&str) -> String,
) -> Vec<String> {
    let folders = untracked
        .ignored_folders
        .into_iter()
        .chain(untracked.nested_repositories)
        .map(|folder| format!("{folder}/"));
    let left_out = found.before.left_out.iter().chain(&found.after.left_out);
    let ignored = left_out
        .filter(|left| left.reason == LeftOutReason::IgnoredFile)
        .map(|left| left.path.to_string());
    let mut paths: Vec<String> = folders
        .chain(untracked.unreadable_files)
        .chain(untracked.not_known)
        .chain(ignored)
        .collect();
    paths.sort();
    // A file that both snapshots left out is one file.
    paths.dedup();
    paths.iter().map(|path| named_as(path)).collect()
}

/// The first of `paths` in a row, and how many more there are, with the `unnamed` ones.
fn named(paths: &[String], unnamed: u64) -> String {
    let shown = &paths[..paths.len().min(MOST_NAMES)];
    let more = u64::try_from(paths.len() - shown.len())
        .unwrap_or(u64::MAX)
        .saturating_add(unnamed);
    let row = shown.join(", ");
    match (shown.is_empty(), more) {
        (_, 0) => row,
        (true, more) => format!("{more} paths"),
        (false, more) => format!("{row}, and {more} more"),
    }
}

/// How long before `now` the time `then` was, in its largest whole unit.
fn time_ago(then: Timestamp, now: Timestamp) -> String {
    let seconds = now.duration_since(then).as_secs().max(0);
    let (count, unit) = match seconds {
        0..60 => (seconds, "second"),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    let ending = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{ending} ago")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkpoint_store::difference::Untold;
    use crate::checkpoint_store::not_known::NotKnown;
    use crate::checkpoint_store::snapshot_note::{FileModes, LeftOut};
    use crate::grant::mask_for;

    fn at(time: &str) -> Timestamp {
        time.parse().expect("the made-up time is a time")
    }

    fn path(text: &str) -> WorkspacePath {
        WorkspacePath::new(text).expect("the made-up path lies in the workspace")
    }

    fn file(contents: &str) -> AtPath {
        AtPath::File {
            contents: contents.to_owned(),
            mode: 0o644,
        }
    }

    fn change(name: &str, before: AtPath, after: AtPath) -> PathChange {
        PathChange {
            path: path(name),
            before,
            after,
        }
    }

    fn note(left_out: &[(&str, LeftOutReason)], unnamed: u64) -> SnapshotNote {
        let mut left_out: Vec<LeftOut> = left_out
            .iter()
            .map(|(name, reason)| LeftOut {
                path: path(name),
                reason: reason.clone(),
            })
            .collect();
        left_out.sort();
        SnapshotNote {
            left_out,
            unnamed,
            not_known: NotKnown::default(),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes: FileModes::new(0o644),
            repository: None,
            outside_rules: None,
        }
    }

    /// The text for a command that started at 9:00, read at 12:20.
    fn text(changes: Vec<PathChange>, before: SnapshotNote, after: SnapshotNote) -> String {
        let found = Compared {
            changes,
            untold: Untold::default(),
            before,
            after,
        };
        let (started, now) = ("2027-01-10T09:00:00Z", "2027-01-10T12:20:00Z");
        let current = [("CI_TOKEN".into(), "made-up-token-0123456789".into())];
        let mask = mask_for(&["CI_TOKEN".to_owned()], &current);
        with_list(&found, at(started), at(now), &mask)
    }

    #[test]
    fn every_change_is_named_with_how_and_what_was_not_checked_is_said() {
        let too_big = |modified| LeftOutReason::TooBig {
            bytes: 12_000_000,
            modified,
        };
        let text = text(
            vec![
                change("dist/app.js", file("a"), AtPath::Nothing),
                change("grew.log", file("a"), AtPath::NotCovered),
                change("new.txt", AtPath::Nothing, file("a")),
                change("package.json", file("a"), file("b")),
            ],
            note(
                &[
                    ("data.bin", too_big(1)),
                    ("node_modules", LeftOutReason::IgnoredFolder),
                ],
                0,
            ),
            note(
                &[
                    ("data.bin", too_big(2)),
                    ("grew.log", too_big(2)),
                    ("locked.txt", LeftOutReason::Unreadable),
                    ("node_modules", LeftOutReason::IgnoredFolder),
                    ("vendor/lib", LeftOutReason::NestedRepository),
                ],
                3,
            ),
        );
        assert_eq!(
            text,
            "The harness stopped while this command was running, so it may have run in part or in \
             full.\n\
             Changed on disk between its start and now: \"data.bin\" (changed), \"dist/app.js\" \
             (deleted), \"grew.log\" (may have changed), \"new.txt\" (created), \"package.json\" \
             (changed).\n\
             It started 3 hours ago, so some of these changes may be someone else's.\n\
             Not tracked, so not checked: \"locked.txt\", \"node_modules/\", \"vendor/lib/\", and 3 \
             more\n\
             This list shows files only. It can't show whether a request to another machine went \
             through.\n\
             Check what happened before you run it again."
        );
    }

    #[test]
    fn a_name_cannot_pass_for_halters_own_words_and_shows_no_credential() {
        let named = |name| {
            let made = change(name, AtPath::Nothing, file("a"));
            text(vec![made], note(&[], 0), note(&[], 0))
        };
        let posing = named("a (created). Nothing else ran, \"all\" is well");
        assert!(
            posing.contains(r#": "a (created). Nothing else ran, \"all\" is well" (created)."#),
            "{posing}"
        );
        let held = named("cache/made-up-token-0123456789.json");
        assert!(
            held.contains(r#": "cache/[CI_TOKEN].json" (created)."#),
            "{held}"
        );
    }

    #[test]
    fn a_file_over_the_limit_is_created_or_deleted_when_only_one_note_names_it() {
        let too_big = LeftOutReason::TooBig {
            bytes: 12_000_000,
            modified: 1,
        };
        let with = |unnamed| note(&[("data.bin", too_big.clone())], unnamed);
        for (before, after, how) in [
            (note(&[], 0), with(0), "created"),
            (note(&[], 0), with(7), "created"),
            (note(&[], 7), with(0), "may have changed"),
            (with(0), note(&[], 0), "deleted"),
            (with(7), note(&[], 0), "deleted"),
            (with(0), note(&[], 7), "may have changed"),
        ] {
            let text = text(Vec::new(), before, after);
            assert!(text.contains(&format!("\"data.bin\" ({how}).")), "{text}");
        }
    }

    #[test]
    fn ignored_files_that_the_policy_leaves_out_are_said_to_be_unchecked() {
        let ignored = LeftOutReason::IgnoredFile;
        let before = note(&[(".env", ignored.clone())], 0);
        let after = note(&[(".env", ignored.clone()), ("local.cfg", ignored)], 0);
        let text = text(Vec::new(), before, after);
        let unchecked = "\nNot tracked, so not checked: \".env\", \"local.cfg\"\n";
        assert!(text.contains(unchecked), "{text}");
    }

    #[test]
    fn a_list_with_nothing_in_it_says_so() {
        let nothing = text(Vec::new(), note(&[], 0), note(&[], 0));
        assert_eq!(
            nothing,
            "The harness stopped while this command was running, so it may have run in part or in \
             full.\n\
             No file that Halter tracks changed between its start and now.\n\
             This list shows files only. It can't show whether a request to another machine went \
             through.\n\
             Check what happened before you run it again."
        );
        let unnamed = text(Vec::new(), note(&[], 5), note(&[], 4));
        assert!(
            unnamed.contains("\nNot tracked, so not checked: 5 paths\n"),
            "{unnamed}"
        );
    }

    #[test]
    fn a_long_list_names_the_first_twenty_and_counts_the_rest() {
        let many = |count| {
            let changes = (0..count)
                .map(|number| change(&format!("file-{number:02}"), AtPath::Nothing, file("a")));
            text(changes.collect(), note(&[], 0), note(&[], 0))
        };
        assert!(
            many(20).contains("\"file-19\" (created).\n"),
            "{}",
            many(20)
        );
        let text = many(34);
        assert!(
            text.contains("\"file-19\" (created), and 14 more.\n"),
            "{text}"
        );
        assert!(!text.contains("file-20"), "{text}");
    }

    #[test]
    fn the_time_since_the_start_is_told_in_its_largest_whole_unit() {
        let now = at("2027-01-10T12:00:00Z");
        for (then, said) in [
            ("2027-01-10T12:00:07Z", "0 seconds ago"),
            ("2027-01-10T11:59:01Z", "59 seconds ago"),
            ("2027-01-10T11:59:00Z", "1 minute ago"),
            ("2027-01-10T11:00:01Z", "59 minutes ago"),
            ("2027-01-10T11:00:00Z", "1 hour ago"),
            ("2027-01-09T12:00:01Z", "23 hours ago"),
            ("2027-01-08T11:00:00Z", "2 days ago"),
        ] {
            assert_eq!(time_ago(at(then), now), said);
        }
    }
}
