//! Writes the model that new sessions start with into the profile file.

use std::fs;
use std::io::{self, ErrorKind};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use toml_edit::ser::ValueSerializer;
use toml_edit::{Document, DocumentMut, Item, Table, Value};

use crate::changed_profile::is_same_model;
use crate::clock::Clock;
use crate::file_lock::FileLock;
use crate::file_swap::{FileSwap, SwapError};
use crate::private_file::make_private_folder;
use crate::profile::{DEFAULT_MAX_OUTPUT_TOKENS, Prices, Profile, ProfileError};
use crate::sandbox::changeable_link::follow_unchangeable;

/// The file whose lock the Halter that saves a model holds, beside the profile file.
const LOCK_FILE: &str = "profile.lock";

/// The longest wait for another Halter that is saving a model. It takes milliseconds.
const LOCK_WAIT: Duration = Duration::from_secs(2);

const MODEL: &str = "model";
const PRICES: &str = "price_usd_per_million_tokens";
const LONG_PROMPTS: &str = "long_prompts";
const PEAK_HOURS: &str = "peak_hours";
const CONTEXT: &str = "context";

/// Why the model of new sessions was not saved. The file is then as it was.
///
/// No message quotes a value from the file, for the reason [`ProfileError`] gives.
#[derive(Debug, thiserror::Error)]
pub enum SaveModelError {
    /// Another Halter held the lock for the whole wait.
    #[error("another Halter is saving a model")]
    Busy,
    /// The file, as it is or with the change, would stop a new session.
    #[error("{} is not valid: {source}", .path.display())]
    NotValid {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        source: ProfileError,
    },
    /// The file holds the model in a layout that Halter does not edit.
    #[error("Halter can't change {} the way it is laid out, so change it there by hand", .0.display())]
    Layout(PathBuf),
    /// Another program wrote the file while the change was being made.
    #[error("another program changed {} just now", .0.display())]
    FileChanged(PathBuf),
    /// The file could not be read or written.
    #[error("cannot write {}: {source}", .path.display())]
    NotWritten {
        /// The file.
        path: PathBuf,
        /// What the operating system said.
        source: io::Error,
    },
}

/// What saving a model came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    /// New sessions start with it from now on.
    Changed,
    /// They did so already.
    AsItWas,
}

/// Makes the model of `to` the one that the profile at `file` starts new sessions with. `window`
/// is the context window of that model where Halter knows it and `to` leaves it out.
///
/// - Only the `[model]` table, the price table and the limits in `[context]` that no longer fit
///   change. Every other setting stays, and so does every comment. Where the file names this model
///   already, only its reasoning effort changes.
/// - The price table goes when `to` has no prices, so that the old model's never count for the new
///   one. The turn cap in the file stays.
/// - A missing file is made, readable by the user alone.
/// - One Halter at a time changes the file. This waits up to 2 seconds on `clock` for another.
/// - The file is replaced whole, so after a failure, a kill or a full disk it is the old one or the
///   new one. Where `file` is a link, the file it leads to is replaced and the link stays. A file
///   that is read-only or another user's is left alone.
/// - Dropping the future before it returns leaves the old file or the new one.
pub async fn save_model(
    file: &Path,
    to: &Profile,
    window: Option<u64>,
    clock: &impl Clock,
) -> Result<Saved, SaveModelError> {
    let not_written = |source| SaveModelError::NotWritten {
        path: file.to_owned(),
        source,
    };
    let not_valid = |source| SaveModelError::NotValid {
        path: file.to_owned(),
        source,
    };
    let folder = file.parent().unwrap_or(file);
    make_private_folder(folder).map_err(not_written)?;
    let _lock = FileLock::take(&folder.join(LOCK_FILE), LOCK_WAIT, clock)
        .await
        .map_err(not_written)?
        .ok_or(SaveModelError::Busy)?;
    let old = match fs::read_to_string(file) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(not_written(error)),
    };
    let now = old.as_deref().map(Profile::from_toml).transpose();
    let now = now.map_err(not_valid)?;
    let new = match old.as_deref() {
        Some(text) => with_model(text, now.as_ref(), to, window),
        None => with_model(&new_file(to), None, to, window),
    }
    .ok_or_else(|| SaveModelError::Layout(file.to_owned()))?;
    if Some(&new) == old.as_ref() {
        return Ok(Saved::AsItWas);
    }
    let saved = Profile::from_toml(&new).map_err(not_valid)?;
    if !is_same_model(&saved, to)
        || saved.model.effort != to.model.effort
        || saved.model.key != to.model.key
        || saved.model.api_key_env != to.model.api_key_env
    {
        return Err(SaveModelError::Layout(file.to_owned()));
    }
    let target = std::path::absolute(file)
        .map(|path| follow_unchangeable(&path, |_| false))
        .map_err(not_written)?
        .map_err(|_| not_written(ErrorKind::PermissionDenied.into()))?;
    FileSwap::prepare(&target, &new)
        .map_err(not_written)?
        .put_in_place(old.as_deref())
        .map_err(|error| match error {
            SwapError::FileChanged => SaveModelError::FileChanged(file.to_owned()),
            SwapError::Io(source) => not_written(source),
        })?;
    Ok(Saved::Changed)
}

/// The start of a profile file that has no model yet.
fn new_file(to: &Profile) -> String {
    format!("schema_version = {}\n\n[{MODEL}]\n", to.schema_version)
}

/// `text`, which reads as the profile `now` where it names a model, with the model of `to`. None
/// where its layout has no place for it.
fn with_model(
    text: &str,
    now: Option<&Profile>,
    to: &Profile,
    window: Option<u64>,
) -> Option<String> {
    // The editor writes every line end as a plain one.
    let plain = text.replace("\r\n", "\n");
    let has_returns = plain != text;
    if has_returns && plain.replace('\n', "\r\n") != text {
        return None;
    }
    let new = if now.is_some_and(|now| is_same_model(now, to)) {
        with_keys(
            &plain,
            MODEL,
            &[
                ("effort", to.model.effort.map(written)),
                ("api_key_env", to.model.api_key_env.as_ref().map(written)),
                ("key", to.model.key.as_ref().map(written)),
            ],
        )?
    } else {
        with_another_model(&plain, to, window)?
    };
    Some(if has_returns {
        new.replace('\n', "\r\n")
    } else {
        new
    })
}

fn with_another_model(text: &str, to: &Profile, window: Option<u64>) -> Option<String> {
    let model = &to.model;
    let window = model.window_tokens.or(window);
    let has_context = text.parse::<DocumentMut>().ok()?.contains_key(CONTEXT);
    let text = match window {
        None if has_context => without_table(text, CONTEXT)?,
        _ => text.to_owned(),
    };
    let window_key = model.window_tokens.or(window.filter(|_| has_context));
    let most_output = Some(model.max_output_tokens).filter(|it| *it != DEFAULT_MAX_OUTPUT_TOKENS);
    let text = with_keys(
        &text,
        MODEL,
        &[
            ("provider", Some(written(model.provider))),
            ("id", Some(written(&model.id))),
            ("base_url", model.base_url.as_ref().map(written)),
            ("api_key_env", model.api_key_env.as_ref().map(written)),
            ("key", model.key.as_ref().map(written)),
            ("file_sha256", model.file_sha256.as_ref().map(written)),
            ("effort", model.effort.map(written)),
            ("window_tokens", window_key.map(written)),
            ("max_output_tokens", most_output.map(written)),
            ("reads_pictures", model.reads_pictures.map(written)),
        ],
    )?;
    let text = match &to.price_usd_per_million_tokens {
        Some(prices) => with_prices(&text, prices)?,
        None => without_table(&text, PRICES)?,
    };
    fitted(&text, window)
}

/// `text` with the limits that have no room in a context window of `window` tokens brought down
/// to it.
fn fitted(text: &str, window: Option<u64>) -> Option<String> {
    let read = Profile::from_toml(text).ok()?;
    let mut fits = read.clone();
    fits.model.window_tokens = window;
    fits.fit_to_window();
    let mut text = text.to_owned();
    if fits.model.max_output_tokens != read.model.max_output_tokens {
        let most = written(fits.model.max_output_tokens);
        text = with_keys(&text, MODEL, &[("max_output_tokens", Some(most))])?;
    }
    if let (Some(fits), Some(read)) = (fits.context, read.context)
        && fits != read
    {
        let limits = [
            ("clear_at_tokens", Some(written(fits.clear_at_tokens))),
            (
                "clear_at_least_tokens",
                Some(written(fits.clear_at_least_tokens)),
            ),
        ];
        text = with_keys(&text, CONTEXT, &limits)?;
    }
    Some(text)
}

/// `text` with its price table set to `prices`, which is added at the end when missing. None where
/// the prices of long prompts or the peak hours have headings of their own, with comments that would
/// go with them.
fn with_prices(text: &str, prices: &Prices) -> Option<String> {
    let mut text = text.to_owned();
    let has_headings = |table: &Item, list| table.get(list).is_some_and(|it: &Item| !it.is_value());
    match text.parse::<DocumentMut>().ok()?.get(PRICES) {
        Some(table) if has_headings(table, LONG_PROMPTS) || has_headings(table, PEAK_HOURS) => {
            return None;
        }
        Some(_) => {}
        None => text = format!("{}\n\n[{PRICES}]\n", text.trim_end()),
    }
    with_keys(
        &text,
        PRICES,
        &[
            ("input", Some(written(prices.input))),
            ("output", Some(written(prices.output))),
            ("cache_read", Some(written(prices.cache_read))),
            ("cache_write", Some(written(prices.cache_write))),
            (
                LONG_PROMPTS,
                (!prices.long_prompts.is_empty()).then(|| written(&prices.long_prompts)),
            ),
            (
                PEAK_HOURS,
                (!prices.peak_hours.is_empty()).then(|| written(&prices.peak_hours)),
            ),
        ],
    )
}

fn written(value: impl Serialize) -> Value {
    value
        .serialize(ValueSerializer::new())
        .expect("a word, a number and a list of named values all have a form in TOML")
}

/// `text` with each of `keys` set in `[table]`, or taken out where it has no value.
fn with_keys(text: &str, table: &str, keys: &[(&str, Option<Value>)]) -> Option<String> {
    let parsed = Document::parse(text).ok()?;
    let old = plain_table(parsed.get(table)?)?;
    let gone = keys.iter().filter(|(_, value)| value.is_none());
    let gone = gone.filter_map(|(key, _)| old.get_key_value(key));
    let gone = gone.map(|(key, value)| Some(key.span()?.start..value.span()?.end));
    let text = without_parts(text, gone.collect::<Option<_>>()?);

    let mut document: DocumentMut = text.parse().ok()?;
    let table = document.get_mut(table)?.as_table_mut()?;
    for (key, value) in keys {
        let Some(value) = value else { continue };
        let mut value = value.clone();
        match table.get_mut(key).and_then(Item::as_value_mut) {
            Some(old) => {
                // With the space and the comment around the old one.
                value.decor_mut().clone_from(old.decor());
                *old = value;
            }
            None => {
                table.insert(key, Item::Value(value));
            }
        }
    }
    Some(document.to_string())
}

/// `text` without `[table]`, when it has it. The comments in it stay.
fn without_table(text: &str, table: &str) -> Option<String> {
    let parsed = Document::parse(text).ok()?;
    let Some(item) = parsed.get(table) else {
        return Some(text.to_owned());
    };
    let table = plain_table(item)?;
    let mut parts = vec![table.span()?];
    for (key, _) in table {
        let (key, value) = table.get_key_value(key)?;
        parts.push(key.span()?.start..value.span()?.end);
    }
    Some(without_parts(text, parts))
}

/// The table of `item` when it stands under a heading of its own.
fn plain_table(item: &Item) -> Option<&Table> {
    item.as_table()
        .filter(|table| !table.is_dotted() && !table.is_implicit())
}

/// `text` without `parts`, none of which overlap. A line that this empties goes, and a comment
/// behind a part keeps its line.
fn without_parts(text: &str, mut parts: Vec<Range<usize>>) -> String {
    let mut text = text.to_owned();
    parts.sort_by_key(|part| part.start);
    for part in parts.into_iter().rev() {
        let line_start = text[..part.start].rfind('\n').map_or(0, |at| at + 1);
        let line_end = text[part.end..]
            .find('\n')
            .map_or(text.len(), |at| part.end + at + 1);
        let rest = text[part.end..line_end].trim_start().to_owned();
        text.replace_range(line_start..line_end, &rest);
        // The two blank lines that a table stood between are one too many.
        let before = &text[..line_start];
        let is_after_a_gap = before.is_empty() || before.ends_with("\n\n");
        let after = &text[line_start..];
        if rest.is_empty() && is_after_a_gap {
            if after.starts_with('\n') {
                text.remove(line_start);
            } else if after.is_empty() && !before.is_empty() {
                text.pop();
            }
        }
    }
    text
}
