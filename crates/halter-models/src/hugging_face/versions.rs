//! Sorts the files of a repository into the versions of its model.

use std::collections::{BTreeMap, BTreeSet};

use halter_core::unseen_characters::is_unseen;
use serde_json::Value;

use super::link::is_model_file;

/// Words in the paths of files that go with a model and hold none themselves: its image part, and the
/// small model that guesses ahead for it.
const COMPANIONS: [&str; 2] = ["mmproj", "eagle3"];

/// The word for the data that a model was quantized with. It is in the name of the file with that
/// data, and also in those of models that were made with it.
const CALIBRATION: &str = "imatrix";

/// One size of a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelVersion {
    /// How its numbers were made smaller, such as `Q4_K_M`, when its name tells. It is
    /// made of letters, digits and `_`.
    pub quantization: Option<String>,
    /// Its files in order. There is more than one when the model is split.
    pub files: Vec<RepositoryFile>,
}

/// One file of a repository, as Hugging Face lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryFile {
    /// Its path in the repository. No step of it is empty or made of dots.
    pub path: String,
    /// Its size.
    pub bytes: u64,
    /// The SHA-256 checksum of its contents, as 64 small hexadecimal digits.
    pub sha256: String,
}

impl ModelVersion {
    /// The size of all its files together.
    pub fn bytes(&self) -> u64 {
        let sizes = self.files.iter().map(|file| file.bytes);
        sizes.fold(0, u64::saturating_add)
    }

    /// Whether the file at `path` is one of its files.
    pub(super) fn has(&self, path: &str) -> bool {
        self.files.iter().any(|file| file.path == path)
    }
}

/// The versions of the model whose repository lists the files `listed`, the largest first. One
/// that lacks a part or a checksum is left out, since it could not be run or checked. So is a file
/// whose path differs from an earlier one only in its capitals, since a Mac keeps both as one file.
pub(super) fn versions_in(listed: &[Value]) -> Vec<ModelVersion> {
    let mut versions = Vec::new();
    let mut split: BTreeMap<(&str, u32), BTreeMap<u32, RepositoryFile>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (path, file) in listed.iter().filter_map(model_file) {
        if !seen.insert(path.to_lowercase()) {
            continue;
        }
        match part_of(path) {
            Some((name, part, count)) => {
                split.entry((name, count)).or_default().insert(part, file);
            }
            None => versions.push(version(stem(path), vec![file])),
        }
    }
    for ((name, count), parts) in split {
        if parts.keys().copied().eq(1..=count) {
            versions.push(version(name, parts.into_values().collect()));
        }
    }
    versions.sort_by_key(|version| std::cmp::Reverse(version.bytes()));
    versions
}

fn version(name: &str, files: Vec<RepositoryFile>) -> ModelVersion {
    ModelVersion {
        quantization: quantization_in(name).map(str::to_owned),
        files,
    }
}

/// The model file that `listed` describes with its path, or none when it is another file or can't
/// be used.
fn model_file(listed: &Value) -> Option<(&str, RepositoryFile)> {
    let path = listed["rfilename"].as_str()?;
    if !is_model_file(path) || is_companion(path) || !is_plain_path(path) {
        return None;
    }
    let sha256 = listed["lfs"]["sha256"].as_str()?;
    let is_digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    if sha256.len() != 64 || !sha256.bytes().all(is_digit) {
        return None;
    }
    let file = RepositoryFile {
        path: path.to_owned(),
        bytes: listed["size"].as_u64()?,
        sha256: sha256.to_owned(),
    };
    Some((path, file))
}

/// Whether the file at `path` goes with a model and holds none itself, by its name.
pub(crate) fn is_companion(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    COMPANIONS.iter().any(|word| lower.contains(word))
        || (lower.contains(CALIBRATION) && quantization_in(stem(path)).is_none())
}

/// Whether every step of `path` is a name, so that it stays in the folder it is put in.
fn is_plain_path(path: &str) -> bool {
    let is_name = |step: &str| step.bytes().any(|byte| byte != b'.');
    path.split('/').all(is_name) && !path.contains('\\') && !path.contains(is_unseen)
}

/// The path without its ending.
fn stem(path: &str) -> &str {
    path.rsplit_once('.').map_or(path, |(stem, _)| stem)
}

/// The name, the number and the count of parts of a path such as `example-00002-of-00003.gguf`.
pub(crate) fn part_of(path: &str) -> Option<(&str, u32, u32)> {
    let (rest, count) = stem(path).rsplit_once("-of-")?;
    let (name, part) = rest.rsplit_once('-')?;
    let number = |digits: &str| {
        let is_number = digits.len() == 5 && digits.bytes().all(|byte| byte.is_ascii_digit());
        is_number.then(|| digits.parse().ok()).flatten()
    };
    Some((name, number(part)?, number(count)?))
}

/// The quantization that the file `name` tells last, as in `example-8b-UD-Q4_K_M`.
fn quantization_in(name: &str) -> Option<&str> {
    name.rsplit(['-', '.', '/']).find_map(quantization_at_end)
}

/// The quantization that `word` is or ends with. Its own name can have underscores too.
fn quantization_at_end(word: &str) -> Option<&str> {
    let after_underscores = word.match_indices('_').map(|(at, _)| &word[at + 1..]);
    std::iter::once(word)
        .chain(after_underscores)
        .find(|end| is_quantization(end))
}

/// Whether `word` begins as the name of a quantization does.
fn is_quantization(word: &str) -> bool {
    let word = word.to_ascii_uppercase();
    let kinds = ["IQ", "TQ", "Q", "BF", "FP", "F", "MXFP"];
    let digits = kinds.iter().find_map(|kind| word.strip_prefix(kind));
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    digits.is_some_and(|digits| digits.starts_with(|first: char| first.is_ascii_digit()))
        && word.bytes().all(is_plain)
}
