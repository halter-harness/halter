//! A tool a session has beyond the shell and the edit tool, such as one of an MCP server.

use std::fmt::Debug;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::brew::PlanInstall;
use crate::event::CalledServer;
use crate::helper::Helper;
use crate::inspector::ToInspect;
use crate::network_use::NetworkUse;
use crate::push::push_tool::Pusher;
use crate::shown_page::ShownPage;
use crate::tool::ToolSpec;
use crate::tool_word::ToolWord;
use crate::viewed::Viewed;
use crate::web_tools::WebTool;

/// The result of a call to a tool of `server`, which the user switched off in the session.
pub(crate) fn switched_off(server: &str) -> String {
    format!(
        "Halter refused this call: the user switched the MCP server {server} off. Nothing was \
         done. Go on without it, or say what you need."
    )
}

/// The result of a call to the tool `name`, which the user switched off in the session.
pub(crate) fn tool_switched_off(name: &str) -> String {
    format!(
        "Halter refused this call: the user switched the tool {name} off. Nothing was done. Go on \
         without it, or say what you need."
    )
}

/// The result of a call to a tool the session started with and this process does not have.
pub(crate) const REFUSED_NOT_SET_UP: &str = "Halter refused this call: this tool was there when \
    the session started and is not set up now. Nothing was done. Go on without it, or say what \
    you need.";

/// The result of a call whose tool answered with nothing to read.
pub(crate) const ANSWERED_WITH_NO_TEXT: &str = "The tool answered with no text.";

/// The result of a call whose arguments hold a credential.
pub(crate) const REFUSED_HOLDS_A_CREDENTIAL: &str = "Halter refused this call: its arguments hold \
    the value of a credential, which the tool would send out. Nothing was done. Leave the value \
    out, or say what you need.";

/// The end of the result of a call that was sent and got no answer.
pub(crate) const MAY_HAVE_BEEN_DONE: &str = "The call was sent, so what it asks for may have been \
    done. Check before you make the same call again.";

/// The result of a call that was running when Halter stopped.
pub(crate) const CUT_OFF_BY_A_STOP: &str = "Halter stopped while this call ran.";

/// The end of the result of a call that was cut off and changes nothing.
pub(crate) const SAFE_TO_REPEAT: &str = "It changes nothing, so you can make it again.";

/// One tool beyond the shell and the edit tool, as a session is given it.
#[derive(Debug, Clone)]
pub struct AddedTool {
    /// What the model is told about it. Its name differs from every other tool's, and the
    /// provider accepts it.
    pub spec: ToolSpec,
    /// The MCP server it belongs to and its name there, or none for a tool of Halter's own.
    pub server: Option<CalledServer>,
    /// Which of Halter's own tools it is, or none for one of an MCP server. The session holds
    /// each of its own to rules of its own, such as how often it is called.
    pub own: Option<OwnTool>,
    /// Whether a call runs without a question. On a web tool, `ask` means that the user has not
    /// chosen yet whether the web search is on: the first call asks, and the answer holds for the
    /// session.
    pub word: ToolWord,
    /// Whether a call may change the workspace, so a snapshot is taken before and after it.
    pub writes_workspace: bool,
    /// How long one call may take. The prompt's time can cut it shorter.
    pub limit: Duration,
    /// What carries its calls out.
    pub runner: ToolRunner,
}

impl AddedTool {
    /// The name that a hook of the user's names for the calls to it. A hook that guards commands has to
    /// see each one, wherever it runs.
    pub(crate) fn name_for_hooks(&self) -> &str {
        match self.own {
            Some(OwnTool::RunOutside) => "shell",
            _ => &self.spec.name,
        }
    }
}

/// What carries out the calls to a tool beyond the shell and the edit tool.
#[derive(Debug, Clone)]
pub enum ToolRunner {
    /// Code that answers each call by itself.
    Tool(Arc<dyn RunTool>),
    /// A helper, which the session starts for each call. The call's `question` is what it is asked.
    Helper(Arc<Helper>),
    /// The session itself, which checks a fault that the inspector of this work reports against its
    /// own record.
    Report(Arc<ToInspect>),
    /// The session itself, which looks at what a push would do and has the server take it.
    Push(Arc<Pusher>),
    /// Code that also says what a call would install, before the user is asked.
    Install(Arc<dyn PlanInstall>),
}

impl ToolRunner {
    /// Ends what the calls left running until the next call, as `RunTool::rest` does. Only a
    /// `Tool` can leave something running.
    pub(crate) async fn rest(&self) {
        match self {
            ToolRunner::Tool(tool) => tool.rest().await,
            ToolRunner::Helper(_)
            | ToolRunner::Report(_)
            | ToolRunner::Push(_)
            | ToolRunner::Install(_) => {}
        }
    }

    /// Ends what the calls left running for good, as `RunTool::end` does. Only a `Tool` can
    /// leave something running.
    pub(crate) async fn end(&self) {
        match self {
            ToolRunner::Tool(tool) => tool.end().await,
            ToolRunner::Helper(_)
            | ToolRunner::Report(_)
            | ToolRunner::Push(_)
            | ToolRunner::Install(_) => {}
        }
    }
}

/// A tool of Halter's own beyond the shell and the edit tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnTool {
    /// One for the web.
    Web(WebTool),
    /// The one with which the model proposes a note about the project.
    ProposeNote,
    /// The one that copies a file out of the project.
    CopyOut,
    /// The one that pushes a branch to GitHub.
    Push,
    /// The one that installs a program with Homebrew.
    BrewInstall,
    /// The one that runs a command again outside the sandbox.
    RunOutside,
    /// The one that shows the model a picture or a PDF.
    View,
    /// The one that shows the user a document as a page.
    Show,
    /// One that asks a helper.
    Helper,
    /// The one with which an inspector reports a fault.
    ReportFinding,
}

/// Resolves when the call is to stop, and never when it is not.
pub type StopCall<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// A call under way.
pub type RunningCall<'a> = Pin<Box<dyn Future<Output = ToolAnswer> + Send + 'a>>;

/// The end of a tool under way.
pub type EndingTool<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// Carries out the calls of one tool or of several.
///
/// The session relies on this:
/// - It gets an answer for every call, and soon after `limit` has passed or `stop` has resolved.
/// - A call that may have reached the other side is never answered as `NotSent`. It is not made
///   a second time.
/// - Dropping the future ends the call as a kill of Halter would.
pub trait RunTool: Debug + Send + Sync {
    /// Makes one call to the tool the model knows as `name`. `input` is a JSON object, and
    /// nothing has checked it against the tool's schema.
    fn run<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        limit: Duration,
        stop: StopCall<'a>,
    ) -> RunningCall<'a>;

    /// Ends what the calls left running, such as a server, until the next call starts it again.
    /// The session calls it between two calls while the tool's server is switched off, as often
    /// as it likes, and waits for it. Hosts that were asked for since the last call are in the
    /// next answer.
    fn rest(&self) -> EndingTool<'_> {
        Box::pin(std::future::ready(()))
    }

    /// Ends what the calls left running, such as a server. The session calls it once it makes no
    /// more calls, once for each of its tools, and waits for it. Hosts that are asked for after
    /// the last call are in no answer, so the record does not have them.
    fn end(&self) -> EndingTool<'_> {
        Box::pin(std::future::ready(()))
    }
}

/// What came of one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolAnswer {
    /// How it ended.
    pub ending: CallEnding,
    /// The images and other files it answered with. The session saves each, and the model reads
    /// where.
    pub files: Vec<AnsweredFile>,
    /// Whether the text of the ending was written outside: by a web page or an MCP server.
    pub outside_text: bool,
    /// Every address a web search returned, in its order.
    pub addresses: Vec<String>,
    /// The hosts reached and refused through a proxy, or none when there was no proxy or it was
    /// asked for no host.
    pub network: Option<NetworkUse>,
}

/// A file that a tool answered with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnsweredFile {
    /// The kind of file, in the tool's words, such as `image/png`.
    pub mime_type: String,
    /// The file itself.
    pub bytes: Vec<u8>,
}

/// How one call ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEnding {
    /// The tool answered.
    Answered {
        /// What the model reads. The session shortens a long one and saves it whole.
        text: String,
        /// Whether the tool said it failed.
        is_error: bool,
    },
    /// A command ran to its end.
    CommandEnded {
        /// What the model reads: how it ended and what it printed.
        text: String,
        /// Its exit code. Any other than 0 means that it failed.
        exit_code: i32,
    },
    /// A file was opened. The session saves what was made of it and tells the model of it.
    Viewed(Box<Viewed>),
    /// A page was kept for the user, and opened where it could be.
    Shown {
        /// What the model reads.
        text: String,
        /// The page.
        page: Box<ShownPage>,
    },
    /// The call never left Halter, so nothing was done.
    NotSent {
        /// Why, as a sentence for the model.
        why: String,
    },
    /// The call was sent and no answer came that could be read, so nobody knows what was done.
    NoAnswer {
        /// Why, as a sentence for the model.
        why: String,
    },
}

impl CallEnding {
    /// Whether the call did what it does and said so.
    pub(crate) fn is_an_answer(&self) -> bool {
        match self {
            CallEnding::Answered { .. }
            | CallEnding::CommandEnded { .. }
            | CallEnding::Viewed(_)
            | CallEnding::Shown { .. } => true,
            CallEnding::NotSent { .. } | CallEnding::NoAnswer { .. } => false,
        }
    }
}

/// The tools named in `offered`, as a list in a sentence.
pub(crate) fn listed_names(offered: &[ToolSpec]) -> String {
    let names: Vec<&str> = offered.iter().map(|spec| spec.name.as_str()).collect();
    match names.as_slice() {
        [] => "none".to_owned(),
        [only] => (*only).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}
