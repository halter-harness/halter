//! The watch over the project's Git repositories around one command, taken in the session's sandbox
//! through the halter binary's git watch mode.

use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use tokio::process::Command;
use tokio::sync::Mutex;

use super::entry_process::{NoAnswer, ask_once};
use super::{Ending, Launch, Shell};
use crate::clock::Clock;
use crate::nested_git::serve_watch::WatchRequest;
use crate::nested_git::state::Repositories;
use crate::nested_git::{GIT_WATCH_MODE, GitFindings, WatchedPlaces};
use crate::sandbox::seatbelt::SANDBOX_EXEC;

/// How long one look may take. It takes a second or so in the largest projects.
const LOOK_LIMIT: Duration = Duration::from_secs(60);

/// What the repositories held before the first command that was not looked after yet, for shells
/// whose commands may run side by side and change the same places.
///
/// Each of these commands is undone by it. So what one of them planted never counts as there before
/// another, and neither does what was planted before a look that failed. It is locked during a look
/// and an undo, so no command starts in the middle of one and no two undo the same thing.
pub(crate) type SharedLook = Arc<Mutex<Option<Arc<Repositories>>>>;

/// Where to look for repositories, and what is still to be undone there.
#[derive(Debug)]
pub(super) struct GitWatch {
    pub(super) places: WatchedPlaces,
    pub(super) look: SharedLook,
}

impl Shell {
    /// Looks at the repositories before a command. None for a shell that watches none.
    ///
    /// Fails with how the command counts as ended, since it must not run then: with what `stop`
    /// gave when that came first, or as could not start when nobody can say what is there,
    /// also after `LOOK_LIMIT`. Other shells that share its look have their turn first.
    pub(super) async fn look_at_git(
        &self,
        stop: impl Future<Output = Ending>,
        clock: &impl Clock,
    ) -> Result<Option<Arc<Repositories>>, Ending> {
        let Some(watch) = &self.git_watch else {
            return Ok(None);
        };
        let request = WatchRequest::Look(watch.places.clone());
        let could_not = |why: &str| {
            Ending::CouldNotStart(format!(
                "the project's Git repositories could not be looked at: {why}"
            ))
        };
        let over = async {
            tokio::select! {
                ending = stop => ending,
                () = clock.sleep(LOOK_LIMIT) => could_not("it took too long"),
            }
        };
        let mut over = pin!(over);
        let mut look = tokio::select! {
            biased;
            look = watch.look.lock() => look,
            ending = &mut over => return Err(ending),
        };
        if let Some(before) = &*look {
            return Ok(Some(Arc::clone(before)));
        }
        let asked = self.ask_git_watch(&request, over).await?;
        let before = Arc::new(asked.map_err(|why| could_not(&why))?);
        *look = Some(Arc::clone(&before));
        Ok(Some(before))
    }

    /// Takes away what a command added to the repositories since `before` that could start a
    /// program. Gives up after `LOOK_LIMIT`. The findings say so then, and the undo after the next
    /// command takes that away too.
    pub(super) async fn undo_in_git(
        &self,
        before: Arc<Repositories>,
        clock: &impl Clock,
    ) -> GitFindings {
        let Some(watch) = &self.git_watch else {
            return GitFindings::default();
        };
        let request = WatchRequest::Undo {
            places: watch.places.clone(),
            before: Repositories::clone(&before),
        };
        let mut over = pin!(clock.sleep(LOOK_LIMIT));
        let turn = tokio::select! {
            biased;
            look = watch.look.lock() => Some(look),
            () = &mut over => None,
        };
        let too_long = || Err("it took too long".to_owned());
        let asked = match turn {
            Some(mut look) => {
                let asked = self.ask_git_watch(&request, over).await;
                // The other shells whose commands still run hold it too.
                let is_last = Arc::strong_count(&before) == 2;
                if is_last && matches!(asked, Ok(Ok(_))) {
                    *look = None;
                }
                asked.unwrap_or_else(|()| too_long())
            }
            None => too_long(),
        };
        let findings = asked.unwrap_or_else(|why| GitFindings {
            not_looked: Some(why),
            ..GitFindings::default()
        });
        findings.shown(&self.mask)
    }

    /// Asks the git watch mode, in the sandbox, for one step. When `over` comes first, the mode is
    /// ended, and what `over` gave is the error.
    async fn ask_git_watch<A: DeserializeOwned, T>(
        &self,
        request: &WatchRequest,
        over: impl Future<Output = T>,
    ) -> Result<Result<A, String>, T> {
        let (program, start) = match &self.launch {
            Launch::Plain => return Ok(Err("commands run outside a sandbox".to_owned())),
            Launch::Seatbelt { seatbelt, .. } => {
                let mut program = Command::new(SANDBOX_EXEC);
                program
                    .args(seatbelt.mode_arguments(GIT_WATCH_MODE))
                    .current_dir(&self.workspace);
                (program, None)
            }
            Launch::Bubblewrap { bubblewrap, .. } => match bubblewrap.start_mode(GIT_WATCH_MODE) {
                Ok(start) => {
                    let mut program = Command::new(bubblewrap.program());
                    program.args(start.arguments());
                    (program, Some(start))
                }
                Err(problem) => return Ok(Err(problem)),
            },
        };
        let answered = tokio::select! {
            // Biased, so an answer that is there counts.
            biased;
            answer = ask_once(program, request) => Ok(answer),
            why = over => Err(why),
        };
        if let Some(start) = start {
            start.restore_protected();
        }
        Ok(answered?.map_err(|no_answer| match no_answer {
            NoAnswer::NotStarted(problem) | NoAnswer::NoReply(problem) => problem,
        }))
    }
}
