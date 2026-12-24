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

/// How many of them the first screen names, and the columns their names can take there.
const NAMED_AT_THE_START: usize = 3;
const NAMES_WIDTH: usize = 60;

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
    /// Whether checkpoints are on, in a word or two, and what that means for the user, in full
    /// sentences.
    pub(crate) fn row(self) -> (&'static str, String) {
        if let Some(reason) = self.off {
            return ("Off", format!("{}, so {NO_FILES_BACK}", why_off(reason)));
        }
        if let Some(SnapshotProgress { stored, files }) = self.storing {
            return (
                "Saving your files",
                format!(
                    "{} of {} are saved so far.",
                    grouped(stored as u64),
                    counted_files(files as u64)
                ),
            );
        }
        match self.store {
            Ok(None) => ("On", WHAT_THEY_DO.to_owned()),
            Err(failure) => {
                let why = shown(&failure.to_string());
                match failure {
                    CheckpointFailure::OverLimit { .. } => (
                        "Off",
                        format!("Halter can't save your files, because {why}. {NO_FILES_BACK}"),
                    ),
                    CheckpointFailure::DiskFull
                    | CheckpointFailure::LowDisk { .. }
                    | CheckpointFailure::LockBusy
                    | CheckpointFailure::TimedOut
                    | CheckpointFailure::Stopped
                    | CheckpointFailure::GitFailed { .. } => (
                        "Not working",
                        format!(
                            "Halter couldn't save your files, because {why}. It tries again \
                             before the next command or edit. Until that works, /rewind can't \
                             undo new changes."
                        ),
                    ),
                }
            }
            Ok(Some(store)) => ("On", format!("{WHAT_THEY_DO}{}", left_out_words(store))),
        }
    }

    /// The paragraphs of /status.
    pub(crate) fn paragraphs(self, now: Timestamp) -> Vec<String> {
        let store = match (self.off, self.store) {
            (None, Ok(Some(store))) => store,
            (None, Ok(None)) => return vec!["Checkpoints are on.".to_owned()],
            (Some(_), _) | (None, Err(_)) => {
                let (value, why) = self.row();
                return vec![format!("Checkpoints are {}. {why}", value.to_lowercase())];
            }
        };
        let oldest = store
            .oldest_second
            .and_then(|second| Timestamp::from_second(second).ok())
            .map(|oldest| format!(" The oldest is from {}.", time_ago(oldest, now)));
        let mut told = vec![format!(
            "Checkpoints are on and cover {}. All checkpoints of this project take {} on disk.{}",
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
            told.push(format!("They don't cover {}{more}.", named.join(", ")));
        }
        told
    }
}

/// What checkpoints are for.
pub(crate) const WHAT_THEY_DO: &str =
    "Halter saves your files before each command and edit, so /rewind can undo it.";

/// What follows from having none.
const NO_FILES_BACK: &str = "/rewind can't restore files.";

/// Why a session takes none, as the start of a sentence.
pub(crate) fn why_off(reason: &CheckpointsOff) -> String {
    match reason {
        CheckpointsOff::Flag => "You started Halter with --no-checkpoints".to_owned(),
        CheckpointsOff::Policy => "Your policy file turns them off".to_owned(),
        CheckpointsOff::GitMissing => "They need git, which is not installed".to_owned(),
        CheckpointsOff::GitTooOld { found } => {
            format!("They need a newer git than your version {}", shown(found))
        }
        CheckpointsOff::DeveloperToolsMissing => {
            "They need git, which comes with Apple's developer tools, and those are not installed"
                .to_owned()
        }
        CheckpointsOff::HomeFolder => {
            "This is your home folder, where Halter takes none".to_owned()
        }
        CheckpointsOff::DiskRoot => {
            "This is the root of a disk, where Halter takes none".to_owned()
        }
        CheckpointsOff::StoreInWorkspace => {
            "Halter would have to keep them inside this folder".to_owned()
        }
        CheckpointsOff::StoreFailed { problem } => {
            format!("Halter can't take any, because {}", shown(problem))
        }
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

/// A sentence on what `store` leaves out, with a space before it: the paths when they are few
/// and short, or how many they are. Nothing when it leaves out nothing.
fn left_out_words(store: &StoreSummary) -> String {
    let count = count_left_out(store);
    let names: Vec<String> = store
        .left_out
        .iter()
        .take(NAMED_AT_THE_START)
        .map(name)
        .collect();
    let names = (names.len() as u64 == count).then(|| names.join(", "));
    match (count, names) {
        (0, _) => String::new(),
        (_, Some(names)) if display_width(&names) <= NAMES_WIDTH => {
            format!(" It can't undo changes in {names}.")
        }
        (1, _) => " It can't undo changes in 1 path, which /status names.".to_owned(),
        (more, _) => format!(
            " It can't undo changes in {} paths, which /status lists.",
            grouped(more)
        ),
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

    fn row(store: Result<StoreSummary, CheckpointFailure>) -> (&'static str, String) {
        let store = &store.map(|store| Some(Box::new(store)));
        Checkpoints { store, ..KNOWN }.row()
    }

    fn paragraphs(store: Result<StoreSummary, CheckpointFailure>) -> Vec<String> {
        let store = &store.map(|store| Some(Box::new(store)));
        Checkpoints { store, ..KNOWN }.paragraphs(NOW)
    }

    #[test]
    fn the_first_screen_names_what_is_not_covered_when_it_is_short() {
        let undone = |left_out, unnamed| {
            let (value, about) = row(Ok(store(left_out, unnamed)));
            assert_eq!(value, "On");
            about.strip_prefix(WHAT_THEY_DO).unwrap().to_owned()
        };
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
        let long = |length: usize| {
            vec![left_out(
                &"x".repeat(length),
                LeftOutReason::NestedRepository,
            )]
        };
        let four = |name| vec![left_out(name, LeftOutReason::Unreadable); 4];

        assert_eq!(undone(Vec::new(), 0), "");
        assert_eq!(
            undone(two(), 0),
            " It can't undo changes in a.bin (48 MB), node_modules/."
        );
        assert_eq!(
            undone(two(), 1_003),
            " It can't undo changes in 1,005 paths, which /status lists."
        );
        assert_eq!(
            undone(four("a"), 0),
            " It can't undo changes in 4 paths, which /status lists."
        );
        // The slash after a folder's name takes the last of the columns.
        assert_eq!(
            undone(long(59), 0),
            format!(" It can't undo changes in {}/.", "x".repeat(59))
        );
        assert_eq!(
            undone(long(60), 0),
            " It can't undo changes in 1 path, which /status names."
        );
    }

    #[test]
    fn status_tells_the_stores_size_and_age_and_names_twenty_paths_at_most() {
        let many = |count: u8| {
            let names = (0..count).map(|number| format!("{number:02}"));
            names
                .map(|name| left_out(&name, LeftOutReason::Unreadable))
                .collect::<Vec<_>>()
        };
        let known = "Checkpoints are on and cover 12,412 files. All checkpoints of this \
                     project take 84 MB on disk.";

        assert_eq!(
            paragraphs(Ok(store(Vec::new(), 0))),
            [format!("{known} The oldest is from 3 days ago.")]
        );
        let damaged = StoreSummary {
            oldest_second: None,
            ..store(Vec::new(), 0)
        };
        assert_eq!(paragraphs(Ok(damaged)), [known]);
        let twenty = &paragraphs(Ok(store(many(20), 0)))[1];
        assert!(twenty.starts_with("They don't cover 00, 01, "), "{twenty}");
        assert!(twenty.ends_with(", 18, 19."), "{twenty}");
        let more = &paragraphs(Ok(store(many(22), 1_000)))[1];
        assert!(more.ends_with(", 18, 19 and 1,002 more."), "{more}");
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
        let why = "They need a newer git than your version 2.30.2, so /rewind can't restore files.";
        assert_eq!(off.row(), ("Off", why.to_owned()));
        assert_eq!(off.paragraphs(NOW), [format!("Checkpoints are off. {why}")]);

        let full = || Err(CheckpointFailure::DiskFull);
        let why = "Halter couldn't save your files, because the disk is full. It tries again \
                   before the next command or edit. Until that works, /rewind can't undo new \
                   changes.";
        assert_eq!(row(full()), ("Not working", why.to_owned()));
        assert_eq!(
            paragraphs(full()),
            [format!("Checkpoints are not working. {why}")]
        );
        let too_large = Err(CheckpointFailure::OverLimit {
            files: 400_000,
            bytes: 1,
        });
        let why = "Halter can't save your files, because the project has 400000 files, which is \
                   over the limit. /rewind can't restore files.";
        assert_eq!(row(too_large), ("Off", why.to_owned()));
    }

    #[test]
    fn before_the_store_is_known_the_row_says_how_far_the_first_snapshot_is() {
        assert_eq!(KNOWN.row(), ("On", WHAT_THEY_DO.to_owned()));
        assert_eq!(KNOWN.paragraphs(NOW), ["Checkpoints are on."]);
        let storing = Checkpoints {
            storing: Some(SnapshotProgress {
                stored: 5_000,
                files: 12_412,
            }),
            ..KNOWN
        };
        assert_eq!(
            storing.row(),
            (
                "Saving your files",
                "5,000 of 12,412 files are saved so far.".to_owned()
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
