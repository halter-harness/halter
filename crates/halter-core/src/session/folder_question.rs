//! The question whether commands may write in a folder outside the project, and what a yes changes.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::{Session, SessionError, unless_cancelled};
use crate::approval::{DecidedBy, Decision, Question};
use crate::clock::Clock;
use crate::earlier_no::was_kept_closed;
use crate::event::EndReason;
use crate::model::ModelClient;
use crate::open_folders::{
    ASKED_WITHOUT_JOBS_LINE, COULD_NOT_OPEN_LINE, KEPT_CLOSED_FOLDER_LINE, NOT_OPENED_LINE,
    OPENED_FOLDER_LINE, OPENED_WITHOUT_JOBS_LINE, recorded_open_folders,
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
                    Some(COULD_NOT_OPEN_LINE.to_owned())
                } else if was_kept_closed(&self.log.lines, &folder) {
                    Some(KEPT_CLOSED_FOLDER_LINE.to_owned())
                } else if !self.can_open_folders() {
                    // While a job runs, what the user has in the folder can't be told from what it adds.
                    Some(match self.when_asked() {
                        WhenAsked::Bypass => OPENED_WITHOUT_JOBS_LINE.to_owned(),
                        WhenAsked::Ask
                        | WhenAsked::Wait
                        | WhenAsked::Refuse
                        | WhenAsked::Review
                        | WhenAsked::Allow => ASKED_WITHOUT_JOBS_LINE.to_owned(),
                    })
                } else {
                    let question = Question::Folder {
                        folder: folder.clone(),
                    };
                    let command = input["command"].as_str().unwrap_or_default();
                    match self
                        .ask_after_the_call(call_id, input, command, question)
                        .await?
                    {
                        (_, DecidedBy::Cancel) => return Ok(Some(EndReason::Cancelled)),
                        (Decision::Refused, DecidedBy::Reviewer) => {
                            Some(NOT_OPENED_LINE.replace("{what}", &folder))
                        }
                        (Decision::Refused, _) => None,
                        (Decision::Allowed, _) => Some(self.opened_line(&folder).await?.to_owned()),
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
            let mut folders: Vec<String> = Vec::new();
            for folder in files.iter().filter_map(|file| sandbox.folder_to_open(file)) {
                let folder = folder.to_string_lossy().into_owned();
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
            }
            folders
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

    /// Has what starts next write in the folders that the person opened for the session, as the record
    /// shows, and in none they opened in a part of the conversation the session has left or that is
    /// gone. It is called before each start. A cancel meanwhile is left for the next step.
    ///
    /// A folder is opened once the Git repositories in it could be looked at in a few seconds, since
    /// that comes before and after each command from then on. None is opened while a job runs. None
    /// needs closing under one that writes there, since a rewind stops the jobs first.
    pub(super) async fn open_recorded_folders(&mut self) -> Result<(), SessionError> {
        let Some(sandbox) = &self.sandbox else {
            return Ok(());
        };
        let recorded = recorded_open_folders(&self.log.lines, self.when_asked()).into_iter();
        let mut recorded: Vec<PathBuf> = recorded.map(PathBuf::from).collect();
        recorded.retain(|folder| !self.too_slow_folders.contains(folder));
        let mut open = sandbox.opened().to_vec();
        if recorded.is_empty() && open.is_empty() {
            return Ok(());
        }
        let usable = if let Some(sandbox) = self.sandbox_opening(recorded.clone()).await? {
            sandbox.opened().to_vec()
        } else {
            // Nobody can say which of them did not answer. A stop says nothing about them.
            if !self.inbox.cancel_waiting {
                self.too_slow_folders.extend(recorded);
            }
            Vec::new()
        };
        open.retain(|folder| usable.contains(folder));
        self.go_on_with(open.clone()).await?;
        for folder in usable {
            if open.contains(&folder) || !self.can_open_folders() {
                continue;
            }
            open.push(folder.clone());
            self.go_on_with(open.clone()).await?;
            if !self.can_look_after_git().await? {
                self.too_slow_folders.insert(folder);
                open.pop();
                self.go_on_with(open.clone()).await?;
            }
        }
        Ok(())
    }

    /// Has what starts next write in `folders`, each as far as it can be opened, and in no other that
    /// the user opened.
    async fn go_on_with(&mut self, folders: Vec<PathBuf>) -> Result<(), SessionError> {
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
        match self.inbox.jobs.open_folders_of(&sandbox) {
            Some(with_jobs) => with_jobs.take_over(&mut self.shell),
            None => sandbox.take_over(&mut self.shell),
        }
        self.sandbox = Some(sandbox);
        Ok(())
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

    /// Whether the Git repositories that commands could change now can be looked at in time.
    async fn can_look_after_git(&mut self) -> Result<bool, SessionError> {
        let look = self.shell.can_look_at_git(GIT_LOOK_LIMIT, &self.clock);
        let (inbox, log) = (&mut self.inbox, &mut self.log);
        let looked = unless_cancelled(look, inbox, log, &self.clock, self.prompt).await?;
        self.inbox.cancel_waiting |= looked.is_none();
        // A stop says nothing about the folder.
        Ok(looked.unwrap_or(true))
    }
}
