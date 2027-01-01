//! The tool that shows the user a document as a page.
//!
//! The document and the files that it names are read where the session's commands run, so a path in it
//! leads no further than it would for a command. What the user sees is a kept copy, so nothing that a
//! command does later changes it.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::time::Duration;

use halter_pages::{Document, MOST_MARKDOWN, document, named_files};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::added_tool::{
    AddedTool, CallEnding, OwnTool, RunTool, RunningCall, StopCall, ToolAnswer, ToolRunner,
};
use crate::clock::Clock;
use crate::manifest::Manifest;
use crate::page_store::{LONGEST_TITLE, NewVersion, PAGES_VARIABLE, PageStore};
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::shown_page::{PageOpener, PageOpening, ShownPage};
use crate::tool::ToolSpec;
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
            "path": { "type": "string", "description": "The Markdown file." }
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
type is line or bar, unit is optional. A ```table block takes data and columns.";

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
/// `sandbox`, or none when that gives them no folder for pages. It keeps the pages in `store`, and
/// `opener` brings each before the user.
pub fn show_tool<C: Clock + Debug + 'static>(
    sandbox: &SessionSandbox,
    workspace: &Path,
    session_folder: &Path,
    store: PageStore,
    opener: Arc<dyn PageOpener>,
    clock: C,
) -> Option<AddedTool> {
    let pages_folder = sandbox.pages_folder()?.to_path_buf();
    let outputs = OutputFolder::new(session_folder, OutputLimits::DEFAULT);
    let workspace = workspace.to_path_buf();
    Some(AddedTool {
        spec: spec(),
        server: None,
        own: Some(OwnTool::Show),
        word: ToolWord::Read,
        writes_workspace: false,
        limit: CALL_LIMIT,
        runner: ToolRunner::Tool(Arc::new(PageShower {
            files: sandbox.file_shell(workspace.clone(), outputs),
            workspace,
            pages_folder,
            store,
            opener,
            clock,
        })),
    })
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
    fn ending(self, path: &str) -> CallEnding {
        let text = match self {
            NotShown::Over(Over::Stopped) => {
                return CallEnding::NotSent {
                    why: "The user stopped this call, so nothing was shown.".to_owned(),
                };
            }
            NotShown::Over(Over::TookLongerThan(limit)) => format!(
                "Nothing was shown: this took more than {} seconds.",
                limit.as_secs()
            ),
            NotShown::Because(why) => {
                let why: String = why.chars().take(LONGEST_REASON).collect();
                format!("{path} was not shown: {why}.")
            }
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
    /// Keeps a version of the document at `path` and brings it before the user, unless `over` comes
    /// first.
    async fn shown(
        &self,
        path: &str,
        mut over: Pin<&mut impl Future<Output = Over>>,
    ) -> Result<CallEnding, NotShown> {
        let source = self.path_to(path);
        let is_markdown = source.extension().is_some_and(|ending| {
            ["md", "markdown"]
                .iter()
                .any(|one| ending.eq_ignore_ascii_case(one))
        });
        if !is_markdown {
            let why = "it is no Markdown file, whose name ends in .md";
            return Err(NotShown::Because(why.to_owned()));
        }
        let markdown = self.read(&source, over.as_mut()).await?;
        let markdown = markdown.map_err(NotShown::Because)?;
        if markdown.len() > MOST_MARKDOWN {
            // Before anything looks through the whole of it for the files it names.
            return Err(NotShown::Because("it has more than 2 MB".to_owned()));
        }
        let markdown = String::from_utf8(markdown)
            .map_err(|_| NotShown::Because("it is not UTF-8 text".to_owned()))?;
        let files = self.files_of(&markdown, &source, over.as_mut()).await?;
        let making = tokio::task::spawn_blocking(move || {
            let made = document(&markdown, &files);
            (markdown, made)
        });
        let (markdown, made) = tokio::select! {
            biased;
            made = making => made.map_err(|error| NotShown::Because(error.to_string()))?,
            over = over.as_mut() => return Err(over.into()),
        };
        let Document {
            title,
            content,
            left_out,
        } = made.map_err(|problem| NotShown::Because(problem.to_string()))?;
        let title = title.unwrap_or_else(|| named_after(&source));
        let title: String = title.chars().take(LONGEST_TITLE).collect();
        let version = NewVersion {
            source,
            title: title.clone(),
            markdown,
            content,
        };
        let kept = tokio::select! {
            biased;
            kept = self.store.keep(version, &self.clock) => kept,
            over = over => return Err(over.into()),
        };
        let kept = kept.map_err(|problem| NotShown::Because(problem.to_string()))?;
        let page = ShownPage {
            opening: self.opener.open(&kept.page, kept.version).await,
            page: kept.page,
            version: kept.version,
            title,
        };
        Ok(CallEnding::Shown {
            text: told_of(&page, &left_out),
            page: Box::new(page),
        })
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

/// The title of a document without a heading.
fn named_after(source: &Path) -> String {
    let name = source.file_stem().unwrap_or(source.as_os_str());
    name.to_string_lossy().into_owned()
}

/// What the model is told of `page`, whose charts and tables show less than their files for the
/// reasons in `left_out`.
fn told_of(page: &ShownPage, left_out: &[String]) -> String {
    let ShownPage { title, version, .. } = page;
    let opening = match page.opening {
        PageOpening::Opened => "It is open in the user's browser.",
        PageOpening::Changed => "The page is open in the user's browser and shows it now.",
        PageOpening::OnKey => "The user opens it with ctrl+s.",
        PageOpening::Failed => "The browser didn't open it. The user can try again with ctrl+s.",
        PageOpening::NoBrowser => "It didn't open, since the user has no browser here.",
    };
    let mut lines = vec![format!("{title}: document, version {version}. {opening}")];
    lines.extend_from_slice(left_out);
    lines.join("\n")
}
