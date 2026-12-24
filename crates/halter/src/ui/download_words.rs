//! How far a download is, in words short enough for one row.

use halter_core::duration_words::duration;
use halter_models::DownloadStage;

use crate::hub_work::{Loading, Step};
use crate::page_lines::size_words;

/// How far `loading` is, such as `9.4 / 22.0 GB   35 MB/s   6m left`.
pub(crate) fn progress_words(loading: &Loading) -> String {
    let progress = match loading.step {
        Step::Download(progress) => progress,
        Step::Test => return "making a test tool call".to_owned(),
    };
    let how_far = how_far(progress.done, progress.total);
    let says = match progress.stage {
        DownloadStage::Downloading => match loading.per_second {
            // The words change once Hugging Face has kept silent for a while.
            None | Some(0) => return how_far,
            Some(speed) => {
                let left = progress.total.saturating_sub(progress.done) / speed;
                format!("{}/s   {} left", whole_size(speed), left_words(left))
            }
        },
        DownloadStage::WaitingForTheServer => "waiting for Hugging Face".to_owned(),
        DownloadStage::InAnotherSession => "in another window of Halter".to_owned(),
        DownloadStage::Checking => "checking the SHA-256 checksum".to_owned(),
    };
    format!("{how_far}   {says}")
}

/// `done` of `total` bytes, with the unit once where it is the same.
pub(crate) fn how_far(done: u64, total: u64) -> String {
    let (done, total) = (size_words(done), size_words(total));
    match (done.split_once(' '), total.split_once(' ')) {
        (Some((number, unit)), Some((_, of))) if unit == of => format!("{number} / {total}"),
        _ => format!("{done} / {total}"),
    }
}

/// A size without a fraction, as a speed that changes all the time is read.
pub(crate) fn whole_size(bytes: u64) -> String {
    let (unit, name) = match bytes {
        0..1_000 => return format!("{bytes} bytes"),
        1_000..1_000_000 => (1_000, "KB"),
        1_000_000..1_000_000_000 => (1_000_000, "MB"),
        _ => (1_000_000_000, "GB"),
    };
    format!("{} {name}", (bytes + unit / 2) / unit)
}

/// The time left, in whole minutes from one minute on.
fn left_words(seconds: u64) -> String {
    match seconds {
        0..60 => duration(seconds),
        _ => duration(seconds.div_ceil(60) * 60),
    }
}

#[cfg(test)]
mod tests {
    use halter_models::DownloadProgress;

    use super::*;
    use crate::hub_work::tests::made_up_loading;

    #[test]
    fn a_download_says_how_far_it_is_and_what_it_waits_for() {
        let words = |stage, per_second| {
            progress_words(&Loading {
                id: "example-8b".to_owned(),
                file_sha256: "a".repeat(64),
                step: Step::Download(DownloadProgress {
                    done: 9_400_000_000,
                    total: 22_000_000_000,
                    stage,
                }),
                per_second,
            })
        };
        for (stage, per_second, says) in [
            (DownloadStage::Downloading, None, "9.4 / 22.0 GB"),
            (
                DownloadStage::Downloading,
                Some(35_100_000),
                "9.4 / 22.0 GB   35 MB/s   6m left",
            ),
            (DownloadStage::Downloading, Some(0), "9.4 / 22.0 GB"),
            (
                DownloadStage::WaitingForTheServer,
                Some(9),
                "9.4 / 22.0 GB   waiting for Hugging Face",
            ),
            (
                DownloadStage::InAnotherSession,
                None,
                "9.4 / 22.0 GB   in another window of Halter",
            ),
            (
                DownloadStage::Checking,
                None,
                "9.4 / 22.0 GB   checking the SHA-256 checksum",
            ),
        ] {
            assert_eq!(words(stage, per_second), says);
        }
        let mut tests = made_up_loading();
        tests.step = Step::Test;
        assert_eq!(progress_words(&tests), "making a test tool call");
    }

    #[test]
    fn sizes_and_times_are_as_short_as_they_can_be() {
        assert_eq!(how_far(512_000_000, 22_000_000_000), "512.0 MB / 22.0 GB");
        for (bytes, words) in [
            (999, "999 bytes"),
            (1_499, "1 KB"),
            (1_500, "2 KB"),
            (34_600_000, "35 MB"),
            (214_000_000_000, "214 GB"),
        ] {
            assert_eq!(whole_size(bytes), words);
        }
        for (seconds, words) in [(59, "59s"), (60, "1m"), (61, "2m"), (7_199, "2h")] {
            assert_eq!(left_words(seconds), words);
        }
    }
}
