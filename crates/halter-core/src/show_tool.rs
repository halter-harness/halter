//! The tool that shows the user a document as a page, or leaves an app for them to open.
//!
//! The page's file and the files that it names are read where the session's commands run, so a path in it
//! leads no further than it would for a command. What the user sees is a kept copy, so nothing that a
//! command does later changes it.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::time::Duration;

use halter_pages::{App, Document, MOST_MARKDOWN, MOST_PAGE, app, document, named_files};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::added_tool::{
    AddedTool, CallEnding, OwnTool, RunTool, RunningCall, StopCall, ToolAnswer, ToolRunner,
};
use crate::clock::Clock;
use crate::manifest::Manifest;
use crate::page_store::{KeptAs, LONGEST_TITLE, NewVersion, PAGES_VARIABLE, PageStore};
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::sha256::sha256_hex;
use crate::shown_page::{PageKind, PageOpener, PageOpening, ShownPage};
use crate::tool::ToolSpec;
use crate::tool::edit::EditInput;
use crate::tool::edit_step::{EditReply, EditRequest, EditStep};
use crate::tool::file_read::FileRequest;
use crate::tool::output_file::{OUTPUTS_VARIABLE, OutputFolder, OutputLimits};
use crate::tool::shell::Shell;
use crate::tool_word::ToolWord;
use crate::workspace_loss::without_dots;

/// The name the model calls the tool by.
pub const SHOW: &str = "show";

/// How long one call may take.
const CALL_LIMIT: Duration = Duration::from_secs(60);

/// How many files a page may name.
const MOST_FILES: usize = 100;

/// How many bytes the files of a page may have together: more than the charts, the tables and the
/// pictures of the largest page.
const MOST_BYTES: usize = 80 * 1024 * 1024;

/// The longest reason that the model gets, in characters. It can quote the document.
const LONGEST_REASON: usize = 1000;

/// What the model is told of the tool.
pub fn spec() -> ToolSpec {
    let mut input_schema = json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "The Markdown or HTML file." }
        },
        "required": ["path"],
        "additionalProperties": false
    });
    // A request's hash covers the bytes of the specs, so their fields have one order.
    input_schema.sort_all_objects();
    ToolSpec {
        name: SHOW.to_owned(),
        description: DESCRIPTION.to_owned(),
        input_schema,
    }
}

/// When to use the tool, and what a document can hold.
const DESCRIPTION: &str = "\
Show the user a Markdown file as a page in their browser. Use it when they ask for a page, a \
document, a report or a chart, never for an ordinary answer. Write a new file with a \
command in $HALTER_PAGES, which outlives the session. After a change, call it again. Local pictures work. A chart or a table \
reads a CSV beside the file, so don't copy its numbers:
```chart
type: line
data: days.csv
x: day
y: solved, cost
title: Solved per day
```
type is line or bar, unit is optional. A ```table block takes data and columns.
Only for something with controls, such as a calculator, write one .html file with its script and \
style in it. It runs in a locked frame: it loads nothing from outside, and storage, forms that are \
sent and dialogs fail there. The user opens it.";

/// How many of the addresses in an app the model is told.
const MOST_ADDRESSES: usize = 10;

/// The longest part of an address that the model is told, in characters.
const LONGEST_ADDRESS: usize = 200;

/// What a call asks to show.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShowInput {
    path: String,
}

/// What a call with `input` asks to show, for a screen. An input that the tool refuses is given as it
/// is.
pub fn asked_for(input: &Value) -> String {
    ShowInput::deserialize(input).map_or_else(|_| input.to_string(), |asked| asked.path)
}

/// Whether a session that began as `manifest` says has the tool.
pub fn is_offered(manifest: &Manifest) -> bool {
    manifest.tools.iter().any(|spec| spec.name == SHOW)
}

/// The tool for the session in `session_folder`, whose commands start in `workspace` and run in
/// `sandbox`, and what changes a page's file on the user's word. None when the sandbox gives commands
/// no folder for pages. The pages are kept in `store`, and `opener` brings each that the tool shows
/// before the user.
pub fn show_tool<C: Clock + Debug + 'static>(
    sandbox: &SessionSandbox,
    workspace: &Path,
    session_folder: &Path,
    store: PageStore,
    opener: Arc<dyn PageOpener>,
    clock: C,
) -> Option<(AddedTool, PageEditor<C>)> {
    let pages_folder = sandbox.pages_folder()?.to_path_buf();
    let outputs = OutputFolder::new(session_folder, OutputLimits::DEFAULT);
    let workspace = workspace.to_path_buf();
    let shower = Arc::new(PageShower {
        files: sandbox.file_shell(workspace.clone(), outputs),
        workspace,
        pages_folder,
        store,
        opener,
        clock,
    });
    let tool = AddedTool {
        spec: spec(),
        server: None,
        own: Some(OwnTool::Show),
        word: ToolWord::Read,
        writes_workspace: false,
        limit: CALL_LIMIT,
        runner: ToolRunner::Tool(shower.clone()),
    };
    Some((tool, PageEditor(shower)))
}

/// Changes the file of a page to what the user wrote, where the session's commands run. So it writes
/// nothing that a command could not.
#[derive(Debug)]
pub struct PageEditor<C>(Arc<PageShower<C>>);

/// Why a page is not what the user wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotEdited {
    /// The file is no longer what the user began with, and stays as it is.
    Changed,
    /// It can't be written, for this reason, and stays as it is.
    NotWritten(String),
    /// The file is what the user wrote, but it can't be shown, for this reason.
    NotShown(String),
}

impl<C: Clock> PageEditor<C> {
    /// The text of the file at `source`, or why there is none, in words that follow the path.
    pub async fn text(&self, source: &Path) -> Result<String, String> {
        let limit = pin!(self.limit());
        let read = self.0.read(source, limit).await;
        let bytes = read.map_err(NotShown::why)??;
        String::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_owned())
    }

    /// Why the user's text can't become the file at `source` whatever it is, in words that follow the
    /// path, or none when it may.
    #[must_use]
    pub fn keeps_out(&self, source: &Path) -> Option<&'static str> {
        // A command can put a link where the page's file was, and the user means that file.
        let is_link = source.is_symlink();
        is_link.then_some("it is a link, and Halter writes a page to no other file")
    }

    /// Makes `text` the whole of the file at `source`, which held `was`, or none when it was not there,
    /// and keeps it as the page's newest version. Nothing opens: a tab with the page shows it by
    /// itself.
    ///
    /// Dropping the future leaves the file with either the old text or the new one.
    pub async fn replace(
        &self,
        source: &Path,
        was: Option<&str>,
        text: &str,
    ) -> Result<KeptAs, NotEdited> {
        if let Some(why) = self.keeps_out(source) {
            return Err(NotEdited::NotWritten(why.to_owned()));
        }
        let now = self.text(source).await.ok();
        if now.as_deref() != was {
            return Err(NotEdited::Changed);
        }
        self.write(source, was, text).await?;
        let kept = self.0.kept(source.to_path_buf(), pin!(self.limit())).await;
        let kept = kept.map_err(|why| NotEdited::NotShown(why.why()))?;
        Ok(kept.page)
    }

    async fn write(&self, source: &Path, was: Option<&str>, text: &str) -> Result<(), NotEdited> {
        let step = |step| EditRequest {
            step,
            input: EditInput {
                path: source.to_string_lossy().into_owned(),
                old_text: was.unwrap_or_default().to_owned(),
                new_text: text.to_owned(),
            },
            workspace: self.0.workspace.clone(),
            session_id: "page".to_owned(),
            call_id: "edited by the user".to_owned(),
        };
        let not_written = |why| Err(NotEdited::NotWritten(why));
        let (before_sha256, after_sha256) = match self.0.files.edit(&step(EditStep::Plan)).await {
            EditReply::Planned {
                before_sha256,
                after_sha256,
            } => (before_sha256, after_sha256),
            EditReply::Refused { text } | EditReply::Unknown { why: text } => {
                return not_written(text);
            }
            EditReply::Made { .. } | EditReply::Landed | EditReply::NotLanded => {
                return not_written("the plan got no answer".to_owned());
            }
        };
        if before_sha256 != was.map(|was| sha256_hex(was.as_bytes())) {
            return Err(NotEdited::Changed);
        }
        let apply = step(EditStep::Apply {
            before_sha256,
            after_sha256,
        });
        match self.0.files.edit(&apply).await {
            EditReply::Made { .. } => Ok(()),
            EditReply::Refused { text } | EditReply::Unknown { why: text } => not_written(text),
            EditReply::Planned { .. } | EditReply::Landed | EditReply::NotLanded => {
                not_written("the write got no answer".to_owned())
            }
        }
    }

    async fn limit(&self) -> Over {
        self.0.clock.sleep(CALL_LIMIT).await;
        Over::TookLongerThan(CALL_LIMIT)
    }
}

/// Shows documents to one session's user.
#[derive(Debug)]
struct PageShower<C> {
    files: Shell,
    workspace: PathBuf,
    pages_folder: PathBuf,
    store: PageStore,
    opener: Arc<dyn PageOpener>,
    clock: C,
}

/// A version that was just kept.
struct NewlyKept {
    page: KeptAs,
    title: String,
    kind: PageKind,
    /// What of its file the user doesn't get, in sentences.
    left_out: Vec<String>,
}

/// What the text of a page's file became.
struct Made {
    text: String,
    title: Option<String>,
    content: String,
    left_out: Vec<String>,
}

/// Why the call is over before its page was kept.
#[derive(Debug, Clone, Copy)]
enum Over {
    Stopped,
    TookLongerThan(Duration),
}

/// Why a document is not shown.
enum NotShown {
    /// For this reason, which ends with no full stop.
    Because(String),
    /// The call was over first.
    Over(Over),
}

impl From<Over> for NotShown {
    fn from(over: Over) -> NotShown {
        NotShown::Over(over)
    }
}

impl NotShown {
    /// Why, in words that end with no full stop.
    fn why(self) -> String {
        match self {
            NotShown::Over(Over::Stopped) => "the user stopped it".to_owned(),
            NotShown::Over(Over::TookLongerThan(limit)) => {
                format!("this took more than {} seconds", limit.as_secs())
            }
            NotShown::Because(why) => why.chars().take(LONGEST_REASON).collect(),
        }
    }

    fn ending(self, path: &str) -> CallEnding {
        let text = match self {
            NotShown::Over(Over::Stopped) => {
                return CallEnding::NotSent {
                    why: "The user stopped this call, so nothing was shown.".to_owned(),
                };
            }
            NotShown::Over(Over::TookLongerThan(_)) => {
                format!("Nothing was shown: {}.", self.why())
            }
            NotShown::Because(_) => format!("{path} was not shown: {}.", self.why()),
        };
        CallEnding::Answered {
            text,
            is_error: true,
        }
    }
}

impl<C: Clock + Debug> RunTool for PageShower<C> {
    fn run<'a>(
        &'a self,
        _name: &'a str,
        input: &'a Value,
        limit: Duration,
        stop: StopCall<'a>,
    ) -> RunningCall<'a> {
        Box::pin(async move {
            let asked = match ShowInput::deserialize(input) {
                Ok(asked) => asked,
                Err(problem) => {
                    return answered(CallEnding::Answered {
                        text: format!("the input does not fit the {SHOW} tool: {problem}"),
                        is_error: true,
                    });
                }
            };
            let mut over = pin!(async {
                tokio::select! {
                    () = stop => Over::Stopped,
                    () = self.clock.sleep(limit) => Over::TookLongerThan(limit),
                }
            });
            let shown = self.shown(&asked.path, over.as_mut()).await;
            answered(shown.unwrap_or_else(|why| why.ending(&asked.path)))
        })
    }
}

fn answered(ending: CallEnding) -> ToolAnswer {
    ToolAnswer {
        ending,
        files: Vec::new(),
        outside_text: false,
        addresses: Vec::new(),
        network: None,
    }
}

impl<C: Clock> PageShower<C> {
    /// Keeps a version of the page from the file at `path` and brings it before the user, unless `over`
    /// comes first.
    async fn shown(
        &self,
        path: &str,
        over: Pin<&mut impl Future<Output = Over>>,
    ) -> Result<CallEnding, NotShown> {
        let NewlyKept {
            page: KeptAs { page, version },
            title,
            kind,
            left_out,
        } = self.kept(self.path_to(path), over).await?;
        let page = ShownPage {
            opening: match kind {
                PageKind::Document => self.opener.open(&page, version).await,
                PageKind::App => self.opener.offer(&page),
            },
            page,
            version,
            title,
            kind,
        };
        Ok(CallEnding::Shown {
            text: told_of(&page, &left_out),
            page: Box::new(page),
        })
    }

    /// Keeps a version of the page from the file at `source`, unless `over` comes first.
    async fn kept(
        &self,
        source: PathBuf,
        mut over: Pin<&mut impl Future<Output = Over>>,
    ) -> Result<NewlyKept, NotShown> {
        let kind = kind_of(&source).ok_or_else(|| {
            let why = "it is no Markdown or HTML file, whose name ends in .md or .html";
            NotShown::Because(why.to_owned())
        })?;
        let Made {
            text,
            title,
            content,
            left_out,
        } = match kind {
            PageKind::Document => self.document(&source, over.as_mut()).await?,
            PageKind::App => self.app(&source, over.as_mut()).await?,
        };
        let title = title.unwrap_or_else(|| named_after(&source));
        let title: String = title.chars().take(LONGEST_TITLE).collect();
        let version = NewVersion {
            source,
            title: title.clone(),
            kind,
            text,
            content,
        };
        let kept = tokio::select! {
            biased;
            kept = self.store.keep(version, &self.clock) => kept,
            over = over => return Err(over.into()),
        };
        let page = kept.map_err(|problem| NotShown::Because(problem.to_string()))?;
        Ok(NewlyKept {
            page,
            title,
            kind,
            left_out,
        })
    }

    /// The document that the Markdown at `source` makes.
    async fn document(
        &self,
        source: &Path,
        mut over: Pin<&mut impl Future<Output = Over>>,
    ) -> Result<Made, NotShown> {
        // Checked before anything looks through the whole of it for the files it names.
        let most = (MOST_MARKDOWN, "2 MB");
        let text = self.text_of(source, most, over.as_mut()).await?;
        let files = self.files_of(&text, source, over.as_mut()).await?;
        let make = move || {
            let Document {
                title,
                content,
                left_out,
            } = document(&text, &files).map_err(|problem| problem.to_string())?;
            Ok(Made {
                text,
                title,
                content,
                left_out,
            })
        };
        made(make, over).await
    }

    /// The app that the HTML at `source` makes.
    async fn app(
        &self,
        source: &Path,
        mut over: Pin<&mut impl Future<Output = Over>>,
    ) -> Result<Made, NotShown> {
        let text = self.text_of(source, (MOST_PAGE, "20 MB"), over.as_mut());
        let text = text.await?;
        let make = move || {
            let App {
                title,
                content,
                addresses,
            } = app(&text);
            Ok(Made {
                text,
                title,
                content,
                left_out: told_of_addresses(&addresses).into_iter().collect(),
            })
        };
        made(make, over).await
    }

    /// The text of the file at `path`, which may have `most` bytes, as these words say.
    async fn text_of(
        &self,
        path: &Path,
        (most, in_words): (usize, &str),
        over: Pin<&mut impl Future<Output = Over>>,
    ) -> Result<String, NotShown> {
        let bytes = self.read(path, over).await?;
        let bytes = bytes.map_err(NotShown::Because)?;
        if bytes.len() > most {
            return Err(NotShown::Because(format!("it has more than {in_words}")));
        }
        String::from_utf8(bytes).map_err(|_| NotShown::Because("it is not UTF-8 text".to_owned()))
    }

    /// The bytes of the files that `markdown` names, which came from `source`.
    async fn files_of(
        &self,
        markdown: &str,
        source: &Path,
        mut over: Pin<&mut impl Future<Output = Over>>,
    ) -> Result<BTreeMap<String, Vec<u8>>, NotShown> {
        let names = named_files(markdown);
        if names.len() > MOST_FILES {
            let count = names.len();
            return Err(NotShown::Because(format!(
                "it names {count} files, and a page has room for {MOST_FILES}"
            )));
        }
        let folder = source.parent().unwrap_or(&self.workspace);
        let mut files = BTreeMap::new();
        let mut bytes = 0;
        for name in names {
            let path = match self.in_a_known_folder(&name) {
                Some(path) => path,
                None => folder.join(&name),
            };
            let file = self.read(&path, over.as_mut()).await?;
            let file =
                file.map_err(|why| NotShown::Because(format!("{name}, which it names: {why}")))?;
            bytes += file.len();
            if bytes > MOST_BYTES {
                let why = "the files it names have more than 80 MB together";
                return Err(NotShown::Because(why.to_owned()));
            }
            files.insert(name, file);
        }
        Ok(files)
    }

    async fn read(
        &self,
        path: &Path,
        over: Pin<&mut impl Future<Output = Over>>,
    ) -> Result<Result<Vec<u8>, String>, NotShown> {
        let request = FileRequest {
            workspace: self.workspace.clone(),
            path: path.to_path_buf(),
        };
        Ok(self.files.read_file(request, over, &self.clock).await?)
    }

    /// The file that `path` names, from the top of the disk. A page is known by it.
    fn path_to(&self, path: &str) -> PathBuf {
        let path = self
            .in_a_known_folder(path)
            .unwrap_or_else(|| PathBuf::from(path));
        without_dots(&self.workspace.join(path))
    }

    /// The file that `path` names when it starts with the variable of a folder of Halter's.
    fn in_a_known_folder(&self, path: &str) -> Option<PathBuf> {
        let after = |variable: &str| {
            let path = path.strip_prefix('$')?;
            let in_braces = path
                .strip_prefix('{')
                .and_then(|path| path.strip_prefix(variable))
                .and_then(|path| path.strip_prefix('}'));
            in_braces
                .or_else(|| path.strip_prefix(variable))?
                .strip_prefix('/')
        };
        let in_pages = after(PAGES_VARIABLE).map(|name| self.pages_folder.join(name));
        in_pages.or_else(|| Some(self.files.outputs().join(after(OUTPUTS_VARIABLE)?)))
    }
}

/// What `work` makes, where it holds up nothing else.
async fn made(
    work: impl FnOnce() -> Result<Made, String> + Send + 'static,
    over: Pin<&mut impl Future<Output = Over>>,
) -> Result<Made, NotShown> {
    tokio::select! {
        biased;
        done = tokio::task::spawn_blocking(work) => {
            let result = done.map_err(|error| NotShown::Because(error.to_string()))?;
            result.map_err(NotShown::Because)
        }
        over = over => Err(over.into()),
    }
}

/// What the file at `source` makes, as the end of its name says, or none when it makes no page.
fn kind_of(source: &Path) -> Option<PageKind> {
    let ending = source.extension()?.to_ascii_lowercase();
    match ending.to_str()? {
        "md" | "markdown" => Some(PageKind::Document),
        "html" | "htm" => Some(PageKind::App),
        _ => None,
    }
}

/// What the model is told of the `addresses` in an app, which load nothing there.
fn told_of_addresses(addresses: &[String]) -> Option<String> {
    let named = addresses.iter().take(MOST_ADDRESSES);
    let named = named.map(|address| address.chars().take(LONGEST_ADDRESS).collect());
    let mut named: Vec<String> = named.collect();
    if addresses.len() > MOST_ADDRESSES {
        named.push(format!("{} more", addresses.len() - MOST_ADDRESSES));
    }
    let named = named.join(", ");
    (!addresses.is_empty())
        .then(|| format!("It can load nothing from outside its file, and it names {named}."))
}

/// The title of a page that gives itself none.
fn named_after(source: &Path) -> String {
    let name = source.file_stem().unwrap_or(source.as_os_str());
    name.to_string_lossy().into_owned()
}

/// What the model is told of `page`, whose user doesn't get what `left_out` says.
fn told_of(page: &ShownPage, left_out: &[String]) -> String {
    let ShownPage { title, version, .. } = page;
    let opening = match page.opening {
        PageOpening::Opened => "It is open in the user's browser.",
        PageOpening::Changed => "The page is open in the user's browser and shows it now.",
        PageOpening::OnKey => "The user opens it with ctrl+s.",
        PageOpening::OnClick => {
            "An older version is open in the user's browser, and this one waits there for their click."
        }
        PageOpening::Failed => "The browser didn't open it. The user can try again with ctrl+s.",
        PageOpening::NoBrowser => "It didn't open, since the user has no browser here.",
    };
    let kind = match page.kind {
        PageKind::Document => "document",
        PageKind::App => "app",
    };
    let mut lines = vec![format!("{title}: {kind}, version {version}. {opening}")];
    lines.extend_from_slice(left_out);
    lines.join("\n")
}
