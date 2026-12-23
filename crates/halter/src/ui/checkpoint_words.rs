//! What the first screen and /status say about the session's checkpoints.

use halter_core::checkpoint_store::snapshot::SnapshotProgress;
use halter_core::checkpoint_store::snapshot_note::{LeftOut, LeftOutReason};
use halter_core::checkpoint_store::store_summary::StoreSummary;
use halter_core::checkpoints::{CheckpointFailure, CheckpointsOff};
use jiff::Timestamp;

use crate::meter_line::grouped;
use crate::text_log::shown;
use crate::ui::cut_off_bar::time_ago;
use crate::ui::item_lines::display_width;

/// How many of the paths no snapshot covers /status names.
const NAMED: usize = 20;

/// What is known of the session's checkpoints.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Checkpoints<'a> {
    /// Why the session takes none, when it does.
    pub(crate) off: Option<&'a CheckpointsOff>,
    /// How far a snapshot that is still storing files is.
    pub(crate) storing: Option<SnapshotProgress>,
    /// What the store holds after the last snapshot the session told of, or why that one could
    /// not be taken. None before the session has said either, and when it could not look.
    pub(crate) store: &'a Result<Option<Box<StoreSummary>>, CheckpointFailure>,
}

impl Checkpoints<'_> {
    /// The value and the note of the first screen's row. The note takes `room` columns at most,
    /// except where it gives a reason, which can be longer.
    pub(crate) fn row(self, room: usize) -> (String, String) {
        if let Some(reason) = self.off {
            return ("off".to_owned(), why_off(reason));
        }
        if let Some(SnapshotProgress { stored, files }) = self.storing {
            return (
                format!("{} of {}", grouped(stored as u64), grouped(files as u64)),
                "files stored so far".to_owned(),
            );
        }
        match self.store {
            Ok(None) => ("on".to_owned(), String::new()),
            Err(failure @ CheckpointFailure::OverLimit { .. }) => {
                ("off".to_owned(), shown(&failure.to_string()))
            }
            Err(failure) => ("not working".to_owned(), shown(&failure.to_string())),
            Ok(Some(store)) => (
                format!("on · {}", counted_files(store.files)),
                left_out_in(store, room),
            ),
        }
    }

    /// The paragraphs of /status.
    pub(crate) fn paragraphs(self, now: Timestamp) -> Vec<String> {
        let store = match (self.off, self.store) {
            (None, Ok(Some(store))) => store,
            (None, Ok(None)) => return vec!["Checkpoints: on".to_owned()],
            (Some(_), _) | (None, Err(_)) => {
                let (value, why) = self.row(0);
                return vec![format!("Checkpoints: {value}, {why}")];
            }
        };
        let oldest = store
            .oldest_second
            .and_then(|second| Timestamp::from_second(second).ok())
            .map(|oldest| format!(" · oldest snapshot {}", time_ago(oldest, now)));
        let mut told = vec![format!(
            "Checkpoints: on · {} · {} for all sessions{}",
            counted_files(store.files),
            size(store.bytes),
            oldest.unwrap_or_default()
        )];
        let named: Vec<String> = store.left_out.iter().take(NAMED).map(name).collect();
        let more = count_left_out(store) - named.len() as u64;
        if !named.is_empty() {
            let more = match more {
                0 => String::new(),
                more => format!(" and {} more", grouped(more)),
            };
            told.push(format!("Not covered: {}{more}", named.join(", ")));
        }
        told
    }
}

fn why_off(reason: &CheckpointsOff) -> String {
    match reason {
        CheckpointsOff::Flag => "by --no-checkpoints".to_owned(),
        CheckpointsOff::Policy => "by your policy".to_owned(),
        CheckpointsOff::GitMissing => "git is not installed".to_owned(),
        CheckpointsOff::GitTooOld { found } => format!("git {} is too old", shown(found)),
        CheckpointsOff::DeveloperToolsMissing => "no developer tools for git".to_owned(),
        CheckpointsOff::HomeFolder => "this is your home folder".to_owned(),
        CheckpointsOff::DiskRoot => "this is the root of a disk".to_owned(),
        CheckpointsOff::StoreInWorkspace => "their store would be in here".to_owned(),
        CheckpointsOff::StoreFailed { problem } => shown(problem),
    }
}

fn counted_files(files: u64) -> String {
    match files {
        1 => "1 file".to_owned(),
        more => format!("{} files", grouped(more)),
    }
}

fn count_left_out(store: &StoreSummary) -> u64 {
    store.left_out.len() as u64 + store.unnamed
}

/// The paths `store` leaves out in `room` columns, or how many they are when that is too few.
fn left_out_in(store: &StoreSummary, room: usize) -> String {
    let count = count_left_out(store);
    if count == 0 {
        return "every file covered".to_owned();
    }
    let names: Vec<String> = store.left_out.iter().take(NAMED).map(name).collect();
    let note = format!("not covered: {}", names.join(", "));
    if names.len() as u64 == count && display_width(&note) <= room {
        return note;
    }
    match count {
        1 => "1 path not covered · /status".to_owned(),
        more => format!("{} paths not covered · /status", grouped(more)),
    }
}

fn name(left_out: &LeftOut) -> String {
    let path = shown(&left_out.path.to_string());
    match &left_out.reason {
        LeftOutReason::IgnoredFolder | LeftOutReason::NestedRepository => format!("{path}/"),
        LeftOutReason::TooBig { bytes, .. } => format!("{path} ({})", size(*bytes)),
        LeftOutReason::IgnoredFile
        | LeftOutReason::Unreadable
        | LeftOutReason::Special
        | LeftOutReason::Hidden
        | LeftOutReason::GitName
        | LeftOutReason::StoreFull => path,
    }
}

/// `bytes` in the largest unit it fills, with one digit after the point below ten of them.
pub(crate) fn size(bytes: u64) -> String {
    const UNITS: [(u64, &str); 3] = [(1 << 30, "GB"), (1 << 20, "MB"), (1 << 10, "KB")];
    UNITS.iter().find(|(unit, _)| bytes >= *unit).map_or_else(
        || format!("{bytes} bytes"),
        |(unit, name)| match bytes / unit {
            whole @ 0..10 => format!("{whole}.{} {name}", bytes % unit * 10 / unit),
            whole => format!("{} {name}", grouped(whole)),
        },
    )
}

#[cfg(test)]
mod tests {
    use halter_core::workspace_path::WorkspacePath;
    use jiff::SignedDuration;

    use super::*;

    const NOW: Timestamp = Timestamp::UNIX_EPOCH;
    const KNOWN: Checkpoints = Checkpoints {
        off: None,
        storing: None,
        store: &Ok(None),
    };

    fn left_out(path: &str, reason: LeftOutReason) -> LeftOut {
        LeftOut {
            path: WorkspacePath::new(path.as_bytes()).expect("the path is inside the workspace"),
            reason,
        }
    }

    fn store(left_out: Vec<LeftOut>, unnamed: u64) -> StoreSummary {
        StoreSummary {
            files: 12_412,
            left_out,
            unnamed,
            bytes: 84 << 20,
            oldest_second: Some((NOW - SignedDuration::from_hours(73)).as_second()),
        }
    }

    fn row(store: Result<StoreSummary, CheckpointFailure>, room: usize) -> (String, String) {
        let store = &store.map(|store| Some(Box::new(store)));
        Checkpoints { store, ..KNOWN }.row(room)
    }

    fn paragraphs(store: Result<StoreSummary, CheckpointFailure>) -> Vec<String> {
        let store = &store.map(|store| Some(Box::new(store)));
        Checkpoints { store, ..KNOWN }.paragraphs(NOW)
    }

    #[test]
    fn the_row_names_what_is_not_covered_only_when_all_of_it_fits() {
        let note = |left_out, unnamed, room| row(Ok(store(left_out, unnamed)), room).1;
        let two = || {
            vec![
                left_out(
                    "a.bin",
                    LeftOutReason::TooBig {
                        bytes: 48 << 20,
                        modified: 0,
                    },
                ),
                left_out("node_modules", LeftOutReason::IgnoredFolder),
            ]
        };
        let named = "not covered: a.bin (48 MB), node_modules/";

        assert_eq!(row(Ok(store(two(), 0)), 41).0, "on · 12,412 files");
        assert_eq!(note(two(), 0, 41), named);
        assert_eq!(note(two(), 0, 40), "2 paths not covered · /status");
        assert_eq!(note(two(), 3, 90), "5 paths not covered · /status");
        let one = vec![left_out("sub", LeftOutReason::NestedRepository)];
        assert_eq!(note(one.clone(), 0, 17), "not covered: sub/");
        assert_eq!(note(one, 0, 16), "1 path not covered · /status");
        assert_eq!(note(Vec::new(), 0, 0), "every file covered");
    }

    #[test]
    fn status_tells_the_stores_size_and_age_and_names_twenty_paths_at_most() {
        let many = |count: u8| {
            let names = (0..count).map(|number| format!("{number:02}"));
            names
                .map(|name| left_out(&name, LeftOutReason::Unreadable))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            paragraphs(Ok(store(Vec::new(), 0))),
            [
                "Checkpoints: on · 12,412 files · 84 MB for all sessions · oldest snapshot 3 \
                 days ago"
            ]
        );
        let damaged = StoreSummary {
            oldest_second: None,
            ..store(Vec::new(), 0)
        };
        assert_eq!(
            paragraphs(Ok(damaged)),
            ["Checkpoints: on · 12,412 files · 84 MB for all sessions"]
        );
        let twenty = &paragraphs(Ok(store(many(20), 0)))[1];
        assert!(twenty.starts_with("Not covered: 00, 01, "), "{twenty}");
        assert!(twenty.ends_with(", 18, 19"), "{twenty}");
        let more = &paragraphs(Ok(store(many(22), 1_000)))[1];
        assert!(more.ends_with(", 18, 19 and 1,002 more"), "{more}");
    }

    #[test]
    fn a_store_that_is_not_used_says_why_in_both_places() {
        let git = CheckpointsOff::GitTooOld {
            found: "2.30.2".to_owned(),
        };
        let kept = Ok(Some(Box::new(store(Vec::new(), 0))));
        let off = Checkpoints {
            off: Some(&git),
            store: &kept,
            ..KNOWN
        };
        let why = "git 2.30.2 is too old";
        assert_eq!(off.row(30), ("off".to_owned(), why.to_owned()));
        assert_eq!(off.paragraphs(NOW), [format!("Checkpoints: off, {why}")]);

        let full = || Err(CheckpointFailure::DiskFull);
        let told = ("not working".to_owned(), "the disk is full".to_owned());
        assert_eq!(row(full(), 30), told);
        assert_eq!(
            paragraphs(full()),
            ["Checkpoints: not working, the disk is full"]
        );
        let too_large = Err(CheckpointFailure::OverLimit {
            files: 400_000,
            bytes: 1,
        });
        assert_eq!(row(too_large, 30).0, "off");
    }

    #[test]
    fn before_the_store_is_known_the_row_says_how_far_the_first_snapshot_is() {
        assert_eq!(KNOWN.row(30), ("on".to_owned(), String::new()));
        assert_eq!(KNOWN.paragraphs(NOW), ["Checkpoints: on"]);
        let storing = Checkpoints {
            storing: Some(SnapshotProgress {
                stored: 5_000,
                files: 12_412,
            }),
            ..KNOWN
        };
        assert_eq!(
            storing.row(30),
            (
                "5,000 of 12,412".to_owned(),
                "files stored so far".to_owned()
            )
        );
    }

    #[test]
    fn a_size_has_one_digit_after_the_point_below_ten() {
        let sizes = [
            (1023, "1023 bytes"),
            (1024, "1.0 KB"),
            (1536, "1.5 KB"),
            (10 << 10, "10 KB"),
            ((1 << 20) - 1, "1,023 KB"),
            (1 << 20, "1.0 MB"),
            ((2 << 30) - 1, "1.9 GB"),
        ];
        for (bytes, words) in sizes {
            assert_eq!(size(bytes), words);
        }
    }

    #[test]
    fn a_name_cannot_put_a_line_break_or_an_escape_on_the_screen() {
        let odd = vec![left_out("a\n\u{1b}[31mb", LeftOutReason::Unreadable)];
        let told = paragraphs(Ok(store(odd, 0))).join("");
        assert!(!told.contains(char::is_control), "{told:?}");
    }
}
