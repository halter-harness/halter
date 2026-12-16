//! The project's own instructions, read once from AGENTS.md in the workspace root.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use nix::errno::Errno;
use nix::fcntl::OFlag;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::sha256::sha256_hex;

/// The file the instructions are read from, in the workspace root.
pub const INSTRUCTIONS_FILE: &str = "AGENTS.md";

/// The most bytes of the file that are kept. Past it the text is cut at a line end.
pub const MAX_INSTRUCTIONS_BYTES: usize = 32 * 1024;

/// The line that opens the block holding the instructions, at the top of the first user message.
pub(crate) const INSTRUCTIONS_OPEN: &str = "<project_instructions file=\"AGENTS.md\">\n";

/// The line that closes the block, followed by the blank line before the prompt.
pub(crate) const INSTRUCTIONS_CLOSE: &str = "\n</project_instructions>\n\n";

/// The note at the end of the block when the file was cut.
pub(crate) const INSTRUCTIONS_CUT_NOTE: &str =
    "\n[The file is longer than 32 KiB, so the rest was cut.]";

/// What became of the workspace's AGENTS.md, as line 0 stores it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProjectInstructions {
    /// The file was read, and its text goes at the top of the first user message.
    Read {
        /// The text as sent, after any cut.
        text: String,
        /// The SHA-256 of `text`, in lowercase hex.
        sha256: String,
        /// How many bytes were cut from the end, or 0.
        bytes_cut: u64,
    },
    /// The file is there but was not used, for the reason given.
    NotUsed {
        /// Why, in words for the person running the session.
        reason: String,
    },
}

impl ProjectInstructions {
    /// The block the model gets at the top of the first user message, or none when the file
    /// was not used.
    pub(crate) fn block(&self) -> Option<String> {
        match self {
            ProjectInstructions::Read {
                text, bytes_cut, ..
            } => {
                let note = if *bytes_cut > 0 {
                    INSTRUCTIONS_CUT_NOTE
                } else {
                    ""
                };
                Some(format!(
                    "{INSTRUCTIONS_OPEN}{text}{note}{INSTRUCTIONS_CLOSE}"
                ))
            }
            ProjectInstructions::NotUsed { .. } => None,
        }
    }
}

/// Reads AGENTS.md from the workspace root, or returns none when there is no such file.
///
/// The file must be a regular file. A link is refused, since a link in a cloned repository can
/// point at any file on the machine, and its text would go to the provider. A file whose kept
/// part is not UTF-8 is not used. A file past `MAX_INSTRUCTIONS_BYTES` is cut at the last line
/// end before the limit.
pub fn read(workspace: &Path) -> Option<ProjectInstructions> {
    let not_used = |reason: String| Some(ProjectInstructions::NotUsed { reason });
    let file = match open_without_following(&workspace.join(INSTRUCTIONS_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) if error.raw_os_error() == Some(Errno::ELOOP as i32) => {
            return not_used("it is a link, which could point at any file".to_owned());
        }
        Err(error) => return not_used(format!("it could not be read: {error}")),
    };
    let (kept, total) = match read_start(file) {
        Ok(Some(read)) => read,
        Ok(None) => return not_used("it is not a regular file".to_owned()),
        Err(error) => return not_used(format!("it could not be read: {error}")),
    };
    let kept = cut_at_line_end(kept, total);
    let bytes_cut = total - kept.len() as u64;
    match String::from_utf8(kept) {
        Ok(text) => Some(ProjectInstructions::Read {
            sha256: sha256_hex(text.as_bytes()),
            text,
            bytes_cut,
        }),
        Err(_) => not_used("it is not UTF-8 text".to_owned()),
    }
}

/// Opens the file for reading, refusing a link at the last step of the path. The open does not
/// wait, so a named pipe left in its place cannot hold up the session's start.
fn open_without_following(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
        .open(path)
}

/// The first bytes of the file, up to the limit, and the file's whole size, or none when what
/// was opened is not a regular file. The check is on the opened file itself, so the name cannot
/// be swapped for something else between a check and the read.
fn read_start(file: File) -> io::Result<Option<(Vec<u8>, u64)>> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Ok(None);
    }
    let mut start = Vec::new();
    file.take(MAX_INSTRUCTIONS_BYTES as u64)
        .read_to_end(&mut start)?;
    // A file that grew after its size was taken is at least as long as what was read.
    let total = metadata.len().max(start.len() as u64);
    Ok(Some((start, total)))
}

/// The bytes kept from the file's start: all of them when the file fits, else everything up to
/// and including the last line end within the limit, or within a whole character when there is
/// none.
fn cut_at_line_end(mut start: Vec<u8>, total: u64) -> Vec<u8> {
    if total <= MAX_INSTRUCTIONS_BYTES as u64 {
        return start;
    }
    start.truncate(MAX_INSTRUCTIONS_BYTES);
    let end = match start.iter().rposition(|&byte| byte == b'\n') {
        Some(newline) => newline + 1,
        // Only a character the limit split is trimmed. Any other bad byte is kept, so the
        // text is refused as not UTF-8.
        None => match std::str::from_utf8(&start) {
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Ok(_) | Err(_) => start.len(),
        },
    };
    start.truncate(end);
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    // The note tells the model the limit, so the two must agree.
    #[test]
    fn the_cut_note_names_the_limit() {
        let limit = format!("{} KiB", MAX_INSTRUCTIONS_BYTES / 1024);
        assert!(INSTRUCTIONS_CUT_NOTE.contains(&limit), "{limit}");
    }
}
