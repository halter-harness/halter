//! Keeps each provider's list of models from models.dev up to date in Halter's home folder.
//!
//! A list is downloaded at most once a day. When the download fails, the last list kept is
//! used, or the one built into Halter when it is newer or no list was kept.

use std::fs;
use std::path::Path;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use serde_json::Value;

use crate::halter_home::prices_dir;
use crate::model_catalog::{ProviderList, built_in};
use crate::run::utc_day;

/// Where models.dev serves one provider's list, followed by `/<provider>.json`.
const MODELS_DEV: &str = "https://models.dev/experimental/v2.0/providers";

/// How long a kept list counts as up to date.
const FRESH_FOR: SignedDuration = SignedDuration::from_hours(24);

/// How long a session's start waits for a list to download.
const DOWNLOAD_WAIT: Duration = Duration::from_secs(5);

/// The largest list taken. The biggest of the providers Halter knows is under 1 MiB.
const MOST_BYTES: usize = 16 * 1024 * 1024;

/// The kept list's name in the record.
const KEPT_NAME: &str = "models.dev, downloaded";

/// `provider`'s newest list as of `now`: the one kept in `folder` while it is up to date, else
/// one downloaded with `download` and kept, else the newer of the kept one and the built-in one.
/// A list that can't be kept is still used, and a failure to download is noted on the list.
pub(crate) fn newest(
    provider: &str,
    folder: &Path,
    now: Timestamp,
    download: impl FnOnce(&str) -> Result<String, String>,
) -> ProviderList {
    let path = folder.join(format!("{provider}.json"));
    let kept = read_kept(&path);
    // A list written after `now`, as by a clock that was set ahead, says nothing of its age.
    if let Some((list, modified)) = &kept
        && *modified <= now
        && now.duration_since(*modified) < FRESH_FOR
    {
        return list.clone();
    }
    let problem = match download(&format!("{MODELS_DEV}/{provider}.json")) {
        Ok(text) => match models_in(&text) {
            Some(models) => {
                // Not keeping it costs only a download next time, so the list is used anyway.
                let _ = keep(folder, &path, &text);
                return ProviderList {
                    models,
                    catalog: KEPT_NAME.to_owned(),
                    date: utc_day(now),
                    download_failed: None,
                };
            }
            None => "the downloaded list has no models".to_owned(),
        },
        Err(problem) => problem,
    };
    let built_in = built_in(provider);
    let fallback = match kept {
        Some((list, _)) if list.date > built_in.date => list,
        _ => built_in,
    };
    ProviderList {
        download_failed: Some(problem),
        ..fallback
    }
}

/// The newest of `provider`'s lists that is on this machine: the one kept in `folder`, or the
/// built-in one when that is newer or none was kept. Nothing is downloaded.
fn at_hand(provider: &str, folder: &Path) -> ProviderList {
    let built_in = built_in(provider);
    match read_kept(&folder.join(format!("{provider}.json"))) {
        Some((list, _)) if list.date >= built_in.date => list,
        _ => built_in,
    }
}

/// `provider`'s newest list on this machine, for a screen that is not to wait on the network.
pub(crate) fn at_hand_in_home(provider: &str) -> ProviderList {
    match prices_dir() {
        Ok(folder) => at_hand(provider, &folder),
        Err(_) => built_in(provider),
    }
}

/// The list kept at `path`, with the time it was written, when there is one that reads.
fn read_kept(path: &Path) -> Option<(ProviderList, Timestamp)> {
    let modified = Timestamp::try_from(fs::metadata(path).ok()?.modified().ok()?).ok()?;
    let models = models_in(&fs::read_to_string(path).ok()?)?;
    let list = ProviderList {
        models,
        catalog: KEPT_NAME.to_owned(),
        date: utc_day(modified),
        download_failed: None,
    };
    Some((list, modified))
}

/// The models in one provider's list as models.dev serves it: `{"models": {"<id>": ...}}`.
fn models_in(text: &str) -> Option<Value> {
    let mut list: Value = serde_json::from_str(text).ok()?;
    let models = list.get_mut("models")?.take();
    models.is_object().then_some(models)
}

/// Writes `text` to `path` in `folder` whole: to a file beside it first, then renamed over it,
/// so a kill part way never leaves half a list.
fn keep(folder: &Path, path: &Path, text: &str) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    let beside = path.with_extension(format!("json.{}.new", std::process::id()));
    fs::write(&beside, text)?;
    fs::rename(&beside, path).inspect_err(|_| {
        // The rename failed, so nothing else will ever read or remove the file beside it.
        let _ = fs::remove_file(&beside);
    })
}

/// Downloads `url` as text, waiting a few seconds at most, on a runtime of its own since a
/// profile is read before any other starts.
pub(crate) fn download(url: &str) -> Result<String, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start the download: {error}"))?;
    let text = runtime.block_on(halter_models::download_text(url, DOWNLOAD_WAIT, MOST_BYTES));
    // A name lookup that outlasts the wait runs on a thread of its own, which a plain drop of
    // the runtime would wait for.
    runtime.shutdown_background();
    text.map_err(|error| error.to_string())
}

/// `provider`'s newest list as of `now`, kept in Halter's home folder. Without a home folder
/// nothing can be kept, so the built-in list is used.
pub(crate) fn newest_in_home(provider: &str, now: Timestamp) -> ProviderList {
    match prices_dir() {
        Ok(folder) => newest(provider, &folder, now, download),
        Err(_) => built_in(provider),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const LIST: &str =
        r#"{"id": "anthropic", "models": {"claude-made-up": {"limit": {"context": 7}}}}"#;

    /// A fresh, empty folder for one test.
    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("halter-prices-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// Keeps `text` as the anthropic list in `folder`, written at `written`.
    fn kept(folder: &Path, text: &str, written: &str) -> Timestamp {
        let written: Timestamp = written.parse().unwrap();
        let path = folder.join("anthropic.json");
        fs::write(&path, text).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        let seconds = u64::try_from(written.as_second()).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
            .unwrap();
        written
    }

    fn not_asked(_: &str) -> Result<String, String> {
        panic!("a list that is up to date is downloaded again")
    }

    fn unreachable(_: &str) -> Result<String, String> {
        Err("the server could not be reached".to_owned())
    }

    #[test]
    fn a_list_kept_less_than_a_day_ago_is_used_as_it_is() {
        let folder = folder("fresh");
        let written = kept(&folder, LIST, "2027-03-01T10:00:00Z");

        let list = newest(
            "anthropic",
            &folder,
            written + SignedDuration::from_hours(23),
            not_asked,
        );

        assert!(list.models.get("claude-made-up").is_some());
        assert_eq!(list.catalog, "models.dev, downloaded");
        assert_eq!(list.date, utc_day(written));
        assert_eq!(list.download_failed, None);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_list_written_after_now_is_downloaded_again() {
        let folder = folder("ahead");
        let written = kept(&folder, LIST, "2027-03-01T10:00:00Z");

        let list = newest(
            "anthropic",
            &folder,
            written - SignedDuration::from_hours(1),
            |_| Ok(r#"{"models": {}}"#.to_owned()),
        );

        assert_eq!(list.models, serde_json::json!({}));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_list_a_day_old_is_downloaded_again_and_kept() {
        let folder = folder("stale");
        let written = kept(&folder, r#"{"models": {}}"#, "2027-03-01T10:00:00Z");
        let now = written + SignedDuration::from_hours(24);
        let mut asked = String::new();

        let list = newest("anthropic", &folder, now, |url| {
            asked = url.to_owned();
            Ok(LIST.to_owned())
        });

        assert_eq!(
            asked,
            "https://models.dev/experimental/v2.0/providers/anthropic.json"
        );
        assert!(list.models.get("claude-made-up").is_some());
        assert_eq!(list.date, utc_day(now));
        assert_eq!(
            fs::read_to_string(folder.join("anthropic.json")).unwrap(),
            LIST
        );
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn with_no_list_kept_and_no_download_the_built_in_list_is_used() {
        let folder = folder("none").join("prices");
        let now: Timestamp = "2027-03-01T10:00:00Z".parse().unwrap();

        let list = newest("anthropic", &folder, now, unreachable);

        assert_eq!(list.catalog, "models.dev, built into Halter");
        assert!(list.models.get("claude-opus-5-5").is_some());
        assert_eq!(
            list.download_failed.as_deref(),
            Some("the server could not be reached")
        );
        assert!(!folder.exists());
        fs::remove_dir_all(folder.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_old_list_is_used_only_while_it_is_newer_than_the_built_in_one() {
        let folder = folder("old");
        let written = kept(&folder, LIST, "2027-03-01T10:00:00Z");

        let list = newest(
            "anthropic",
            &folder,
            written + SignedDuration::from_hours(48),
            unreachable,
        );

        assert_eq!(list.catalog, "models.dev, downloaded");
        assert_eq!(list.date, "2027-03-01");
        assert!(list.download_failed.is_some());

        kept(&folder, LIST, "2026-01-01T10:00:00Z");
        let list = newest("anthropic", &folder, written, unreachable);

        assert_eq!(list.catalog, "models.dev, built into Halter");
        assert!(list.download_failed.is_some());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_download_that_is_not_a_list_is_neither_used_nor_kept() {
        let folder = folder("junk");
        let now: Timestamp = "2027-03-01T10:00:00Z".parse().unwrap();

        for junk in ["<html>", r#"{"models": []}"#, r#"{"id": "x"}"#] {
            let list = newest("anthropic", &folder, now, |_| Ok(junk.to_owned()));

            assert_eq!(list.catalog, "models.dev, built into Halter");
            assert_eq!(
                list.download_failed.as_deref(),
                Some("the downloaded list has no models")
            );
            assert!(!folder.join("anthropic.json").exists());
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_download_that_cannot_be_kept_is_still_used() {
        let parent = folder("unkept");
        let folder = parent.join("prices");
        fs::write(&folder, "a file where the folder should be").unwrap();
        let now: Timestamp = "2027-03-01T10:00:00Z".parse().unwrap();

        let list = newest("anthropic", &folder, now, |_| Ok(LIST.to_owned()));

        assert!(list.models.get("claude-made-up").is_some());
        assert_eq!(list.download_failed, None);
        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn the_newest_list_at_hand_is_taken_without_a_download() {
        let folder = folder("at-hand");
        let built_in = built_in("anthropic");
        assert_eq!(at_hand("anthropic", &folder).catalog, built_in.catalog);
        let day = &built_in.date;
        for (written, is_kept) in [
            ("2020-01-01T00:00:00Z".to_owned(), false),
            (format!("{day}T12:00:00Z"), true),
            ("2090-01-01T00:00:00Z".to_owned(), true),
        ] {
            kept(&folder, LIST, &written);
            let list = at_hand("anthropic", &folder);
            assert_eq!(list.catalog == KEPT_NAME, is_kept, "{written}");
            assert_eq!(list.download_failed, None);
        }
        let _ = fs::remove_dir_all(folder);
    }
}
