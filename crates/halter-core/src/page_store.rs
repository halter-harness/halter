//! Keeps each version of a page that was shown, where no command can reach it.
//!
//! A project has a folder of its own, with `files`, where commands write the files that pages are
//! made from, and `kept`, which only Halter writes. A page has a folder in there with three files for
//! each version: `3.md` with the text of its file, `3.html` with what it became, and `3.json` with what
//! a list says about it. The last is written last, and a version without it doesn't count.

use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use halter_pages::{app_file, file_that_leads_to, page_file};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::clock::Clock;
use crate::disk_room::{filled, free_space};
use crate::file_lock::FileLock;
use crate::private_file::{make_private_folder, replace_private_file};
use crate::sha256::sha256_hex;
use crate::shown_page::PageKind;

/// The variable that tells commands where they write the files of pages.
pub const PAGES_VARIABLE: &str = "HALTER_PAGES";

/// The folder with the files that browsers open.
const TO_OPEN: &str = "open";

/// The folder that says for each deleted page which number its last version had.
const DELETED: &str = "deleted";

/// The most letters of a title that the store keeps.
pub(crate) const LONGEST_TITLE: usize = 200;

/// The most letters of a file's name in the name of its page.
const LONGEST_NAME: usize = 40;

/// How long to wait for another Halter that is keeping a page.
const LONGEST_WAIT: Duration = Duration::from_secs(10);

/// The end of the name of a file that is still being written.
const UNFINISHED: &str = "part";

/// How much of the pages of one project is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageLimits {
    /// The most versions of one page.
    pub versions: usize,
    /// The most bytes of all pages together.
    pub bytes: u64,
}

impl PageLimits {
    /// 20 versions of a page, and 200 MB.
    pub const DEFAULT: PageLimits = PageLimits {
        versions: 20,
        bytes: 200 * 1024 * 1024,
    };
}

/// The kept pages of one project.
#[derive(Clone)]
pub struct PageStore {
    folder: PathBuf,
    limits: PageLimits,
    free_space: FreeSpace,
}

/// How many bytes are free on the disk that holds a folder, when the system says.
type FreeSpace = Arc<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

/// A page as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVersion {
    /// The absolute path of the file that it was made from. Pages from the same path are versions of
    /// one page.
    pub source: PathBuf,
    /// Its title.
    pub title: String,
    /// What the page is.
    pub kind: PageKind,
    /// The text of that file.
    pub text: String,
    /// What it became.
    pub content: String,
}

/// Which version of which page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptAs {
    /// The page's name, which is made of letters, digits, `-` and `_`.
    pub page: String,
    /// The version, from 1.
    pub version: u32,
}

/// The pages of a project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageList {
    /// Them, the one shown last first.
    pub pages: Vec<KeptPage>,
    /// What is wrong with each version that can't be shown because its note is damaged.
    pub damaged: Vec<String>,
}

/// A page of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptPage {
    /// Its name.
    pub name: String,
    /// The path of the file that its newest version was made from.
    pub source: String,
    /// The title of its newest version.
    pub title: String,
    /// What it is.
    pub kind: PageKind,
    /// When its newest version was shown.
    pub shown_at: Timestamp,
    /// The versions that are still there, from the oldest to the newest. There are none when the
    /// pages shown after it took all the room.
    pub versions: Vec<KeptVersion>,
    /// How many older versions were removed to make room.
    pub removed: u32,
}

/// A version of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptVersion {
    /// Its number, from 1.
    pub number: u32,
    /// When it was shown.
    pub shown_at: Timestamp,
    /// How many bytes it takes.
    pub bytes: u64,
}

/// Why a version was not kept.
#[derive(Debug, thiserror::Error)]
pub enum NotKept {
    /// Another Halter was keeping one all the while.
    #[error("another Halter is still keeping a page of this project")]
    Busy,
    /// The disk has too little room for it.
    #[error("the disk is nearly full")]
    DiskFull,
    /// The system said no.
    #[error("cannot keep the page: {0}")]
    Failed(#[from] io::Error),
}

/// What a list says about a version, as it is on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct VersionNote {
    source: String,
    title: String,
    /// A note without it is that of a document.
    #[serde(default)]
    kind: PageKind,
    /// A time as in `2026-12-06T10:00:00Z`.
    shown_at: String,
}

/// A version whose files are all there.
#[derive(Debug)]
struct WholeVersion {
    number: u32,
    bytes: u64,
    /// Its note and when it was shown, or what is wrong with the note.
    note: Result<(VersionNote, Timestamp), String>,
}

impl fmt::Debug for PageStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PageStore")
            .field("folder", &self.folder)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// The project's folder for pages that has `files` as its [`files_folder`].
pub fn project_of(files: &Path) -> &Path {
    files.parent().unwrap_or(files)
}

/// The folder in `project`, a project's folder for pages, that commands write in.
pub fn files_folder(project: &Path) -> PathBuf {
    project.join("files")
}

impl PageStore {
    /// The pages of the project whose folder for them is `project`. No command may be able to write
    /// there, apart from its [`files_folder`].
    pub fn new(project: &Path, limits: PageLimits) -> PageStore {
        PageStore {
            folder: project.to_owned(),
            limits,
            free_space: Arc::new(free_space),
        }
    }

    /// This store, which goes by what `free` says is free on the disk that holds a folder.
    #[must_use]
    pub fn told_of_free_space(
        mut self,
        free: impl Fn(&Path) -> Option<u64> + Send + Sync + 'static,
    ) -> PageStore {
        self.free_space = Arc::new(free);
        self
    }

    /// Keeps `page` as the newest version of the page from its path. The oldest versions past the
    /// limits make room for it first, and it always gets its place.
    ///
    /// Two Halters in one project take turns, and `clock` measures the wait. When this fails, is
    /// dropped or is killed part way, the version is there whole or not at all, and every other
    /// version stays readable, apart from those that made room. What a kill leaves half done is
    /// cleared up by the next call.
    pub async fn keep(&self, page: NewVersion, clock: &impl Clock) -> Result<KeptAs, NotKept> {
        make_private_folder(&self.folder)?;
        let lock = self.lock(clock).await?;
        let store = self.clone();
        let now = clock.now();
        let written = tokio::task::spawn_blocking(move || {
            let kept = store.write(&page, now);
            // Held up to here, also when nobody waits for the answer any more.
            drop(lock);
            kept
        });
        written.await.map_err(io::Error::other)?
    }

    /// The turn of this Halter among those in the project.
    async fn lock(&self, clock: &impl Clock) -> Result<FileLock, NotKept> {
        let lock = FileLock::take(&self.folder.join("lock"), LONGEST_WAIT, clock).await?;
        lock.ok_or(NotKept::Busy)
    }

    /// The pages of the project. A version that another Halter removes meanwhile may be left out.
    ///
    /// Fails when a folder or a file can't be read, and names it.
    pub fn pages(&self) -> io::Result<PageList> {
        let mut list = PageList::default();
        for name in self.page_names()? {
            self.list_page(name, &mut list)?;
        }
        list.pages.sort_by(|one, other| {
            let newest_first = other.shown_at.cmp(&one.shown_at);
            newest_first.then_with(|| one.name.cmp(&other.name))
        });
        Ok(list)
    }

    /// The content of `version` of `page`, or none when it is not there or was removed.
    pub fn content(&self, page: &str, version: u32) -> io::Result<Option<String>> {
        if !is_page_name(page) || !self.numbers(page)?.contains(&version) {
            return Ok(None);
        }
        let path = self.file(page, version, "html");
        found(fs::read_to_string(&path)).map_err(|error| about(&path, &error))
    }

    /// The text of the file that `version` of `page` was made from, or none when it is not there or was
    /// removed.
    pub fn text(&self, page: &str, version: u32) -> io::Result<Option<String>> {
        if !is_page_name(page) || !self.numbers(page)?.contains(&version) {
            return Ok(None);
        }
        let path = self.file(page, version, "md");
        found(fs::read_to_string(&path)).map_err(|error| about(&path, &error))
    }

    /// `version` of `page` as one HTML file that works without Halter, or none when it is not there
    /// or was removed.
    pub fn whole_file(&self, page: &str, version: u32) -> io::Result<Option<String>> {
        let Some(content) = self.content(page, version)? else {
            return Ok(None);
        };
        let title = self.title(page, version)?;
        Ok(Some(match self.kind(page, version)? {
            PageKind::Document => page_file(&title, &content),
            PageKind::App => app_file(&title, &content),
        }))
    }

    /// Removes `page` with all its versions. The file that it was made from stays. A page that isn't
    /// there is no failure. When its file is shown again, its versions go on from the last number, so
    /// a tab that still has the page open gets the new one.
    ///
    /// Two Halters in one project take turns, and `clock` measures the wait. A removal that is cut off
    /// leaves the page as it was or takes some of its older versions with it, and can be made again.
    pub async fn delete(&self, page: &str, clock: &impl Clock) -> Result<(), NotKept> {
        let name = page.to_owned();
        let remove = move |store: &PageStore| store.remove_page(&name).map(Some);
        self.in_turn(clock, remove).await.map(|_| ())
    }

    fn remove_page(&self, page: &str) -> io::Result<()> {
        if !is_page_name(page) {
            return Ok(());
        }
        let numbers = self.numbers(page)?;
        if let Some(last) = numbers.last() {
            make_private_folder(&self.folder.join(DELETED))?;
            let path = self.deleted(page);
            let beside = path.with_added_extension(UNFINISHED);
            replace_private_file(&path, &beside, last.to_string().as_bytes())?;
        }
        remove_file(&self.to_reach(page))?;
        // The oldest go first, so that what a kill leaves is still a page with its newest version.
        for number in numbers {
            remove_file(&self.to_open(page, number))?;
            for ending in ["html", "md", "json"] {
                remove_file(&self.file(page, number, ending))?;
            }
        }
        let folder = self.kept().join(page);
        match found(fs::remove_dir(&folder)) {
            // Something that isn't Halter's lies in it, and an empty page is in no list.
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
            removed => removed.map(|_| ()).map_err(|error| about(&folder, &error)),
        }
    }

    /// The number of the last version of `page` when the user deleted it, or 0.
    fn last_deleted(&self, page: &str) -> io::Result<u32> {
        let number = found(fs::read_to_string(self.deleted(page)))?;
        // Halter writes the file whole, and a page whose number is lost begins again.
        Ok(number.and_then(|number| number.parse().ok()).unwrap_or(0))
    }

    fn deleted(&self, page: &str) -> PathBuf {
        self.folder.join(DELETED).join(page)
    }

    /// Writes `text`, which the user wrote for `page` from the file at `source`, to a new file of its own
    /// that only they can read, and returns where it is. The end of its name is that of `source`. A
    /// failure leaves no part of it.
    pub fn put_aside(&self, page: &str, source: &Path, text: &str) -> io::Result<PathBuf> {
        let folder = self.folder.join("unsaved");
        make_private_folder(&folder)?;
        let name = if is_page_name(page) { page } else { "page" };
        let ending = source.extension().and_then(OsStr::to_str);
        let ending = ending
            .filter(|ending| is_page_name(ending))
            .unwrap_or("txt");
        for number in 1..=u32::MAX {
            let path = folder.join(format!("{name}-{number}.{ending}"));
            let mut made = OpenOptions::new();
            match made.write(true).create_new(true).mode(0o600).open(&path) {
                Ok(mut file) => {
                    let written = file.write_all(text.as_bytes()).inspect_err(|_| {
                        // The first failure is the one to report.
                        let _ = fs::remove_file(&path);
                    });
                    written.map_err(|error| about(&path, &error))?;
                    return Ok(path);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(about(&path, &error)),
            }
        }
        Err(about(&folder, &"it is full"))
    }

    /// Writes `version` of `page` as one file that a browser can open, which no other version changes,
    /// and returns where it is. None when that version is not there or was removed.
    ///
    /// Only the user can read the file. It goes when the version does. Two Halters in one
    /// project take turns, and `clock` measures the wait.
    pub async fn file_to_open(
        &self,
        page: &str,
        version: u32,
        clock: &impl Clock,
    ) -> Result<Option<PathBuf>, NotKept> {
        let name = page.to_owned();
        let write = move |store: &PageStore| store.write_file_to_open(&name, version);
        self.in_turn(clock, write).await
    }

    /// Writes a file that sends a browser on to `address`, where `page` is, and returns where the file
    /// is. None when the page has no version. The file is as private as that of
    /// [`file_to_open`](PageStore::file_to_open) and waits for its turn as that does. It takes the place
    /// of the one before it, and goes when the page has no version left.
    pub async fn file_to_reach(
        &self,
        page: &str,
        address: &str,
        clock: &impl Clock,
    ) -> Result<Option<PathBuf>, NotKept> {
        let (name, html) = (page.to_owned(), file_that_leads_to(address));
        let write = move |store: &PageStore| match store.newest(&name)? {
            Some(_) => store
                .write_for_a_browser(store.to_reach(&name), &html)
                .map(Some),
            None => Ok(None),
        };
        self.in_turn(clock, write).await
    }

    /// Does `work` while no other Halter in the project may. None when the project has no page yet.
    async fn in_turn<T: Send + 'static>(
        &self,
        clock: &impl Clock,
        work: impl FnOnce(&PageStore) -> io::Result<Option<T>> + Send + 'static,
    ) -> Result<Option<T>, NotKept> {
        if !self.folder.exists() {
            return Ok(None);
        }
        let lock = self.lock(clock).await?;
        let store = self.clone();
        let done = tokio::task::spawn_blocking(move || {
            let done = work(&store);
            // Held up to here, also when nobody waits for the answer any more.
            drop(lock);
            done
        });
        Ok(done.await.map_err(io::Error::other)??)
    }

    fn write_file_to_open(&self, page: &str, version: u32) -> io::Result<Option<PathBuf>> {
        let html = self.whole_file(page, version)?;
        html.map(|html| self.write_for_a_browser(self.to_open(page, version), &html))
            .transpose()
    }

    /// Removes the file that sends a browser to `address`, where `page` is. Another file that took its
    /// place stays. Waits for its turn as [`file_to_open`](PageStore::file_to_open) does.
    pub async fn remove_file_to_reach(
        &self,
        page: &str,
        address: &str,
        clock: &impl Clock,
    ) -> Result<(), NotKept> {
        if !is_page_name(page) {
            return Ok(());
        }
        let (path, html) = (self.to_reach(page), file_that_leads_to(address));
        let remove = move |_: &PageStore| {
            if found(fs::read_to_string(&path))?.is_some_and(|there| there == html) {
                remove_file(&path)?;
            }
            Ok(None::<()>)
        };
        self.in_turn(clock, remove).await.map(|_| ())
    }

    /// The number of the newest version of `page` that is still there, or none when the store has none.
    pub fn newest(&self, page: &str) -> io::Result<Option<u32>> {
        if !is_page_name(page) {
            return Ok(None);
        }
        for number in self.numbers(page)?.into_iter().rev() {
            if self.size(page, number)?.is_some() {
                return Ok(Some(number));
            }
        }
        Ok(None)
    }

    /// Whether `version` of `page` is still there.
    pub fn has(&self, page: &str, version: u32) -> io::Result<bool> {
        Ok(is_page_name(page) && self.size(page, version)?.is_some())
    }

    /// The title of `version` of `page`, or the page's name when its note can't be read.
    pub fn title(&self, page: &str, version: u32) -> io::Result<String> {
        if !is_page_name(page) {
            return Ok(page.to_owned());
        }
        let note = self.note(page, version)?.and_then(Result::ok);
        Ok(note.map_or_else(|| page.to_owned(), |(note, _)| note.title))
    }

    /// What `version` of `page` is. Fails when its note can't be read, since the script of an app must
    /// never pass for a document's text.
    pub fn kind(&self, page: &str, version: u32) -> io::Result<PageKind> {
        let note = if is_page_name(page) {
            self.note(page, version)?
        } else {
            None
        };
        let gone = || "the page has no such version".to_owned();
        let read = note.unwrap_or_else(|| Err(gone()));
        let (note, _) = read.map_err(io::Error::other)?;
        Ok(note.kind)
    }

    fn write_for_a_browser(&self, path: PathBuf, html: &str) -> io::Result<PathBuf> {
        make_private_folder(&self.folder.join(TO_OPEN))?;
        let beside = path.with_added_extension(UNFINISHED);
        replace_private_file(&path, &beside, html.as_bytes())?;
        Ok(path)
    }

    /// The file that leads a browser to `page`.
    fn to_reach(&self, page: &str) -> PathBuf {
        self.folder.join(TO_OPEN).join(format!("{page}.html"))
    }

    /// The file with all of `version` of `page`.
    fn to_open(&self, page: &str, version: u32) -> PathBuf {
        let name = format!("{page}-version-{version}.html");
        self.folder.join(TO_OPEN).join(name)
    }

    fn kept(&self) -> PathBuf {
        self.folder.join("kept")
    }

    fn file(&self, page: &str, version: u32, ending: &str) -> PathBuf {
        self.kept().join(page).join(format!("{version}.{ending}"))
    }

    /// Makes room for `page` and writes it, while this Halter alone may.
    fn write(&self, page: &NewVersion, now: Timestamp) -> Result<KeptAs, NotKept> {
        self.clear_up()?;
        let name = page_name(&page.source);
        let last = self.numbers(&name)?.last().copied();
        let version = last.unwrap_or(0).max(self.last_deleted(&name)?) + 1;
        let bytes = page.text.len() as u64 + page.content.len() as u64;
        if let Some(free) = (self.free_space)(&self.folder)
            && (bytes > free || filled(free, free.saturating_sub(bytes)).is_some())
        {
            return Err(NotKept::DiskFull);
        }
        self.make_room(&name, bytes)?;
        self.write_files(&name, version, page, now)
            .inspect_err(|_| {
                for ending in ["html", "md"] {
                    // The first failure is the one to report, and the next call clears up what is left.
                    let _ = fs::remove_file(self.file(&name, version, ending));
                }
            })?;
        Ok(KeptAs {
            page: name,
            version,
        })
    }

    fn write_files(
        &self,
        name: &str,
        version: u32,
        page: &NewVersion,
        now: Timestamp,
    ) -> io::Result<()> {
        let note = VersionNote {
            source: page.source.to_string_lossy().into_owned(),
            title: page.title.chars().take(LONGEST_TITLE).collect(),
            kind: page.kind,
            shown_at: now.to_string(),
        };
        let note = serde_json::to_vec(&note).map_err(io::Error::other)?;
        // The version counts from the moment that its note is there.
        for (ending, bytes) in [
            ("md", page.text.as_bytes()),
            ("html", page.content.as_bytes()),
            ("json", &note),
        ] {
            let path = self.file(name, version, ending);
            let beside = path.with_added_extension(UNFINISHED);
            replace_private_file(&path, &beside, bytes)?;
        }
        Ok(())
    }

    /// Removes the oldest versions, so that one more of `page` with this many `bytes` stays within
    /// the limits.
    fn make_room(&self, page: &str, bytes: u64) -> io::Result<()> {
        let mut kept = Vec::new();
        for name in self.page_names()? {
            let versions = self.whole_versions(&name, &self.numbers(&name)?)?;
            let most = self.limits.versions - usize::from(name == page);
            let too_many = versions.len().saturating_sub(most);
            // The clock can be set back, and still the lower number is the older one.
            let mut latest = None;
            for (index, version) in versions.into_iter().enumerate() {
                if index < too_many {
                    self.remove(&name, version.number)?;
                } else {
                    // One that nobody can open goes before all others.
                    let age = version.note.ok().and_then(|(_, shown_at)| {
                        latest = latest.max(Some(shown_at));
                        latest
                    });
                    kept.push((age, version.number, name.clone(), version.bytes));
                }
            }
        }
        kept.sort();
        let mut bytes = bytes + kept.iter().map(|(_, _, _, bytes)| bytes).sum::<u64>();
        for (_, number, name, freed) in kept {
            if bytes <= self.limits.bytes {
                break;
            }
            self.remove(&name, number)?;
            bytes -= freed;
        }
        Ok(())
    }

    /// Removes a version. The note of a page's newest one stays, so that a list can say that the page
    /// was there and its numbers go on.
    fn remove(&self, page: &str, version: u32) -> io::Result<()> {
        for ending in ["html", "md"] {
            remove_file(&self.file(page, version, ending))?;
        }
        remove_file(&self.to_open(page, version))?;
        if self.numbers(page)?.last() != Some(&version) {
            remove_file(&self.file(page, version, "json"))?;
        }
        if self.whole_versions(page, &self.numbers(page)?)?.is_empty() {
            remove_file(&self.to_reach(page))?;
        }
        Ok(())
    }

    /// Removes what belongs to no whole version, apart from the note of a page's newest one. A write
    /// or a removal that was cut off leaves such files.
    fn clear_up(&self) -> io::Result<()> {
        for page in self.page_names()? {
            let numbers = self.numbers(&page)?;
            let newest = numbers.last().copied();
            let whole = self.whole_versions(&page, &numbers)?;
            let is_whole = |number| whole.iter().any(|version| version.number == number);
            let folder = self.kept().join(&page);
            for name in names_in(&folder)? {
                let Some((number, ending)) = name.split_once('.') else {
                    continue;
                };
                // Only what Halter itself put there.
                let Ok(number) = number.parse::<u32>() else {
                    continue;
                };
                let is_last_note = ending == "json" && Some(number) == newest;
                let is_unfinished = ending.ends_with(UNFINISHED);
                if is_unfinished || (!is_whole(number) && !is_last_note) {
                    remove_file(&folder.join(name))?;
                }
            }
        }
        Ok(())
    }

    /// Adds the page `name` to `list`, and what is wrong with its notes.
    fn list_page(&self, name: String, list: &mut PageList) -> io::Result<()> {
        // Read once, so that a version kept meanwhile is not taken for one that was removed.
        let numbers = self.numbers(&name)?;
        let Some(newest) = numbers.last().copied() else {
            return Ok(());
        };
        let versions = self.whole_versions(&name, &numbers)?;
        let kept = u32::try_from(versions.len()).unwrap_or(newest);
        let last_note = match versions.last() {
            Some(_) => None,
            // The note of a version that made room says what the page was.
            None => self.note(&name, newest)?,
        };
        let mut shown = Vec::new();
        let mut said = None;
        for version in versions {
            match version.note {
                Ok((note, shown_at)) => {
                    shown.push(KeptVersion {
                        number: version.number,
                        shown_at,
                        bytes: version.bytes,
                    });
                    said = Some((note, shown_at));
                }
                Err(problem) => list.damaged.push(problem),
            }
        }
        match last_note {
            Some(Ok(note)) => said = Some(note),
            Some(Err(problem)) => list.damaged.push(problem),
            None => {}
        }
        list.pages.extend(said.map(|(note, shown_at)| KeptPage {
            name,
            source: note.source,
            title: note.title,
            kind: note.kind,
            shown_at,
            versions: shown,
            removed: newest.saturating_sub(kept),
        }));
        Ok(())
    }

    /// The names of the pages.
    fn page_names(&self) -> io::Result<Vec<String>> {
        let kept = self.kept();
        let names = names_in(&kept)?;
        // A file browser puts files of its own there.
        let is_page = |name: &String| is_page_name(name) && kept.join(name).is_dir();
        Ok(names.into_iter().filter(is_page).collect())
    }

    /// Those of the versions of `page` with these `numbers` that are all there, in order.
    fn whole_versions(&self, page: &str, numbers: &[u32]) -> io::Result<Vec<WholeVersion>> {
        let mut versions = Vec::new();
        for number in numbers.iter().copied() {
            if let Some(bytes) = self.size(page, number)?
                && let Some(note) = self.note(page, number)?
            {
                versions.push(WholeVersion {
                    number,
                    bytes,
                    note,
                });
            }
        }
        Ok(versions)
    }

    /// The numbers of the versions of `page` that have a note, in order.
    fn numbers(&self, page: &str) -> io::Result<Vec<u32>> {
        let mut numbers: Vec<u32> = names_in(&self.kept().join(page))?
            .iter()
            .filter_map(|name| name.strip_suffix(".json")?.parse().ok())
            .collect();
        numbers.sort_unstable();
        Ok(numbers)
    }

    /// The note of a version with the time in it, or what is wrong with it, or none when it isn't
    /// there.
    fn note(
        &self,
        page: &str,
        version: u32,
    ) -> io::Result<Option<Result<(VersionNote, Timestamp), String>>> {
        let path = self.file(page, version, "json");
        let bytes = found(fs::read(&path)).map_err(|error| about(&path, &error))?;
        let read = |bytes: Vec<u8>| {
            let note: VersionNote =
                serde_json::from_slice(&bytes).map_err(|error| about(&path, &error).to_string())?;
            let shown_at = note.shown_at.parse();
            let shown_at = shown_at.map_err(|error| about(&path, &error).to_string())?;
            Ok((note, shown_at))
        };
        Ok(bytes.map(read))
    }

    /// How many bytes a version takes, or none when one of its files is missing.
    fn size(&self, page: &str, version: u32) -> io::Result<Option<u64>> {
        let mut bytes = 0;
        for ending in ["html", "md"] {
            let path = self.file(page, version, ending);
            match found(fs::metadata(&path)).map_err(|error| about(&path, &error))? {
                Some(file) => bytes += file.len(),
                None => return Ok(None),
            }
        }
        Ok(Some(bytes))
    }
}

/// The name of the page from the file at `source`: the file's own name, for a person who reads the
/// folder, and a hash of its whole path, so that two files with one name are two pages.
fn page_name(source: &Path) -> String {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let stem: String = stem
        .chars()
        .take(LONGEST_NAME)
        .map(|letter| if is_plain(letter) { letter } else { '-' })
        .collect();
    let hash = sha256_hex(source.as_os_str().as_encoded_bytes());
    format!("{stem}-{}", &hash[..12])
}

/// Whether `name` can be the name of a page. One from elsewhere could lead out of the store.
fn is_page_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(is_plain)
}

fn is_plain(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || letter == '-' || letter == '_'
}

/// The names of what is in `folder`, or none when it isn't there.
fn names_in(folder: &Path) -> io::Result<Vec<String>> {
    let Some(entries) = found(fs::read_dir(folder)).map_err(|error| about(folder, &error))? else {
        return Ok(Vec::new());
    };
    let name = |entry: io::Result<fs::DirEntry>| entry.map(|entry| entry.file_name());
    let names: Vec<_> = entries.map(name).collect::<io::Result<_>>()?;
    // Halter writes no other names.
    Ok(names
        .into_iter()
        .filter_map(|name| name.into_string().ok())
        .collect())
}

fn remove_file(path: &Path) -> io::Result<()> {
    found(fs::remove_file(path))
        .map(|_| ())
        .map_err(|error| about(path, &error))
}

/// `answer`, with none for a file that isn't there.
fn found<T>(answer: io::Result<T>) -> io::Result<Option<T>> {
    match answer {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// `problem` with the path that it is about.
fn about(path: &Path, problem: &dyn fmt::Display) -> io::Error {
    io::Error::other(format!("{}: {problem}", path.display()))
}
