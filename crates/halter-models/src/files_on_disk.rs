//! Finds the model files that other tools left on this machine.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::hugging_face::{is_companion, is_model_file, part_of};
use crate::model_file::{MOST_HEADER_BYTES, ModelFile, ModelFileError, ModelPart, read_model_file};

/// How deep a tool keeps its files. Hugging Face's own has the most steps, with one for the
/// repository, one for its versions, one for a version and up to two inside it.
const DEEPEST: usize = 5;

/// The most entries that are looked at in the folders of one tool.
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
    /// It is a part of a split model, and the other parts aren't beside it under their names.
    #[error("other parts of the model are missing")]
    LacksParts,
}

/// Where Hugging Face, LM Studio and llama.cpp keep the models of a user whose home folder is
/// `home`. `variable` gives the value of an environment variable, as some of them can be moved to another
/// whole path.
pub fn folders_of_models(home: &Path, variable: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    // A path from the working folder could lead into the project, where commands write.
    let variable = |name: &str| variable(name).filter(|path| path.is_absolute());
    let caches = variable("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"));
    let of_hugging_face = variable("HF_HUB_CACHE")
        // Its older name, which Hugging Face's own library still reads.
        .or_else(|| variable("HUGGINGFACE_HUB_CACHE"))
        .unwrap_or_else(|| {
            let own = variable("HF_HOME").unwrap_or_else(|| caches.join("huggingface"));
            own.join("hub")
        });
    let mut folders = vec![
        of_hugging_face,
        home.join(".lmstudio/models"),
        home.join(".cache/lm-studio/models"),
        caches.join("llama.cpp"),
        home.join("Library/Caches/llama.cpp"),
    ];
    folders.extend(variable("LLAMA_CACHE"));
    folders
}

/// The models in `folders`, by their paths. A folder that isn't there or can't be read has none, and
/// so has a split model that lacks a part. A model that several names lead to counts once. In
/// a folder with tens of thousands of files, not all of them are looked at.
///
/// It reads the first part of each file, so call it off the threads that draw the screen.
pub fn models_on_disk(folders: &[PathBuf]) -> Vec<ModelOnDisk> {
    let mut models = Vec::new();
    let mut split: BTreeMap<(String, u32), BTreeMap<u32, PathBuf>> = BTreeMap::new();
    for path in folders.iter().flat_map(|folder| model_files(folder)) {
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
    // Hugging Face's own tool names each file by a link to where its bytes are, once for each
    // version of the repository.
    let mut seen = BTreeSet::new();
    models.retain(|files| {
        let real: io::Result<Vec<_>> = files.iter().map(fs::canonicalize).collect();
        real.is_ok_and(|real| seen.insert(real))
    });
    models.into_iter().map(ModelOnDisk::read).collect()
}

/// The model that the file at `path` belongs to: the file alone, or all the parts that its name counts,
/// which have to lie beside it.
///
/// It reads the first part of each file, so it can take a moment.
pub fn model_at(path: &Path) -> ModelOnDisk {
    let part = path.to_str().and_then(part_of);
    ModelOnDisk::read(match part {
        Some((name, _, count)) => {
            let parts = 1..=count;
            let ending = path.extension().unwrap_or_default().to_string_lossy();
            parts
                .map(|part| format!("{name}-{part:05}-of-{count:05}.{ending}").into())
                .collect()
        }
        None => vec![path.to_owned()],
    })
}

/// The paths of all model files in the folder `root`.
fn model_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut waiting = VecDeque::from([(root.to_owned(), 0)]);
    let mut entries = 0;
    while let Some((folder, depth)) = waiting.pop_front() {
        // One that can't be read has nothing to offer, and the user didn't ask for it by name.
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            entries += 1;
            if entries > MOST_ENTRIES {
                return found;
            }
            let (path, name) = (entry.path(), entry.file_name());
            let Some(name) = name.to_str() else {
                continue;
            };
            // A link to a folder isn't followed, so no loop can form.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if depth < DEEPEST && !holds_no_models(name) {
                    waiting.push_back((path, depth + 1));
                }
            } else if is_model_file(name) && !is_companion(name) && path.is_file() {
                found.push(path);
            }
        }
    }
    found
}

/// Whether Hugging Face's own tool has no model files under their names in its folder `name`.
fn holds_no_models(name: &str) -> bool {
    name == "blobs" || name.starts_with("datasets--") || name.starts_with("spaces--")
}

impl ModelOnDisk {
    fn read(files: Vec<PathBuf>) -> ModelOnDisk {
        let sizes = files.iter().filter_map(|file| fs::metadata(file).ok());
        let sizes = sizes.map(|about| about.len());
        let headers: Result<Vec<_>, _> = files.iter().map(|file| header_of(file)).collect();
        ModelOnDisk {
            bytes: sizes.fold(0, u64::saturating_add),
            headers: headers.and_then(|headers| {
                let are_all = are_all_parts(&headers);
                are_all.then_some(headers).ok_or(FileProblem::LacksParts)
            }),
            files,
        }
    }
}

/// Whether `headers` are those of all the parts of one model, in their order.
fn are_all_parts(headers: &[ModelFile]) -> bool {
    let count = headers.len() as u64;
    let whole = ModelPart { index: 0, count: 1 };
    let parts = headers.iter().map(|header| header.part.unwrap_or(whole));
    parts.eq((0..count).map(|index| ModelPart { index, count }))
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
