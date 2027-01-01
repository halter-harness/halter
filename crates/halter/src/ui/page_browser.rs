//! Opens the user's pages in their browser.

use std::collections::HashSet;
use std::env::consts::OS;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use halter_core::clock::{Clock, SystemClock};
use halter_core::page_store::{PageLimits, PageStore, project_of};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::shown_page::{OpeningPage, PageOpener, PageOpening, ShownPage};

use crate::ui::desktop_opener::{DesktopOpener, open_with};

/// How long a call waits for word that the browser didn't start. Some systems give none until the
/// user closes it.
const WAIT_FOR_A_FAILURE: Duration = Duration::from_secs(3);

/// Opens the pages of one session's project.
#[derive(Debug)]
pub(crate) struct PageBrowser<C = SystemClock> {
    store: PageStore,
    opener: DesktopOpener,
    clock: C,
    /// The pages that this session brought before the user by itself.
    brought: Mutex<HashSet<String>>,
}

impl PageBrowser {
    /// The one for the session whose commands run in `sandbox`, or none when that has no folder for
    /// pages.
    pub(crate) fn of_the_session(sandbox: &SessionSandbox) -> Option<PageBrowser> {
        let project = project_of(sandbox.pages_folder()?);
        Some(PageBrowser {
            store: PageStore::new(project, PageLimits::DEFAULT),
            opener: DesktopOpener::for_this_machine(OS, |name| std::env::var(name).ok()),
            clock: SystemClock,
            brought: Mutex::default(),
        })
    }
}

impl<C: Clock> PageBrowser<C> {
    /// Where it finds the pages.
    pub(crate) fn store(&self) -> PageStore {
        self.store.clone()
    }

    /// Opens `shown` in the browser, on the user's word. Returns what they are told when it does not
    /// open.
    pub(crate) async fn open_shown(&self, shown: &ShownPage) -> Result<(), String> {
        let ShownPage { page, version, .. } = shown;
        let Some(place) = self.file_of(page, *version).await? else {
            return Err(format!(
                "Halter no longer has version {version} of this page, since newer ones took its \
                 room."
            ));
        };
        let is_at = format!("The page is at {}", place.display());
        let Some(command) = self.opener.0 else {
            return Err(format!("Halter can't open a browser here. {is_at}"));
        };
        if self.starts(command, &place).await {
            Ok(())
        } else {
            Err(format!("{command} didn't open the page. {is_at}"))
        }
    }

    /// Whether this session brings `page` before the user for the first time, which it then has.
    fn is_first_time(&self, page: &str) -> bool {
        let mut brought = self.brought.lock().unwrap_or_else(PoisonError::into_inner);
        brought.insert(page.to_owned())
    }

    async fn file_of(&self, page: &str, version: u32) -> Result<Option<PathBuf>, String> {
        let made = self.store.file_to_open(page, version, &self.clock).await;
        made.map_err(|error| format!("Halter can't make the file for the browser: {error}"))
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

impl<C: Clock + Debug> PageOpener for PageBrowser<C> {
    /// Opens a page the first time that the session shows it. The user has it by then, so later
    /// versions wait for their key.
    fn open<'a>(&'a self, page: &'a str, version: u32) -> OpeningPage<'a> {
        Box::pin(async move {
            let Some(command) = self.opener.0 else {
                return PageOpening::NoBrowser;
            };
            if !self.is_first_time(page) {
                return PageOpening::OnKey;
            }
            match self.file_of(page, version).await {
                Ok(Some(place)) if self.starts(command, &place).await => PageOpening::Opened,
                Ok(_) | Err(_) => PageOpening::Failed,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use halter_core::clock::ManualClock;
    use halter_core::page_store::NewVersion;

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
                    markdown: "words".to_owned(),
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
            PageBrowser {
                store: PageStore::new(&self.folder.join("shop"), PageLimits::DEFAULT),
                opener: DesktopOpener(command),
                clock: self.clock.clone(),
                brought: Mutex::default(),
            }
        }

        fn shown(&self, version: u32) -> ShownPage {
            ShownPage {
                page: self.page.clone(),
                version,
                title: "Report".to_owned(),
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

    #[tokio::test]
    async fn a_page_opens_by_itself_once_and_then_on_the_users_word() {
        let desk = Desk::new("once").await;
        let seen = desk.folder.join("seen");
        let browser = desk.browser(&format!("cat \"$1\" >> '{}'", seen.display()));

        assert_eq!(browser.open(&desk.page, 1).await, PageOpening::Opened);
        assert!(desk.wrote("seen").contains("<p>one</p>"));
        assert_eq!(browser.open(&desk.page, 2).await, PageOpening::OnKey);
        assert!(!desk.wrote("seen").contains("<p>two</p>"));

        browser.open_shown(&desk.shown(2)).await.unwrap();
        assert!(desk.wrote("seen").contains("<p>two</p>"));
        let told = browser.open_shown(&desk.shown(9)).await.unwrap_err();
        assert_eq!(
            told,
            "Halter no longer has version 9 of this page, since newer ones took its room."
        );
    }

    #[tokio::test]
    async fn a_browser_that_does_not_start_is_told_with_the_place_of_the_page() {
        let desk = Desk::new("fails").await;
        let place = desk.folder.join(format!("shop/open/{}.html", desk.page));
        let browser = desk.browser("exit 3");
        assert_eq!(browser.open(&desk.page, 1).await, PageOpening::Failed);
        let told = browser.open_shown(&desk.shown(1)).await.unwrap_err();
        let end = format!(
            "/browser didn't open the page. The page is at {}",
            place.display()
        );
        assert!(told.ends_with(&end), "{told}");

        let nowhere = desk.browser_of(None);
        assert_eq!(nowhere.open(&desk.page, 1).await, PageOpening::NoBrowser);
        let told = nowhere.open_shown(&desk.shown(1)).await.unwrap_err();
        assert_eq!(
            told,
            format!(
                "Halter can't open a browser here. The page is at {}",
                place.display()
            )
        );
    }

    #[tokio::test]
    async fn a_browser_that_stays_open_holds_nothing_up() {
        let desk = Desk::new("stays").await;
        let started = desk.folder.join("started");
        // It ends when the file goes, which also happens when a check here fails, and with this
        // program when something kills that.
        let browser = desk.browser(&format!(
            ": > '{0}'\nwhile [ -e '{0}' ] && kill -0 $PPID; do :; done",
            started.display()
        ));
        let time_passes = async {
            while !started.exists() {
                tokio::task::yield_now().await;
            }
            desk.clock.advance(WAIT_FOR_A_FAILURE);
        };
        let (opening, ()) = tokio::join!(browser.open(&desk.page, 1), time_passes);
        assert_eq!(opening, PageOpening::Opened);
    }
}
