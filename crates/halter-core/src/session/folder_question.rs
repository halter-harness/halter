//! The question whether commands may write in a folder outside the project, and what a yes changes.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::{Session, SessionError, sha256_of_input, unless_cancelled};
use crate::approval::{Decision, Question};
use crate::clock::Clock;
use crate::earlier_no::was_kept_closed;
use crate::event::EndReason;
use crate::model::ModelClient;
use crate::open_folders::{
    ASKED_WITHOUT_JOBS_LINE, COULD_NOT_OPEN_LINE, KEPT_CLOSED_FOLDER_LINE, OPENED_FOLDER_LINE,
    OPENED_WITHOUT_JOBS_LINE, OpenedFolder, opened_now, recorded_open_folders,
};
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::when_asked::WhenAsked;

/// How long the disk may take to say which folders lie around the files.
const LOOK_LIMIT: Duration = Duration::from_secs(5);

/// How long a look at the Git repositories in an open folder may take, and those in the project with
/// them. Every command waits for two such looks.
const GIT_LOOK_LIMIT: Duration = Duration::from_secs(10);

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Asks the person about each folder around the `files` that the command of `call_id`, with
    /// `input`, named as closed, and adds what came of it to `output`. One is asked about only when a
    /// person can answer, it is never one that the computer runs or trusts things from, and they did
    /// not keep it closed before. Returns how the prompt ends when the person stopped it.
    ///
    /// The files come from what the command printed, so it can bring up any folder. The question names
    /// the real one, and nothing is opened without a yes.
    pub(super) async fn ask_about_folders(
        &mut self,
        call_id: &str,
        input: &Value,
        files: &[PathBuf],
        output: &mut String,
    ) -> Result<Option<EndReason>, SessionError> {
        if files.is_empty() || !self.asks_about_what_is_closed() {
            return Ok(None);
        }
        let Some(folders) = self.folders_to_open(files).await? else {
            return Ok(Some(EndReason::Cancelled));
        };
        for folder in folders {
            // A yes to a folder around it was given just now.
            if self.is_open(&folder) {
                continue;
            }
            let line =
                if recorded_open_folders(&self.log.lines, self.when_asked()).contains(&folder) {
                    Some(COULD_NOT_OPEN_LINE)
                } else if was_kept_closed(&self.log.lines, &folder) {
                    Some(KEPT_CLOSED_FOLDER_LINE)
                } else if !self.can_open_folders() {
                    // While a job runs, what the user has in the folder can't be told from what it adds.
                    Some(match self.when_asked() {
                        WhenAsked::Bypass => OPENED_WITHOUT_JOBS_LINE,
                        WhenAsked::Ask
                        | WhenAsked::Wait
                        | WhenAsked::Refuse
                        | WhenAsked::Review
                        | WhenAsked::Allow => ASKED_WITHOUT_JOBS_LINE,
                    })
                } else {
                    let question = Question::Folder {
                        folder: folder.clone(),
                    };
                    let input_sha256 = sha256_of_input(input);
                    match self
                        .ask_after_the_call(call_id, input_sha256, question)
                        .await?
                    {
                        (_, true) => return Ok(Some(EndReason::Cancelled)),
                        (Decision::Refused, false) => None,
                        (Decision::Allowed, false) => Some(self.opened_line(&folder).await?),
                    }
                };
            if let Some(line) = line {
                output.push('\n');
                output.push_str(&line.replace("{folder}", &folder));
            }
        }
        Ok(None)
    }

    /// Opens `folder`, which the user just said yes to, and returns the line that says how that went.
    async fn opened_line(&mut self, folder: &str) -> Result<&'static str, SessionError> {
        self.open_recorded_folders().await?;
        Ok(if self.is_open(folder) {
            OPENED_FOLDER_LINE
        } else {
            COULD_NOT_OPEN_LINE
        })
    }

    /// The folders to ask about for `files`, each once, or none when the person stopped the prompt
    /// first. A disk that does not answer in time gives no folder.
    async fn folders_to_open(
        &mut self,
        files: &[PathBuf],
    ) -> Result<Option<Vec<String>>, SessionError> {
        let Session {
            sandbox: Some(sandbox),
            clock,
            inbox,
            log,
            prompt,
            ..
        } = self
        else {
            return Ok(Some(Vec::new()));
        };
        let (sandbox, files) = (sandbox.clone(), files.to_vec());
        let looking = tokio::task::spawn_blocking(move || {
            let folders = sandbox.folders_to_open(&files).into_iter();
            folders
                .map(|folder| folder.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        });
        let in_time = async {
            tokio::select! {
                biased;
                folders = looking => folders.unwrap_or_default(),
                () = clock.sleep(LOOK_LIMIT) => Vec::new(),
            }
        };
        unless_cancelled(in_time, inbox, log, &*clock, *prompt).await
    }

    fn can_open_folders(&self) -> bool {
        self.sandbox
            .as_ref()
            .is_some_and(SessionSandbox::git_is_looked_after)
    }

    /// Whether commands write in `folder` since the user opened it or one around it.
    fn is_open(&self, folder: &str) -> bool {
        let opened = self
            .sandbox
            .as_ref()
            .map_or(&[][..], SessionSandbox::opened);
        opened.iter().any(|at| Path::new(folder).starts_with(at))
    }

    /// Closes every folder that the person opened, from the next start on, and returns whether there is
    /// one. It is for when a look at the Git repositories took too long, and every command waits for
    /// two of them.
    pub(super) fn close_as_too_slow(&mut self) -> bool {
        let Some(sandbox) = &self.sandbox else {
            return false;
        };
        let open = sandbox.opened().to_vec();
        let any = !open.is_empty();
        self.leave_closed(&open);
        any
    }

    /// Has `folders` stay closed until the person says yes to them again.
    fn leave_closed(&mut self, folders: &[PathBuf]) {
        for opened in opened_now(&self.log.lines, self.when_asked()) {
            let folder = PathBuf::from(opened.folder);
            if folders.contains(&folder) {
                self.too_slow_folders.insert(folder, opened.last_yes);
            }
        }
    }

    /// Has what starts next write in the folders that the person opened for the session, as the record
    /// shows, and in none they opened in a part of the conversation the session has left or that is
    /// gone. It is called before each start. A cancel meanwhile is left for the next step.
    ///
    /// A folder is opened once the Git repositories in it could be looked at in a few seconds, since
    /// that comes before and after each command from then on. None is opened while a job runs. A
    /// rewind stops the jobs before a folder closes, and one that is closed since it is gone or too
    /// slow closes under a job too.
    pub(super) async fn open_recorded_folders(&mut self) -> Result<(), SessionError> {
        let Some(sandbox) = &self.sandbox else {
            return Ok(());
        };
        let is_too_slow = |opened: &OpenedFolder| {
            let yes = self.too_slow_folders.get(Path::new(&opened.folder));
            yes == Some(&opened.last_yes)
        };
        let recorded = opened_now(&self.log.lines, self.when_asked()).into_iter();
        let recorded: Vec<PathBuf> = recorded
            .filter(|opened| !is_too_slow(opened))
            .map(|opened| opened.folder.into())
            .collect();
        let mut open = sandbox.opened().to_vec();
        if recorded.is_empty() && open.is_empty() {
            return Ok(());
        }
        let usable = match self.sandbox_opening(recorded.clone()).await? {
            Some(sandbox) => sandbox.opened().to_vec(),
            // A stop says nothing about them.
            None if self.inbox.cancel_waiting => {
                open.retain(|folder| recorded.contains(folder));
                open.clone()
            }
            None => {
                // Nobody can say which of them did not answer.
                self.leave_closed(&recorded);
                Vec::new()
            }
        };
        let before = open.len();
        open.retain(|folder| usable.contains(folder));
        if open.len() < before && !self.can_open_folders() {
            // Nothing looks at a folder once it is closed.
            self.undo_of_jobs_in_git().await?;
        }
        self.go_on_with(open.clone()).await?;
        for folder in usable {
            if open.contains(&folder) || !self.can_open_folders() {
                continue;
            }
            let without = self.sandbox.clone();
            open.push(folder.clone());
            self.go_on_with(open.clone()).await?;
            let looked = self.can_look_after_git().await?;
            if looked == Some(true) {
                continue;
            }
            open.pop();
            if let Some(without) = without {
                self.start_in(without);
            }
            if looked.is_none() {
                // The next start looks again.
                break;
            }
            self.leave_closed(&[folder]);
        }
        Ok(())
    }

    /// Has what starts next write in `folders`, each as far as it can be opened, and in no other that
    /// the user opened.
    pub(super) async fn go_on_with(&mut self, folders: Vec<PathBuf>) -> Result<(), SessionError> {
        let Some(sandbox) = &self.sandbox else {
            return Ok(());
        };
        if folders == sandbox.opened() {
            return Ok(());
        }
        let closed = sandbox.opening_none();
        let sandbox = if folders.is_empty() {
            closed
        } else {
            self.sandbox_opening(folders).await?.unwrap_or(closed)
        };
        self.start_in(sandbox);
        Ok(())
    }

    /// Has the next command and the next job start in `sandbox`.
    fn start_in(&mut self, sandbox: SessionSandbox) {
        match self.inbox.jobs.open_folders_of(&sandbox) {
            Some(with_jobs) => with_jobs.take_over(&mut self.shell),
            None => sandbox.take_over(&mut self.shell),
        }
        self.sandbox = Some(sandbox);
    }

    /// The session's sandbox with those of `folders` open that can be, or none when the disk did not
    /// answer in time or the prompt was stopped first.
    async fn sandbox_opening(
        &mut self,
        folders: Vec<PathBuf>,
    ) -> Result<Option<SessionSandbox>, SessionError> {
        let Some(sandbox) = self.sandbox.clone() else {
            return Ok(None);
        };
        let clock = self.clock.clone();
        let opening = tokio::task::spawn_blocking(move || sandbox.opening(&folders));
        let in_time = async move {
            tokio::select! {
                biased;
                sandbox = opening => sandbox.ok(),
                () = clock.sleep(LOOK_LIMIT) => None,
            }
        };
        let opened = self.unless_stopped(in_time).await?;
        self.inbox.cancel_waiting |= opened.is_none();
        Ok(opened.flatten())
    }

    /// Whether the Git repositories that commands could change now can be looked at in time. None when
    /// the prompt was stopped first.
    async fn can_look_after_git(&mut self) -> Result<Option<bool>, SessionError> {
        let look = self.shell.can_look_at_git(GIT_LOOK_LIMIT, &self.clock);
        let (inbox, log) = (&mut self.inbox, &mut self.log);
        let looked = unless_cancelled(look, inbox, log, &self.clock, self.prompt).await?;
        self.inbox.cancel_waiting |= looked.is_none();
        Ok(looked)
    }
}
