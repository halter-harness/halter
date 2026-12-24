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

use crate::added_tool::{
    AddedTool, CallEnding, OwnTool, RunTool, RunningCall, StopCall, ToolAnswer, ToolRunner,
};
use crate::clock::Clock;
use crate::file_decoder::{FileDecoder, NotDecoded};
use crate::file_reader::ReadFailure;
use crate::file_reader::request::{FileKind, UnreadFormat, Unreadable};
use crate::manifest::Manifest;
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::sha256::sha256_hex;
use crate::tool::ToolSpec;
use crate::tool::file_read::FileRequest;
use crate::tool::output_file::{OUTPUTS_VARIABLE, OutputFolder, OutputLimits};
use crate::tool::shell::Shell;
use crate::tool_word::ToolWord;
pub use crate::view_input::VIEW;
use crate::view_input::{ViewInput, tool_spec};
use crate::viewed::{Made, Viewed, for_a_person};

/// How long one call may take. The two processes that decode a file have 20 seconds each.
const CALL_LIMIT: Duration = Duration::from_secs(60);

/// What the model is told of the tool.
pub fn spec() -> ToolSpec {
    tool_spec()
}

/// What a call with `input` asks to see, for a screen: `scan.pdf, page 3`. An input that the tool
/// refuses is given as it is.
pub fn asked_for(input: &Value) -> String {
    ViewInput::read(input).map_or_else(|_| input.to_string(), |asked| asked.named())
}

/// What a screen shows of `output`, which is what a call gave the model. It says what was sent, where
/// the model reads what it was shown.
pub fn shown_to_a_person(output: &str) -> String {
    for_a_person(output)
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
    let (files, decoder) = match place {
        ViewPlace::Sandbox(sandbox) => (
            sandbox.file_shell(workspace.clone(), outputs),
            FileDecoder::sandboxed(sandbox, session_folder),
        ),
        ViewPlace::Outside(entry) => (
            Shell::new(workspace.clone(), Vec::new(), outputs),
            FileDecoder::outside(entry, session_folder),
        ),
    };
    AddedTool {
        spec: tool_spec(),
        server: None,
        own: Some(OwnTool::View),
        word: ToolWord::Read,
        writes_workspace: false,
        limit: CALL_LIMIT,
        runner: ToolRunner::Tool(Arc::new(FileViewer {
            files,
            decoder,
            workspace,
            clock,
        })),
    }
}

/// Shows files to one session's model.
#[derive(Debug)]
struct FileViewer<C> {
    files: Shell,
    decoder: FileDecoder,
    workspace: PathBuf,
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
        let decoded = self
            .decoder
            .decode(asked.page, asked.region, file, &self.clock);
        decoded.await.map_err(|problem| self.not_shown(&problem))
    }

    fn not_shown(&self, problem: &NotDecoded) -> NotShown {
        let as_written = || self.decoder.cleaned(&problem.to_string());
        match problem {
            NotDecoded::NotRead(ReadFailure::NoAnswer(_))
            | NotDecoded::Unreadable(Unreadable::Damaged { .. } | Unreadable::Unsupported { .. }) => {
                NotShown::AsRead(as_written())
            }
            NotDecoded::Unreadable(Unreadable::NotAPdf {
                kind: FileKind::Picture { .. },
            }) => NotShown::Because(
                "this is a picture, which has no pages. Leave page out".to_owned(),
            ),
            NotDecoded::Unreadable(
                Unreadable::NotAPicture { kind } | Unreadable::NotAPdf { kind },
            ) => NotShown::Because(what_to_do_with(*kind).to_owned()),
            NotDecoded::Unreadable(
                Unreadable::TooLarge { .. }
                | Unreadable::Locked
                | Unreadable::NoSuchPage { .. }
                | Unreadable::EmptyRegion { .. },
            )
            | NotDecoded::NotRead(
                ReadFailure::TimedOut
                | ReadFailure::OutOfMemory
                | ReadFailure::MemoryNotSeen
                | ReadFailure::TooLong
                | ReadFailure::NotStarted(_),
            )
            | NotDecoded::NotChecked(_)
            | NotDecoded::RegionOfNoPage
            | NotDecoded::AnotherAnswer => NotShown::Because(as_written()),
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
