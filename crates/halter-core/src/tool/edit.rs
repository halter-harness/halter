//! The edit tool: replaces one exact piece of text in a file, or creates a file, in one atomic
//! write whose before and after hashes are known in advance.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::page_store::PAGES_VARIABLE;
use crate::sha256::sha256_hex;
use crate::tool::output_file::OUTPUTS_VARIABLE;

/// What the model asks the edit tool to do.
///
/// Each field is also read under the names that other harnesses give it, since models use those
/// from habit. It is written under Halter's own name only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditInput {
    /// The file, relative to the workspace or absolute.
    #[serde(alias = "file_path", alias = "filePath")]
    pub path: String,
    /// The text to replace, which must appear exactly once. Empty or not given to create a file,
    /// or to fill one that is empty.
    #[serde(default, alias = "old_string", alias = "old_str", alias = "oldString")]
    pub old_text: String,
    /// The text to put in its place.
    #[serde(
        alias = "new_string",
        alias = "new_str",
        alias = "newString",
        alias = "content",
        alias = "file_text"
    )]
    pub new_text: String,
}

/// The file that a call to the edit tool names, also when the rest of its input does not fit.
pub fn named_file(input: &serde_json::Value) -> Option<String> {
    let given = input["path"].as_str().map(str::to_owned);
    given.or_else(|| Some(EditInput::deserialize(input).ok()?.path))
}

/// Why an edit was refused or failed. Its text is what the model is shown.
#[derive(Debug, thiserror::Error)]
pub enum EditError {
    /// The path is empty, or does not end in a file name.
    #[error("{path:?} does not name a file")]
    NotAFileName {
        /// The path as the model gave it.
        path: String,
    },
    /// The path starts with a variable that only a command and some other tools know.
    #[error(
        "{path} starts with a variable, which this tool doesn't know. Write the file with a command, \
         or give the whole path"
    )]
    AVariable {
        /// The path as the model gave it.
        path: String,
    },
    /// The file does not exist, and the edit is not a create.
    #[error("{path} does not exist")]
    Missing {
        /// The path as the model gave it.
        path: String,
    },
    /// The edit is a create, and the file already has content.
    #[error("old_text is empty or missing, which creates a file, but {path} already exists")]
    AlreadyExists {
        /// The path as the model gave it.
        path: String,
    },
    /// The path is a symbolic link to nothing, which a create would replace.
    #[error("{path} is a symbolic link to a file that does not exist")]
    DanglingLink {
        /// The path as the model gave it.
        path: String,
    },
    /// The path is a folder or some other thing that is not a file.
    #[error("{path} is not a file")]
    NotAFile {
        /// The path as the model gave it.
        path: String,
    },
    /// The file may not be written, so it is not replaced either.
    #[error("{path} is read-only")]
    ReadOnly {
        /// The path as the model gave it.
        path: String,
    },
    /// The file is not text.
    #[error("{path} is not valid UTF-8")]
    NotUtf8 {
        /// The path as the model gave it.
        path: String,
    },
    /// `old_text` is not in the file.
    #[error("old_text was not found in {path}")]
    NoMatch {
        /// The path as the model gave it.
        path: String,
    },
    /// `old_text` is in the file more than once, counting matches that overlap.
    #[error(
        "old_text appears {count} times in {path}, so add surrounding lines until it matches once"
    )]
    Ambiguous {
        /// The path as the model gave it.
        path: String,
        /// How many times it appears.
        count: usize,
    },
    /// The file changed, or appeared, between planning the edit and writing it, so the edit
    /// was not written.
    #[error("{path} changed while the edit was being made, so it was left as it was")]
    Changed {
        /// The path as the model gave it.
        path: String,
    },
    /// A file operation failed, and the file is as it was.
    #[error("{path} cannot be {action}: {error}")]
    Io {
        /// The path as the model gave it.
        path: String,
        /// What was being done, such as "read".
        action: &'static str,
        /// What the operating system said.
        error: io::Error,
    },
    /// The file was replaced, but its folder could not be flushed, so a power cut may undo it.
    #[error("{path} was changed, but its folder could not be flushed to disk: {error}")]
    NotFlushed {
        /// The path as the model gave it.
        path: String,
        /// What the operating system said.
        error: io::Error,
    },
}

/// An edit worked out in full but not yet written.
///
/// Its two hashes go on the intent line before the write, so a resume can tell whether an
/// interrupted edit landed: the file has `before_sha256` if it did not, and `after_sha256` if it
/// did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPlan {
    /// The SHA-256 of the file as it is, or none when the edit creates it.
    pub before_sha256: Option<String>,
    /// The SHA-256 the file will have once the edit is written.
    pub after_sha256: String,
    /// The path as the model gave it, for the text the model reads.
    shown_path: String,
    /// The real file, with any symbolic link followed.
    target: PathBuf,
    /// Where the new content is written before it takes the file's place.
    temporary: PathBuf,
    content: String,
    /// The permissions to keep, or none for a new file.
    permissions: Option<Permissions>,
    summary: String,
}

/// Works out an edit without writing anything.
///
/// A caller can rely on this:
/// - Nothing on disk changes.
/// - A relative path is taken from `workspace`. A symbolic link is followed to the file it
///   names, so the edit changes that file and leaves the link a link.
/// - The edit will put a new file at the path, so another hard link to the old file keeps the
///   old content, and the new file belongs to the user Halter runs as.
/// - The temporary file's name is made from a hash of `session_id` and `call_id`, so the same
///   call always gets the same name and no id can steer it out of the file's folder.
pub fn plan_edit(
    input: &EditInput,
    workspace: &Path,
    session_id: &str,
    call_id: &str,
) -> Result<EditPlan, EditError> {
    let shown = input.path.clone();
    if !matches!(
        Path::new(&shown).components().next_back(),
        Some(Component::Normal(_))
    ) {
        return Err(EditError::NotAFileName { path: shown });
    }
    let variables = [PAGES_VARIABLE, OUTPUTS_VARIABLE];
    if variables
        .iter()
        .any(|name| starts_with_variable(&shown, name))
    {
        return Err(EditError::AVariable { path: shown });
    }
    let given = workspace.join(&shown);
    let target = match fs::canonicalize(&given) {
        Ok(target) => target,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return plan_new_file(input, given, session_id, call_id);
        }
        Err(error) => return Err(io_error(&shown, "read", error)),
    };
    let (old_content, permissions) = read_text_file(&target, &shown)?;
    let start = match find_once(&old_content, &input.old_text) {
        Matches::None => return Err(EditError::NoMatch { path: shown }),
        Matches::Many(_) if input.old_text.is_empty() => {
            return Err(EditError::AlreadyExists { path: shown });
        }
        Matches::Many(count) => return Err(EditError::Ambiguous { path: shown, count }),
        Matches::One(start) => start,
    };
    let content = [
        &old_content[..start],
        &input.new_text,
        &old_content[start + input.old_text.len()..],
    ]
    .concat();
    Ok(EditPlan {
        before_sha256: Some(sha256_hex(old_content.as_bytes())),
        after_sha256: sha256_hex(content.as_bytes()),
        summary: format!(
            "edited {shown}: replaced {} with {}",
            lines(&input.old_text),
            lines(&input.new_text)
        ),
        shown_path: shown,
        temporary: temporary_path(&target, session_id, call_id),
        target,
        content,
        permissions: Some(permissions),
    })
}

/// Reads a file the edit may replace, with its permissions, refusing what is not a writable
/// text file.
fn read_text_file(target: &Path, shown: &str) -> Result<(String, Permissions), EditError> {
    let metadata = fs::metadata(target).map_err(|error| io_error(shown, "read", error))?;
    if !metadata.is_file() {
        return Err(EditError::NotAFile {
            path: shown.to_owned(),
        });
    }
    // The rename needs only the folder to be writable, so the file's own permission is checked
    // here: a file the shell could not change is not changed by an edit either.
    if let Err(error) = OpenOptions::new().append(true).open(target) {
        return Err(match error.kind() {
            io::ErrorKind::PermissionDenied => EditError::ReadOnly {
                path: shown.to_owned(),
            },
            _ => io_error(shown, "opened for writing", error),
        });
    }
    let bytes = fs::read(target).map_err(|error| io_error(shown, "read", error))?;
    let text = String::from_utf8(bytes).map_err(|_| EditError::NotUtf8 {
        path: shown.to_owned(),
    })?;
    Ok((text, metadata.permissions()))
}

fn plan_new_file(
    input: &EditInput,
    target: PathBuf,
    session_id: &str,
    call_id: &str,
) -> Result<EditPlan, EditError> {
    let shown = input.path.clone();
    if !input.old_text.is_empty() {
        return Err(EditError::Missing { path: shown });
    }
    // The new file would replace a link to nothing, so it is refused.
    if fs::symlink_metadata(&target).is_ok() {
        return Err(EditError::DanglingLink { path: shown });
    }
    Ok(EditPlan {
        before_sha256: None,
        after_sha256: sha256_hex(input.new_text.as_bytes()),
        summary: format!("created {shown} with {}", lines(&input.new_text)),
        shown_path: shown,
        temporary: temporary_path(&target, session_id, call_id),
        target,
        content: input.new_text.clone(),
        permissions: None,
    })
}

/// Writes a planned edit, and returns the text the model is shown.
///
/// A caller can rely on this:
/// - A reader of the file sees the old content or the new, never a mix. The new content goes
///   to the temporary file, which is flushed and then takes the file's place, and then the
///   folder is flushed. When this returns `Ok`, the edit is on disk.
/// - The edit is written only if the file still has the content it was planned against, and a
///   create never replaces a file that appeared after planning. A writer that races the last
///   check can still be overwritten; nothing short of a lock the writer also takes stops that.
/// - The file keeps its permissions. A new file gets its missing folders, each flushed.
/// - A temporary file left by an earlier, interrupted try of the same call is replaced.
/// - On `Err`, the file is unchanged and the temporary file is gone, except for `NotFlushed`,
///   where the file was changed but may not survive a power cut.
pub fn apply_edit(plan: &EditPlan) -> Result<String, EditError> {
    let shown = &plan.shown_path;
    let folder = plan
        .target
        .parent()
        .ok_or_else(|| EditError::NotAFileName {
            path: shown.clone(),
        })?;
    if plan.permissions.is_none() {
        create_folders(folder).map_err(|error| io_error(shown, "given its folders", error))?;
    }
    write_temporary(plan).map_err(|error| io_error(shown, "written", error))?;
    let placed = put_in_place(plan);
    if placed.is_err() {
        // The file is as it was. This call made the temporary file, so it goes; a failure to
        // remove it leaves a hidden file and changes nothing else.
        let _ = fs::remove_file(&plan.temporary);
    }
    placed?;
    File::open(folder)
        .and_then(|folder| folder.sync_all())
        .map_err(|error| EditError::NotFlushed {
            path: shown.clone(),
            error,
        })?;
    Ok(plan.summary.clone())
}

/// Moves the temporary file to the file's path, once the path still holds what was planned.
fn put_in_place(plan: &EditPlan) -> Result<(), EditError> {
    let shown = &plan.shown_path;
    let changed = || EditError::Changed {
        path: shown.clone(),
    };
    if let Some(before) = &plan.before_sha256 {
        let now = fs::read(&plan.target).map_err(|error| io_error(shown, "read", error))?;
        if sha256_hex(&now) != *before {
            return Err(changed());
        }
        return fs::rename(&plan.temporary, &plan.target)
            .map_err(|error| io_error(shown, "replaced", error));
    }
    // A hard link fails when the path is taken, so a file made since planning is kept.
    fs::hard_link(&plan.temporary, &plan.target).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            changed()
        } else {
            io_error(shown, "created", error)
        }
    })?;
    // The new file is in place. A temporary name that cannot be removed is a hidden second
    // name for it and changes nothing else, so the edit still counts as done.
    let _ = fs::remove_file(&plan.temporary);
    Ok(())
}

fn write_temporary(plan: &EditPlan) -> io::Result<()> {
    // A file at this path can only be left by an earlier try of this same call that was killed
    // part way, so it is removed. When there is none, or it cannot be removed, `create_new`
    // below says what is wrong.
    let _ = fs::remove_file(&plan.temporary);
    // `create_new` never opens through a link someone placed at the path. The file starts
    // private to its owner, so nobody else can open it before it gets the file's own mode.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&plan.temporary)?;
    let written = write_content(&mut file, plan);
    if written.is_err() {
        // This call made the file, and half of it is of no use. A failure to remove it leaves a
        // hidden file and changes nothing else.
        let _ = fs::remove_file(&plan.temporary);
    }
    written
}

fn write_content(file: &mut File, plan: &EditPlan) -> io::Result<()> {
    if let Some(permissions) = &plan.permissions {
        // Only the read, write and run bits carry over. The new file belongs to the user Halter
        // runs as, so a set-user or set-group bit would hand that user's rights to the file.
        let mode = permissions.mode() & 0o777;
        file.set_permissions(Permissions::from_mode(mode))?;
    }
    file.write_all(plan.content.as_bytes())?;
    file.sync_all()
}

/// Whether `path` starts with the variable `name`, as a shell writes it.
fn starts_with_variable(path: &str, name: &str) -> bool {
    [format!("${name}/"), format!("${{{name}}}/")]
        .iter()
        .any(|start| path.starts_with(start))
}

/// Makes a folder and any missing folder above it, and flushes each new name into its parent.
fn create_folders(folder: &Path) -> io::Result<()> {
    let missing: Vec<&Path> = folder
        .ancestors()
        .take_while(|ancestor| !ancestor.exists())
        .collect();
    fs::create_dir_all(folder)?;
    for made in missing.iter().rev() {
        if let Some(parent) = made.parent() {
            File::open(parent)?.sync_all()?;
        }
    }
    Ok(())
}

/// The temporary file for one call's edit: beside the file, hidden, and named from a hash of the
/// session and call ids.
pub fn temporary_path(target: &Path, session_id: &str, call_id: &str) -> PathBuf {
    let ids = format!("{session_id}\n{call_id}");
    let name = format!(".halter-edit-{}.tmp", &sha256_hex(ids.as_bytes())[..16]);
    target.with_file_name(name)
}

fn io_error(shown: &str, action: &'static str, error: io::Error) -> EditError {
    EditError::Io {
        path: shown.to_owned(),
        action,
        error,
    }
}

/// Where `needle` appears in `haystack`, counting matches that overlap.
enum Matches {
    None,
    One(usize),
    Many(usize),
}

/// Finds `needle` in `haystack`. An empty needle matches at every character boundary, so it
/// matches an empty file once and any other file many times.
fn find_once(haystack: &str, needle: &str) -> Matches {
    let mut starts = haystack
        .char_indices()
        .map(|(start, _)| start)
        .chain([haystack.len()])
        .filter(|&start| haystack[start..].starts_with(needle));
    match (starts.next(), starts.count()) {
        (None, _) => Matches::None,
        (Some(start), 0) => Matches::One(start),
        (Some(_), others) => Matches::Many(others + 1),
    }
}

/// "1 line", "3 lines" or "nothing", for the text the model reads.
fn lines(text: &str) -> String {
    match text.lines().count() {
        0 => "nothing".to_owned(),
        1 => "1 line".to_owned(),
        count => format!("{count} lines"),
    }
}
