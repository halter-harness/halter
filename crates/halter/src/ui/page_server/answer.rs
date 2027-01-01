//! Answers one request for a page, or refuses it.

use std::io;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::page_comments::{PageComment, PageComments};
use halter_core::page_store::{NotKept, PageStore};
use halter_core::shown_page::PageKind;
use halter_pages::{ServedPage, app_in_its_frame, served_app, served_page, way_in};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Body, Bytes};
use hyper::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, HOST, HeaderMap, HeaderName,
    HeaderValue, ORIGIN, REFERRER_POLICY, SET_COOKIE, X_CONTENT_TYPE_OPTIONS,
    X_DNS_PREFETCH_CONTROL,
};
use hyper::{Method, Request, Response, StatusCode};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::ui::page_server::guests::{Guests, TabState};
use crate::ui::page_server::{Destination, SentComments};

/// The most bytes of what a tab says of itself.
const MOST_NEWS: usize = 1024;

/// The most bytes of what a page sends with its comments. The most and the longest ones take half.
const MOST_COMMENT_BYTES: usize = 1024 * 1024;

/// How long a page waits to hear that its comments are on their way. The screen takes nothing in while
/// an editor or a pager is open.
const WAIT_FOR_THE_SESSION: Duration = Duration::from_secs(5);

/// What a page is told that got no answer within that time.
const NOBODY_ANSWERED: &str = "Halter is busy, as when an editor is open in it. Try again.";

/// What a page is told whose session has ended.
const HAS_ENDED: &str = "This session has ended.";

/// What a person reads who comes without the cookie, as after the browser was closed.
const REFUSED: &str = "Halter opens this page itself. Press ctrl+s in Halter.\n";

/// The header with the second secret.
const TAB_SECRET: HeaderName = HeaderName::from_static("x-halter");

/// What the browser says a request is for.
const FETCH_DEST: HeaderName = HeaderName::from_static("sec-fetch-dest");
const FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");

/// The pages of one project with who may read them.
#[derive(Debug)]
pub(super) struct Pages<C> {
    store: PageStore,
    clock: C,
    port: u16,
    guests: Mutex<Guests>,
    /// Told when a browser comes with a one-time code.
    came: Notify,
    session: mpsc::Sender<SentComments>,
}

/// What a tab says of itself.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct TabNews {
    tab: String,
    said: u32,
    state: TabState,
}

/// The comments that a page sends.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Sent {
    version: u32,
    comments: Vec<SentComment>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SentComment {
    quote: Option<String>,
    words: String,
}

type Answer = Response<Full<Bytes>>;

impl<C: Clock> Pages<C> {
    pub(super) fn new(
        store: PageStore,
        clock: C,
        port: u16,
        guests: Guests,
        session: mpsc::Sender<SentComments>,
    ) -> Pages<C> {
        Pages {
            store,
            clock,
            port,
            guests: Mutex::new(guests),
            came: Notify::new(),
            session,
        }
    }

    pub(super) fn port(&self) -> u16 {
        self.port
    }

    pub(super) fn has_open(&self, page: &str) -> bool {
        self.guests().has_open(page, self.clock.awake())
    }

    pub(super) fn expect_nobody(&self, page: &str) {
        self.guests().expect_nobody(page);
    }

    /// Waits until every browser has come that is on its way to `page`.
    pub(super) async fn they_came(&self, page: &str) {
        loop {
            let mut came = pin!(self.came.notified());
            // From here on it hears of one that comes before it waits.
            came.as_mut().enable();
            if !self.guests().expects_one(page, self.clock.awake()) {
                return;
            }
            came.await;
        }
    }

    pub(super) fn address_of(&self, to: &Destination) -> String {
        let code = self.guests().invite(to, self.clock.awake());
        self.way_in(&code)
    }

    pub(super) async fn file_to_reach(&self, to: &Destination) -> Result<Option<PathBuf>, NotKept> {
        let (page, address) = (to.page(), self.address_of(to));
        let made = self.store.file_to_reach(page, &address, &self.clock).await;
        if !matches!(made, Ok(Some(_))) {
            self.guests().expect_nobody(page);
        }
        made
    }

    /// Answers `request`. Anything that is not a page's own request gets the same refusal, whatever is
    /// wrong with it.
    pub(super) async fn answer<B>(&self, request: Request<B>) -> Answer
    where
        B: Body<Error: std::error::Error + Send + Sync + 'static>,
    {
        let (head, body) = request.into_parts();
        let headers = &head.headers;
        if !says(headers, &HOST, &self.host()) {
            return refused();
        }
        let path: Vec<&str> = head.uri.path().split('/').skip(1).collect();
        let answered = match (&head.method, path.as_slice()) {
            (&Method::GET, ["open", code]) if says(headers, &FETCH_DEST, "document") => {
                self.let_in(code).await
            }
            (&Method::GET, ["page", page]) if self.may_read(headers, "document") => {
                self.document(page).await
            }
            // A page of another server on this machine gets the cookie along, and can send its tab
            // here. The user didn't ask for the app then.
            (&Method::GET, ["page", page, version])
                if self.may_read(headers, "document")
                    && ["same-origin", "none"]
                        .iter()
                        .any(|from| says(headers, &FETCH_SITE, from)) =>
            {
                self.app_page(page, version).await
            }
            // Only a page of Halter's own has such a frame, and the app in one that asks for another
            // comes from no site.
            (&Method::GET, ["app", page, version])
                if self.may_read(headers, "iframe")
                    && says(headers, &FETCH_SITE, "same-origin") =>
            {
                self.app(page, version).await
            }
            (&Method::GET, ["page", page, "newest", tab, said, state])
                if self.may_read(headers, "empty") && says(headers, &FETCH_SITE, "same-origin") =>
            {
                self.newest(page, tab, said, state).await
            }
            (&Method::POST, ["page", page, "tab"]) if self.may_write(headers) => {
                self.told(page, body).await
            }
            (&Method::POST, ["page", page, "comments"]) if self.may_write(headers) => {
                self.commented(page, body).await
            }
            _ => None,
        };
        answered.unwrap_or_else(refused)
    }

    /// Lets a browser in that comes with a one-time code, and sends it on to the page.
    async fn let_in(&self, code: &str) -> Option<Answer> {
        let (page, answer) = {
            let mut guests = self.guests();
            let Destination { page, path } = guests.let_in(code, self.clock.awake())?;
            let mut answer = html(way_in(guests.tab_secret(), &path));
            let cookie = format!(
                "{}={}; HttpOnly; SameSite=Strict; Path=/",
                self.cookie_name(),
                guests.cookie()
            );
            answer.headers_mut().insert(SET_COOKIE, value(&cookie));
            (page, answer)
        };
        self.came.notify_waiters();
        let address = self.way_in(code);
        // The code in the file is used up, so a file that stays behind opens nothing.
        let _ = self
            .store
            .remove_file_to_reach(&page, &address, &self.clock)
            .await;
        Some(answer)
    }

    /// The newest version of `page`, or none when the store has no such document.
    async fn document(&self, page: &str) -> Option<Answer> {
        let name = page.to_owned();
        let read = move |store: &PageStore| {
            let Some(version) = store.newest(&name)? else {
                return Ok(None);
            };
            if store.kind(&name, version)? != PageKind::Document {
                return Ok(None);
            }
            let title = store.title(&name, version)?;
            let content = store.content(&name, version)?;
            Ok(content.map(|content| served_page(&name, version, &title, &content)))
        };
        self.served(read).await
    }

    /// The page around `version` of `page`, or none when the store has no such app.
    async fn app_page(&self, page: &str, version: &str) -> Option<Answer> {
        let (name, version) = (page.to_owned(), version.parse().ok()?);
        let read = move |store: &PageStore| {
            let content = app_content(store, &name, version)?;
            let title = store.title(&name, version)?;
            Ok(content.map(|_| served_app(&name, version, &title)))
        };
        self.served(read).await
    }

    /// What runs in the frame of `version` of `page`, or none when the store has no such app.
    async fn app(&self, page: &str, version: &str) -> Option<Answer> {
        let (name, version) = (page.to_owned(), version.parse().ok()?);
        let read = move |store: &PageStore| {
            let content = app_content(store, &name, version)?;
            Ok(content.map(|content| app_in_its_frame(&content)))
        };
        self.served(read).await
    }

    /// The answer with what `read` finds in the store.
    async fn served(
        &self,
        read: impl FnOnce(&PageStore) -> io::Result<Option<ServedPage>> + Send + 'static,
    ) -> Option<Answer> {
        match self.read(read).await {
            Ok(page) => page.map(html),
            Err(error) => Some(failed(&error)),
        }
    }

    /// The number of the newest version of `page`, for `tab`, which says for the time `said` that it
    /// is in this `state`.
    async fn newest(&self, page: &str, tab: &str, said: &str, state: &str) -> Option<Answer> {
        let (said, state) = (said.parse().ok()?, TabState::named(state)?);
        if !is_tab(tab) {
            return None;
        }
        let name = page.to_owned();
        match self.read(move |store| store.newest(&name)).await {
            Ok(newest) => {
                let newest = newest?;
                self.told_by(page, tab, said, state);
                Some(answer(
                    StatusCode::OK,
                    "application/json",
                    newest.to_string(),
                ))
            }
            Err(error) => Some(failed(&error)),
        }
    }

    /// Takes in what a tab with `page` says of itself.
    async fn told<B>(&self, page: &str, body: B) -> Option<Answer>
    where
        B: Body<Error: std::error::Error + Send + Sync + 'static>,
    {
        let news: TabNews = read_json(body, MOST_NEWS).await?;
        if !is_tab(&news.tab) {
            return None;
        }
        let name = page.to_owned();
        self.read(move |store| store.newest(&name)).await.ok()??;
        self.told_by(page, &news.tab, news.said, news.state);
        Some(answer(StatusCode::NO_CONTENT, "text/plain", String::new()))
    }

    fn told_by(&self, page: &str, tab: &str, said: u32, state: TabState) {
        let now = self.clock.awake();
        self.guests().told(page, tab, said, state, now);
    }

    /// Sends the comments that a page has on to the session, and answers with whether it took them.
    async fn commented<B>(&self, page: &str, body: B) -> Option<Answer>
    where
        B: Body<Error: std::error::Error + Send + Sync + 'static>,
    {
        let sent: Sent = read_json(body, MOST_COMMENT_BYTES).await?;
        let (name, version) = (page.to_owned(), sent.version);
        let title = self.read(move |store| {
            let newest = store.newest(&name)?;
            let is_there = newest.is_some_and(|newest| (1..=newest).contains(&version));
            is_there.then(|| store.title(&name, version)).transpose()
        });
        let comments = sent.comments.into_iter();
        let comments = PageComments {
            title: title.await.ok()??,
            version,
            comments: comments
                .map(|SentComment { quote, words }| PageComment { quote, words })
                .collect(),
        };
        let taken = self.hand_over(comments.cleaned()?).await;
        let text = "text/plain; charset=utf-8";
        Some(match taken {
            Ok(()) => answer(StatusCode::NO_CONTENT, text, String::new()),
            Err(why) => answer(StatusCode::CONFLICT, text, why),
        })
    }

    /// Gives `comments` to the session, or says why it did not take them.
    async fn hand_over(&self, comments: PageComments) -> Result<(), String> {
        let (taken, mut answer) = oneshot::channel();
        let mut waited = pin!(self.clock.sleep(WAIT_FOR_THE_SESSION));
        tokio::select! {
            biased;
            sent = self.session.send(SentComments { comments, taken }) => {
                sent.map_err(|_| HAS_ENDED)?;
            }
            () = &mut waited => return Err(NOBODY_ANSWERED.to_owned()),
        }
        tokio::select! {
            biased;
            answered = &mut answer => return answered.map_err(|_| HAS_ENDED)?,
            () = &mut waited => {}
        }
        // From here on no answer can come, and one that came just now counts.
        answer.close();
        let just_now = answer.try_recv();
        just_now.unwrap_or_else(|_| Err(NOBODY_ANSWERED.to_owned()))
    }

    /// Whether a browser that Halter let in asks, for something of the kind `wanted`.
    fn may_read(&self, headers: &HeaderMap, wanted: &str) -> bool {
        let cookie = format!("{}={}", self.cookie_name(), self.guests().cookie());
        let cookies = headers.get_all(COOKIE).iter();
        let mut cookies = cookies
            .filter_map(|cookies| cookies.to_str().ok())
            .flat_map(|cookies| cookies.split(';'));
        cookies.any(|sent| sent.trim() == cookie) && says(headers, &FETCH_DEST, wanted)
    }

    /// Whether the script of a page asks, in a tab that Halter let in.
    fn may_write(&self, headers: &HeaderMap) -> bool {
        self.may_read(headers, "empty")
            && says(headers, &TAB_SECRET, self.guests().tab_secret())
            && says(headers, &ORIGIN, &self.origin())
            && says(headers, &CONTENT_TYPE, "application/json")
    }

    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// The address that `code` makes.
    fn way_in(&self, code: &str) -> String {
        format!("{}/open/{code}", self.origin())
    }

    fn origin(&self) -> String {
        format!("http://{}", self.host())
    }

    /// The cookie has the port in its name, since a browser keeps one jar for all ports.
    fn cookie_name(&self) -> String {
        format!("halter{}", self.port)
    }

    fn guests(&self) -> MutexGuard<'_, Guests> {
        self.guests.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `work` on the store where it holds up nothing else.
    async fn read<T: Send + 'static>(
        &self,
        work: impl FnOnce(&PageStore) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        let store = self.store.clone();
        let done = tokio::task::spawn_blocking(move || work(&store)).await;
        done.unwrap_or_else(|error| Err(io::Error::other(error)))
    }
}

/// The JSON in `body`, or none when it is something else or has more than `most` bytes.
async fn read_json<T: serde::de::DeserializeOwned, B>(body: B, most: usize) -> Option<T>
where
    B: Body<Error: std::error::Error + Send + Sync + 'static>,
{
    let body = Limited::new(body, most).collect().await.ok()?;
    serde_json::from_slice(&body.to_bytes()).ok()
}

/// The HTML of `version` of `page` when that is an app, and it is there.
fn app_content(store: &PageStore, page: &str, version: u32) -> io::Result<Option<String>> {
    let Some(content) = store.content(page, version)? else {
        return Ok(None);
    };
    let is_app = store.kind(page, version)? == PageKind::App;
    Ok(is_app.then_some(content))
}

/// Whether the one header `name` is `wanted`.
fn says(headers: &HeaderMap, name: &HeaderName, wanted: &str) -> bool {
    let mut sent = headers.get_all(name).iter();
    sent.next().is_some_and(|sent| sent == wanted) && sent.next().is_none()
}

/// Whether `name` is one that a page's script gives its tab.
fn is_tab(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn html(page: ServedPage) -> Answer {
    let mut answer = answer(StatusCode::OK, "text/html; charset=utf-8", page.html);
    let policy = value(&page.policy);
    answer.headers_mut().insert(CONTENT_SECURITY_POLICY, policy);
    answer
}

fn refused() -> Answer {
    let text = "text/plain; charset=utf-8";
    answer(StatusCode::NOT_FOUND, text, REFUSED.to_owned())
}

fn failed(error: &io::Error) -> Answer {
    let said = format!("Halter can't read this page: {error}\n");
    let text = "text/plain; charset=utf-8";
    answer(StatusCode::INTERNAL_SERVER_ERROR, text, said)
}

/// An answer with what every answer has: no copy of it is kept, and it gives nothing away to another
/// site.
fn answer(status: StatusCode, kind: &'static str, body: String) -> Answer {
    let mut answer = Response::new(Full::new(Bytes::from(body)));
    *answer.status_mut() = status;
    let headers = answer.headers_mut();
    for (name, value) in [
        (CONTENT_TYPE, kind),
        (
            CONTENT_SECURITY_POLICY,
            "default-src 'none'; frame-ancestors 'none'",
        ),
        (CACHE_CONTROL, "no-store"),
        (REFERRER_POLICY, "no-referrer"),
        (X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (X_DNS_PREFETCH_CONTROL, "off"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    answer
}

/// Text of Halter's own as the value of a header.
fn value(text: &str) -> HeaderValue {
    HeaderValue::from_str(text).expect("it has only letters that a header can hold")
}
