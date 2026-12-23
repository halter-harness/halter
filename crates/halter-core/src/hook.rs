//! A script of the user's that a session runs before calls. It can refuse a call, and it can't
//! allow one.

use std::fmt::Debug;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::added_tool::StopCall;
use crate::extensions::{HookEnding, SetHook};

/// The exit status by which a hook refuses a call.
pub(crate) const REFUSES: i32 = 2;

/// A hook as a session is given it.
#[derive(Debug, Clone)]
pub struct Hook {
    /// What the record says of it.
    pub set: SetHook,
    /// How long one run may take. The prompt's time can cut it shorter.
    pub limit: Duration,
    /// What runs it.
    pub runner: Arc<dyn RunHook>,
}

/// A run under way.
pub type RunningHook<'a> = Pin<Box<dyn Future<Output = HookRun> + Send + 'a>>;

/// Runs one hook, as often as the session has a call for it.
///
/// The session relies on this:
/// - It gets an ending for every run, soon after `limit` has passed or `stop` has resolved, and
///   nothing of the hook runs any more then.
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
