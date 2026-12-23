//! A script of the user's that a session runs before calls. It can refuse a call, and it can't
//! allow one.

use std::fmt::Debug;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::added_tool::StopCall;
use crate::extensions::{HookEnding, SetHook};

/// The exit status by which a hook refuses a call.
const REFUSES: i32 = 2;

/// The result of a call that a hook refused.
const REFUSED: &str = "The user's hook {hook} refused this call. Nothing was done. Don't try the \
    same thing another way. Go on without it, or say what you need.";

/// The result of a call whose hook did not say whether it may run.
const BROKEN: &str = "Halter refused this call: the user's hook {hook} has to let it through, and \
    the hook is broken: it {problem}. Nothing was done. Tell the user, who can repair the hook.";

/// A hook as a session is given it.
#[derive(Debug, Clone)]
pub struct Hook {
    /// What the record says of it.
    pub set: SetHook,
    /// How long the script may take. The end of the prompt's time stops it earlier.
    pub limit: Duration,
    /// What runs it.
    pub runner: Arc<dyn RunHook>,
}

/// A run under way.
pub type RunningHook<'a> = Pin<Box<dyn Future<Output = HookRun> + Send + 'a>>;

/// Runs one hook, as often as the session has a call for it.
///
/// The session relies on this:
/// - It gets an ending for every run, soon after `stop` has resolved or the script has run for
///   `limit`, and nothing of the hook runs any more then. What Halter does before the script
///   starts has a limit of its own.
/// - An ending other than `Exited` or `Signalled` never stands for a hook that ended by itself.
/// - Dropping the future ends the hook.
pub trait RunHook: Debug + Send + Sync {
    /// Runs the hook once with `input` on its standard input.
    fn run<'a>(&'a self, input: &'a str, limit: Duration, stop: StopCall<'a>) -> RunningHook<'a>;
}

/// What came of one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRun {
    /// How it ended.
    pub ending: HookEnding,
    /// The last of what it wrote to its error output, without the space around it.
    pub errors: String,
}

/// Why the call that `hook` ran before may not run, as the model reads it, or nothing when the hook
/// lets it through.
pub(crate) fn why_refused(hook: &Hook, run: &HookRun) -> Option<String> {
    let problem = match &run.ending {
        HookEnding::Exited { code: 0 } => return None,
        HookEnding::Exited { code: REFUSES } => {
            let refused = REFUSED.replace("{hook}", hook.program());
            return Some(with_errors(refused, "It says", &run.errors));
        }
        HookEnding::Exited { code } => format!("ended with exit status {code}"),
        HookEnding::Signalled { signal } => format!("was ended by signal {signal}"),
        HookEnding::TimedOut => format!("took longer than its {} s", hook.limit.as_secs()),
        HookEnding::Cancelled => "was stopped".to_owned(),
        HookEnding::NotStarted { reason } => format!("could not run: {reason}"),
    };
    let broken = BROKEN
        .replace("{hook}", hook.program())
        .replace("{problem}", &problem);
    Some(with_errors(broken, "It wrote", &run.errors))
}

/// `text`, and what the hook wrote to its error output, if anything.
fn with_errors(mut text: String, lead_in: &str, errors: &str) -> String {
    if !errors.is_empty() {
        for part in ["\n\n", lead_in, ":\n", errors] {
            text.push_str(part);
        }
    }
    text
}

impl Hook {
    /// The path of its program.
    fn program(&self) -> &str {
        self.set.command.first().map_or("", String::as_str)
    }
}
