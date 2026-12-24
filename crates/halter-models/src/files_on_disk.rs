//! Finds the model files that other tools left on this machine.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::hugging_face::{is_companion, is_model_file, part_of};
use crate::model_file::{MOST_HEADER_BYTES, ModelFile, ModelFileError, read_model_file};

/// How deep a tool keeps its files. Hugging Face's own has the most steps, with one for the
/// repository, one for its versions, one for a version and up to two inside it.
const DEEPEST: usize = 5;

/// The most files and folders that are looked at.
const MOST_ENTRIES: usize = 20_000;

/// How much of a file is read before its header is looked at.
const FIRST_READ: usize = 1024 * 1024;

/// A model that lies on the disk.
#[derive(Debug, PartialEq, Eq)]
pub struct ModelOnDisk {
    /// Its files, the first part first, as the tool names them.
    pub files: Vec<PathBuf>,
    /// The size of all of them together, in bytes.
    pub bytes: u64,
    /// What their headers say, in the same order, or why Halter wouldn't run one of them.
    pub headers: Result<Vec<ModelFile>, FileProblem>,
}

/// Why the header of a file on the disk tells nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FileProblem {
    /// It could not be read.
    #[error("it can't be read: {0}")]
    Unreadable(String),
    /// It is one that Halter doesn't run.
    #[error(transparent)]
    File(#[from] ModelFileError),
}

/// Where Hugging Face, LM Studio and llama.cpp keep the models of a user whose home folder is
/// `home`. `variable` gives the value of an environment variable, as some of them can be moved.
pub fn folders_of_models(home: &Path, variable: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let caches = variable("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"));
    let of_hugging_face = || {
        let own = variable("HF_HOME").unwrap_or_else(|| caches.join("huggingface"));
        own.join("hub")
    };
    let mut folders = vec![
        variable("HF_HUB_CACHE").unwrap_or_else(of_hugging_face),
        home.join(".lmstudio/models"),
        home.join(".cache/lm-studio/models"),
        caches.join("llama.cpp"),
        home.join("Library/Caches/llama.cpp"),
    ];
    folders.extend(variable("LLAMA_CACHE"));
    folders
}

/// The models in `folders`, by their paths. A folder that isn't there or can't be read has none, and
/// so has a split model that lacks a part. A file that several names lead to counts once.
///
/// It reads the first part of each file, so call it off the threads that draw the screen.
pub fn models_on_disk(folders: &[PathBuf]) -> Vec<ModelOnDisk> {
    let mut models = Vec::new();
    let mut split: BTreeMap<(String, u32), BTreeMap<u32, PathBuf>> = BTreeMap::new();
    for path in model_files(folders) {
        let part = path.to_str().and_then(part_of);
        match part.map(|(name, part, count)| (name.to_owned(), part, count)) {
            Some((name, part, count)) => {
                split.entry((name, count)).or_default().insert(part, path);
            }
            None => models.push(vec![path]),
        }
    }
    for ((_, count), parts) in split {
        if parts.keys().copied().eq(1..=count) {
            models.push(parts.into_values().collect());
        }
    }
    models.sort();
    models.into_iter().map(ModelOnDisk::read).collect()
}

/// The paths of all model files in `folders`.
fn model_files(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    let mut waiting: VecDeque<_> = folders.iter().map(|folder| (folder.clone(), 0)).collect();
    let mut entries = 0;
    while let Some((folder, depth)) = waiting.pop_front() {
        // One that can't be read has nothing to offer, and the user didn't ask for it by name.
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            entries += 1;
            if entries > MOST_ENTRIES {
                return found;
            }
            let path = entry.path();
            // A link to a folder isn't followed, so no loop can form.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if depth < DEEPEST {
                    waiting.push_back((path, depth + 1));
                }
                continue;
            }
            let name = entry.file_name();
            let is_model = name
                .to_str()
                .is_some_and(|name| is_model_file(name) && !is_companion(name));
            // Hugging Face's own tool names each file by a link to where its bytes are.
            let Some(real) = is_model.then(|| fs::canonicalize(&path).ok()).flatten() else {
                continue;
            };
            if real.is_file() && seen.insert(real) {
                found.push(path);
            }
        }
    }
    found
}

impl ModelOnDisk {
    fn read(files: Vec<PathBuf>) -> ModelOnDisk {
        let sizes = files.iter().filter_map(|file| fs::metadata(file).ok());
        ModelOnDisk {
            bytes: sizes.map(|about| about.len()).sum(),
            headers: files.iter().map(|file| header_of(file)).collect(),
            files,
        }
    }
}

/// Reads the header of the file at `path`, and no more of it than that takes.
pub fn header_of(path: &Path) -> Result<ModelFile, FileProblem> {
    let failed = |error: io::Error| FileProblem::Unreadable(error.to_string());
    let mut file = File::open(path).map_err(failed)?;
    let bytes = file.metadata().map_err(failed)?.len();
    let mut start = Vec::new();
    let mut wanted = FIRST_READ;
    loop {
        let more = (wanted - start.len()) as u64;
        let read = (&mut file)
            .take(more)
            .read_to_end(&mut start)
            .map_err(failed)?;
        match read_model_file(&start, bytes) {
            Err(ModelFileError::NeedsMore) if read > 0 && wanted < MOST_HEADER_BYTES => {
                wanted *= 2;
            }
            result => return Ok(result?),
        }
    }
}
