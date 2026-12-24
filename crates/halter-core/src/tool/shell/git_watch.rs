//! The watch over the project's Git repositories around one command, taken in the session's sandbox
//! through the halter binary's git watch mode.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::de::DeserializeOwned;
use tokio::process::Command;

use super::entry_process::{NoAnswer, ask_once};
use super::{Ending, Launch, Shell};
use crate::clock::Clock;
use crate::nested_git::serve_watch::WatchRequest;
use crate::nested_git::state::Repositories;
use crate::nested_git::{GIT_WATCH_MODE, GitFindings, WatchedPlaces};
use crate::sandbox::seatbelt::SANDBOX_EXEC;

/// How long one look may take. It takes a second or so in the largest projects.
const LOOK_LIMIT: Duration = Duration::from_secs(60);

/// Where to look for repositories, and what is still to be undone there.
#[derive(Debug)]
pub(super) struct GitWatch {
    places: WatchedPlaces,
    /// What the repositories held before a command after which nobody could look. The next look
    /// after a command goes by it, so what was planted meanwhile never counts as there before.
    not_undone: Mutex<Option<Repositories>>,
}

impl GitWatch {
    pub(super) fn over(places: WatchedPlaces) -> GitWatch {
        GitWatch {
            places,
            not_undone: Mutex::new(None),
        }
    }

    fn keep(&self, before: Option<Repositories>) {
        *self
            .not_undone
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = before;
    }

    fn kept(&self) -> Option<Repositories> {
        self.not_undone
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Shell {
    /// Looks at the repositories before a command. None for a shell that watches none.
    ///
    /// Fails with how the command counts as ended, since it must not run then: with what `stop`
    /// gave when that came first, or as could not start when nobody can say what is there,
    /// also after `LOOK_LIMIT`.
    pub(super) async fn look_at_git(
        &self,
        stop: impl Future<Output = Ending>,
        clock: &impl Clock,
    ) -> Result<Option<Repositories>, Ending> {
        let Some(watch) = &self.git_watch else {
            return Ok(None);
        };
        if let Some(before) = watch.kept() {
            return Ok(Some(before));
        }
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
        let asked = self.ask_git_watch(&request, over).await?;
        asked.map_err(|why| could_not(&why))
    }

    /// Takes away what a command added to the repositories since `before` that could start a
    /// program. Gives up after `LOOK_LIMIT`. The findings say so then, and the undo after the next
    /// command takes that away too.
    pub(super) async fn undo_in_git(
        &self,
        before: Repositories,
        clock: &impl Clock,
    ) -> GitFindings {
        let Some(watch) = &self.git_watch else {
            return GitFindings::default();
        };
        let request = WatchRequest::Undo {
            places: watch.places.clone(),
            before: before.clone(),
        };
        let asked = self
            .ask_git_watch(&request, clock.sleep(LOOK_LIMIT))
            .await
            .unwrap_or_else(|()| Err("it took too long".to_owned()));
        watch.keep(asked.is_err().then_some(before));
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
