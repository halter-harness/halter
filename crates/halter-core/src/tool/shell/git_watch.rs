//! The watch over the project's Git repositories around one command, taken in the session's sandbox
//! through the halter binary's git watch mode.

use std::path::PathBuf;
use std::pin::pin;
use std::sync::{Arc, MutexGuard, PoisonError};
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

const TOO_LONG: &str = "it took too long";

/// What the repositories held before what is not looked after yet.
#[derive(Debug, Clone, Default)]
pub(crate) struct SharedLook {
    /// Before the first command that was not looked after yet, for shells whose commands may run side
    /// by side and change the same places.
    ///
    /// Each of these commands is undone by it. So what one of them planted never counts as there
    /// before another, and neither does what was planted before a look that failed. It is locked
    /// during a look and an undo, so no command starts in the middle of one and no two undo the same
    /// thing.
    before: Arc<Mutex<Option<Arc<Repositories>>>>,
    /// Before the first of the jobs that may run beside the commands. A helper's shells have none,
    /// since what jobs add is looked after by the session's own.
    ///
    /// It counts for every command until no job runs. So nothing that is new since is taken for the
    /// user's, not even in a repository that the jobs can't write: a command can give a job a way
    /// in, as by a second name for a file.
    before_jobs: Arc<std::sync::Mutex<Option<Repositories>>>,
}

impl SharedLook {
    fn before_jobs(&self) -> MutexGuard<'_, Option<Repositories>> {
        self.before_jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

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
    pub(crate) async fn look_at_git(
        &self,
        stop: impl Future<Output = Ending>,
        clock: &impl Clock,
    ) -> Result<Option<Arc<Repositories>>, Ending> {
        let Some(watch) = &self.git_watch else {
            return Ok(None);
        };
        let could_not = |why: String| Ending::CouldNotStart(could_not_look(&why));
        let over = async {
            tokio::select! {
                ending = stop => ending,
                () = clock.sleep(LOOK_LIMIT) => could_not(TOO_LONG.to_owned()),
            }
        };
        let looked = self.repositories_before(watch, over).await?;
        looked.map(Some).map_err(could_not)
    }

    /// Looks at the repositories before a job starts, and returns the folders of those that it must
    /// not write. What it adds all the same, or to others, is taken away by the undo after a command
    /// that runs beside it, and by [`Shell::undo_of_jobs`].
    ///
    /// Fails with why nobody can say what is there, also after `LOOK_LIMIT`, and then the job must
    /// not start.
    pub(crate) async fn look_before_a_job(
        &self,
        clock: &impl Clock,
    ) -> Result<Vec<PathBuf>, String> {
        let Some(watch) = &self.git_watch else {
            return Ok(Vec::new());
        };
        let request = WatchRequest::Look(watch.places.clone());
        let asked = self.ask_git_watch(&request, clock.sleep(LOOK_LIMIT)).await;
        let now: Repositories = asked
            .unwrap_or_else(|()| Err(TOO_LONG.to_owned()))
            .map_err(|why| could_not_look(&why))?;
        let closed = now.to_close_to_a_job();
        // After an undo that failed, what is there now is not what was there before.
        let not_undone = watch.look.before.lock().await.as_deref().cloned();
        let mut before_jobs = watch.look.before_jobs();
        if before_jobs.is_none() {
            *before_jobs = Some(not_undone.unwrap_or(now));
        }
        Ok(closed)
    }

    /// Lets `before` count as there before for the next undo too, after an undo that may have come
    /// too early for something that still writes.
    pub(crate) async fn count_as_before(&self, before: Repositories) {
        if let Some(watch) = &self.git_watch {
            *watch.look.before.lock().await = Some(Arc::new(before));
        }
    }

    /// Takes away what jobs added to the repositories, as the undo after a command does, and what
    /// came after an undo that has to be done again. There is nothing to find when there is no such
    /// undo and no job started since [`Shell::forget_jobs`].
    pub(crate) async fn undo_of_jobs(&self, clock: &impl Clock) -> GitFindings {
        let Some(watch) = &self.git_watch else {
            return GitFindings::default();
        };
        // What another shell's command still holds is for the undo after that one.
        let is_left = |before: &Arc<Repositories>| Arc::strong_count(before) == 1;
        let left_over = watch.look.before.lock().await.as_ref().is_some_and(is_left);
        if !left_over && watch.look.before_jobs().is_none() {
            return GitFindings::default();
        }
        let looked = self.repositories_before(watch, clock.sleep(LOOK_LIMIT));
        match looked.await.unwrap_or_else(|()| Err(TOO_LONG.to_owned())) {
            Ok(before) => self.undo_in_git(before, clock).await,
            Err(why) => GitFindings {
                not_looked: Some(why),
                ..GitFindings::default()
            }
            .shown(&self.mask),
        }
    }

    /// Lets what is there now count as there before the next job. Call it after an undo while no job
    /// runs.
    pub(crate) fn forget_jobs(&self) {
        if let Some(watch) = &self.git_watch {
            *watch.look.before_jobs() = None;
        }
    }

    /// What counts as there before what is not looked after yet, or why nobody can say. When `over`
    /// comes first, what it gave is the error.
    async fn repositories_before<T>(
        &self,
        watch: &GitWatch,
        over: impl Future<Output = T>,
    ) -> Result<Result<Arc<Repositories>, String>, T> {
        let mut over = pin!(over);
        let mut look = tokio::select! {
            biased;
            look = watch.look.before.lock() => look,
            over = &mut over => return Err(over),
        };
        if let Some(before) = &*look {
            return Ok(Ok(Arc::clone(before)));
        }
        let before_jobs = watch.look.before_jobs().clone();
        let before = if let Some(before) = before_jobs {
            Arc::new(before)
        } else {
            let request = WatchRequest::Look(watch.places.clone());
            match self.ask_git_watch(&request, over).await? {
                Ok(now) => Arc::new(now),
                Err(why) => return Ok(Err(why)),
            }
        };
        *look = Some(Arc::clone(&before));
        Ok(Ok(before))
    }

    /// Takes away what a command added to the repositories since `before` that could start a
    /// program. Gives up after `LOOK_LIMIT`. The findings say so then, and the undo after the next
    /// command takes that away too.
    pub(crate) async fn undo_in_git(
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
            look = watch.look.before.lock() => Some(look),
            () = &mut over => None,
        };
        let too_long = || Err(TOO_LONG.to_owned());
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

fn could_not_look(why: &str) -> String {
    format!("the project's Git repositories could not be looked at: {why}")
}
