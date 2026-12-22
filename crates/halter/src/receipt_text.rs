//! The receipt of a rewind as text for the terminal.

use std::fmt::Write;

use halter_core::receipt::{LeftAloneReason, Receipt, RestoreAction, RestoredPath};
use halter_core::rewind::untouched_text;

use crate::text_log::shown;

/// How wide the column of headings is.
const HEADING_WIDTH: usize = 13;

/// The words of a receipt that differ between a rewind that was done and one that was not yet.
struct Words {
    restored: &'static str,
    left_alone: &'static str,
    contents_put_back: &'static str,
    brought_back: &'static str,
    removed: &'static str,
    untouched: &'static str,
}

/// What a rewind did to the files.
pub(crate) fn receipt_text(receipt: &Receipt) -> String {
    let words = Words {
        restored: "restored",
        left_alone: "left alone",
        contents_put_back: "contents put back",
        brought_back: "brought back",
        removed: "removed, created since",
        untouched: "no file was touched",
    };
    text(receipt, &words)
}

/// What a rewind would do to the files.
pub(crate) fn preview_text(receipt: &Receipt) -> String {
    let words = Words {
        restored: "restore",
        left_alone: "leave alone",
        contents_put_back: "contents will be put back",
        brought_back: "deleted since, comes back",
        removed: "created since, will be removed",
        untouched: "no file would be touched",
    };
    text(receipt, &words)
}

fn text(receipt: &Receipt, words: &Words) -> String {
    if let Some(reason) = &receipt.files_untouched {
        let why = shown(&untouched_text(reason));
        return format!("{:<HEADING_WIDTH$}{}: {why}\n", "files", words.untouched);
    }
    let mut out = String::new();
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
    out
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
    let noun = if count == 1 { "file" } else { "files" };
    format!("{count} {noun}")
}

fn action_words(path: &RestoredPath, words: &Words) -> &'static str {
    match path.action {
        RestoreAction::ContentsPutBack => words.contents_put_back,
        RestoreAction::BroughtBack => words.brought_back,
        RestoreAction::Removed => words.removed,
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
        LeftAloneReason::OtherSession { session_id } => {
            format!("changed by session {session_id}")
        }
        LeftAloneReason::Blocked { by } => format!("blocked by {}", shown(by)),
        LeftAloneReason::RefusedByBoundary => "protected by the boundary".to_owned(),
        LeftAloneReason::ChangedDuringRewind => "changed while the rewind ran".to_owned(),
        LeftAloneReason::WriteFailed { problem } => {
            format!("not written: {}", shown(problem))
        }
    }
}
