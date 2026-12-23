//! What the user approved of each extension, kept in `pins.json` in Halter's home folder.
//!
//! A yes holds for exact content: the settings, the files and the texts of the tools. An
//! extension runs only while what is there now equals its pin.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::event::millisecond_time;
use crate::pinned_files::PinnedFiles;
use crate::sha256::sha256_hex;

/// The version of the pins file this build writes and reads.
const PINS_VERSION: u32 = 1;

/// Every pin the user approved, by the kind of extension and then by a name that kind chooses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pins {
    version: u32,
    /// The MCP servers, by their names in the policy file.
    #[serde(default)]
    pub servers: BTreeMap<String, ApprovedServer>,
    /// The hooks.
    #[serde(default)]
    pub hooks: BTreeMap<String, ApprovedPin>,
    /// The skills.
    #[serde(default)]
    pub skills: BTreeMap<String, ApprovedPin>,
}

impl Default for Pins {
    fn default() -> Pins {
        Pins {
            version: PINS_VERSION,
            servers: BTreeMap::new(),
            hooks: BTreeMap::new(),
            skills: BTreeMap::new(),
        }
    }
}

/// A pin with the moment the user approved it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovedPin {
    /// When the user said yes, in UTC to the millisecond.
    #[serde(with = "millisecond_time")]
    pub approved_at: Timestamp,
    /// What the yes covers.
    pub pin: Pin,
}

/// A server's pin, with how its connection opened when the user looked at it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovedServer {
    /// When the user said yes, in UTC to the millisecond.
    #[serde(with = "millisecond_time")]
    pub approved_at: Timestamp,
    /// How to open the connection. It is no part of what the user said yes to.
    pub opening: Opening,
    /// What the yes covers.
    pub pin: Pin,
}

/// How a server's connection is opened, which depends on the version of the protocol it speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    /// The server is asked what it speaks, and every later request stands alone. New in the
    /// version of July 2026.
    Discover,
    /// The two sides agree on a version first. Every version before July 2026.
    Initialize,
}

/// The exact content of an extension.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    /// The extension's settings in the policy file, by key. Empty for one that has none there.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, serde_json::Value>,
    /// The files it is made of. Empty for a server at an address.
    #[serde(default)]
    pub files: PinnedFiles,
    /// The tools it may offer the model, by the names the server gives them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, PinnedTool>,
}

/// What a server says about one of its tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedTool {
    /// The server's description of the tool, which the model reads.
    pub description: String,
    /// The JSON Schema of the tool's input.
    pub input_schema: serde_json::Value,
}

/// One difference between what the user approved and what is there now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinChange {
    /// Which part of the extension it is in.
    pub part: PinnedPart,
    /// The setting's key, the file's path or the tool's name.
    pub name: String,
    /// What happened to it since the yes.
    pub how: Changed,
}

/// The parts of an extension that a pin covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinnedPart {
    /// A key of its table in the policy file.
    Setting,
    /// A file or a link.
    File,
    /// A tool's description or input.
    Tool,
}

/// What happened to a pinned thing since the user approved it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    /// It was not there.
    Added,
    /// It is gone.
    Removed,
    /// It is not what it was.
    Altered,
}

/// Why the pins cannot be used. Nothing counts as approved then.
#[derive(Debug, thiserror::Error)]
pub enum PinsError {
    /// The file exists and could not be read.
    #[error("cannot read the approvals in {}: {error}", .path.display())]
    Unreadable {
        /// The file.
        path: PathBuf,
        /// What the operating system said.
        error: io::Error,
    },
    /// The file is not a pins file this build reads.
    #[error("the approvals in {} cannot be used: {problem}", .path.display())]
    NotValid {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        problem: String,
    },
    /// The file could not be written, and the old one is still in place. Only when the very last
    /// step failed, the flush of the folder, is the new one there, and a power cut may undo it.
    #[error("cannot write the approvals to {}: {error}", .path.display())]
    NotWritten {
        /// The file.
        path: PathBuf,
        /// What the operating system said.
        error: io::Error,
    },
}

impl Pins {
    /// Reads the pins file at `path`. A file that does not exist holds no approval, and one that
    /// is damaged or of another version is an error rather than an empty one.
    pub fn read(path: &Path) -> Result<Pins, PinsError> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Pins::default()),
            Err(error) => {
                return Err(PinsError::Unreadable {
                    path: path.to_owned(),
                    error,
                });
            }
        };
        let not_valid = |problem| PinsError::NotValid {
            path: path.to_owned(),
            problem,
        };
        let pins: Pins =
            serde_json::from_slice(&bytes).map_err(|error| not_valid(error.to_string()))?;
        if pins.version != PINS_VERSION {
            return Err(not_valid(format!(
                "it has version {}, and this Halter reads version {PINS_VERSION}",
                pins.version
            )));
        }
        Ok(pins)
    }

    /// Writes the pins to `path`, readable by the user alone, making its folder when missing.
    /// Pins that `read` could not read again are refused.
    ///
    /// The whole file is written beside the old one, which it then replaces, so a kill part way
    /// or a full disk leaves the old approvals. Of two processes that read, change and write
    /// the file at the same moment, the later one wins, and the other's yes is asked for again.
    pub fn write(&self, path: &Path) -> Result<(), PinsError> {
        self.replace(path).map_err(|error| PinsError::NotWritten {
            path: path.to_owned(),
            error,
        })
    }

    fn replace(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self)?;
        // A tool's input schema can be nested deeper than the reader goes, and one such file
        // would cost the user every approval in it.
        serde_json::from_slice::<Pins>(&bytes)?;
        let folder = path.parent().unwrap_or(path);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        let beside = path.with_extension(format!("json.{}", std::process::id()));
        write_new(&beside, &bytes)
            .and_then(|()| fs::rename(&beside, path))
            .inspect_err(|_| {
                // The first failure is the one to report. A file left behind harms nothing.
                let _ = fs::remove_file(&beside);
            })?;
        // Without this a power cut could bring back an approval the user took away.
        File::open(folder)?.sync_all()
    }
}

/// Writes `bytes` to a file only the user can read, and waits until the disk has them.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file: File = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

impl Pin {
    /// One SHA-256 over all the pin covers, in lowercase hex. Two pins with the same hash hold
    /// the same content.
    ///
    /// # Panics
    ///
    /// Never: only a map with keys that are not strings fails to convert, and a pin has none.
    pub fn sha256(&self) -> String {
        let mut pin = serde_json::to_value(self).expect("every map in a pin has text keys");
        // A server may write a tool's fields in another order each time it starts.
        pin.sort_all_objects();
        sha256_hex(pin.to_string().as_bytes())
    }

    /// Every difference between what the user `approved` and this pin, taken now: settings
    /// first, then files, then tools, each in the order of their names. Empty exactly when the
    /// two are equal.
    pub fn changes_since(&self, approved: &Pin) -> Vec<PinChange> {
        let settings = changes(PinnedPart::Setting, &approved.settings, &self.settings);
        let files = changes(
            PinnedPart::File,
            approved.files.entries(),
            self.files.entries(),
        );
        let tools = changes(PinnedPart::Tool, &approved.tools, &self.tools);
        [settings, files, tools].concat()
    }
}

fn changes<T: PartialEq>(
    part: PinnedPart,
    before: &BTreeMap<String, T>,
    now: &BTreeMap<String, T>,
) -> Vec<PinChange> {
    let gone = before
        .keys()
        .filter(|name| !now.contains_key(*name))
        .map(|name| (name, Changed::Removed));
    let new_or_altered = now
        .iter()
        .filter_map(|(name, value)| match before.get(name) {
            None => Some((name, Changed::Added)),
            Some(old) if old != value => Some((name, Changed::Altered)),
            Some(_) => None,
        });
    let mut changes: Vec<_> = gone
        .chain(new_or_altered)
        .map(|(name, how)| PinChange {
            part,
            name: name.clone(),
            how,
        })
        .collect();
    changes.sort_by(|one, other| one.name.cmp(&other.name));
    changes
}

impl fmt::Display for PinChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let part = match self.part {
            PinnedPart::Setting => "the setting",
            PinnedPart::File => "the file",
            PinnedPart::Tool => "the tool",
        };
        let how = match self.how {
            Changed::Added => "is new",
            Changed::Removed => "is gone",
            Changed::Altered => "has changed",
        };
        // The name can come from a package or a server, and this may be printed on a terminal.
        write!(f, "{part} {} {how}", self.name.escape_debug())
    }
}
