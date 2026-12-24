//! Reads the header of a model file in the GGUF format, the one llama.cpp runs.
//!
//! The reader is Halter's own, so that a file is judged before any other program opens it. Every
//! length in the header is a claim of whoever made the file and is checked before it is used.

mod conversation_memory;
mod header_bytes;
mod tensor_kind;

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;

use header_bytes::{Fact, HeaderBytes};
use tensor_kind::tensor_bytes;

pub use conversation_memory::ConversationMemory;
pub use header_bytes::MOST_HEADER_BYTES;

/// What a model file says about itself. All of it is the word of whoever made the file, and its
/// texts can hold any character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFile {
    /// The kind of model, such as `qwen4moe`. None in the later parts of a split model.
    pub architecture: Option<String>,
    /// The largest context window the model was made for, in tokens.
    pub window_tokens: Option<u64>,
    /// Every chat template in the file. llama.cpp picks one by its name, so each of them counts.
    pub chat_templates: Vec<ChatTemplate>,
    /// The size of the model's data that has to be in memory.
    pub memory_bytes: u64,
    /// The size of the one table that llama.cpp can leave on disk, or 0 where a model has none.
    pub left_on_disk_bytes: u64,
    /// The memory it needs for the conversation, on top of that. Nothing in the later parts of a
    /// split model.
    pub conversation: ConversationMemory,
    /// Which part of a split model this file is, or none for a model in one file.
    pub part: Option<ModelPart>,
}

/// The text that turns a conversation into the model's input. It can carry instructions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatTemplate {
    /// Its name, such as `tool_use`, or none for the one that is used by default.
    pub name: Option<String>,
    /// The template.
    pub text: String,
}

/// The place of a file among the files of one split model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelPart {
    /// Which part this is. The first is 0.
    pub index: u64,
    /// How many parts the model has.
    pub count: u64,
}

/// Why a file isn't one Halter would run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelFileError {
    /// The header goes on after the bytes that were given. More of the file is needed.
    NeedsMore,
    /// The header is larger than [`MOST_HEADER_BYTES`], or says it is.
    HeaderTooLarge,
    /// The file isn't in the GGUF format.
    OtherFormat,
    /// The file has a version of the format that Halter doesn't read.
    OtherVersion(u32),
    /// The file holds no model itself: it is a companion to one, such as its image part, or it has
    /// a word list alone.
    NoModel,
    /// The mark that begins or ends each prompt is made of words, which the model would read as
    /// instructions whatever the template says.
    WordsInMark,
    /// The header contradicts itself.
    Broken(&'static str),
    /// The file ends before the model's data does.
    CutShort {
        /// How many bytes are missing.
        missing: u64,
    },
    /// The file goes on after the model's data. Programs have been hidden there.
    MoreAfterTheEnd {
        /// How many bytes follow.
        extra: u64,
    },
}

impl fmt::Display for ModelFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelFileError::NeedsMore => write!(f, "more of the file is needed to read its header"),
            ModelFileError::HeaderTooLarge => write!(f, "the file's header is larger than 64 MB"),
            ModelFileError::OtherFormat => write!(f, "the file isn't a GGUF model"),
            ModelFileError::OtherVersion(version) => {
                write!(
                    f,
                    "the file has GGUF version {version}, and Halter reads 2 and 3"
                )
            }
            ModelFileError::NoModel => {
                write!(
                    f,
                    "the file holds no model, only something that goes with one"
                )
            }
            ModelFileError::WordsInMark => {
                write!(f, "the file adds words of its own to every prompt")
            }
            ModelFileError::Broken(what) => write!(f, "the file is damaged: {what}"),
            ModelFileError::CutShort { missing } => {
                write!(
                    f,
                    "the file isn't complete: {missing} bytes are missing at its end"
                )
            }
            ModelFileError::MoreAfterTheEnd { extra } => {
                write!(
                    f,
                    "the file has {extra} bytes after the end of the model's data"
                )
            }
        }
    }
}

impl Error for ModelFileError {}

/// Reads the header of a model file whose first bytes are `start` and whose size is `file_bytes`.
///
/// It never panics, and its memory grows with `start` alone, whatever the file claims. When it
/// fails with [`ModelFileError::NeedsMore`], a call with more of the file goes on from the
/// beginning. `start` never has to be longer than [`MOST_HEADER_BYTES`]. On success the file holds
/// its header, its tensors and the format's padding after each, which is 63 bytes at most.
pub fn read_model_file(start: &[u8], file_bytes: u64) -> Result<ModelFile, ModelFileError> {
    let mut header = HeaderBytes::new(start, file_bytes);
    if header.take(4)? != b"GGUF" {
        return Err(ModelFileError::OtherFormat);
    }
    let version = header.u32()?;
    if !matches!(version, 2 | 3) {
        return Err(ModelFileError::OtherVersion(version));
    }
    let tensors = header.u64()?;
    let facts = header.u64()?;
    let facts = Facts::read(&mut header, facts)?;
    let part = facts.part()?;
    let architecture = facts.text(ARCHITECTURE)?;
    if architecture.is_none() && part.is_none_or(|part| part.index == 0) {
        return Err(ModelFileError::Broken("it doesn't say what model it holds"));
    }
    // An image part and a control vector are the companions that may not name their type.
    if matches!(architecture, Some("clip" | "controlvector"))
        || facts.text("general.type")?.unwrap_or("model") != "model"
    {
        return Err(ModelFileError::NoModel);
    }
    facts.check_marks()?;
    let window = architecture.map(|name| format!("{name}.context_length"));
    if tensors == 0 && part.is_none() {
        return Err(ModelFileError::NoModel);
    }
    let tensors = Tensors::read(&mut header, tensors, facts.alignment()?)?;
    tensors.end_with_the_file(header.position(), file_bytes)?;
    Ok(ModelFile {
        architecture: architecture.map(str::to_owned),
        window_tokens: window.and_then(|key| facts.number(&key)),
        chat_templates: facts.chat_templates()?,
        memory_bytes: tensors.in_memory,
        left_on_disk_bytes: tensors.on_disk,
        conversation: architecture.map_or_else(ConversationMemory::default, |architecture| {
            ConversationMemory::of(&facts, architecture)
        }),
        part,
    })
}

const ARCHITECTURE: &str = "general.architecture";
const CHAT_TEMPLATE: &str = "tokenizer.chat_template";

/// The largest step a tensor may start at. The format's usual one is 32. A larger one would leave
/// room for something else in the padding, which this reader doesn't see.
const LARGEST_ALIGNMENT: u64 = 64;

/// The one table that is read row by row, so llama.cpp can leave it on disk.
const TABLE_LEFT_ON_DISK: &str = "per_layer_token_embd.weight";

/// The facts of a header, by their names.
struct Facts<'a>(HashMap<&'a str, Fact<'a>>);

impl<'a> Facts<'a> {
    fn read(header: &mut HeaderBytes<'a>, count: u64) -> Result<Facts<'a>, ModelFileError> {
        let mut facts = HashMap::new();
        for _ in 0..count {
            let name = header.name()?;
            if facts.insert(name, header.fact()?).is_some() {
                // Two readers could each take another one of the two.
                return Err(ModelFileError::Broken(
                    "its header says the same thing twice",
                ));
            }
        }
        Ok(Facts(facts))
    }

    fn number(&self, name: &str) -> Option<u64> {
        match self.0.get(name)? {
            Fact::Number(number) => Some(*number),
            Fact::Text(_) | Fact::List(_) | Fact::Other => None,
        }
    }

    fn text(&self, name: &str) -> Result<Option<&'a str>, ModelFileError> {
        match self.0.get(name) {
            None => Ok(None),
            Some(Fact::Text(text)) => as_text(text).map(Some),
            Some(Fact::Number(_) | Fact::List(_) | Fact::Other) => Err(NOT_TEXT),
        }
    }

    fn part(&self) -> Result<Option<ModelPart>, ModelFileError> {
        let Some(count) = self.number("split.count").filter(|count| *count > 1) else {
            return Ok(None);
        };
        self.number("split.no")
            .filter(|index| *index < count)
            .map(|index| Some(ModelPart { index, count }))
            .ok_or(ModelFileError::Broken(
                "it doesn't say which part of a model it is",
            ))
    }

    fn alignment(&self) -> Result<u64, ModelFileError> {
        if !self.0.contains_key("general.alignment") {
            return Ok(32);
        }
        self.number("general.alignment")
            .filter(|step| step.is_power_of_two() && *step <= LARGEST_ALIGNMENT)
            .ok_or(ModelFileError::Broken(
                "its data is spaced in an unusual way",
            ))
    }

    /// Checks the marks that begin and end a prompt. Templates put their text in every prompt, and
    /// it comes from the file's own word list. One of the kind made for marks is always read as
    /// that one mark. Any other is read as the words it holds, so it has to be too short for them.
    fn check_marks(&self) -> Result<(), ModelFileError> {
        let Some(Fact::List(words)) = self.0.get("tokenizer.ggml.tokens") else {
            return Ok(());
        };
        let kinds = match self.0.get("tokenizer.ggml.token_type") {
            Some(Fact::List(kinds)) => Some(kinds),
            _ => None,
        };
        let named = ["tokenizer.ggml.bos_token_id", "tokenizer.ggml.eos_token_id"]
            .into_iter()
            .filter_map(|name| self.number(name));
        for place in named.chain(USUAL_MARKS) {
            let is_mark = kinds.and_then(|kinds| kinds.number_at(place)) == Some(KIND_OF_MARKS);
            let length = words.text_at(place).map_or(0, <[u8]>::len);
            if !is_mark && length > LONGEST_PLAIN_MARK {
                return Err(ModelFileError::WordsInMark);
            }
        }
        Ok(())
    }

    /// The templates, the default one first and the others by their names.
    fn chat_templates(&self) -> Result<Vec<ChatTemplate>, ModelFileError> {
        let mut templates = Vec::new();
        for (key, fact) in &self.0 {
            let Some(rest) = key.strip_prefix(CHAT_TEMPLATE) else {
                continue;
            };
            let name = rest.strip_prefix('.').map(str::to_owned);
            // `tokenizer.chat_templates` lists the names alone.
            if name.is_none() && !rest.is_empty() {
                continue;
            }
            let Fact::Text(text) = fact else {
                return Err(NOT_TEXT);
            };
            let text = as_text(text)?.to_owned();
            templates.push(ChatTemplate { name, text });
        }
        templates.sort_by(|one, other| one.name.cmp(&other.name));
        Ok(templates)
    }
}

/// Where llama.cpp looks for the marks in a word list that doesn't say, by the kind of list.
const USUAL_MARKS: [u64; 4] = [1, 2, 11, 101];

/// The kind of word that llama.cpp calls a control token.
const KIND_OF_MARKS: u64 = 3;

/// The longest text in bytes that a mark of another kind may have. `</s>` has 4.
const LONGEST_PLAIN_MARK: usize = 16;

const NOT_TEXT: ModelFileError =
    ModelFileError::Broken("its header has something else where a text belongs");

/// The text in `bytes`. llama.cpp ends one at a zero byte, so what follows would show only here.
fn as_text(bytes: &[u8]) -> Result<&str, ModelFileError> {
    std::str::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
        .ok_or(NOT_TEXT)
}

/// How large the data of a file's tensors is.
struct Tensors {
    count: u64,
    in_memory: u64,
    on_disk: u64,
    /// Where the data ends, counted from where it begins and without the last tensor's padding.
    end: u64,
    alignment: u64,
}

impl Tensors {
    fn read(
        header: &mut HeaderBytes<'_>,
        count: u64,
        alignment: u64,
    ) -> Result<Tensors, ModelFileError> {
        let mut names = HashSet::new();
        let mut tensors = Tensors {
            count,
            in_memory: 0,
            on_disk: 0,
            end: 0,
            alignment,
        };
        for _ in 0..count {
            let name = header.name()?;
            if !names.insert(name) {
                return Err(ModelFileError::Broken("it holds the same tensor twice"));
            }
            let bytes = tensor_size(header)?;
            // Each tensor starts right after the one before it, so nothing can hide between two.
            if Some(header.u64()?) != tensors.end.checked_next_multiple_of(alignment) {
                return Err(ModelFileError::Broken(
                    "its tensors don't follow each other",
                ));
            }
            tensors.add(name, bytes).ok_or(TENSOR_TOO_LARGE)?;
        }
        Ok(tensors)
    }

    fn add(&mut self, name: &str, bytes: u64) -> Option<()> {
        let start = self.end.checked_next_multiple_of(self.alignment)?;
        self.end = start.checked_add(bytes)?;
        let place = if name == TABLE_LEFT_ON_DISK {
            &mut self.on_disk
        } else {
            &mut self.in_memory
        };
        *place = place.checked_add(bytes)?;
        Some(())
    }

    /// Checks that the data, which begins after `header` bytes, ends where the file does. The last
    /// tensor may have its padding or not.
    fn end_with_the_file(&self, header: u64, file_bytes: u64) -> Result<(), ModelFileError> {
        let start = header.checked_next_multiple_of(self.alignment);
        let end = start.and_then(|start| start.checked_add(self.end));
        let padded = end.and_then(|end| end.checked_next_multiple_of(self.alignment));
        let (Some(end), Some(padded)) = (end, padded) else {
            return Err(TENSOR_TOO_LARGE);
        };
        // A part of a split model may hold facts alone, with no padding after them.
        let end = if self.count == 0 { header } else { end };
        if file_bytes < end {
            return Err(ModelFileError::CutShort {
                missing: end - file_bytes,
            });
        }
        if file_bytes > padded {
            return Err(ModelFileError::MoreAfterTheEnd {
                extra: file_bytes - padded,
            });
        }
        Ok(())
    }
}

const TENSOR_TOO_LARGE: ModelFileError =
    ModelFileError::Broken("it says a tensor has a size that can't be");

/// The most dimensions a tensor has in this format.
const MOST_DIMENSIONS: u32 = 4;

/// Reads a tensor's shape and kind, and gives its size in bytes.
fn tensor_size(header: &mut HeaderBytes<'_>) -> Result<u64, ModelFileError> {
    let dimensions = header.u32()?;
    if dimensions > MOST_DIMENSIONS {
        return Err(TENSOR_TOO_LARGE);
    }
    let mut row = 1;
    let mut numbers: u64 = 1;
    for dimension in 0..dimensions {
        let length = header.u64()?;
        if dimension == 0 {
            row = length;
        }
        numbers = numbers.checked_mul(length).ok_or(TENSOR_TOO_LARGE)?;
    }
    tensor_bytes(header.u32()?, row, numbers).ok_or(ModelFileError::Broken(
        "it holds a tensor whose size Halter can't tell",
    ))
}
