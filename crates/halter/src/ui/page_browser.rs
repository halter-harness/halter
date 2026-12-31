//! Opens the user's pages in their browser.

use std::collections::HashSet;
use std::env::consts::OS;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use halter_core::clock::{Clock, SystemClock};
use halter_core::page_store::{NotKept, PageLimits, PageStore, project_of};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::shown_page::{OpeningPage, PageKind, PageOpener, PageOpening, ShownPage};
use tokio::sync::{OnceCell, mpsc};
use uuid::Uuid;

use crate::ui::desktop_opener::{DesktopOpener, open_with};
use crate::ui::page_server::{Destination, PageServer, SentComments};
use crate::ui::settings::OpenPages;

/// How long a call waits for word that the browser didn't start. Some systems give none until the
/// user closes it.
const WAIT_FOR_A_FAILURE: Duration = Duration::from_secs(3);

/// How long a browser may take to come for a page before the user is told that none did.
const WAIT_FOR_THE_BROWSER: Duration = Duration::from_secs(10);

/// What the user is told when no browser came. Halter hears nothing of why.
const NOBODY_CAME: &str = "No browser has come for the page yet. One that is installed as a snap can't \
                           read the file that leads it there. /pages saves a copy that it can.";

/// What became of a page that Halter told the browser to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Brought {
    Opened,
    /// Its command failed.
    NotStarted,
    /// Its command gave no failure, and yet no browser came.
    NobodyCame,
}

/// Opens the pages of one session's project.
#[derive(Debug)]
pub(crate) struct PageBrowser<C = SystemClock> {
    store: PageStore,
    opener: DesktopOpener,
    clock: C,
    /// Serves the pages from the first one on, or none when it couldn't start.
    server: OnceCell<Option<PageServer<C>>>,
    /// The pages that this session brought before the user by itself.
    brought: Mutex<HashSet<String>>,
    /// Whether a page waits for the user's key the first time too.
    waits: AtomicBool,
    /// Whether it waits whatever the user chose, see [`PageBrowser::waits_from_now_on`].
    always_waits: AtomicBool,
    /// Where the server puts the comments that the user sends, and where they are taken from.
    to_the_session: mpsc::Sender<SentComments>,
    comments: tokio::sync::Mutex<mpsc::Receiver<SentComments>>,
}

impl PageBrowser {
    /// The one for the session whose commands run in `sandbox`, or none when that has no folder for
    /// pages.
    pub(crate) fn of_the_session(sandbox: &SessionSandbox) -> Option<PageBrowser> {
        let project = project_of(sandbox.pages_folder()?);
        let store = PageStore::new(project, PageLimits::DEFAULT);
        let opener = DesktopOpener::for_this_machine(OS, |name| std::env::var(name).ok());
        Some(PageBrowser::new(store, opener, SystemClock))
    }
}

impl<C: Clock + Clone + 'static> PageBrowser<C> {
    fn new(store: PageStore, opener: DesktopOpener, clock: C) -> PageBrowser<C> {
        let (to_the_session, comments) = mpsc::channel(1);
        PageBrowser {
            store,
            opener,
            clock,
            server: OnceCell::new(),
            brought: Mutex::default(),
            waits: AtomicBool::new(false),
            always_waits: AtomicBool::new(false),
            to_the_session,
            comments: tokio::sync::Mutex::new(comments),
        }
    }

    /// Waits for the next comments that the user sends from a page. Dropping the future loses none.
    pub(crate) async fn next_comments(&self) -> SentComments {
        let next = self.comments.lock().await.recv().await;
        next.expect("this holds a sender itself")
    }

    /// Where it finds the pages.
    pub(crate) fn store(&self) -> PageStore {
        self.store.clone()
    }

    /// Whether a browser can be opened here.
    pub(crate) fn has_browser(&self) -> bool {
        self.opener.0.is_some()
    }

    /// Goes by whether the user wants pages to open by themselves from now on.
    pub(crate) fn opens_by_itself(&self, open: OpenPages) {
        self.waits.store(open == OpenPages::Off, Ordering::Relaxed);
    }

    /// Opens no page by itself any more, also in a later session that this opens the pages of. For one
    /// whose commands can run outside the sandbox: such a command can change which program the desktop
    /// opens a page with, and the model could then have Halter start it, with Halter's own folder open.
    pub(crate) fn waits_from_now_on(&self) {
        self.always_waits.store(true, Ordering::Relaxed);
    }

    /// An address that brings one browser to the page that `shown` names once, within a minute, and the
    /// port it is at. Only the user may see it. Fails with what they are told.
    pub(crate) async fn address_of(&self, shown: &ShownPage) -> Result<(String, u16), String> {
        let server = self.server().await;
        server
            .map(|server| server.address_of(&Destination::of(shown)))
            .ok_or_else(|| "Halter can't open a port for the page on this machine.".to_owned())
    }

    /// Opens `version` of `page` in the browser as a file of its own, which later versions don't change.
    /// Returns what the user is told when it does not open.
    pub(crate) async fn open_version(&self, page: &str, version: u32) -> Result<(), String> {
        let place = self.place_of_version(page, version).await?;
        match self.opener.0 {
            Some(command) if self.starts(command, &place).await => Ok(()),
            command => Err(not_opened(command, &place)),
        }
    }

    async fn place_of_version(&self, page: &str, version: u32) -> Result<PathBuf, String> {
        let place = self.whole_page(page, version).await;
        let place = place.map_err(|error| cannot_make(&error))?;
        place.ok_or_else(|| is_gone(version))
    }

    /// Opens the page that `shown` names in the browser, on the user's word: an app at that version, and
    /// a document at its newest one.
    /// Returns what they are told when it does not open.
    pub(crate) async fn open_shown(&self, shown: &ShownPage) -> Result<(), String> {
        let ShownPage {
            page,
            version,
            kind,
            ..
        } = shown;
        // A document always has a newest version to show.
        if *kind == PageKind::App && matches!(self.store.has(page, *version), Ok(false)) {
            return Err(is_gone(*version));
        }
        let Some(command) = self.opener.0 else {
            return Err(
                "Halter can't open a browser here. /pages has an address for yours.".to_owned(),
            );
        };
        let brought = self.bring(command, &Destination::of(shown), *version).await;
        match brought.map_err(|error| cannot_make(&error))? {
            Brought::Opened => return Ok(()),
            Brought::NobodyCame => return Err(NOBODY_CAME.to_owned()),
            Brought::NotStarted => {}
        }
        let place = self.place_of_version(page, *version).await?;
        Err(not_opened(Some(command), &place))
    }

    /// Opens the page where `to` is with `command`, at the server or else as a file with all of
    /// `version`.
    async fn bring(
        &self,
        command: &str,
        to: &Destination,
        version: u32,
    ) -> Result<Brought, NotKept> {
        let (page, server) = (to.page(), self.server().await);
        let place = match server {
            Some(server) => server.file_to_reach(to).await?,
            None => self.whole_page(page, version).await?,
        };
        let Some(place) = place else {
            return Ok(Brought::NotStarted);
        };
        let Some(server) = server else {
            let starts = self.starts(command, &place).await;
            return Ok(if starts {
                Brought::Opened
            } else {
                Brought::NotStarted
            });
        };
        let brought = self.comes_to(server, page, command, &place).await;
        if brought != Brought::Opened {
            server.expect_nobody(page);
        }
        Ok(brought)
    }

    /// Whether the browser that `command` opens `place` with comes to `server` for `page`.
    async fn comes_to(
        &self,
        server: &PageServer<C>,
        page: &str,
        command: &str,
        place: &Path,
    ) -> Brought {
        let mut came = pin!(server.they_came(page));
        tokio::select! {
            biased;
            () = &mut came => return Brought::Opened,
            starts = self.starts(command, place) => if !starts {
                return Brought::NotStarted;
            },
        }
        tokio::select! {
            biased;
            () = came => Brought::Opened,
            () = self.clock.sleep(WAIT_FOR_THE_BROWSER) => Brought::NobodyCame,
        }
    }

    /// The server of the pages, which the first call starts.
    async fn server(&self) -> Option<&PageServer<C>> {
        let start = || async {
            let new_secret = || Uuid::new_v4().simple().to_string();
            let (store, clock) = (self.store(), self.clock.clone());
            let server = PageServer::start(store, clock, new_secret, self.to_the_session.clone());
            let server = server.await;
            // Without one the browser gets the page as a file, which shows all of it.
            server.ok()
        };
        self.server.get_or_init(start).await.as_ref()
    }

    /// Whether this session brings `page` before the user for the first time, which it then has.
    fn is_first_time(&self, page: &str) -> bool {
        let mut brought = self.brought.lock().unwrap_or_else(PoisonError::into_inner);
        brought.insert(page.to_owned())
    }

    /// The file with all of `version` of `page` in it.
    async fn whole_page(&self, page: &str, version: u32) -> Result<Option<PathBuf>, NotKept> {
        self.store.file_to_open(page, version, &self.clock).await
    }

    /// Whether `command` opened `place`, or has said nothing to the contrary for a while.
    async fn starts(&self, command: &str, place: &Path) -> bool {
        tokio::select! {
            biased;
            opened = open_with(command, place) => opened,
            () = self.clock.sleep(WAIT_FOR_A_FAILURE) => true,
        }
    }
}

impl<C: Clock + Clone + Debug + 'static> PageOpener for PageBrowser<C> {
    /// Opens a page the first time that the session shows it. A tab that has the page open shows each
    /// later version by itself. Once the user has closed it, a new version waits for their key.
    fn open<'a>(&'a self, page: &'a str, version: u32) -> OpeningPage<'a> {
        Box::pin(async move {
            let Some(command) = self.opener.0 else {
                return PageOpening::NoBrowser;
            };
            let waits = [&self.waits, &self.always_waits];
            let waits = waits.iter().any(|waits| waits.load(Ordering::Relaxed));
            let is_first_time = !waits && self.is_first_time(page);
            let server = self.server().await;
            if server.is_some_and(|server| server.has_open(page)) {
                return PageOpening::Changed;
            }
            if !is_first_time {
                return PageOpening::OnKey;
            }
            let to = Destination::document(page);
            match self.bring(command, &to, version).await {
                Ok(Brought::Opened) => PageOpening::Opened,
                Ok(Brought::NotStarted | Brought::NobodyCame) | Err(_) => PageOpening::Failed,
            }
        })
    }

    fn offer(&self, page: &str) -> PageOpening {
        // Before the first page there is no server, and so no tab that has one open.
        let server = self.server.get().and_then(Option::as_ref);
        if self.opener.0.is_none() {
            PageOpening::NoBrowser
        } else if server.is_some_and(|server| server.has_open(page)) {
            PageOpening::OnClick
        } else {
            PageOpening::OnKey
        }
    }
}

fn is_gone(version: u32) -> String {
    format!("Halter no longer has version {version} of this page, since newer ones took its room.")
}

fn not_opened(command: Option<&str>, place: &Path) -> String {
    let why = command.map_or_else(
        || "Halter can't open a browser here.".to_owned(),
        |command| format!("{command} didn't open the page."),
    );
    format!("{why} The page is at {}", place.display())
}

fn cannot_make(error: &NotKept) -> String {
    format!("Halter can't make the file for the browser: {error}")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use halter_core::clock::ManualClock;
    use halter_core::page_store::NewVersion;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use super::*;

    /// A project with two versions of one page and a browser that is a script.
    struct Desk {
        folder: PathBuf,
        page: String,
        clock: ManualClock,
    }

    impl Desk {
        async fn new(name: &str) -> Desk {
            let of_this_test = format!("halter-pages-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(of_this_test);
            let start = "2027-01-10T09:00:00Z".parse().expect("the time is valid");
            let clock = ManualClock::new(start);
            let store = PageStore::new(&folder.join("shop"), PageLimits::DEFAULT);
            let mut page = String::new();
            for content in ["<p>one</p>", "<p>two</p>"] {
                let version = NewVersion {
                    source: PathBuf::from("/made-up/report.md"),
                    title: "Report".to_owned(),
                    kind: PageKind::Document,
                    text: "words".to_owned(),
                    content: content.to_owned(),
                };
                page = store.keep(version, &clock).await.expect("it is kept").page;
            }
            Desk {
                folder,
                page,
                clock,
            }
        }

        /// The browser whose command is a script with `body`, which gets the page's file.
        fn browser(&self, body: &str) -> PageBrowser<ManualClock> {
            let script = self.folder.join("browser");
            fs::write(&script, format!("#!/bin/sh\n{body}\n")).expect("it can be written");
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("it is there");
            let command = script.to_str().expect("the path is text").to_owned();
            self.browser_of(Some(command.leak()))
        }

        fn browser_of(&self, command: Option<&'static str>) -> PageBrowser<ManualClock> {
            let store = PageStore::new(&self.folder.join("shop"), PageLimits::DEFAULT);
            PageBrowser::new(store, DesktopOpener(command), self.clock.clone())
        }

        fn shown(&self, version: u32) -> ShownPage {
            ShownPage {
                page: self.page.clone(),
                version,
                title: "Report".to_owned(),
                kind: PageKind::Document,
                opening: PageOpening::OnKey,
            }
        }

        /// What the script wrote to `name`.
        fn wrote(&self, name: &str) -> String {
            fs::read_to_string(self.folder.join(name)).unwrap_or_default()
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            // Nothing depends on a folder that stays behind.
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    /// Goes where the file that the script noted in `seen` leads, as a browser does.
    async fn follow(desk: &Desk, seen: &Path) {
        let html = loop {
            let html = fs::read_to_string(seen).unwrap_or_default();
            if html.ends_with("</html>\n") {
                break html;
            }
            tokio::task::yield_now().await;
        };
        let (_, address) = html.split_once("0;url=http://").expect("it leads there");
        let (host, path) = address.split_once('/').expect("it has a path");
        let (path, _) = path.split_once('"').expect("it ends");
        let mut stream = TcpStream::connect(host).await.expect("the server listens");
        let asks =
            format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nSec-Fetch-Dest: document\r\n\r\n");
        stream.write_all(asks.as_bytes()).await.expect("it reads");
        let mut got = [0; 12];
        stream.read_exact(&mut got).await.expect("it answers");
        assert_eq!(&got, b"HTTP/1.1 200", "{}", desk.page);
        fs::remove_file(seen).expect("the script wrote it");
    }

    #[tokio::test]
    async fn a_page_opens_by_itself_once_and_then_on_the_users_word() {
        let desk = Desk::new("once").await;
        let seen = desk.folder.join("seen");
        let browser = desk.browser(&format!("cat \"$1\" > '{}'", seen.display()));

        let (opening, ()) = tokio::join!(browser.open(&desk.page, 1), follow(&desk, &seen));
        assert_eq!(opening, PageOpening::Opened);
        // The tab is loading the page, and shows the newest version by itself.
        assert_eq!(browser.open(&desk.page, 2).await, PageOpening::Changed);
        // The user closed it.
        desk.clock.advance(Duration::from_mins(1));
        assert_eq!(browser.open(&desk.page, 2).await, PageOpening::OnKey);
        assert!(!seen.exists());

        let shown = desk.shown(1);
        let (told, ()) = tokio::join!(browser.open_shown(&shown), follow(&desk, &seen));
        told.unwrap();
        assert_eq!(browser.open(&desk.page, 2).await, PageOpening::Changed);
        let mut gone = desk.shown(1);
        gone.page = "gone".to_owned();
        assert_eq!(
            browser.open_shown(&gone).await.unwrap_err(),
            "Halter no longer has version 1 of this page, since newer ones took its room."
        );
    }

    #[tokio::test]
    async fn a_browser_that_never_comes_for_the_page_has_not_opened_it() {
        let desk = Desk::new("nobody").await;
        let browser = desk.browser("exit 0");
        let nobody_comes = desk.clock.advance_through_sleep(WAIT_FOR_THE_BROWSER);
        let (opening, ()) = tokio::join!(browser.open(&desk.page, 1), nobody_comes);
        assert_eq!(opening, PageOpening::Failed);
        assert_eq!(browser.open(&desk.page, 2).await, PageOpening::OnKey);
        let nobody_comes = desk.clock.advance_through_sleep(WAIT_FOR_THE_BROWSER);
        let shown = desk.shown(2);
        let (told, ()) = tokio::join!(browser.open_shown(&shown), nobody_comes);
        assert_eq!(told.unwrap_err(), NOBODY_CAME);
    }

    #[tokio::test]
    async fn no_page_opens_by_itself_once_the_user_turned_that_off() {
        let desk = Desk::new("off").await;
        let seen = desk.folder.join("seen");
        let browser = desk.browser(&format!("cat \"$1\" > '{}'", seen.display()));
        browser.opens_by_itself(OpenPages::Off);
        assert_eq!(browser.open(&desk.page, 1).await, PageOpening::OnKey);
        assert!(!seen.exists());
        // It was not brought to the user yet, so it is once they turn it on again.
        browser.opens_by_itself(OpenPages::On);
        let (opening, ()) = tokio::join!(browser.open(&desk.page, 2), follow(&desk, &seen));
        assert_eq!(opening, PageOpening::Opened);
    }

    #[tokio::test]
    async fn an_app_waits_for_the_users_key_and_then_for_their_click() {
        let desk = Desk::new("app").await;
        let seen = desk.folder.join("seen");
        let browser = desk.browser(&format!("cat \"$1\" > '{}'", seen.display()));
        assert_eq!(browser.offer(&desk.page), PageOpening::OnKey);
        assert!(!seen.exists());
        assert!(browser.server.get().is_none(), "nothing serves it yet");

        let shown = ShownPage {
            kind: PageKind::App,
            ..desk.shown(1)
        };
        let (told, ()) = tokio::join!(browser.open_shown(&shown), follow(&desk, &seen));
        told.unwrap();
        assert_eq!(browser.offer(&desk.page), PageOpening::OnClick);
        assert!(!seen.exists());
        // The user closed it.
        desk.clock.advance(Duration::from_mins(1));
        assert_eq!(browser.offer(&desk.page), PageOpening::OnKey);
        // The newest one doesn't come in the place of a version that nobody can open any more.
        let gone = ShownPage {
            kind: PageKind::App,
            ..desk.shown(3)
        };
        assert_eq!(
            browser.open_shown(&gone).await.unwrap_err(),
            "Halter no longer has version 3 of this page, since newer ones took its room."
        );
        assert!(!seen.exists());
        assert_eq!(
            desk.browser_of(None).offer(&desk.page),
            PageOpening::NoBrowser
        );
    }

    #[tokio::test]
    async fn an_earlier_version_opens_as_a_file_that_stays_as_it_is() {
        let desk = Desk::new("earlier").await;
        let seen = desk.folder.join("seen");
        let browser = desk.browser(&format!("cat \"$1\" >> '{}'", seen.display()));
        browser.open_version(&desk.page, 2).await.unwrap();
        fs::remove_file(&seen).unwrap();
        browser.open_version(&desk.page, 1).await.unwrap();
        let second = desk
            .folder
            .join("shop/open")
            .join(format!("{}-version-2.html", desk.page));
        assert!(fs::read_to_string(second).unwrap().contains("<p>two</p>"));
        let html = desk.wrote("seen");
        assert!(html.contains("<p>one</p>"), "{html}");
        assert!(!html.contains("127.0.0.1"), "{html}");
        assert_eq!(
            browser.open_version(&desk.page, 3).await.unwrap_err(),
            "Halter no longer has version 3 of this page, since newer ones took its room."
        );
    }

    #[tokio::test]
    async fn an_address_for_another_machine_is_new_each_time() {
        let desk = Desk::new("address").await;
        let nowhere = desk.browser_of(None);
        let (first, port) = nowhere.address_of(&desk.shown(2)).await.unwrap();
        assert!(
            first.starts_with(&format!("http://127.0.0.1:{port}/open/")),
            "{first}"
        );
        let (second, same) = nowhere.address_of(&desk.shown(2)).await.unwrap();
        assert_eq!(same, port);
        assert_ne!(first, second);
    }

    #[tokio::test]
    async fn a_browser_gets_the_whole_page_where_there_is_no_server() {
        let desk = Desk::new("no-server").await;
        let seen = desk.folder.join("seen");
        let mut browser = desk.browser(&format!("cat \"$1\" >> '{}'", seen.display()));
        browser.server = OnceCell::new_with(Some(None));

        assert_eq!(browser.open(&desk.page, 1).await, PageOpening::Opened);
        assert!(desk.wrote("seen").contains("<p>one</p>"));
        assert_eq!(browser.open(&desk.page, 2).await, PageOpening::OnKey);
        assert!(!desk.wrote("seen").contains("<p>two</p>"));
        browser.open_shown(&desk.shown(2)).await.unwrap();
        assert!(desk.wrote("seen").contains("<p>two</p>"));
    }

    #[tokio::test]
    async fn a_browser_that_does_not_start_is_told_with_the_place_of_the_page() {
        let desk = Desk::new("fails").await;
        let name = format!("{}-version-1.html", desk.page);
        let place = desk.folder.join("shop/open").join(name);
        let browser = desk.browser("exit 3");
        assert_eq!(browser.open(&desk.page, 1).await, PageOpening::Failed);
        assert_eq!(browser.open(&desk.page, 2).await, PageOpening::OnKey);
        let told = browser.open_shown(&desk.shown(1)).await.unwrap_err();
        let end = format!(
            "/browser didn't open the page. The page is at {}",
            place.display()
        );
        assert!(told.ends_with(&end), "{told}");
        // It needs no Halter, so it can be opened in any way.
        assert!(fs::read_to_string(&place).unwrap().contains("<p>one</p>"));

        let nowhere = desk.browser_of(None);
        assert!(browser.has_browser() && !nowhere.has_browser());
        assert_eq!(nowhere.open(&desk.page, 1).await, PageOpening::NoBrowser);
        let told = nowhere.open_shown(&desk.shown(2)).await.unwrap_err();
        assert_eq!(
            told,
            "Halter can't open a browser here. /pages has an address for yours."
        );
        let told = nowhere.open_version(&desk.page, 2).await.unwrap_err();
        let place = place.with_file_name(format!("{}-version-2.html", desk.page));
        let end = format!("The page is at {}", place.display());
        assert!(told.ends_with(&end), "{told}");
        assert!(fs::read_to_string(&place).unwrap().contains("<p>two</p>"));

        let open = desk.folder.join("shop/open");
        fs::remove_dir_all(&open).unwrap();
        fs::write(&open, "a file where the folder has to be").unwrap();
        let told = browser.open_shown(&desk.shown(2)).await.unwrap_err();
        let start = "Halter can't make the file for the browser: ";
        assert!(
            told.starts_with(start) && told.len() > start.len(),
            "{told}"
        );
    }

    #[tokio::test]
    async fn a_command_that_goes_on_holds_nothing_up_once_the_browser_came() {
        let desk = Desk::new("stays").await;
        let (seen, started) = (desk.folder.join("seen"), desk.folder.join("started"));
        // It ends when the file goes, which also happens when a check here fails, and with this
        // program when something kills that.
        let browser = desk.browser(&format!(
            ": > '{0}'\ncat \"$1\" > '{1}'\nwhile [ -e '{0}' ] && kill -0 $PPID; do :; done",
            started.display(),
            seen.display()
        ));
        let (opening, ()) = tokio::join!(browser.open(&desk.page, 1), follow(&desk, &seen));
        assert_eq!(opening, PageOpening::Opened);

        // One that says nothing gets some more time to come.
        fs::remove_file(&started).unwrap();
        let time_passes = async {
            while !started.exists() {
                tokio::task::yield_now().await;
            }
            desk.clock.advance_through_sleep(WAIT_FOR_A_FAILURE).await;
            follow(&desk, &seen).await;
        };
        let shown = desk.shown(2);
        let (told, ()) = tokio::join!(browser.open_shown(&shown), time_passes);
        told.unwrap();
    }
}
