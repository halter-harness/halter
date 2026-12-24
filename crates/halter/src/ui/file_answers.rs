//! Finds and reads the files that the message being written names, for one session.

use std::future::pending;
use std::panic::resume_unwind;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use halter_core::clock::SystemClock;
use halter_core::picked_file::{FilePicker, PickedFile};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::session::{FileKeeper, KeptMessage};
use tokio::task::JoinSet;

use crate::exit::Outcome;
use crate::ui::driver::News;
use crate::ui::file_list::{folder_files, path_of, project_files};
use crate::ui::named_files::{Answer, NamedFile, meant_by};
use crate::ui::state::Action;

/// Finds and reads the files of one session off the screen's thread.
#[derive(Debug, Clone)]
pub(crate) struct FileAnswers {
    picker: Arc<FilePicker<SystemClock>>,
    workspace: PathBuf,
    home: Option<PathBuf>,
}

impl FileAnswers {
    /// For the session in `session_folder` that works in `workspace`, in its `sandbox` when it has
    /// one.
    pub(crate) fn new(
        sandbox: Option<&SessionSandbox>,
        workspace: &Path,
        session_folder: &Path,
    ) -> Result<FileAnswers, Outcome> {
        let picker = if let Some(sandbox) = sandbox {
            FilePicker::sandboxed(sandbox, session_folder, SystemClock)
        } else {
            let entry = std::env::current_exe().map_err(|error| {
                Outcome::CannotRun(format!("cannot find the halter binary: {error}"))
            })?;
            FilePicker::outside(&entry, workspace, session_folder, SystemClock)
        };
        Ok(FileAnswers {
            picker: Arc::new(picker),
            workspace: links_followed(workspace.to_path_buf()),
            home: std::env::var_os("HOME").map(|home| links_followed(PathBuf::from(home))),
        })
    }

    /// Starts to read the file that is typed as `typed`, in `tasks`, which end with what the screen
    /// is told.
    fn read(&self, typed: String, tasks: &mut JoinSet<News>) {
        let files = self.clone();
        tasks.spawn(async move {
            let answer = files.answer(&typed).await;
            News::FileRead { typed, answer }
        });
    }

    /// Starts to find the files in the `folder` that is typed, or in the project when there is none,
    /// in `tasks`, which end with what the screen is told.
    fn list(&self, folder: Option<String>, tasks: &mut JoinSet<News>) {
        let of = self.clone();
        tasks.spawn_blocking(move || {
            let hides = |path: &Path| of.picker.hides(path);
            let files = match &folder {
                None => project_files(&of.workspace, hides),
                Some(typed) => folder_files(&of.path_of(typed), typed, hides),
            };
            News::FilesListed { folder, files }
        });
    }

    async fn answer(&self, typed: &str) -> Answer {
        for name in meant_by(typed) {
            let path = self.path_of(name);
            let read = match self.picker.finds(&path).await {
                Ok(false) => continue,
                Ok(true) => self.picker.pick(name, &path).await,
                Err(failed) => Err(failed),
            };
            let leads_to = read
                .as_ref()
                .ok()
                .map(PickedFile::place)
                .filter(|place| *place != without_dots(&path));
            return Answer::File(Box::new(NamedFile {
                name: name.to_owned(),
                leads_to: leads_to.map(Path::to_path_buf),
                read,
            }));
        }
        Answer::NoFile
    }

    fn path_of(&self, typed: &str) -> PathBuf {
        path_of(typed, &self.workspace, self.home.as_deref())
    }
}

/// The work on files that a screen asked for and that is not done.
pub(crate) struct MessageFiles {
    answers: FileAnswers,
    /// What is being found and read.
    looking: JoinSet<News>,
    /// The message whose files are being saved, if there is one.
    keeping: Option<Keeping>,
}

type Keeping = Pin<Box<dyn Future<Output = KeptMessage> + Send>>;

/// What came of work on files.
pub(crate) enum FileWork {
    /// This is for the screen.
    Told(News),
    /// The files of this message are saved, so it can be sent.
    Kept(Box<KeptMessage>),
}

impl MessageFiles {
    /// Nothing is under way yet.
    pub(crate) fn new(answers: FileAnswers) -> MessageFiles {
        MessageFiles {
            answers,
            looking: JoinSet::new(),
            keeping: None,
        }
    }

    /// Whether the files of a message are being saved.
    pub(crate) fn is_keeping(&self) -> bool {
        self.keeping.is_some()
    }

    /// Starts what `action` asks to do with files, and says whether it asked for that. The files of a
    /// message are saved with `keeper`. An action that asks for something else is left as it is.
    pub(crate) fn starts(&mut self, action: &mut Option<Action>, keeper: &FileKeeper) -> bool {
        match action.take() {
            Some(Action::ReadFile(typed)) => self.answers.read(typed, &mut self.looking),
            Some(Action::ListFiles(folder)) => self.answers.list(folder, &mut self.looking),
            Some(Action::SendWithFiles(text, picked)) => {
                let keeper = keeper.clone();
                self.keeping = Some(Box::pin(async move { keeper.keep(text, picked).await }));
            }
            other => {
                *action = other;
                return false;
            }
        }
        true
    }

    /// Waits for the next work that is done, or for ever when none is under way. Dropping the future
    /// loses none.
    pub(crate) async fn next(&mut self) -> FileWork {
        tokio::select! {
            told = next_told(&mut self.looking) => FileWork::Told(told),
            message = next_kept(&mut self.keeping) => {
                self.keeping = None;
                FileWork::Kept(Box::new(message))
            }
        }
    }
}

async fn next_kept(keeping: &mut Option<Keeping>) -> KeptMessage {
    match keeping {
        Some(keeping) => keeping.await,
        None => pending().await,
    }
}

async fn next_told(looking: &mut JoinSet<News>) -> News {
    loop {
        match looking.join_next().await {
            Some(Ok(told)) => return told,
            Some(Err(failed)) if failed.is_panic() => resume_unwind(failed.into_panic()),
            // Only the end of the program cancels one.
            Some(Err(_)) => {}
            None => return pending().await,
        }
    }
}

/// `folder` with its links followed, so that a file in it doesn't count as reached by a link. A folder
/// that can't be looked at stays as it is.
fn links_followed(folder: PathBuf) -> PathBuf {
    folder.canonicalize().unwrap_or(folder)
}

/// The absolute `path` without its `.` and `..`, read as they are written.
fn without_dots(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => plain.push(part),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_in_a_path_are_read_as_they_are_written() {
        for (path, plain) in [
            ("/home/dev/shop/a.png", "/home/dev/shop/a.png"),
            ("/home/dev/shop/../other/./a.png", "/home/dev/other/a.png"),
            ("/../a.png", "/a.png"),
        ] {
            assert_eq!(without_dots(Path::new(path)), Path::new(plain));
        }
    }

    #[test]
    fn a_folder_that_can_not_be_looked_at_stays_as_it_is() {
        let missing = PathBuf::from("/no/such/folder");
        assert_eq!(links_followed(missing.clone()), missing);
        assert_eq!(links_followed("/usr/../usr".into()), Path::new("/usr"));
    }
}
