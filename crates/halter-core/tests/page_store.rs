//! Tests of the store that keeps the versions of pages.
//!
//! No test in this file starts a process. A process that another test starts holds a copy of every
//! open file for a moment, and a copy of the lock's file keeps the store locked.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::clock::{Clock, ManualClock};
use halter_core::file_lock::FileLock;
use halter_core::page_store::{
    KeptAs, KeptPage, NewVersion, NotKept, PageLimits, PageList, PageStore,
};
use halter_core::shown_page::PageKind;

/// A made-up project's folder for pages, removed when the test ends.
struct Project {
    folder: PathBuf,
    clock: ManualClock,
}

impl Project {
    fn new() -> Project {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "page-store-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let start = "2027-01-10T09:00:00Z".parse().expect("the time is valid");
        Project {
            folder: folder.join("pages/shop"),
            clock: ManualClock::new(start),
        }
    }

    fn store(&self) -> PageStore {
        PageStore::new(&self.folder, PageLimits::DEFAULT)
    }

    fn with_limits(&self, versions: usize, bytes: u64) -> PageStore {
        PageStore::new(&self.folder, PageLimits { versions, bytes })
    }

    /// Keeps a version a minute after the one before.
    async fn keep(&self, store: &PageStore, page: NewVersion) -> KeptAs {
        self.clock.advance(Duration::from_mins(1));
        let kept = store.keep(page, &self.clock).await;
        kept.expect("the version is kept")
    }

    fn kept(&self, page: &str) -> PathBuf {
        self.folder.join("kept").join(page)
    }

    /// The names of the files that a page has, in order.
    fn files(&self, page: &str) -> Vec<String> {
        let entries = fs::read_dir(self.kept(page)).expect("the page has a folder");
        let mut names: Vec<String> = entries
            .map(|entry| entry.expect("it can be read").file_name())
            .map(|name| name.into_string().expect("the name is text"))
            .collect();
        names.sort();
        names
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // A folder left in the build's temporary folder is harmless.
        let _ = self.folder.ancestors().nth(2).map(fs::remove_dir_all);
    }
}

fn page(source: &str, words: &str) -> NewVersion {
    NewVersion {
        source: PathBuf::from(source),
        title: format!("About {words}"),
        kind: PageKind::Document,
        text: format!("# About {words}\n"),
        content: format!("<h1>About {words}</h1>"),
    }
}

/// Each page with the numbers of its versions and how many were removed.
fn listed(store: &PageStore) -> Vec<(String, Vec<u32>, u32)> {
    let pages = store.pages().expect("the pages can be read").pages;
    let numbers = |page: &KeptPage| page.versions.iter().map(|version| version.number).collect();
    pages
        .iter()
        .map(|page| (page.title.clone(), numbers(page), page.removed))
        .collect()
}

#[tokio::test]
async fn versions_of_one_file_are_one_page() {
    let project = Project::new();
    let store = project.store();
    assert_eq!(store.pages().unwrap(), PageList::default());
    let first = project
        .keep(&store, page("/work/a/my report.md", "tea"))
        .await;
    let other = project
        .keep(&store, page("/work/b/my report.md", "salt"))
        .await;
    let second = project
        .keep(&store, page("/work/a/my report.md", "coffee"))
        .await;

    assert!(first.page.starts_with("my-report-"), "{}", first.page);
    assert_eq!((&first.page, first.version), (&second.page, 1));
    assert_eq!(second.version, 2);
    assert_ne!(other.page, first.page);
    let content = |kept: &KeptAs| store.content(&kept.page, kept.version).unwrap();
    assert_eq!(content(&first).as_deref(), Some("<h1>About tea</h1>"));
    assert_eq!(content(&second).as_deref(), Some("<h1>About coffee</h1>"));
    let markdown = fs::read_to_string(project.kept(&first.page).join("1.md")).unwrap();
    assert_eq!(markdown, "# About tea\n");

    let pages = store.pages().unwrap().pages;
    assert_eq!(pages.len(), 2);
    // The one shown last comes first, under what its newest version says.
    let KeptPage {
        name,
        source,
        title,
        kind,
        shown_at,
        versions,
        removed,
    } = &pages[0];
    assert_eq!(*kind, PageKind::Document);
    assert_eq!((name, *removed), (&first.page, 0));
    assert_eq!(source, "/work/a/my report.md");
    assert_eq!(title, "About coffee");
    assert_eq!(*shown_at, project.clock.now());
    let bytes = ("# About tea\n".len() + "<h1>About tea</h1>".len()) as u64;
    assert_eq!((versions[0].number, versions[0].bytes), (1, bytes));
    assert_eq!(versions[0].shown_at.to_string(), "2027-01-10T09:01:00Z");
    assert_eq!(versions[1].number, 2);
    assert_eq!(pages[1].name, other.page);
}

#[tokio::test]
async fn only_the_user_can_read_what_is_kept() {
    let project = Project::new();
    let kept = project
        .keep(&project.store(), page("/work/a.md", "tea"))
        .await;
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let folder = project.kept(&kept.page);
    assert_eq!(mode(&project.folder), 0o700);
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(&folder.join("1.html")), 0o600);
}

#[tokio::test]
async fn the_oldest_versions_of_a_page_go_first_and_the_list_says_so() {
    let project = Project::new();
    let store = project.with_limits(3, 1_000_000);
    for words in ["one", "two", "three"] {
        project.keep(&store, page("/work/a.md", words)).await;
    }
    assert_eq!(
        listed(&store),
        [("About three".to_owned(), vec![1, 2, 3], 0)]
    );
    let other = project.keep(&store, page("/work/b.md", "tea")).await;
    let kept = project.keep(&store, page("/work/a.md", "four")).await;
    assert_eq!(kept.version, 4);
    assert_eq!(
        listed(&store),
        [
            ("About four".to_owned(), vec![2, 3, 4], 1),
            ("About tea".to_owned(), vec![1], 0)
        ]
    );
    assert_eq!(store.content(&kept.page, 1).unwrap(), None);
    assert!(store.content(&kept.page, 2).unwrap().is_some());
    assert!(store.content(&other.page, 1).unwrap().is_some());
    let left = project.files(&kept.page);
    assert!(!left.iter().any(|name| name.starts_with("1.")), "{left:?}");
}

#[tokio::test]
async fn the_pages_of_a_project_share_its_room() {
    let project = Project::new();
    let sized = |source: &str, bytes: usize| NewVersion {
        content: "x".repeat(bytes),
        kind: PageKind::Document,
        text: String::new(),
        ..page(source, source)
    };
    let store = project.with_limits(20, 100);
    let a = project.keep(&store, sized("/a.md", 30)).await;
    project.keep(&store, sized("/b.md", 30)).await;
    project.keep(&store, sized("/a.md", 40)).await;
    // They fill it to the last byte.
    assert_eq!(
        listed(&store),
        [
            ("About /a.md".to_owned(), vec![1, 2], 0),
            ("About /b.md".to_owned(), vec![1], 0)
        ]
    );
    project.keep(&store, sized("/c.md", 31)).await;
    let gone = ("About /b.md".to_owned(), Vec::new(), 1);
    assert_eq!(
        listed(&store),
        [
            ("About /c.md".to_owned(), vec![1], 0),
            ("About /a.md".to_owned(), vec![2], 1),
            gone.clone()
        ]
    );
    // One that takes more than all the room is there alone.
    project.keep(&store, sized("/c.md", 500)).await;
    assert_eq!(
        listed(&store),
        [
            ("About /c.md".to_owned(), vec![2], 1),
            ("About /a.md".to_owned(), Vec::new(), 2),
            gone
        ]
    );
    // A page that lost every version leads nowhere, and goes on with its numbers.
    assert_eq!(store.newest(&a.page).unwrap(), None);
    let address = "http://127.0.0.1:1/open/made-up";
    let to_reach = store.file_to_reach(&a.page, address, &project.clock);
    assert_eq!(to_reach.await.unwrap(), None);
    let again = project.keep(&store, sized("/a.md", 1)).await;
    assert_eq!((again.page, again.version), (a.page, 3));
}

#[tokio::test]
async fn the_versions_shown_longest_ago_make_room_and_one_with_a_damaged_note_before_them() {
    let project = Project::new();
    let sized = |source: &str| NewVersion {
        content: "x".repeat(10),
        kind: PageKind::Document,
        text: String::new(),
        ..page(source, source)
    };
    let store = project.with_limits(20, 50);
    let a = project.keep(&store, sized("/a.md")).await;
    project.keep(&store, sized("/a.md")).await;
    let b = project.keep(&store, sized("/b.md")).await;
    // The clock was wrong by then, and is set back.
    let back = ManualClock::new("2027-01-01T09:00:00Z".parse().unwrap());
    store.keep(sized("/b.md"), &back).await.unwrap();
    project.keep(&store, sized("/a.md")).await;
    let versions = || {
        let mut pages = listed(&store);
        pages.sort();
        let numbers: Vec<_> = pages.into_iter().map(|(_, numbers, _)| numbers).collect();
        numbers
    };
    assert_eq!(versions(), [vec![1, 2, 3], vec![1, 2]]);
    // `b` 1 was shown before `b` 2 whatever the clock said, and after `a` 2.
    for left in [
        [vec![2, 3], vec![1, 2], vec![1]],
        [vec![3], vec![1, 2], vec![1, 2]],
        [vec![3], vec![2], vec![1, 2, 3]],
    ] {
        project.keep(&store, sized("/c.md")).await;
        assert_eq!(versions(), left);
    }
    fs::write(project.kept(&a.page).join("3.json"), "{").unwrap();
    project.keep(&store, sized("/c.md")).await;
    assert_eq!(versions(), [vec![2], vec![1, 2, 3, 4]]);
    // Its note is all that is left of the page, so the list says what is wrong.
    assert_eq!(store.pages().unwrap().damaged.len(), 1);
    assert!(store.content(&b.page, 2).unwrap().is_some());
}

#[test]
fn a_project_keeps_20_versions_of_a_page_and_200_megabytes() {
    let PageLimits { versions, bytes } = PageLimits::DEFAULT;
    assert_eq!((versions, bytes), (20, 209_715_200));
}

#[tokio::test]
async fn what_a_killed_halter_left_is_no_version() {
    let project = Project::new();
    let store = project.store();
    let kept = project.keep(&store, page("/work/a.md", "tea")).await;
    let folder = project.kept(&kept.page);
    // As it is after a kill just before the last file, and part way through one.
    fs::write(folder.join("2.md"), "half").unwrap();
    fs::write(folder.join("2.html"), "half").unwrap();
    fs::write(folder.join("2.json.part"), "{").unwrap();
    fs::write(folder.join("7.html.part"), "h").unwrap();
    let never = project.folder.join("kept/never-finished-0123456789ab");
    fs::create_dir(&never).unwrap();
    fs::write(never.join("1.html"), "half").unwrap();
    assert_eq!(listed(&store), [("About tea".to_owned(), vec![1], 0)]);
    assert_eq!(store.content(&kept.page, 2).unwrap(), None);

    let next = project.keep(&store, page("/work/a.md", "coffee")).await;
    assert_eq!(next.version, 2);
    let content = store.content(&next.page, 2).unwrap();
    assert_eq!(content.as_deref(), Some("<h1>About coffee</h1>"));
    assert_eq!(
        project.files(&kept.page),
        ["1.html", "1.json", "1.md", "2.html", "2.json", "2.md"]
    );
    assert_eq!(project.files("never-finished-0123456789ab"), [""; 0]);
}

#[tokio::test]
async fn what_is_left_of_a_removed_version_goes_with_the_next_one() {
    let project = Project::new();
    let store = project.store();
    let kept = project.keep(&store, page("/work/a.md", "one")).await;
    for words in ["two", "three"] {
        project.keep(&store, page("/work/a.md", words)).await;
    }
    // As a kill part way through the removal leaves them.
    let folder = project.kept(&kept.page);
    fs::remove_file(folder.join("1.html")).unwrap();
    fs::remove_file(folder.join("3.html")).unwrap();
    project.keep(&store, page("/work/b.md", "tea")).await;
    // The note of the newest version holds the page's number.
    assert_eq!(
        project.files(&kept.page),
        ["2.html", "2.json", "2.md", "3.json"]
    );
    let next = project.keep(&store, page("/work/a.md", "four")).await;
    assert_eq!(next.version, 4);
    project.keep(&store, page("/work/b.md", "tea")).await;
    assert_eq!(
        project.files(&kept.page),
        ["2.html", "2.json", "2.md", "4.html", "4.json", "4.md"]
    );
}

#[tokio::test]
async fn a_strange_file_among_the_pages_is_left_alone() {
    let project = Project::new();
    let store = project.store();
    let kept = project.keep(&store, page("/work/a.md", "tea")).await;
    let strange = [
        project.folder.join("kept/.DS_Store"),
        project.folder.join("kept/notes"),
        project.kept(&kept.page).join(".DS_Store"),
        project.kept(&kept.page).join("my.notes.html"),
    ];
    for path in &strange {
        fs::write(path, "x").unwrap();
    }
    project.keep(&store, page("/work/a.md", "coffee")).await;
    assert_eq!(listed(&store), [("About coffee".to_owned(), vec![1, 2], 0)]);
    assert!(strange.iter().all(|path| path.exists()));
}

#[tokio::test]
async fn a_failed_write_leaves_nothing_behind() {
    let project = Project::new();
    let kept = project
        .keep(&project.store(), page("/work/a.md", "tea"))
        .await;
    // A folder in the place of the note, so that the last of the three files can't be written. It
    // comes once Halter has looked for what was left by another write.
    let in_the_way = project.kept(&kept.page).join("2.json");
    let folder = in_the_way.join("x");
    let filling = project.store().told_of_free_space(move |_| {
        fs::create_dir_all(&folder).expect("the folder can be made");
        None
    });
    let failed = filling.keep(page("/work/a.md", "coffee"), &project.clock);
    let failed = failed.await;
    assert!(matches!(failed, Err(NotKept::Failed(_))), "{failed:?}");
    fs::remove_dir_all(in_the_way).unwrap();
    assert_eq!(project.files(&kept.page), ["1.html", "1.json", "1.md"]);
}

#[tokio::test]
async fn a_full_disk_leaves_the_older_version() {
    let project = Project::new();
    project
        .keep(&project.store(), page("/work/a.md", "tea"))
        .await;
    let size = page("/work/a.md", "tea").text.len() + page("/work/a.md", "tea").content.len();
    let least = 1_000_000_000 + size as u64;
    let with = |free: Option<u64>| project.store().told_of_free_space(move |_| free);
    let full = with(Some(least - 1));
    let failed = full.keep(page("/work/a.md", "tea"), &project.clock).await;
    assert!(matches!(failed, Err(NotKept::DiskFull)), "{failed:?}");
    assert_eq!(listed(&full), [("About tea".to_owned(), vec![1], 0)]);
    project
        .keep(&with(Some(least)), page("/work/a.md", "tea"))
        .await;
    // A disk with no room at all, where the older versions stay too.
    let none = project.with_limits(1, 1).told_of_free_space(|_| Some(0));
    let failed = none.keep(page("/work/a.md", "tea"), &project.clock).await;
    assert!(matches!(failed, Err(NotKept::DiskFull)), "{failed:?}");
    assert_eq!(listed(&none), [("About tea".to_owned(), vec![1, 2], 0)]);
    // When the system doesn't say, a full disk shows in the write.
    let kept = project.keep(&with(None), page("/work/a.md", "tea")).await;
    assert_eq!(kept.version, 3);
}

#[tokio::test]
async fn two_halters_take_turns() {
    let project = Project::new();
    let store = project.store();
    project.keep(&store, page("/work/a.md", "tea")).await;
    let lock = FileLock::try_take(&project.folder.join("lock"))
        .unwrap()
        .unwrap();
    let keeping = store.keep(page("/work/a.md", "coffee"), &project.clock);
    let waiting = async {
        for _ in 0..500 {
            project
                .clock
                .advance_through_sleep(Duration::from_millis(20))
                .await;
        }
    };
    let (kept, ()) = tokio::join!(keeping, waiting);
    assert!(matches!(kept, Err(NotKept::Busy)), "{kept:?}");

    let keeping = store.keep(page("/work/a.md", "coffee"), &project.clock);
    let letting_go = async {
        project
            .clock
            .advance_through_sleep(Duration::from_millis(20))
            .await;
        drop(lock);
    };
    let (kept, ()) = tokio::join!(keeping, letting_go);
    assert_eq!(kept.unwrap().version, 2);
}

#[tokio::test]
async fn a_name_from_elsewhere_leads_to_no_other_file() {
    let project = Project::new();
    let store = project.store();
    let kept = project.keep(&store, page("/work/a.md", "tea")).await;
    let around = format!("../kept/{}", kept.page);
    for name in [around.as_str(), "", ".", "no-such-page"] {
        assert_eq!(store.content(name, 1).unwrap(), None, "{name}");
        assert_eq!(store.text(name, 1).unwrap(), None, "{name}");
    }
    let odd = project
        .keep(&store, page("/work/..é/ü.$(x) y.tar.md", "salt"))
        .await;
    assert!(odd.page.starts_with("----x--y-tar-"), "{}", odd.page);
    assert_eq!(store.title(&odd.page, 1).unwrap(), "About salt");
    assert_eq!(store.title(&around, 1).unwrap(), around);
    assert!(store.content(&odd.page, 1).unwrap().is_some());
}

#[tokio::test]
async fn a_long_title_and_a_long_name_are_cut() {
    let project = Project::new();
    let store = project.store();
    let long = NewVersion {
        title: "ü".repeat(5000),
        ..page(&format!("/work/{}.md", "n".repeat(240)), "tea")
    };
    let kept = project.keep(&store, long).await;
    assert_eq!(kept.page.len(), 40 + 1 + 12);
    assert_eq!(store.pages().unwrap().pages[0].title, "ü".repeat(200));
}

#[tokio::test]
async fn a_damaged_note_is_named_and_stops_nothing_else() {
    let project = Project::new();
    let store = project.with_limits(2, 1_000_000);
    let kept = project.keep(&store, page("/work/a.md", "tea")).await;
    project.keep(&store, page("/work/a.md", "coffee")).await;
    let note = project.kept(&kept.page).join("1.json");
    for damaged in [
        "{",
        "{\"source\":\"a\",\"title\":\"b\",\"shown_at\":\"today\"}",
    ] {
        fs::write(&note, damaged).unwrap();
        assert_eq!(listed(&store), [("About coffee".to_owned(), vec![2], 0)]);
        let named = store.pages().unwrap().damaged;
        assert_eq!(named.len(), 1);
        let path = note.display().to_string();
        assert!(named[0].starts_with(&path), "{named:?}");
    }
    project.keep(&store, page("/work/a.md", "salt")).await;
    assert_eq!(listed(&store), [("About salt".to_owned(), vec![2, 3], 1)]);
    assert_eq!(store.pages().unwrap().damaged, [""; 0]);
}

#[tokio::test]
async fn a_version_becomes_one_private_file_that_a_browser_can_open() {
    let project = Project::new();
    let store = project.with_limits(1, 1_000_000);
    let name = project
        .keep(&store, page("/work/report.md", "one"))
        .await
        .page;
    let first = store
        .file_to_open(&name, 1, &project.clock)
        .await
        .unwrap()
        .unwrap();
    let whole = fs::read_to_string(&first).unwrap();
    assert!(whole.starts_with("<!doctype html>"), "{whole}");
    assert!(whole.contains("one"), "{whole}");
    let mode = fs::metadata(&first).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    // A version's file goes with it, and another version has another file.
    project.keep(&store, page("/work/report.md", "two")).await;
    assert!(!first.exists());
    assert_eq!(
        store.file_to_open(&name, 1, &project.clock).await.unwrap(),
        None
    );
    let second = store.file_to_open(&name, 2, &project.clock).await;
    let second = second.unwrap().unwrap();
    assert_ne!(second, first);
    assert!(fs::read_to_string(&second).unwrap().contains("two"));
    assert_eq!(
        store
            .file_to_open("../kept", 1, &project.clock)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn the_files_for_the_browser_go_with_the_last_version_of_their_page() {
    let project = Project::new();
    let store = project.with_limits(5, 59);
    let old = project.keep(&store, page("/work/old.md", "old")).await.page;
    let opened = store
        .file_to_open(&old, 1, &project.clock)
        .await
        .unwrap()
        .unwrap();
    let address = "http://127.0.0.1:1/open/a";
    let leads = store.file_to_reach(&old, address, &project.clock).await;
    let leads = leads.unwrap().unwrap();
    assert!(opened.exists() && leads.exists() && opened != leads);
    project.keep(&store, page("/work/new.md", "new")).await;
    assert_eq!(store.content(&old, 1).unwrap(), None);
    assert!(!opened.exists() && !leads.exists());
}

#[tokio::test]
async fn a_version_that_can_not_be_read_is_not_called_gone() {
    let project = Project::new();
    let store = project.store();
    let name = project
        .keep(&store, page("/work/report.md", "one"))
        .await
        .page;
    let content = project.kept(&name).join("1.html");
    fs::remove_file(&content).unwrap();
    fs::create_dir(&content).unwrap();
    let error = store.content(&name, 1).unwrap_err().to_string();
    assert!(error.contains("1.html"), "{error}");
}

#[tokio::test]
async fn only_one_halter_at_a_time_writes_the_file_for_the_browser() {
    let project = Project::new();
    let store = project.store();
    let name = project.keep(&store, page("/work/a.md", "tea")).await.page;
    let lock = FileLock::try_take(&project.folder.join("lock"))
        .unwrap()
        .unwrap();
    let opening = store.file_to_open(&name, 1, &project.clock);
    let letting_go = async {
        let pause = Duration::from_millis(20);
        project.clock.advance_through_sleep(pause).await;
        assert!(!project.folder.join("open").exists());
        drop(lock);
    };
    let (opened, ()) = tokio::join!(opening, letting_go);
    assert!(opened.unwrap().unwrap().exists());
}

#[tokio::test]
async fn the_file_that_leads_to_a_page_goes_only_with_the_address_in_it() {
    let project = Project::new();
    let store = project.store();
    let kept = project.keep(&store, page("/work/report.md", "one")).await;
    assert_eq!(store.newest(&kept.page).unwrap(), Some(1));
    let clock = &project.clock;
    let address = |code: &str| format!("http://127.0.0.1:1/open/{code}");
    let file = store.file_to_reach(&kept.page, &address("b"), clock).await;
    let file = file.unwrap().unwrap();
    for (name, code) in [(kept.page.as_str(), "a"), ("../kept", "b")] {
        store
            .remove_file_to_reach(name, &address(code), clock)
            .await
            .unwrap();
        assert!(file.exists(), "{name} {code}");
    }
    for _ in 0..2 {
        store
            .remove_file_to_reach(&kept.page, &address("b"), clock)
            .await
            .unwrap();
        assert!(!file.exists());
    }
}

#[tokio::test]
async fn a_version_is_read_as_its_markdown_or_as_a_file_that_works_alone() {
    let project = Project::new();
    let store = project.store();
    let kept = project.keep(&store, page("/work/report.md", "tea")).await;
    let markdown = store.text(&kept.page, 1).unwrap();
    assert_eq!(markdown.as_deref(), Some("# About tea\n"));
    let html = store.whole_file(&kept.page, 1).unwrap().unwrap();
    assert!(html.starts_with("<!doctype html>"), "{html}");
    assert!(html.contains("<title>About tea</title>"), "{html}");
    assert!(html.contains("<h1>About tea</h1>"), "{html}");
    for (name, version) in [(kept.page.as_str(), 2), ("gone", 1), ("../files", 1)] {
        assert_eq!(store.text(name, version).unwrap(), None, "{name}");
        assert_eq!(store.whole_file(name, version).unwrap(), None, "{name}");
    }
}

#[tokio::test]
async fn an_app_stays_an_app_and_its_file_keeps_it_in_a_locked_frame() {
    let project = Project::new();
    let store = project.store();
    let app = NewVersion {
        kind: PageKind::App,
        ..page("/work/budget.html", "tea")
    };
    let kept = project.keep(&store, app).await;
    assert_eq!(store.kind(&kept.page, 1).unwrap(), PageKind::App);
    assert_eq!(store.pages().unwrap().pages[0].kind, PageKind::App);
    let html = store.whole_file(&kept.page, 1).unwrap().unwrap();
    assert!(html.contains("<iframe sandbox=\"allow-scripts\""), "{html}");
    assert!(html.contains(" srcdoc=\"<h1>About tea</h1>\""), "{html}");

    // What is kept from before there were apps is a document.
    let note = project.kept(&kept.page).join("1.json");
    let written = fs::read_to_string(&note).unwrap();
    let without = written.replace(",\"kind\":\"app\"", "");
    assert_ne!(without, written);
    fs::write(&note, without).unwrap();
    assert_eq!(store.kind(&kept.page, 1).unwrap(), PageKind::Document);

    for (page, version, is_there) in [(kept.page.as_str(), 1, true), (&kept.page, 2, false)] {
        assert_eq!(store.has(page, version).unwrap(), is_there);
    }
    assert!(!store.has("../kept", 1).unwrap());

    // Nothing is taken for a document whose note can't be read.
    fs::write(&note, "{").unwrap();
    assert!(store.kind(&kept.page, 1).is_err());
    assert!(store.whole_file(&kept.page, 1).is_err());
    assert!(store.kind(&kept.page, 2).is_err());
    assert!(store.kind("../kept", 1).is_err());
}

#[tokio::test]
async fn a_deleted_page_is_gone_with_its_versions_and_its_numbers_go_on() {
    let project = Project::new();
    let store = project.store();
    store
        .delete("report-1a2b3c4d5e6f", &project.clock)
        .await
        .unwrap();
    let other = project.keep(&store, page("/work/other.md", "salt")).await;
    let mut kept = project.keep(&store, page("/work/report.md", "tea")).await;
    kept = project
        .keep(&store, page("/work/report.md", &kept.page))
        .await;
    let to_open = store.file_to_open(&kept.page, 2, &project.clock).await;
    let to_open = to_open.unwrap().unwrap();
    let address = "http://127.0.0.1:1/open/a";
    let leads = store.file_to_reach(&kept.page, address, &project.clock);
    let leads = leads.await.unwrap().unwrap();

    store.delete(&kept.page, &project.clock).await.unwrap();
    assert!(!project.kept(&kept.page).exists());
    assert!(!to_open.exists() && !leads.exists());
    let left: Vec<String> = store
        .pages()
        .unwrap()
        .pages
        .into_iter()
        .map(|page| page.name)
        .collect();
    assert_eq!(left, [other.page]);

    // A name from elsewhere leads nowhere.
    fs::create_dir_all(project.folder.join("files")).unwrap();
    store.delete("../files", &project.clock).await.unwrap();
    assert!(project.folder.join("files").exists());

    let again = project.keep(&store, page("/work/report.md", "tea")).await;
    // A tab that still has version 2 open sees that this is another one.
    assert_eq!(
        (again.page.as_str(), again.version),
        (kept.page.as_str(), 3)
    );
    // So it is after one more, and after a deletion that was cut off before the last file.
    let next = project.keep(&store, page("/work/report.md", "milk")).await;
    assert_eq!(next.version, 4);
    fs::write(project.folder.join("deleted").join(&kept.page), "4").unwrap();
    let next = project.keep(&store, page("/work/report.md", "salt")).await;
    assert_eq!(next.version, 5);
}

#[tokio::test]
async fn a_deletion_leaves_what_is_not_halters_and_tells_of_a_folder_that_stays() {
    let project = Project::new();
    let store = project.store();
    let kept = project.keep(&store, page("/work/a.md", "tea")).await;
    let strange = project.kept(&kept.page).join("notes.txt");
    fs::write(&strange, "mine").unwrap();
    store.delete(&kept.page, &project.clock).await.unwrap();
    assert_eq!(fs::read_to_string(&strange).unwrap(), "mine");
    assert_eq!(listed(&store), []);

    // A link has no versions of its own, and it is not taken for an empty folder.
    let elsewhere = project.folder.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let link = project.kept("link-1a2b3c4d5e6f");
    symlink(&elsewhere, &link).unwrap();
    let told = store.delete("link-1a2b3c4d5e6f", &project.clock).await;
    assert!(told.is_err());
    assert!(elsewhere.exists());
}

#[tokio::test]
async fn what_is_put_aside_gets_a_private_file_of_its_own_each_time() {
    let project = Project::new();
    let store = project.store();
    let source = Path::new("/work/report.html");
    let first = store
        .put_aside("report-1a2b3c4d5e6f", source, "mine")
        .unwrap();
    let second = store
        .put_aside("report-1a2b3c4d5e6f", source, "mine too")
        .unwrap();
    let elsewhere = store
        .put_aside("../../out", Path::new("/work/a.b c"), "and this")
        .unwrap();
    // No disk takes a name this long.
    let long = "n".repeat(300);
    let told = store.put_aside(&long, source, "nowhere").unwrap_err();
    assert!(told.to_string().contains("-1.html"), "{told}");
    for (place, text, ending) in [
        (&first, "mine", "html"),
        (&second, "mine too", "html"),
        (&elsewhere, "and this", "txt"),
    ] {
        assert_eq!(place.extension().unwrap(), ending);
        assert_eq!(fs::read_to_string(place).unwrap(), text);
        let mode = fs::metadata(place).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            place.parent(),
            Some(project.folder.join("unsaved").as_path())
        );
    }
}
