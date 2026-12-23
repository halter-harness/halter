//! The tool that shows the model a picture or a PDF.
//!
//! The file's bytes are read where the session's commands run, so a path leads no further than it
//! would for a command. What decodes them is a process of its own that can reach nothing.

use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::OnceCell;

use crate::added_tool::{
    AddedTool, CallEnding, OwnTool, RunTool, RunningCall, StopCall, ToolAnswer,
};
use crate::clock::Clock;
use crate::file_reader::request::{FileKind, ReaderReply, ReaderRequest, UnreadFormat, Unreadable};
use crate::file_reader::{Answer, FileReader, ReadFailure};
use crate::grant::Mask;
use crate::manifest::Manifest;
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::sha256::sha256_hex;
use crate::tool::ToolSpec;
use crate::tool::file_read::FileRequest;
use crate::tool::output_file::{OUTPUTS_VARIABLE, OutputFolder, OutputLimits};
use crate::tool::shell::Shell;
use crate::tool_word::ToolWord;
use crate::unseen_characters::with_unseen_written_out;
pub use crate::view_input::VIEW;
use crate::view_input::{ViewInput, tool_spec};
use crate::viewed::{Made, Viewed};

/// How long one call may take. The two processes that decode a file have 20 seconds each.
const CALL_LIMIT: Duration = Duration::from_secs(60);

/// The longest reason a decoder gives that the model is shown, in characters.
const LONGEST_REASON: usize = 300;

/// What the model is told of the tool.
pub fn spec() -> ToolSpec {
    tool_spec()
}

/// What a call with `input` asks to see, for a screen: `scan.pdf, page 3`. An input that the tool
/// refuses is given as it is.
pub fn asked_for(input: &Value) -> String {
    ViewInput::read(input).map_or_else(|_| input.to_string(), |asked| asked.named())
}

/// Whether a session that began as `manifest` says has the tool.
pub fn is_offered(manifest: &Manifest) -> bool {
    manifest.tools.iter().any(|spec| spec.name == VIEW)
}

/// Where the tool works.
#[derive(Debug, Clone, Copy)]
pub enum ViewPlace<'a> {
    /// In the session's sandbox.
    Sandbox(&'a SessionSandbox),
    /// In a container that is the boundary, where the halter binary at this path decodes the
    /// files. An attack on a decoder then reaches what the container holds.
    Outside(&'a Path),
}

/// The tool for the session in `session_folder`, whose commands start in `workspace`.
pub fn view_tool<C: Clock + Debug + 'static>(
    place: ViewPlace<'_>,
    workspace: &Path,
    session_folder: &Path,
    clock: C,
) -> AddedTool {
    let outputs = OutputFolder::new(session_folder, OutputLimits::DEFAULT);
    let workspace = workspace.to_path_buf();
    let (files, reader, checked, mask) = match place {
        ViewPlace::Sandbox(sandbox) => (
            sandbox.file_shell(workspace.clone(), outputs),
            sandbox.file_reader().clone(),
            OnceCell::new(),
            sandbox.mask().clone(),
        ),
        ViewPlace::Outside(entry) => (
            Shell::new(workspace.clone(), Vec::new(), outputs),
            FileReader::outside(entry.to_path_buf()),
            // There is no sandbox to check.
            OnceCell::new_with(Some(())),
            // Nor is a credential granted.
            Mask::default(),
        ),
    };
    AddedTool {
        spec: tool_spec(),
        server: None,
        own: Some(OwnTool::View),
        word: ToolWord::Read,
        writes_workspace: false,
        limit: CALL_LIMIT,
        runner: Arc::new(FileViewer {
            files,
            reader,
            checked,
            mask,
            workspace,
            session_folder: session_folder.to_path_buf(),
            clock,
        }),
    }
}

/// Shows files to one session's model.
#[derive(Debug)]
struct FileViewer<C> {
    files: Shell,
    reader: FileReader,
    /// Set once the reader's sandbox was seen to hold.
    checked: OnceCell<()>,
    /// Hides the credentials the session was granted.
    mask: Mask,
    workspace: PathBuf,
    session_folder: PathBuf,
    clock: C,
}

/// Why a file is not shown.
enum NotShown {
    /// For this reason, in Halter's own words, which end with no full stop.
    Because(String),
    /// For this reason, in words the file may have led a decoder to.
    AsRead(String),
    /// The call was over first.
    Over(CallEnding),
}

/// Why the call is over before its file was read.
#[derive(Debug, Clone, Copy)]
enum Over {
    Stopped,
    TookLongerThan(Duration),
}

impl From<Over> for NotShown {
    fn from(over: Over) -> NotShown {
        NotShown::Over(match over {
            Over::Stopped => CallEnding::NotSent {
                why: "The user stopped this call, so nothing was shown.".to_owned(),
            },
            Over::TookLongerThan(limit) => failed(format!(
                "Nothing was shown: this took more than {} seconds.",
                limit.as_secs()
            )),
        })
    }
}

impl<C: Clock + Debug> RunTool for FileViewer<C> {
    fn run<'a>(
        &'a self,
        _name: &'a str,
        input: &'a Value,
        limit: Duration,
        stop: StopCall<'a>,
    ) -> RunningCall<'a> {
        Box::pin(async move {
            let asked = match ViewInput::read(input) {
                Ok(asked) => asked,
                Err(problem) => {
                    let text = format!("the input does not fit the {VIEW} tool: {problem}");
                    return answered(failed(text), WrittenBy::Halter);
                }
            };
            let mut over = pin!(async {
                tokio::select! {
                    () = stop => Over::Stopped,
                    () = self.clock.sleep(limit) => Over::TookLongerThan(limit),
                }
            });
            let named = asked.named();
            match self.shown(asked, over.as_mut()).await {
                Ok(viewed) => answered(CallEnding::Viewed(Box::new(viewed)), WrittenBy::TheFile),
                Err(NotShown::Because(why)) => {
                    answered(failed(format!("{named}: {why}.")), WrittenBy::Halter)
                }
                Err(NotShown::AsRead(why)) => {
                    answered(failed(format!("{named}: {why}.")), WrittenBy::TheFile)
                }
                Err(NotShown::Over(ending)) => answered(ending, WrittenBy::Halter),
            }
        })
    }
}

/// Whose words an answer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WrittenBy {
    Halter,
    TheFile,
}

fn answered(ending: CallEnding, by: WrittenBy) -> ToolAnswer {
    ToolAnswer {
        ending,
        files: Vec::new(),
        outside_text: by == WrittenBy::TheFile,
        addresses: Vec::new(),
        network: None,
    }
}

fn failed(text: String) -> CallEnding {
    CallEnding::Answered {
        text,
        is_error: true,
    }
}

impl<C: Clock> FileViewer<C> {
    /// Reads and decodes what is `asked` for, unless `over` comes first.
    async fn shown(
        &self,
        asked: ViewInput,
        mut over: Pin<&mut impl Future<Output = Over>>,
    ) -> Result<Viewed, NotShown> {
        let request = FileRequest {
            workspace: self.workspace.clone(),
            path: self.path_to(&asked.path),
        };
        let file = self
            .files
            .read_file(request, over.as_mut(), &self.clock)
            .await?
            .map_err(NotShown::Because)?;
        let made = tokio::select! {
            biased;
            made = self.made_of(&asked, &file) => made?,
            over = over => return Err(over.into()),
        };
        Ok(Viewed {
            asked,
            source_sha256: sha256_hex(&file),
            made,
        })
    }

    /// The file that `path` names. The model knows the outputs folder by its variable alone.
    fn path_to(&self, path: &str) -> PathBuf {
        let in_outputs = path
            .strip_prefix('$')
            .and_then(|path| path.strip_prefix(OUTPUTS_VARIABLE))
            .and_then(|path| path.strip_prefix('/'));
        match in_outputs {
            Some(name) => self.files.outputs().join(name),
            None => PathBuf::from(path),
        }
    }

    async fn made_of(&self, asked: &ViewInput, file: &[u8]) -> Result<Made, NotShown> {
        let checked = self
            .checked
            .get_or_try_init(|| self.reader.check(&self.session_folder, &self.clock));
        if let Err(problem) = checked.await {
            return Err(NotShown::Because(format!(
                "it was not opened, since {problem}"
            )));
        }
        let region = asked.region;
        let request = match asked.page {
            Some(page) => ReaderRequest::PdfPage { page, region },
            None => ReaderRequest::Picture { region },
        };
        let read = self.reader.read(&request, file, &self.clock).await;
        let is_whole_pdf = matches!(
            &read,
            Ok(Answer {
                reply: ReaderReply::Unreadable {
                    reason: Unreadable::NotAPicture {
                        kind: FileKind::Pdf
                    }
                },
                ..
            })
        );
        let read = match (is_whole_pdf, region) {
            (true, Some(_)) => {
                return Err(NotShown::Because(
                    "a region of a PDF needs page as well".to_owned(),
                ));
            }
            (true, None) => self.reader.read_pdf_text(file, &self.clock).await,
            (false, _) => read,
        };
        self.made_from(read.map_err(|failure| self.not_read(&failure))?)
    }

    /// What the reader's `answer` holds, or why it holds nothing to show.
    fn made_from(&self, answer: Answer) -> Result<Made, NotShown> {
        match answer.reply {
            ReaderReply::Picture { picture } => Ok(Made::Picture {
                picture,
                bytes: answer.contents,
            }),
            ReaderReply::PdfText { text } => match String::from_utf8(answer.contents) {
                Ok(words) => Ok(Made::Text { text, words }),
                Err(error) => Err(NotShown::Because(error.to_string())),
            },
            ReaderReply::Unreadable { reason } => Err(self.unreadable(&reason)),
            ReaderReply::Identified { .. } | ReaderReply::GotOut { .. } => Err(NotShown::Because(
                "the process that reads files answered another question".to_owned(),
            )),
        }
    }

    fn not_read(&self, failure: &ReadFailure) -> NotShown {
        match failure {
            ReadFailure::NoAnswer(_) => NotShown::AsRead(cleaned(&self.mask, &failure.to_string())),
            ReadFailure::TimedOut
            | ReadFailure::OutOfMemory
            | ReadFailure::MemoryNotSeen
            | ReadFailure::TooLong
            | ReadFailure::NotStarted(_) => {
                NotShown::Because(cleaned(&self.mask, &failure.to_string()))
            }
        }
    }

    fn unreadable(&self, reason: &Unreadable) -> NotShown {
        match reason {
            Unreadable::NotAPicture { kind } => {
                NotShown::Because(what_to_do_with(*kind).to_owned())
            }
            Unreadable::NotAPdf { kind } => NotShown::Because(match kind {
                FileKind::Picture { .. } => {
                    "this is a picture, which has no pages. Leave page out".to_owned()
                }
                FileKind::Pdf | FileKind::Text | FileKind::Unread { .. } | FileKind::Unknown => {
                    what_to_do_with(*kind).to_owned()
                }
            }),
            Unreadable::Damaged { .. } | Unreadable::Unsupported { .. } => {
                NotShown::AsRead(cleaned(&self.mask, &reason.to_string()))
            }
            Unreadable::TooLarge { .. }
            | Unreadable::Locked
            | Unreadable::NoSuchPage { .. }
            | Unreadable::EmptyRegion { .. } => NotShown::Because(reason.to_string()),
        }
    }
}

/// What a file that can't be shown is, and what the model can do with it.
fn what_to_do_with(kind: FileKind) -> &'static str {
    let format = match kind {
        FileKind::Text => return "this is a text file. Read it with the shell",
        FileKind::Picture { .. } | FileKind::Pdf | FileKind::Unknown => {
            return "this is no picture or PDF that Halter knows. Look at it with the shell";
        }
        FileKind::Unread { format } => format,
    };
    match format {
        UnreadFormat::Heic => "this is a HEIC picture. Convert it to PNG or JPEG first",
        UnreadFormat::Avif => "this is an AVIF picture. Convert it to PNG or JPEG first",
        UnreadFormat::Tiff => "this is a TIFF picture. Convert it to PNG or JPEG first",
        UnreadFormat::Bmp => "this is a BMP picture. Convert it to PNG or JPEG first",
        UnreadFormat::JpegXl => "this is a JPEG XL picture. Convert it to PNG or JPEG first",
        UnreadFormat::Photoshop => "this is a Photoshop picture. Convert it to PNG or JPEG first",
        UnreadFormat::Zip => {
            "this is a ZIP archive, as the files of Word, Excel and PowerPoint are too. Open it \
             with the shell"
        }
        UnreadFormat::OldOffice => {
            "this is an Office file of the kind before 2007. Open it with the shell"
        }
        UnreadFormat::Gzip => "this is a file packed with gzip. Unpack it with the shell",
        UnreadFormat::Program => "this is a program",
        UnreadFormat::Sqlite => "this is a SQLite database. Open it with the shell",
    }
}

/// `reason` in one line of what a screen shows, cut when it is long. A file can have written it.
fn cleaned(mask: &Mask, reason: &str) -> String {
    // Masked before the cut, which could leave part of a value that nothing finds.
    let masked = mask.text(reason);
    let line = masked.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown: String = with_unseen_written_out(&line)
        .chars()
        .take(LONGEST_REASON)
        .collect();
    shown.trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grant::mask_for;

    #[test]
    fn a_credential_at_the_cut_of_a_long_reason_leaves_nothing_of_itself() {
        let token = "made-up-token-0123456789";
        let mask = mask_for(
            &["CI_TOKEN".to_owned()],
            &[("CI_TOKEN".into(), token.into())],
        );
        let start = "x".repeat(LONGEST_REASON - 10);
        let reason = cleaned(&mask, &format!("{start}{token} and more"));
        assert_eq!(reason.chars().count(), LONGEST_REASON);
        assert!(!reason.contains("made-up"), "{reason}");
    }
}
