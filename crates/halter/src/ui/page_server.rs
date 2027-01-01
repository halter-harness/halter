//! Serves the pages of one session's project to the user's browser, on this machine alone.
//!
//! Every program on the machine can connect to the port. So a page needs the cookie of a browser that
//! Halter let in with an address that works once, and a change needs a second secret besides.

mod answer;
mod connection_timer;
mod guests;

use std::convert::Infallible;
use std::io;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::page_comments::PageComments;
use halter_core::page_store::{NotKept, PageStore};
use halter_core::shown_page::{PageKind, ShownPage};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};

use crate::ui::page_server::answer::Pages;
use crate::ui::page_server::connection_timer::ConnectionTimer;
use crate::ui::page_server::guests::{Guests, NewSecret};

/// How many connections are open at once. A browser keeps at most six to one server.
const MOST_CONNECTIONS: usize = 64;

/// How long a connection stays open on which nobody asks for anything.
const LONGEST_SILENCE: Duration = Duration::from_secs(30);

/// How long the server waits before it takes connections again after taking one failed, such as when
/// Halter has run out of open files.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// What the user sent from a page, and where the page hears what became of it.
#[derive(Debug)]
pub(crate) struct SentComments {
    /// The comments.
    pub(crate) comments: PageComments,
    /// Takes word that they are on their way to the model, or why not. It is closed once the page
    /// was told that nobody answered, and then they have to stay out of the session.
    pub(crate) taken: oneshot::Sender<Result<(), String>>,
}

/// Where a browser that Halter lets in goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Destination {
    /// The page.
    page: String,
    /// The path that answers with it.
    path: String,
}

impl Destination {
    /// The document `page`, which is always at its newest version.
    pub(crate) fn document(page: &str) -> Destination {
        Destination {
            page: page.to_owned(),
            path: format!("/page/{page}"),
        }
    }

    /// The page that `shown` names. An app is at the one version in it, since each runs only on the
    /// user's own word.
    pub(crate) fn of(shown: &ShownPage) -> Destination {
        let ShownPage {
            page,
            version,
            kind,
            ..
        } = shown;
        match kind {
            PageKind::Document => Destination::document(page),
            PageKind::App => Destination {
                page: page.clone(),
                path: format!("/page/{page}/{version}"),
            },
        }
    }

    /// The page.
    pub(crate) fn page(&self) -> &str {
        &self.page
    }
}

/// A running server. Dropping it closes the port and every connection.
#[derive(Debug)]
pub(crate) struct PageServer<C> {
    pages: Arc<Pages<C>>,
    task: JoinHandle<()>,
}

impl<C: Clock + Clone + 'static> PageServer<C> {
    /// Starts to serve the pages of `store` on a free port, inside the runtime that this is called in.
    /// `new_secret` makes text that nobody can guess. What the user writes on a page goes to `session`.
    pub(crate) async fn start(
        store: PageStore,
        clock: C,
        new_secret: NewSecret,
        session: mpsc::Sender<SentComments>,
    ) -> io::Result<PageServer<C>> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let guests = Guests::new(new_secret);
        let pages = Arc::new(Pages::new(store, clock.clone(), port, guests, session));
        let task = tokio::spawn(serve(listener, Arc::clone(&pages), clock));
        Ok(PageServer { pages, task })
    }

    /// Writes a file that brings one browser where `to` is, once, within a minute, and returns where it is,
    /// or none when the store has no such page. The file is gone once a browser came that way.
    pub(crate) async fn file_to_reach(&self, to: &Destination) -> Result<Option<PathBuf>, NotKept> {
        self.pages.file_to_reach(to).await
    }

    /// An address that brings one browser where `to` is, once, within a minute, and the port it is at.
    pub(crate) fn address_of(&self, to: &Destination) -> (String, u16) {
        (self.pages.address_of(to), self.pages.port())
    }

    /// Waits until every browser has come to `page` that was sent there. Dropping the future changes
    /// nothing.
    pub(crate) async fn they_came(&self, page: &str) {
        self.pages.they_came(page).await;
    }

    /// Notes that the browser sent to `page` may not come, as when it didn't start. The page then doesn't
    /// count as open, and a browser that comes late gets it all the same.
    pub(crate) fn expect_nobody(&self, page: &str) {
        self.pages.expect_nobody(page);
    }

    /// Whether `page` is open in a tab of the browser, or on its way into one.
    pub(crate) fn has_open(&self, page: &str) -> bool {
        self.pages.has_open(page)
    }
}

impl<C> Drop for PageServer<C> {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Answers what comes to `listener` until the task is stopped, which stops every connection too.
async fn serve<C: Clock + Clone + 'static>(listener: TcpListener, pages: Arc<Pages<C>>, clock: C) {
    let room = Arc::new(Semaphore::new(MOST_CONNECTIONS));
    let mut connections = JoinSet::new();
    let mut builder = http1::Builder::new();
    // So nobody keeps a place among the connections by saying nothing.
    builder
        .timer(ConnectionTimer::new(clock.clone()))
        .header_read_timeout(LONGEST_SILENCE);
    loop {
        tokio::select! {
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
            accepted = listener.accept() => match accepted {
                Ok((client, _)) => {
                    let Ok(place) = Arc::clone(&room).try_acquire_owned() else {
                        continue;
                    };
                    let (pages, builder) = (Arc::clone(&pages), builder.clone());
                    connections.spawn(async move {
                        let answer = service_fn(|request| {
                            let pages = Arc::clone(&pages);
                            async move { Ok::<_, Infallible>(pages.answer(request).await) }
                        });
                        let connection = builder.serve_connection(TokioIo::new(client), answer);
                        // A browser that goes away in the middle is no failure of Halter's.
                        let _ = connection.await;
                        drop(place);
                    });
                }
                Err(_) => clock.sleep(ACCEPT_PAUSE).await,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use halter_core::clock::ManualClock;
    use halter_core::page_comments::{LONGEST_COMMENT, MOST_COMMENTS, PageComment};
    use halter_core::page_store::{NewVersion, PageLimits};
    use halter_core::shown_page::PageOpening;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use uuid::Uuid;

    use super::*;

    const TAB: &str = "0123456789abcdef0123456789abcdef";
    const OTHER_TAB: &str = "fedcba9876543210fedcba9876543210";

    /// A server with one page, and the ways of a browser.
    struct Site {
        folder: PathBuf,
        clock: ManualClock,
        store: PageStore,
        page: String,
        server: PageServer<ManualClock>,
        port: u16,
        /// What the session is sent.
        session: mpsc::Receiver<SentComments>,
    }

    /// What a browser got.
    struct Got {
        status: u16,
        head: String,
        body: String,
    }

    impl Site {
        async fn new(name: &str) -> Site {
            let of_this_test = format!("halter-server-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(of_this_test);
            let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().expect("a valid time"));
            let store = PageStore::new(&folder.join("shop"), PageLimits::DEFAULT);
            let page = keep(&store, &clock, "<p>one</p>").await;
            let new_secret = || Uuid::new_v4().simple().to_string();
            let (to_the_session, session) = mpsc::channel(1);
            let server =
                PageServer::start(store.clone(), clock.clone(), new_secret, to_the_session);
            let server = server.await.expect("a port is free");
            let port = server.pages.port();
            Site {
                folder,
                clock,
                store,
                page,
                server,
                port,
                session,
            }
        }

        /// The path that the file for a browser leads to.
        async fn way_in(&self) -> (PathBuf, String) {
            let file = self
                .server
                .file_to_reach(&Destination::document(&self.page))
                .await;
            let file = file.expect("it can be written").expect("there is a page");
            let html = fs::read_to_string(&file).expect("it is there");
            let start = format!("0;url=http://127.0.0.1:{}", self.port);
            let (_, address) = html.split_once(&start).expect("it leads to the server");
            let (path, _) = address.split_once('"').expect("the address ends");
            (file, path.to_owned())
        }

        async fn send(&self, first_line: &str, headers: &[(&str, &str)], body: &str) -> Got {
            let headers: Vec<String> = headers
                .iter()
                .map(|(name, value)| format!("{name}: {value}\r\n"))
                .collect();
            let request = format!(
                "{first_line} HTTP/1.1\r\nConnection: close\r\n{}Content-Length: {}\r\n\r\n{body}",
                headers.concat(),
                body.len(),
            );
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port))
                .await
                .expect("the server listens");
            stream
                .write_all(request.as_bytes())
                .await
                .expect("it reads");
            let mut got = String::new();
            stream.read_to_string(&mut got).await.expect("it answers");
            let (head, body) = got.split_once("\r\n\r\n").expect("the head ends");
            let status = head.split(' ').nth(1).expect("there is a status");
            Got {
                status: status.parse().expect("it is a number"),
                head: head.to_lowercase(),
                body: body.to_owned(),
            }
        }

        /// Lets a browser in, and gives its cookie and its tab's secret.
        async fn let_in(&self) -> (String, String) {
            let (_, path) = self.way_in().await;
            let host = format!("127.0.0.1:{}", self.port);
            let headers = [("Host", host.as_str()), ("Sec-Fetch-Dest", "document")];
            let got = self.send(&format!("GET {path}"), &headers, "").await;
            assert_eq!(got.status, 200, "{}", got.body);
            let after = |text: &str, start: &str, end: char| {
                let (_, rest) = text.split_once(start).expect("it is there");
                rest.split(end).next().expect("it has text").to_owned()
            };
            let cookie = after(&got.head, "set-cookie: ", ';');
            (cookie, after(&got.body, "data-secret=\"", '"'))
        }
    }

    /// A browser that was let in.
    struct Guest<'a> {
        site: &'a Site,
        cookie: String,
        secret: String,
    }

    impl Site {
        async fn guest(&self) -> Guest<'_> {
            let (cookie, secret) = self.let_in().await;
            Guest {
                site: self,
                cookie,
                secret,
            }
        }
    }

    impl Guest<'_> {
        async fn asks(&self, said: u32, state: &str) -> String {
            self.asks_as(TAB, said, state).await
        }

        async fn asks_as(&self, tab: &str, said: u32, state: &str) -> String {
            let host = format!("127.0.0.1:{}", self.site.port);
            let headers = [
                ("Host", host.as_str()),
                ("Cookie", &self.cookie),
                ("Sec-Fetch-Dest", "empty"),
                ("Sec-Fetch-Site", "same-origin"),
            ];
            let page = &self.site.page;
            let asks = format!("GET /page/{page}/newest/{tab}/{said}/{state}");
            self.site.send(&asks, &headers, "").await.body
        }

        async fn tells(&self, said: u32, state: &str) {
            self.tells_as(TAB, said, state).await;
        }

        async fn tells_as(&self, tab: &str, said: u32, state: &str) {
            let host = format!("127.0.0.1:{}", self.site.port);
            let origin = format!("http://{host}");
            let headers = [
                ("Host", host.as_str()),
                ("Cookie", &self.cookie),
                ("Sec-Fetch-Dest", "empty"),
                ("X-Halter", &self.secret),
                ("Origin", &origin),
                ("Content-Type", "application/json"),
            ];
            let news = format!(r#"{{"tab":"{tab}","said":{said},"state":"{state}"}}"#);
            let path = format!("POST /page/{}/tab", self.site.page);
            let got = self.site.send(&path, &headers, &news).await;
            assert_eq!(got.status, 204, "{}", got.body);
        }
    }

    impl Drop for Site {
        fn drop(&mut self) {
            // Nothing depends on a folder that stays behind.
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    async fn keep(store: &PageStore, clock: &ManualClock, content: &str) -> String {
        let version = NewVersion {
            source: PathBuf::from("/made-up/report.md"),
            title: "Report".to_owned(),
            kind: PageKind::Document,
            text: "words".to_owned(),
            content: content.to_owned(),
        };
        store.keep(version, clock).await.expect("it is kept").page
    }

    #[tokio::test]
    async fn an_address_lets_one_browser_in_and_its_cookie_reads_the_page() {
        let site = Site::new("once").await;
        let host = format!("127.0.0.1:{}", site.port);
        let (file, path) = site.way_in().await;
        let arrives = [("Host", host.as_str()), ("Sec-Fetch-Dest", "document")];
        // One that doesn't come as a page of its own gets nothing, and uses nothing up.
        for headers in [&arrives[..1], &[arrives[0], ("Sec-Fetch-Dest", "iframe")]] {
            let got = site.send(&format!("GET {path}"), headers, "").await;
            assert_eq!(got.status, 404, "{headers:?}");
        }
        let got = site.send(&format!("GET {path}"), &arrives, "").await;
        assert_eq!(got.status, 200);
        let rules = "; httponly; samesite=strict; path=/\r\n";
        assert!(got.head.contains(rules), "{}", got.head);
        assert!(
            got.body
                .contains(&format!("data-to=\"/page/{}\"", site.page))
        );
        assert!(!got.body.contains("<p>one</p>"));
        assert!(!Path::exists(&file), "the file is used up");
        let again = site.send(&format!("GET {path}"), &arrives, "").await;
        assert_eq!(again.status, 404);

        let (cookie, _) = site.let_in().await;
        // A browser keeps one cookie of a name for all ports, so two Halters need two names.
        assert!(cookie.starts_with(&format!("halter{}=", site.port)));
        let mut reads = arrives.to_vec();
        reads.push(("Cookie", &cookie));
        let page = format!("GET /page/{}", site.page);
        let got = site.send(&page, &reads, "").await;
        assert_eq!(got.status, 200);
        assert!(got.body.contains("<title>Report</title>"));
        assert!(got.body.contains("<p>one</p>"));
        for header in [
            "content-security-policy: default-src 'none'; script-src 'sha256-",
            "cache-control: no-store",
            "referrer-policy: no-referrer",
            "x-content-type-options: nosniff",
            "x-dns-prefetch-control: off",
        ] {
            assert!(got.head.contains(header), "{header} is not in {}", got.head);
        }
        // The same address has the newest version.
        keep(&site.store, &site.clock, "<p>two</p>").await;
        let got = site.send(&page, &reads, "").await;
        assert!(got.body.contains("<p>two</p>"));
        assert!(got.body.contains("data-version=\"2\""));

        let kept = site.folder.join(format!("shop/kept/{}/2.html", site.page));
        fs::remove_file(&kept).unwrap();
        fs::create_dir(&kept).unwrap();
        let got = site.send(&page, &reads, "").await;
        assert_eq!(got.status, 500);
        let why = "Halter can't read this page: ";
        assert!(got.body.starts_with(why), "{}", got.body);
    }

    /// Keeps a version of an app and gives its name as a page.
    async fn keep_app(site: &Site, content: &str) -> String {
        let version = NewVersion {
            source: PathBuf::from("/made-up/budget.html"),
            title: "Budget".to_owned(),
            kind: PageKind::App,
            text: "the file".to_owned(),
            content: content.to_owned(),
        };
        let kept = site.store.keep(version, &site.clock).await;
        kept.expect("it is kept").page
    }

    #[tokio::test]
    async fn an_app_runs_only_in_the_frame_of_the_version_that_the_user_opened() {
        let site = Site::new("app").await;
        let app = keep_app(&site, "<p>first</p>").await;
        keep_app(&site, "<p>second</p>").await;
        let shown = ShownPage {
            page: app.clone(),
            version: 1,
            title: "Budget".to_owned(),
            kind: PageKind::App,
            opening: PageOpening::OnKey,
        };
        let (address, _) = site.server.address_of(&Destination::of(&shown));
        let path = address.rsplit_once('/').unwrap().1;
        let host = format!("127.0.0.1:{}", site.port);
        let host = ("Host", host.as_str());
        let document = ("Sec-Fetch-Dest", "document");
        let path = format!("GET /open/{path}");
        let got = site.send(&path, &[host, document], "").await;
        let leads = format!("data-to=\"/page/{app}/1\"");
        assert!(got.body.contains(&leads), "{}", got.body);

        let (cookie, _) = site.let_in().await;
        let cookie = ("Cookie", cookie.as_str());
        let around = format!("GET /page/{app}/1");
        let own = ("Sec-Fetch-Site", "same-origin");
        // So asks a tab that the browser opens again.
        let again = ("Sec-Fetch-Site", "none");
        let got = site
            .send(&around, &[host, cookie, document, again], "")
            .await;
        assert_eq!(got.status, 200);
        let got = site.send(&around, &[host, cookie, document, own], "").await;
        assert_eq!(got.status, 200);
        let frame = format!("src=\"/app/{app}/1\"");
        assert!(got.body.contains(&frame), "{}", got.body);
        assert!(!got.body.contains("<p>"), "{}", got.body);
        assert!(got.head.contains("script-src 'sha256-"), "{}", got.head);

        let inside = format!("GET /app/{app}/1");
        let in_a_frame = ("Sec-Fetch-Dest", "iframe");
        let got = site
            .send(&inside, &[host, cookie, in_a_frame, own], "")
            .await;
        assert_eq!((got.status, got.body.as_str()), (200, "<p>first</p>"));
        for rule in ["; sandbox allow-scripts\r\n", "; frame-ancestors 'self';"] {
            assert!(got.head.contains(rule), "{rule} is not in {}", got.head);
        }

        let report = &site.page;
        for (path, headers) in [
            // Outside a frame it would be a page of its own.
            (inside.clone(), vec![host, cookie, document, own]),
            (inside.clone(), vec![host, in_a_frame, own]),
            // So asks an app that goes elsewhere by itself.
            (
                inside.clone(),
                vec![host, cookie, in_a_frame, ("Sec-Fetch-Site", "cross-site")],
            ),
            (inside, vec![host, cookie, in_a_frame]),
            (around.clone(), vec![host, cookie, in_a_frame, own]),
            (around.clone(), vec![host, document, own]),
            // So asks a page of another server on this machine.
            (
                around,
                vec![host, cookie, document, ("Sec-Fetch-Site", "same-site")],
            ),
            // Without a version nobody said which one may run.
            (format!("GET /page/{app}"), vec![host, cookie, document]),
            (
                format!("GET /page/{app}/3"),
                vec![host, cookie, document, own],
            ),
            (
                format!("GET /page/{app}/x"),
                vec![host, cookie, document, own],
            ),
            // A document is no app, whatever the address says.
            (
                format!("GET /page/{report}/1"),
                vec![host, cookie, document],
            ),
            (
                format!("GET /app/{report}/1"),
                vec![host, cookie, in_a_frame, own],
            ),
        ] {
            let got = site.send(&path, &headers, "").await;
            assert_eq!(got.status, 404, "{path} {headers:?}");
        }
    }

    #[tokio::test]
    async fn no_two_servers_and_no_cookie_and_tab_share_a_secret() {
        let mut secrets = std::collections::HashSet::new();
        for name in ["secret-one", "secret-two"] {
            let site = Site::new(name).await;
            let (cookie, of_the_tab) = site.let_in().await;
            let (_, of_the_cookie) = cookie.split_once('=').unwrap();
            for secret in [of_the_cookie, &of_the_tab] {
                assert_eq!(secret.len(), 32, "{secret}");
                secrets.insert(secret.to_owned());
            }
        }
        assert_eq!(secrets.len(), 4);
    }

    #[tokio::test]
    async fn an_address_ends_after_a_minute() {
        let site = Site::new("minute").await;
        let (_, path) = site.way_in().await;
        assert!(site.server.has_open(&site.page), "a browser is on its way");
        site.clock.advance(Duration::from_mins(1));
        assert!(!site.server.has_open(&site.page));
        let host = format!("127.0.0.1:{}", site.port);
        let headers = [("Host", host.as_str()), ("Sec-Fetch-Dest", "document")];
        assert_eq!(
            site.send(&format!("GET {path}"), &headers, "").await.status,
            404
        );
        assert!(!site.server.has_open(&site.page));
    }

    #[tokio::test]
    async fn a_reader_that_halter_did_not_let_in_gets_nothing() {
        let site = Site::new("readers").await;
        let (cookie, _) = site.let_in().await;
        let host = format!("127.0.0.1:{}", site.port);
        let page = format!("/page/{}", site.page);
        let newest = format!("{page}/newest/{TAB}/1/shown");
        let host = ("Host", host.as_str());
        let sent = ("Cookie", cookie.as_str());
        let other = format!("{cookie}0");
        let document = ("Sec-Fetch-Dest", "document");
        let (empty, own) = (
            ("Sec-Fetch-Dest", "empty"),
            ("Sec-Fetch-Site", "same-origin"),
        );
        assert_eq!(
            site.send(&format!("GET {newest}"), &[host, sent, empty, own], "")
                .await
                .body,
            "1"
        );
        for (path, headers) in [
            (&page, vec![host, document]),
            (&page, vec![host, ("Cookie", &other), document]),
            (&page, vec![sent, document]),
            (&page, vec![("Host", "evil.test"), sent, document]),
            (&page, vec![host, host, sent, document]),
            (&page, vec![host, sent]),
            (&page, vec![host, sent, ("Sec-Fetch-Dest", "iframe")]),
            (&newest, vec![host, empty, own]),
            (&newest, vec![host, sent, empty]),
            (
                &newest,
                vec![host, sent, empty, ("Sec-Fetch-Site", "same-site")],
            ),
            (&newest, vec![host, sent, document, own]),
            (&"/page/none".to_owned(), vec![host, sent, document]),
            (&"/page/..".to_owned(), vec![host, sent, document]),
            (&format!("{page}/newest"), vec![host, sent, empty, own]),
            (&newest.replace(TAB, "short"), vec![host, sent, empty, own]),
            (
                &newest.replace(TAB, &"z".repeat(32)),
                vec![host, sent, empty, own],
            ),
            (&newest.replace("/1/", "/-1/"), vec![host, sent, empty, own]),
            (
                &newest.replace("shown", "closed"),
                vec![host, sent, empty, own],
            ),
            (&"/".to_owned(), vec![host, sent, document]),
        ] {
            let got = site.send(&format!("GET {path}"), &headers, "").await;
            assert!((400..500).contains(&got.status), "{path} {headers:?}");
            assert!(!got.body.contains("one"), "{path} {headers:?}");
        }
    }

    #[tokio::test]
    async fn the_server_knows_which_pages_are_open() {
        let site = Site::new("open").await;
        let is_open = || site.server.has_open(&site.page);
        assert!(!is_open());
        site.way_in().await;
        assert!(is_open(), "a browser is on its way");
        site.server.expect_nobody(&site.page);
        assert!(!is_open());
        let guest = site.guest().await;
        assert!(is_open(), "a tab loads the page");
        site.clock.advance(Duration::from_secs(30));
        assert!(!is_open(), "it never got it");

        assert_eq!(guest.asks(1, "shown").await, "1");
        assert!(is_open());
        site.clock.advance(Duration::from_secs(5));
        assert!(!is_open(), "it has been silent for too long");

        // A tab behind another one asks once a minute.
        guest.asks(2, "hidden").await;
        site.clock.advance(Duration::from_secs(149));
        assert!(is_open());
        site.clock.advance(Duration::from_secs(1));
        assert!(!is_open(), "its browser is gone");

        guest.asks(3, "shown").await;
        guest.tells(4, "loading").await;
        site.clock.advance(Duration::from_secs(29));
        assert!(is_open(), "it loads the next version");
        guest.asks_as(OTHER_TAB, 1, "shown").await;
        assert!(is_open());
        guest.tells_as(OTHER_TAB, 2, "closed").await;
        assert!(!is_open(), "the tab that loaded is the one that closed");
    }

    #[tokio::test]
    async fn what_a_tab_said_before_counts_no_more_when_it_comes_late() {
        let site = Site::new("late").await;
        let guest = site.guest().await;
        let is_open = || site.server.has_open(&site.page);
        guest.asks(2, "hidden").await;
        guest.asks(1, "shown").await;
        site.clock.advance(Duration::from_secs(5));
        assert!(is_open(), "it is still hidden");
        guest.tells(4, "closed").await;
        guest.asks(3, "hidden").await;
        assert!(!is_open());
        // The user went back to it.
        guest.asks(5, "shown").await;
        assert!(is_open());
    }

    #[tokio::test]
    async fn a_tab_says_what_it_does_only_with_all_that_halter_gave_it() {
        let site = Site::new("tells").await;
        let guest = site.guest().await;
        let host = format!("127.0.0.1:{}", site.port);
        let origin = format!("http://{host}");
        let tells = [
            ("Host", host.as_str()),
            ("Cookie", &guest.cookie),
            ("Sec-Fetch-Dest", "empty"),
            ("X-Halter", &guest.secret),
            ("Origin", &origin),
            ("Content-Type", "application/json"),
        ];
        let path = format!("POST /page/{}/tab", site.page);
        let news = format!(r#"{{"tab":"{TAB}","said":1,"state":"hidden"}}"#);
        site.clock.advance(Duration::from_secs(30));
        for left_out in 0..tells.len() {
            let mut some = tells.to_vec();
            some.remove(left_out);
            let got = site.send(&path, &some, &news).await;
            assert!((400..500).contains(&got.status), "{:?}", tells[left_out]);
        }
        let too_long = format!("{news}{}", " ".repeat(2000));
        for body in ["", "{}", &too_long, &news.replace(TAB, "short")] {
            assert_eq!(site.send(&path, &tells, body).await.status, 404, "{body}");
        }
        assert!(!site.server.has_open(&site.page));
        assert_eq!(site.send(&path, &tells, &news).await.status, 204);
        assert!(site.server.has_open(&site.page));
    }

    #[tokio::test]
    async fn a_browser_takes_away_only_the_file_that_led_it_there() {
        let site = Site::new("files").await;
        let (file, first) = site.way_in().await;
        let (same, second) = site.way_in().await;
        assert_eq!(file, same);
        let host = format!("127.0.0.1:{}", site.port);
        let headers = [("Host", host.as_str()), ("Sec-Fetch-Dest", "document")];
        let got = site.send(&format!("GET {first}"), &headers, "").await;
        assert_eq!(got.status, 200);
        assert!(fs::read_to_string(&file).unwrap().contains(&second));
        let got = site.send(&format!("GET {second}"), &headers, "").await;
        assert_eq!(got.status, 200);
        assert!(!file.exists());
    }

    #[tokio::test]
    async fn a_connection_on_which_nobody_asks_ends() {
        let site = Site::new("silent").await;
        let mut silent = TcpStream::connect((Ipv4Addr::LOCALHOST, site.port))
            .await
            .unwrap();
        silent.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
        site.clock.advance_through_sleep(LONGEST_SILENCE).await;
        let mut got = Vec::new();
        // The end of the connection is an end or an error, by what was still unread.
        let _ = silent.read_to_end(&mut got).await;
        assert!(!String::from_utf8_lossy(&got).contains("200"));
    }

    /// The path and the headers with which a page sends comments.
    fn sends<'a>(
        site: &Site,
        host: &'a str,
        origin: &'a str,
        cookie: &'a str,
        secret: &'a str,
    ) -> (String, [(&'a str, &'a str); 6]) {
        let headers = [
            ("Host", host),
            ("Cookie", cookie),
            ("Sec-Fetch-Dest", "empty"),
            ("X-Halter", secret),
            ("Origin", origin),
            ("Content-Type", "application/json"),
        ];
        (format!("POST /page/{}/comments", site.page), headers)
    }

    const COMMENTS: &str = r#"{"version":1,"comments":[
        {"quote":"one\u001b[2J","words":"Why?"},{"quote":null,"words":"Shorter."}]}"#;

    #[tokio::test]
    async fn comments_go_to_the_session_and_the_page_hears_what_became_of_them() {
        let mut site = Site::new("comments").await;
        let (cookie, secret) = site.let_in().await;
        keep(&site.store, &site.clock, "<p>two</p>").await;
        let host = format!("127.0.0.1:{}", site.port);
        let origin = format!("http://{host}");
        let (path, headers) = sends(&site, &host, &origin, &cookie, &secret);
        let (_, no_session) = mpsc::channel(1);
        let mut session = std::mem::replace(&mut site.session, no_session);
        for (answer, status, said) in [
            (Ok(()), 204, ""),
            (Err("Not now.".to_owned()), 409, "Not now."),
        ] {
            let takes = async {
                let SentComments { comments, taken } = session.recv().await.unwrap();
                taken.send(answer).unwrap();
                comments
            };
            let (got, comments) = tokio::join!(site.send(&path, &headers, COMMENTS), takes);
            assert_eq!((got.status, got.body.as_str()), (status, said));
            // The version is the one that the user had before them.
            assert_eq!((comments.title.as_str(), comments.version), ("Report", 1));
            let on = |quote: Option<&str>, words: &str| PageComment {
                quote: quote.map(str::to_owned),
                words: words.to_owned(),
            };
            assert_eq!(
                comments.comments,
                [on(Some("one[2J"), "Why?"), on(None, "Shorter.")]
            );
        }
        drop(session);
        let got = site.send(&path, &headers, COMMENTS).await;
        assert_eq!(
            (got.status, got.body.as_str()),
            (409, "This session has ended.")
        );
    }

    #[tokio::test]
    async fn the_most_and_the_longest_comments_reach_the_session() {
        let mut site = Site::new("most").await;
        let (cookie, secret) = site.let_in().await;
        let host = format!("127.0.0.1:{}", site.port);
        let origin = format!("http://{host}");
        let (path, headers) = sends(&site, &host, &origin, &cookie, &secret);
        let (_, no_session) = mpsc::channel(1);
        let mut session = std::mem::replace(&mut site.session, no_session);
        let longest = "ä".repeat(LONGEST_COMMENT);
        let comment = serde_json::json!({"quote": longest, "words": longest});
        let sent = serde_json::json!({"version": 1, "comments": vec![comment; MOST_COMMENTS]});
        let takes = async {
            let SentComments { comments, taken } = session.recv().await.unwrap();
            taken.send(Ok(())).unwrap();
            comments.comments
        };
        let sent = sent.to_string();
        let (got, comments) = tokio::join!(site.send(&path, &headers, &sent), takes);
        assert_eq!(got.status, 204);
        assert_eq!(comments.len(), MOST_COMMENTS);
        assert!(comments.iter().all(|comment| comment.words == longest));
    }

    #[tokio::test]
    async fn a_page_is_told_when_nobody_takes_its_comments_and_then_they_stay_out() {
        let mut site = Site::new("busy").await;
        let (cookie, secret) = site.let_in().await;
        let host = format!("127.0.0.1:{}", site.port);
        let origin = format!("http://{host}");
        let (path, headers) = sends(&site, &host, &origin, &cookie, &secret);
        let (_, no_session) = mpsc::channel(1);
        let mut session = std::mem::replace(&mut site.session, no_session);
        let takes = async {
            let sent = session.recv().await.unwrap();
            site.clock.advance(Duration::from_secs(5));
            sent
        };
        let (got, sent) = tokio::join!(site.send(&path, &headers, COMMENTS), takes);
        assert_eq!(got.status, 409);
        assert!(got.body.contains("Try again."), "{}", got.body);
        assert!(sent.taken.is_closed());

        // The session took them in the last moment, so the user must not send them again.
        let takes = async {
            let sent = session.recv().await.unwrap();
            site.clock.advance(Duration::from_secs(5));
            sent.taken.send(Ok(())).unwrap();
        };
        let (got, ()) = tokio::join!(site.send(&path, &headers, COMMENTS), takes);
        assert_eq!(got.status, 204, "{}", got.body);
    }

    #[tokio::test]
    async fn comments_that_no_page_of_halters_sent_reach_no_session() {
        let mut site = Site::new("forged").await;
        let (cookie, secret) = site.let_in().await;
        let host = format!("127.0.0.1:{}", site.port);
        let origin = format!("http://{host}");
        let (path, headers) = sends(&site, &host, &origin, &cookie, &secret);
        // Each of the headers is needed.
        for left_out in 0..headers.len() {
            let mut some = headers.to_vec();
            some.remove(left_out);
            let got = site.send(&path, &some, COMMENTS).await;
            assert!((400..500).contains(&got.status), "{:?}", headers[left_out]);
        }
        // A server at another port gets the cookie, but neither the secret nor the origin.
        let other_port = [
            ("X-Halter", cookie.as_str()),
            ("Origin", "http://127.0.0.1:1"),
        ];
        for forged in other_port {
            let mut some = headers.to_vec();
            some.retain(|(name, _)| *name != forged.0);
            some.push(forged);
            assert_eq!(site.send(&path, &some, COMMENTS).await.status, 404);
        }
        let many = format!("{}{}", COMMENTS, " ".repeat(1024 * 1024));
        for body in [
            "",
            r#"{"version":1,"comments":[]}"#,
            &COMMENTS.replace("\"version\":1", "\"version\":0"),
            &COMMENTS.replace("\"version\":1", "\"version\":2"),
            &many,
        ] {
            let got = site.send(&path, &headers, body).await;
            assert_eq!(got.status, 404, "{}", body.len());
        }
        let nowhere = site.send("POST /page/none/comments", &headers, COMMENTS);
        assert_eq!(nowhere.await.status, 404);
        assert!(site.session.try_recv().is_err());
    }

    #[tokio::test]
    async fn the_port_is_closed_once_the_server_is_dropped() {
        let site = Site::new("closed").await;
        let mut waiting = TcpStream::connect((Ipv4Addr::LOCALHOST, site.port))
            .await
            .unwrap();
        waiting.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
        let (port, folder) = (site.port, site.folder.clone());
        drop(site);
        let mut left = Vec::new();
        // The end of the connection is an end or an error, by what was still unread.
        let _ = waiting.read_to_end(&mut left).await;
        assert_eq!(left, b"");
        assert!(!folder.exists());
        assert!(
            TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .is_err()
        );
    }
}
