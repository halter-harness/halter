//! A script of the user's that a session runs before or after calls. One before a call can refuse
//! it, and can't allow it. What one after a call says is added to the call's result.

use std::fmt::Debug;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::added_tool::StopCall;
use crate::event::EndReason;
use crate::extensions::{HookEnding, SetHook};

/// The most of a hook's output that is added to a call's result.
pub(crate) const MOST_OUTPUT: usize = 2 * 1024;

/// The exit status by which a hook refuses a call.
const REFUSES: i32 = 2;

/// The result of a call that a hook refused.
const REFUSED: &str = "The user's hook {hook} refused this call. Nothing was done. Don't try the \
    same thing another way. Go on without it, or say what you need.";

/// The result of a call whose hook did not say whether it may run.
const BROKEN: &str = "Halter refused this call: the user's hook {hook} has to let it through, and \
    the hook is broken: it {problem}. Nothing was done. Tell the user, who can repair the hook.";

/// What a call's result gets when a hook after it has something to say.
const SAYS: &str = "The user's hook {hook} ran after this call. It says:\n{output}";

/// What stands under a hook's output when there was more of it.
const LEFT_OUT: &str = "[Halter left out the {bytes} bytes after this.]";

/// What a call's result gets when a hook after it failed.
const FAILED: &str = "The user's hook {hook}, which runs after this call, failed: it {problem}. The \
    call itself was made. What the hook does to files may be missing or half done. If you can't \
    put that right, tell the user.";

/// What the result of a cut-off call says of a hook after it.
const CUT_OFF: &str = "The user's hook {hook}, which runs after this call, may not have run, or may \
    have changed files. Read a file again before you edit it.";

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
    /// The start of what it wrote to its standard output, at most 2 KiB, without the space around
    /// it.
    pub output: String,
    /// How many bytes it wrote there after that.
    pub left_out: u64,
    /// The last of what it wrote to its error output, without the space around it.
    pub errors: String,
}

impl HookRun {
    /// A run that ended as `ending` and wrote nothing.
    #[must_use]
    pub fn silent(ending: HookEnding) -> HookRun {
        HookRun {
            ending,
            output: String::new(),
            left_out: 0,
            errors: String::new(),
        }
    }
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
        ending => problem_of(hook, ending),
    };
    let broken = BROKEN
        .replace("{hook}", hook.program())
        .replace("{problem}", &problem);
    Some(with_errors(broken, "It wrote", &run.errors))
}

/// What the result of a call says of `hook`, which ran after it, or nothing when the hook ended well
/// and wrote nothing. `stopped_by` is why the prompt ended meanwhile, if it did.
pub(crate) fn after_the_call(
    hook: &Hook,
    run: &HookRun,
    stopped_by: Option<&EndReason>,
) -> Option<String> {
    let problem = match &run.ending {
        HookEnding::Exited { code: 0 } if run.output.is_empty() => return None,
        HookEnding::Exited { code: 0 } => {
            let mut says = SAYS
                .replace("{hook}", hook.program())
                .replace("{output}", &run.output);
            if run.left_out > 0 {
                says.push('\n');
                says.push_str(&LEFT_OUT.replace("{bytes}", &run.left_out.to_string()));
            }
            return Some(says);
        }
        HookEnding::TimedOut if stopped_by == Some(&EndReason::TimeCap) => {
            "was stopped at the end of the prompt's time".to_owned()
        }
        ending => problem_of(hook, ending),
    };
    let failed = FAILED
        .replace("{hook}", hook.program())
        .replace("{problem}", &problem);
    // Many checkers write what they found to their standard output and end with status 1.
    let wrote = if run.errors.is_empty() {
        &run.output
    } else {
        &run.errors
    };
    Some(with_errors(failed, "It wrote", wrote))
}

/// What the result of a call that was cut off says of `hook`, which runs after it.
pub(crate) fn may_have_been_cut_off(hook: &Hook) -> String {
    CUT_OFF.replace("{hook}", hook.program())
}

/// How a hook that did not end well ended, in words that follow "it".
fn problem_of(hook: &Hook, ending: &HookEnding) -> String {
    match ending {
        HookEnding::Exited { code } => format!("ended with exit status {code}"),
        HookEnding::Signalled { signal } => format!("was ended by signal {signal}"),
        HookEnding::TimedOut => format!("took longer than its {} s", hook.limit.as_secs()),
        HookEnding::Cancelled => "was stopped".to_owned(),
        HookEnding::NotStarted { reason } => format!("could not run: {reason}"),
    }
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
