//! Finds and reads the files that the screen of one session asks for: those that the message being
//! written names, and those that the parts of the work changed.

use std::collections::BTreeSet;
use std::env::consts::OS;
use std::future::pending;
use std::panic::resume_unwind;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use halter_core::clock::SystemClock;
use halter_core::picked_file::{FilePicker, NotPicked, PickedFile};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::session::{FileKeeper, KeptMessage};
use halter_core::session_checkpoints::CheckpointSetup;
use tokio::task::JoinSet;

use crate::exit::Outcome;
use crate::file_picker::file_picker;
use crate::show_setup::Pages;
use crate::ui::clipboard_picture::{Clipboard, NoPicture, OnClipboard};
use crate::ui::desktop_opener::DesktopOpener;
use crate::ui::driver::News;
use crate::ui::dropped_files::name_of;
use crate::ui::file_list::{folder_files, path_of, project_files};
use crate::ui::named_files::{Answer, NamedFile, meant_by};
use crate::ui::page_browser::PageBrowser;
use crate::ui::page_server::SentComments;
use crate::ui::part_answers::PartAnswers;
use crate::ui::picture_viewer::PictureViewer;
use crate::ui::state::{Action, Taken};
use crate::ui::to_open::ToOpen;

/// Said where a session can show no page.
pub(crate) const NO_PAGES: &str =
    "This session has no folder for pages. It needs Halter's own sandbox, the setting os.";

/// Finds and reads the files of one session off the screen's thread.
#[derive(Debug, Clone)]
pub(crate) struct FileAnswers {
    picker: Arc<FilePicker<SystemClock>>,
    workspace: PathBuf,
    home: Option<PathBuf>,
    session_folder: PathBuf,
    clipboard: Clipboard,
    viewer: PictureViewer,
    parts: PartAnswers,
    pages: Option<Arc<PageBrowser>>,
}

impl FileAnswers {
    /// For the session in `session_folder` that works in `workspace`, in its `sandbox` when it has
    /// one, and takes its snapshots with `checkpoints`. `pages` opens the pages that it shows.
    pub(crate) fn new(
        sandbox: Option<&SessionSandbox>,
        workspace: &Path,
        session_folder: &Path,
        checkpoints: &CheckpointSetup,
        pages: Option<&Pages>,
    ) -> Result<FileAnswers, Outcome> {
        Ok(FileAnswers {
            picker: Arc::new(file_picker(sandbox, workspace, session_folder)?),
            workspace: links_followed(workspace.to_path_buf()),
            home: std::env::var_os("HOME").map(|home| links_followed(PathBuf::from(home))),
            // The viewer starts in another folder. This one stays as it is when the one that Halter
            // runs in is gone.
            session_folder: std::path::absolute(session_folder)
                .unwrap_or_else(|_| session_folder.to_path_buf()),
            clipboard: Clipboard::for_this_machine(OS, |name| std::env::var(name).ok()),
            viewer: PictureViewer(DesktopOpener::for_this_machine(OS, |name| {
                std::env::var(name).ok()
            })),
            pages: pages.map(|pages| Arc::clone(&pages.browser)),
            parts: PartAnswers::new(checkpoints, sandbox),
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

    /// Whether a picture can be opened in a viewer here.
    pub(crate) fn has_viewer(&self) -> bool {
        self.viewer.is_here()
    }

    /// Starts to look for the files that were dropped, in `tasks`, which end with what the screen is
    /// told.
    fn find_dropped(&self, arrival: u64, readings: Vec<Vec<PathBuf>>, tasks: &mut JoinSet<News>) {
        let files = self.clone();
        tasks.spawn(async move {
            for paths in readings {
                if files.are_all_there(&paths).await {
                    let names = paths.iter().map(|path| files.name_of(path)).collect();
                    let names = Some(names);
                    return News::DroppedFound { arrival, names };
                }
            }
            let names = None;
            News::DroppedFound { arrival, names }
        });
    }

    fn name_of(&self, path: &Path) -> String {
        name_of(path, &self.workspace, self.home.as_deref())
    }

    async fn are_all_there(&self, paths: &[PathBuf]) -> bool {
        for path in paths {
            // A disk that doesn't answer leaves the paste as text.
            if self.picker.finds(path).await != Ok(true) {
                return false;
            }
        }
        true
    }

    /// Starts to take the picture on the clipboard, in `tasks`, which end with what the screen is
    /// told. It gets a name that is not in `taken`, and that no file in the project has.
    fn take_picture(&self, arrival: u64, taken: BTreeSet<String>, tasks: &mut JoinSet<News>) {
        let files = self.clone();
        tasks.spawn(async move {
            let taken = files.on_the_clipboard(&taken).await;
            News::PictureTaken { arrival, taken }
        });
    }

    async fn on_the_clipboard(&self, taken: &BTreeSet<String>) -> Result<Taken, String> {
        let found = self.clipboard.take(&SystemClock).await;
        let bytes = match found.map_err(NoPicture::said)? {
            OnClipboard::File(path) => return Ok(Taken::File(self.name_of(&path))),
            OnClipboard::Picture(bytes) => bytes,
        };
        let is_free = |name: &String| {
            !taken.contains(name) && self.workspace.join(name).symlink_metadata().is_err()
        };
        let mut names = (1..).map(|number: u64| format!("clipboard-{number}.png"));
        let name = names.find(is_free).unwrap_or_default();
        let picked = self.picker.pick_from_memory(&name, bytes).await;
        let picture = picked.map_err(|why| match why {
            NotPicked::AnotherKind(_) => NoPicture::HoldsNone.said(),
            NotPicked::Hidden(_) | NotPicked::NotRead(_) => {
                format!("The picture on the clipboard can't be read: {why}.")
            }
        })?;
        Ok(Taken::Picture(Box::new(picture)))
    }

    /// Starts to open `it` outside the terminal, in `tasks`, which end with what the screen is told,
    /// if anything.
    fn open(&self, it: ToOpen, tasks: &mut JoinSet<News>) {
        let files = self.clone();
        tasks.spawn(async move {
            News::Opened(match it {
                ToOpen::Picture(picture) => {
                    files.viewer.open(&files.session_folder, &picture).await
                }
                ToOpen::Page(page) => match &files.pages {
                    Some(pages) => pages.open_shown(&page).await,
                    None => Err(NO_PAGES.to_owned()),
                },
                ToOpen::OnePageVersion(page, version) => match &files.pages {
                    Some(pages) => pages.open_version(&page, version).await,
                    None => Err(NO_PAGES.to_owned()),
                },
            })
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
                .and_then(PickedFile::place)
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
            Some(Action::FindDropped { arrival, readings }) => {
                self.answers
                    .find_dropped(arrival, readings, &mut self.looking);
            }
            Some(Action::TakePicture { arrival, taken }) => {
                self.answers.take_picture(arrival, taken, &mut self.looking);
            }
            Some(Action::Open(it)) => self.answers.open(it, &mut self.looking),
            Some(Action::ReadPart(of)) => self.answers.parts.read(of, &mut self.looking),
            Some(Action::ReadStep(of)) => {
                self.answers.parts.read_step(of, &mut self.looking);
            }
            Some(Action::ReadList(of)) => {
                self.answers.parts.read_list(of, &mut self.looking);
            }
            Some(Action::SendWithFiles(text, picked, pasted)) => {
                let keeper = keeper.clone();
                self.keeping = Some(Box::pin(async move {
                    keeper.keep(text, picked).await.with_pasted(pasted)
                }));
            }
            other => {
                *action = other;
                return false;
            }
        }
        true
    }

    /// Waits for the next work that is done or the next comments from a page. Dropping the future
    /// loses none.
    pub(crate) async fn next(&mut self) -> FileWork {
        tokio::select! {
            told = next_told(&mut self.looking) => FileWork::Told(told),
            sent = next_comments(self.answers.pages.as_deref()) => {
                FileWork::Told(News::Comments(sent))
            }
            message = next_kept(&mut self.keeping) => {
                self.keeping = None;
                FileWork::Kept(Box::new(message))
            }
        }
    }
}

async fn next_comments(pages: Option<&PageBrowser>) -> SentComments {
    match pages {
        Some(pages) => pages.next_comments().await,
        None => pending().await,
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
