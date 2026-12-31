//! The stored GitHub sign-in, its renewal, and the hosted server that gets its access token.

use std::fmt;
use std::fs;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::file_lock::FileLock;
use halter_core::key_store::{KeyOwner, KeyStore, KeyStoreError, StoredKey};
use halter_core::policy::{GITHUB_MCP_URL, Policy};
use halter_mcp::{
    HostedServer, NotStarted, ReuseServer, StartServer, StartedServer, StartingServer,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::credentials::Credentials;
use crate::github_app::{GitHubApp, NoAnswer};
use crate::github_sign_in::{Account, TOKEN_PATH, Tokens, is_token};
use crate::hosted_servers::refused_hosts;
use crate::mcp_servers::LeftOut;
use crate::own_runtime::{aside, wait_here};

/// How long an access token must still last to be sent, in seconds.
const KEEP_AT_LEAST: i64 = 30;

/// How long one Halter waits while another renews the sign-in. A renewal is one request, which gets
/// 10 seconds.
const LOCK_WAIT: Duration = Duration::from_secs(12);

/// How long Halter tries to store a renewed sign-in. The old one is worth nothing by then.
const SAVE_WAIT: Duration = Duration::from_secs(5);

/// How long it waits between two tries.
const SAVE_AGAIN: Duration = Duration::from_millis(50);

/// How long a server or a push waits for its sign-in, which can hang on a question that macOS asks.
const SIGN_IN_WAIT: Duration = Duration::from_secs(20);

/// The longest that the request and the storing take together.
const RENEWAL_LIMIT: Duration = Duration::from_secs(16);

/// The file in Halter's home folder that one renewal at a time holds.
const LOCK_FILE: &str = "github-refresh.lock";

/// The file there that says which sign-in is stored. It holds no secret.
const NOTE_FILE: &str = "github-sign-in";

/// Why the sign-in can't be used now. Shown, each is one or more whole sentences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoSignIn {
    /// There is none for this connection, or GitHub takes it no more.
    SignedOut,
    /// It may work later, for the reason in the text.
    NotNow(String),
}

impl fmt::Display for NoSignIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NoSignIn::SignedOut => {
                "Sign in to GitHub again: open MCP servers in /settings, then github."
            }
            NoSignIn::NotNow(why) => why,
        })
    }
}

/// One sign-in with its two tokens, which the store holds as a single secret.
#[derive(Deserialize, Serialize, Clone, PartialEq, Eq)]
pub(crate) struct Grant {
    /// What the policy file and the user's approval know this sign-in by.
    pub(crate) connection: String,
    pub(crate) account: Account,
    /// The app that the user signed in through, which alone can renew it. A record without one is
    /// of Halter's own app.
    #[serde(default = "GitHubApp::own_client_id")]
    client_id: String,
    access_token: String,
    refresh_token: String,
    expires_at: i64,
}

impl fmt::Debug for Grant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GitHub sign-in (credentials hidden)")
    }
}

/// What the store holds for GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stored {
    pub(crate) key: StoredKey,
    /// None when this build can't read it, so that a new sign-in can still take its place.
    pub(crate) grant: Option<Grant>,
}

impl Grant {
    /// A sign-in through `app` that nothing was approved for yet.
    pub(crate) fn new(app: &GitHubApp, account: Account, tokens: &Tokens, now: Timestamp) -> Grant {
        Grant {
            connection: Uuid::new_v4().simple().to_string(),
            account,
            client_id: app.client_id().to_owned(),
            access_token: tokens.access_token.clone(),
            refresh_token: tokens.refresh_token.clone(),
            expires_at: now.as_second() + i64::from(tokens.expires_in),
        }
    }

    /// What the store holds for GitHub. The environment is not looked at.
    pub(crate) fn stored(store: &KeyStore) -> Result<Option<Stored>, KeyStoreError> {
        let key = store.key_of(&KeyOwner::GitHub)?;
        Ok(key.map(|key| Stored {
            grant: serde_json::from_str(key.expose())
                .ok()
                .filter(Grant::is_valid),
            key,
        }))
    }

    fn is_valid(&self) -> bool {
        is_token(&self.access_token, "ghu_")
            && is_token(&self.refresh_token, "ghr_")
            && self.connection.len() == 32
            && self.connection.bytes().all(|c| c.is_ascii_hexdigit())
            && self.account.is_valid()
    }

    /// Stores it in the place of `before`. Fails with [`KeyStoreError::Changed`] when something else
    /// is stored by now.
    pub(crate) fn save(
        &self,
        store: &KeyStore,
        before: Option<&StoredKey>,
    ) -> Result<(), KeyStoreError> {
        let record = serde_json::to_string(self).expect("a sign-in is plain text and numbers");
        note_aside(store);
        store.replace_if(&KeyOwner::GitHub, before, Some(&record))?;
        // Without it the store is looked at more often, and nothing else changes.
        let _ = fs::write(store.home().join(NOTE_FILE), self.note());
        Ok(())
    }

    /// Stores it in the place of `before`, or of what a renewal made of that meanwhile. Nothing is
    /// left to do when it is stored already, renewed or not.
    pub(crate) fn save_over(
        &self,
        store: &KeyStore,
        before: Option<&Stored>,
    ) -> Result<(), KeyStoreError> {
        let changed = match self.save(store, before.map(|before| &before.key)) {
            Err(changed @ KeyStoreError::Changed(_)) => changed,
            ended => return ended,
        };
        let Some(Stored {
            key,
            grant: Some(now),
        }) = Grant::stored(store)?
        else {
            return Err(changed);
        };
        let before = before.and_then(|before| before.grant.as_ref());
        let is_renewed = before.is_some_and(|before| before.connection == now.connection);
        if now == *self || (is_renewed && before == Some(self)) {
            Ok(())
        } else if is_renewed {
            self.save(store, Some(&key))
        } else {
            Err(changed)
        }
    }

    /// What tells this sign-in from the ones before and after it, without a secret.
    fn note(&self) -> String {
        format!("{} {} {}", self.connection, self.expires_at, self.client_id)
    }

    /// Whether both were made through one app, so that they reach the same repositories.
    pub(crate) fn is_of_the_app_of(&self, other: &Grant) -> bool {
        self.client_id == other.client_id
    }

    fn lasts(&self, clock: &impl Clock) -> bool {
        self.expires_at > clock.now().as_second().saturating_add(KEEP_AT_LEAST)
    }

    pub(crate) fn access_token(&self) -> &str {
        &self.access_token
    }

    /// Whether GitHub still takes the access token, which the user can take back on GitHub at any
    /// time.
    pub(crate) async fn is_accepted(
        &self,
        app: &GitHubApp,
        refused_hosts: &[String],
    ) -> Result<bool, NoAnswer> {
        match app.get("/user", &self.access_token, refused_hosts).await? {
            (200, _) => Ok(true),
            (401, _) => Ok(false),
            // GitHub also refuses this way what came too often.
            _ => Err(NoAnswer),
        }
    }

    /// GitHub's hosted server, which gets the access token.
    pub(crate) fn host(&self, refused_hosts: &[String]) -> Result<HostedServer, String> {
        HostedServer::new(GITHUB_MCP_URL, Some(&self.access_token), refused_hosts)
            .map_err(|problem| format!("Halter can't connect to GitHub: {problem}."))
    }
}

/// Takes the stored sign-in away, which has to be `before` still.
pub(crate) fn remove(store: &KeyStore, before: &StoredKey) -> Result<(), KeyStoreError> {
    note_aside(store);
    store.replace_if(&KeyOwner::GitHub, Some(before), None)
}

/// Takes away the note beside `store` before the store changes, so that no kill part way leaves one
/// that is wrong.
///
/// A look at the store can have macOS ask the user, so Halter looks at the note first, and at the
/// store where the note is missing or names another connection.
fn note_aside(store: &KeyStore) {
    // A folder where this fails takes no change of the store either, which locks a file there.
    let _ = fs::remove_file(store.home().join(NOTE_FILE));
}

/// How many renewals are under way, for the wait at the end of the process.
struct Renewals {
    count: Mutex<usize>,
    ended: Condvar,
}

/// Those of this process.
static RENEWALS: Renewals = Renewals::none();

impl Renewals {
    const fn none() -> Renewals {
        Renewals {
            count: Mutex::new(0),
            ended: Condvar::new(),
        }
    }

    fn begin(&self) -> UnderWay<'_> {
        *self.count.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        UnderWay(self)
    }

    /// Waits until none is under way, and says whether that came within `longest`.
    fn finish(&self, longest: Duration) -> bool {
        let count = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        let waited = self
            .ended
            .wait_timeout_while(count, longest, |count| *count > 0);
        *waited.unwrap_or_else(PoisonError::into_inner).0 == 0
    }
}

/// A renewal that is under way until this is dropped.
struct UnderWay<'a>(&'a Renewals);

impl Drop for UnderWay<'_> {
    fn drop(&mut self) {
        let count = &self.0.count;
        *count.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.ended.notify_all();
    }
}

/// Waits until no renewal is under way, before the process ends: GitHub may have taken the old
/// tokens back already, and the new ones are not stored yet. Returns at once when there is none.
pub(crate) fn finish_renewals() {
    // One that takes longer than its request and its tries to store may is given up.
    RENEWALS.finish(RENEWAL_LIMIT);
}

/// Finds the sign-in of one connection, and renews it when it runs out.
#[derive(Debug, Clone)]
pub(crate) struct SignIn<C> {
    connection: String,
    /// None in a build that names no app, which can use a sign-in and can't renew it.
    app: Option<GitHubApp>,
    store: KeyStore,
    refused_hosts: Vec<String>,
    clock: C,
}

impl<C: Clock + Clone + 'static> SignIn<C> {
    /// The sign-in `connection` in `store`, renewed through `app`.
    pub(crate) fn new(
        connection: &str,
        app: Option<GitHubApp>,
        store: KeyStore,
        refused_hosts: Vec<String>,
        clock: C,
    ) -> Self {
        Self {
            connection: connection.to_owned(),
            app,
            store,
            refused_hosts,
            clock,
        }
    }

    /// The user's sign-in `connection` in `store`, renewed through this build's app.
    pub(crate) fn of_this_user(
        connection: &str,
        policy: &Policy,
        store: &KeyStore,
        clock: C,
    ) -> Self {
        let app = GitHubApp::of_this_build();
        SignIn::new(connection, app, store.clone(), refused_hosts(policy), clock)
    }

    /// What the note beside the store says is stored, or none when there is no note.
    fn note(&self) -> Option<String> {
        fs::read_to_string(self.store.home().join(NOTE_FILE)).ok()
    }

    /// Fails when no sign-in through this app is stored for the connection.
    fn check(&self) -> Result<(), NoSignIn> {
        let is_noted = |note: &str| {
            let app = self.app.as_ref();
            note.starts_with(&self.connection)
                && app.is_none_or(|app| note.split(' ').next_back() == Some(app.client_id()))
        };
        match self.note() {
            Some(note) if is_noted(&note) => Ok(()),
            _ => self.stored().map(|_| ()),
        }
    }

    /// Whether `grant`, which was stored once, is stored still and lasts.
    fn holds(&self, grant: &Grant) -> bool {
        let is_stored = match self.note() {
            Some(note) if note == grant.note() => true,
            _ => self.stored().is_ok_and(|(_, stored)| stored == *grant),
        };
        is_stored && grant.lasts(&self.clock)
    }

    /// What is stored for the connection, whether or not it has run out. A sign-in through another
    /// app doesn't count: it can't be renewed here, and it reaches the repositories chosen for that
    /// app.
    fn stored(&self) -> Result<(StoredKey, Grant), NoSignIn> {
        Grant::stored(&self.store)
            .map_err(|error| NoSignIn::NotNow(format!("Halter can't read the sign-in: {error}.")))?
            .and_then(|stored| Some((stored.key, stored.grant?)))
            .filter(|(_, grant)| {
                let app = self.app.as_ref();
                grant.connection == self.connection
                    && app.is_none_or(|app| app.client_id() == grant.client_id)
            })
            .ok_or(NoSignIn::SignedOut)
    }

    /// As [`SignIn::current`], and fails when it takes too long.
    pub(crate) async fn current_in_time(&self) -> Result<Grant, NoSignIn> {
        let grant = async { self.current().await.map(|(_, grant)| grant) };
        self.in_time(grant).await
    }

    async fn in_time(
        &self,
        grant: impl Future<Output = Result<Grant, NoSignIn>>,
    ) -> Result<Grant, NoSignIn> {
        tokio::select! {
            biased;
            grant = grant => grant,
            () = self.clock.sleep(SIGN_IN_WAIT) => Err(NoSignIn::NotNow(
                "Halter couldn't get the GitHub sign-in in time.".to_owned(),
            )),
        }
    }

    /// The sign-in, renewed first when it has run out.
    ///
    /// GitHub takes the old tokens back as it gives new ones. So a renewal that began goes on to
    /// its end when this future is dropped, and what it got is stored.
    pub(crate) async fn current(&self) -> Result<(StoredKey, Grant), NoSignIn> {
        let sign_in = self.clone();
        let found = aside(move || {
            let found = sign_in.stored()?;
            if found.1.lasts(&sign_in.clock) {
                return Ok(found);
            }
            wait_here(sign_in.renewed()).unwrap_or_else(|why| Err(NoSignIn::NotNow(why + ".")))
        });
        found.await.unwrap_or_else(|_| {
            Err(NoSignIn::NotNow(
                "Halter couldn't read the GitHub sign-in.".to_owned(),
            ))
        })
    }

    async fn renewed(&self) -> Result<(StoredKey, Grant), NoSignIn> {
        let not_now = |why: &str| NoSignIn::NotNow(why.to_owned());
        let _lock = FileLock::take(&self.store.home().join(LOCK_FILE), LOCK_WAIT, &self.clock)
            .await
            .map_err(|_| not_now("Halter can't lock the GitHub sign-in to renew it."))?
            .ok_or_else(|| not_now("Another Halter is renewing the GitHub sign-in."))?;
        // Another Halter may have renewed it during the wait.
        let (before, mut grant) = self.stored()?;
        if grant.lasts(&self.clock) {
            return Ok((before, grant));
        }
        let _under_way = RENEWALS.begin();
        let tokens = self.new_tokens(&grant.refresh_token).await?;
        grant.access_token = tokens.access_token;
        grant.refresh_token = tokens.refresh_token;
        grant.expires_at = self.clock.now().as_second() + i64::from(tokens.expires_in);
        self.save_renewed(&grant, &before).await?;
        self.stored()
    }

    async fn new_tokens(&self, refresh_token: &str) -> Result<Tokens, NoSignIn> {
        let app = self.app.as_ref().ok_or_else(|| {
            NoSignIn::NotNow("This build of Halter can't renew a GitHub sign-in.".to_owned())
        })?;
        app.check_hosts(&self.refused_hosts)
            .map_err(NoSignIn::NotNow)?;
        let fields = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ];
        let (status, reply) = app
            .post(TOKEN_PATH, &fields, &self.refused_hosts)
            .await
            .map_err(|NoAnswer| {
                NoSignIn::NotNow("Halter couldn't reach GitHub to renew the sign-in.".to_owned())
            })?;
        // GitHub names an error of the request with the status 200. Another status without one, as
        // for requests that came too often, says nothing of the sign-in.
        if status == 401 || reply["error"].is_string() {
            return Err(NoSignIn::SignedOut);
        }
        Tokens::read(reply).ok_or_else(|| {
            NoSignIn::NotNow("GitHub didn't renew the sign-in. Try again later.".to_owned())
        })
    }

    /// Stores a renewed sign-in, trying again for a while, since nothing else can bring it back. One
    /// that the user forgot or replaced meanwhile stays as they left it.
    async fn save_renewed(&self, grant: &Grant, before: &StoredKey) -> Result<(), NoSignIn> {
        let mut waited = Duration::ZERO;
        loop {
            match grant.save(&self.store, Some(before)) {
                Ok(()) | Err(KeyStoreError::Changed(_)) => return Ok(()),
                Err(error) if waited >= SAVE_WAIT => {
                    return Err(NoSignIn::NotNow(format!(
                        "GitHub renewed the sign-in, and Halter can't store it: {error}."
                    )));
                }
                Err(_) => {
                    self.clock.sleep(SAVE_AGAIN).await;
                    waited += SAVE_AGAIN;
                }
            }
        }
    }
}

/// GitHub's hosted server for one session. It gets the access token that is stored when a call is
/// made, not the one from when the session began.
#[derive(Debug)]
pub(crate) struct GitHubServer<C> {
    sign_in: SignIn<C>,
    used: Mutex<Option<Grant>>,
}

impl<C: Clock + Clone + 'static> GitHubServer<C> {
    /// The server for the user's sign-in `connection`. Nothing is sent yet. Fails when there is no
    /// such sign-in, or when the policy refuses the server's host.
    pub(crate) fn new(
        connection: &str,
        policy: &Policy,
        credentials: &Credentials,
        clock: C,
    ) -> Result<Self, LeftOut> {
        let store = credentials.store();
        let store = store.ok_or(LeftOut::GitHub(NoSignIn::SignedOut))?;
        GitHubServer::of(SignIn::of_this_user(connection, policy, store, clock))
    }

    fn of(sign_in: SignIn<C>) -> Result<Self, LeftOut> {
        HostedServer::new(GITHUB_MCP_URL, None, &sign_in.refused_hosts)
            .map_err(LeftOut::Address)?;
        sign_in.check().map_err(LeftOut::GitHub)?;
        Ok(GitHubServer {
            sign_in,
            used: Mutex::new(None),
        })
    }
}

impl<C: Clock + Clone + fmt::Debug + 'static> GitHubServer<C> {
    /// The sign-in that the last start used, while it holds.
    async fn used_still(&self) -> Option<Grant> {
        let sign_in = self.sign_in.clone();
        let used = self.used.lock();
        let used = used.unwrap_or_else(PoisonError::into_inner).clone()?;
        aside(move || sign_in.holds(&used).then_some(used))
            .await
            .ok()?
    }

    async fn sign_in(&self) -> Result<Grant, NoSignIn> {
        let grant = async {
            match self.used_still().await {
                Some(grant) => Ok(grant),
                None => self.sign_in.current().await.map(|(_, grant)| grant),
            }
        };
        self.sign_in.in_time(grant).await
    }
}

impl<C: Clock + Clone + fmt::Debug + 'static> StartServer for GitHubServer<C> {
    fn start(&self) -> StartingServer<'_> {
        Box::pin(async {
            let out_of_reach = |why: NoSignIn| NotStarted::OutOfReach(why.to_string());
            let grant = self.sign_in().await.map_err(out_of_reach)?;
            let host = grant
                .host(&self.sign_in.refused_hosts)
                .map_err(NotStarted::OutOfReach)?;
            *self.used.lock().unwrap_or_else(PoisonError::into_inner) = Some(grant);
            Ok(StartedServer::Hosted(host))
        })
    }

    fn can_reuse(&self) -> Option<ReuseServer<'_>> {
        Some(Box::pin(async { self.used_still().await.is_some() }))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;

    use halter_core::clock::ManualClock;
    use serde_json::{Value, json};

    use super::*;
    use crate::github_app::tests::FakeGitHub;

    /// The connection of the account 42.
    const CONNECTION: &str = "0000000000000000000000000000002a";
    const START: &str = "2027-01-10T09:00:00Z";

    /// A made-up sign-in of the account with this number, whose access token lasts an hour.
    pub(crate) fn grant_of(account: u64) -> Grant {
        let now: Timestamp = START.parse().unwrap();
        Grant {
            connection: format!("{account:032x}"),
            account: Account {
                login: format!("example-{account}"),
                id: account,
            },
            client_id: "made-up-app".to_owned(),
            access_token: "ghu_madeupaccess".to_owned(),
            refresh_token: "ghr_madeuprefresh".to_owned(),
            expires_at: now.as_second() + 3600,
        }
    }

    /// The same sign-in, made through another app.
    pub(crate) fn through_another_app(grant: Grant) -> Grant {
        Grant {
            client_id: "another-app".to_owned(),
            ..grant
        }
    }

    /// A folder of its own for a test, which goes with this.
    pub(crate) struct Home(pub(crate) PathBuf);

    impl Home {
        pub(crate) fn new() -> Home {
            let path = std::env::temp_dir().join(format!("halter-github-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Home(fs::canonicalize(path).unwrap())
        }

        pub(crate) fn store(&self) -> KeyStore {
            KeyStore::in_a_file(&self.0)
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn renewal() -> (u16, Value) {
        let tokens = json!({
            "access_token": "ghu_anotheraccess",
            "refresh_token": "ghr_anotherrefresh",
            "expires_in": 28800,
        });
        (200, tokens)
    }

    /// A stored sign-in that has run out, at a GitHub that gives `answers`.
    fn run_out(
        home: &Home,
        answers: impl IntoIterator<Item = (u16, Value)>,
    ) -> (SignIn<ManualClock>, FakeGitHub) {
        grant_of(42).save(&home.store(), None).unwrap();
        let clock = ManualClock::new(START.parse().unwrap());
        clock.advance(Duration::from_secs(3600));
        let github = FakeGitHub::new(answers);
        let app = Some(github.app.clone());
        let sign_in = SignIn::new(CONNECTION, app, home.store(), Vec::new(), clock);
        (sign_in, github)
    }

    fn stored_token(home: &Home) -> Option<String> {
        let stored = Grant::stored(&home.store()).unwrap()?;
        Some(stored.grant.unwrap().access_token)
    }

    #[tokio::test]
    async fn a_sign_in_that_ran_out_is_renewed_once_and_stored() {
        let home = Home::new();
        let (sign_in, github) = run_out(&home, [renewal()]);
        for _ in 0..2 {
            let (key, grant) = sign_in.current().await.unwrap();
            assert_eq!(grant.access_token, "ghu_anotheraccess");
            assert_eq!(grant.connection, CONNECTION);
            assert!(key.expose().contains("ghr_anotherrefresh"));
        }
        assert_eq!(stored_token(&home).unwrap(), "ghu_anotheraccess");
        assert_eq!(
            github.asked(),
            [
                "POST /login/oauth/access_token client_id=made-up-app&grant_type=refresh_token&\
              refresh_token=ghr_madeuprefresh"
            ]
        );
        // It lasts for the time GitHub gave, less the margin.
        sign_in.clock.advance(Duration::from_secs(28800 - 31));
        assert!(sign_in.current().await.is_ok());
        assert_eq!(github.asked().len(), 1);
        sign_in.clock.advance(Duration::from_secs(1));
        assert!(sign_in.current().await.is_err());
        assert_eq!(github.asked().len(), 2);
    }

    #[test]
    fn a_renewal_goes_on_to_its_end_when_the_wait_for_it_is_given_up() {
        let home = Home::new();
        let (sign_in, github) = run_out(&home, [renewal()]);
        // Nothing but the lock holds the renewal back, so it is under way when the wait ends.
        let lock = FileLock::try_take(&home.0.join(LOCK_FILE))
            .unwrap()
            .unwrap();
        let clock = sign_in.clock.clone();
        wait_here(async {
            tokio::select! {
                biased;
                _ = sign_in.current() => panic!("the lock is held"),
                () = clock.sleep_begins(Duration::from_millis(20)) => {}
            }
        })
        .unwrap();
        drop(lock);
        clock.advance(Duration::from_millis(20));

        // The renewal lets go of the lock once it is done with the folder, which goes with this test.
        let is_free = || {
            let lock = FileLock::try_take(&home.0.join(LOCK_FILE));
            lock.unwrap().is_some()
        };
        while stored_token(&home).unwrap() != "ghu_anotheraccess" || !is_free() {
            std::thread::yield_now();
        }
        assert_eq!(github.asked().len(), 1);
    }

    #[tokio::test]
    async fn a_store_that_is_busy_loses_no_renewed_sign_in() {
        let home = Home::new();
        let (sign_in, github) = run_out(&home, [renewal()]);
        let busy = FileLock::try_take(&home.0.join("keys.lock"))
            .unwrap()
            .unwrap();
        let clock = sign_in.clock.clone();
        let let_go = async {
            clock.sleep_begins(SAVE_AGAIN).await;
            drop(busy);
            clock.advance(SAVE_AGAIN);
        };
        let (renewed, ()) = tokio::join!(sign_in.current(), let_go);
        assert_eq!(renewed.unwrap().1.access_token, "ghu_anotheraccess");
        assert_eq!(stored_token(&home).unwrap(), "ghu_anotheraccess");
        assert_eq!(github.asked().len(), 1);
    }

    #[tokio::test]
    async fn only_githubs_refusal_asks_for_a_new_sign_in() {
        let home = Home::new();
        let too_often = json!({"message": "You have exceeded a secondary rate limit."});
        let refused = json!({"error": "bad_refresh_token"});
        let answers = [
            (502, json!({})),
            (403, too_often),
            (200, refused),
            (401, json!({})),
        ];
        let (sign_in, _github) = run_out(&home, answers);
        for expected in ["couldn't reach", "didn't renew"] {
            let not_now = sign_in.current().await.unwrap_err();
            assert!(matches!(&not_now, NoSignIn::NotNow(why) if why.contains(expected)));
        }
        for _ in 0..2 {
            assert_eq!(sign_in.current().await.unwrap_err(), NoSignIn::SignedOut);
        }
        assert_eq!(stored_token(&home).unwrap(), "ghu_madeupaccess");
    }

    #[tokio::test]
    async fn a_sign_in_through_another_app_is_neither_used_nor_renewed() {
        for expires_in in [0, 3600] {
            let home = Home::new();
            let (sign_in, github) = run_out(&home, [renewal()]);
            let before = Grant::stored(&home.store()).unwrap().unwrap();
            let mut other = through_another_app(grant_of(42));
            other.expires_at += expires_in;
            other.save(&home.store(), Some(&before.key)).unwrap();
            assert_eq!(sign_in.current().await.unwrap_err(), NoSignIn::SignedOut);
            assert_eq!(github.asked(), Vec::<String>::new());
            assert_eq!(
                GitHubServer::of(sign_in).unwrap_err(),
                LeftOut::GitHub(NoSignIn::SignedOut)
            );
        }
    }

    #[test]
    fn a_stored_sign_in_that_names_no_app_is_of_halters_own() {
        let mut record = serde_json::to_value(grant_of(42)).unwrap();
        record.as_object_mut().unwrap().remove("client_id").unwrap();
        let grant: Grant = serde_json::from_value(record).unwrap();
        assert_eq!(grant.client_id, "Iv23liOdYuzp0WHT2Cae");
    }

    #[tokio::test]
    async fn a_sign_in_that_was_forgotten_during_a_renewal_stays_forgotten() {
        let home = Home::new();
        let (sign_in, _github) = run_out(&home, [renewal()]);
        let before = Grant::stored(&home.store()).unwrap().unwrap().key;
        remove(&home.store(), &before).unwrap();
        sign_in.save_renewed(&grant_of(42), &before).await.unwrap();
        assert_eq!(stored_token(&home), None);
        assert_eq!(sign_in.current().await.unwrap_err(), NoSignIn::SignedOut);
    }

    #[tokio::test]
    async fn a_connection_is_kept_only_while_its_own_token_is_stored_and_lasts() {
        let home = Home::new();
        let (sign_in, _github) = run_out(&home, [renewal()]);
        let clock = sign_in.clock.clone();
        let server = GitHubServer::of(sign_in).unwrap();
        let can_reuse = async || server.can_reuse().unwrap().await;
        assert!(!can_reuse().await);
        assert!(server.start().await.is_ok());
        assert!(can_reuse().await);

        let stored = Grant::stored(&home.store()).unwrap().unwrap();
        let mut newer = stored.grant.unwrap();
        newer.access_token = "ghu_yetanotherone".to_owned();
        newer.expires_at += 1;
        newer.save(&home.store(), Some(&stored.key)).unwrap();
        assert!(!can_reuse().await);
        assert!(server.start().await.is_ok());
        assert!(can_reuse().await);
        clock.advance(Duration::from_secs(28800));
        assert!(!can_reuse().await);
    }

    #[tokio::test]
    async fn a_server_without_its_sign_in_or_with_a_refused_host_is_left_out() {
        let home = Home::new();
        let (sign_in, _github) = run_out(&home, []);
        let mut other = sign_in.clone();
        other.connection = "f".repeat(32);
        assert_eq!(
            GitHubServer::of(other).unwrap_err(),
            LeftOut::GitHub(NoSignIn::SignedOut)
        );
        let mut refused = sign_in.clone();
        refused.refused_hosts = vec!["api.githubcopilot.com".to_owned()];
        assert!(matches!(
            GitHubServer::of(refused),
            Err(LeftOut::Address(_))
        ));

        let server = GitHubServer::of(sign_in).unwrap();
        assert!(matches!(
            server.start().await,
            Err(NotStarted::OutOfReach(_))
        ));
    }

    #[tokio::test]
    async fn a_connection_that_holds_needs_no_look_at_the_store() {
        let home = Home::new();
        let (sign_in, _github) = run_out(&home, [renewal()]);
        let server = GitHubServer::of(sign_in.clone()).unwrap();
        assert!(server.start().await.is_ok());

        // From here on the store can't be read.
        let (keys, note) = (home.0.join("keys.json"), home.0.join(NOTE_FILE));
        let (kept_keys, kept_note) = (fs::read(&keys).unwrap(), fs::read(&note).unwrap());
        fs::write(&keys, "made up").unwrap();
        assert!(server.can_reuse().unwrap().await);
        assert!(server.start().await.is_ok());
        assert!(GitHubServer::of(sign_in.clone()).is_ok());

        // Without its note the store is what counts.
        fs::remove_file(&note).unwrap();
        assert!(!server.can_reuse().unwrap().await);
        assert!(GitHubServer::of(sign_in).is_err());
        fs::write(&keys, kept_keys).unwrap();
        assert!(server.can_reuse().unwrap().await);
        fs::write(&note, "another note").unwrap();
        assert!(server.can_reuse().unwrap().await);
        fs::write(&note, kept_note).unwrap();
        assert!(server.can_reuse().unwrap().await);
    }

    #[tokio::test]
    async fn a_sign_in_that_is_not_there_in_time_is_no_failure_of_the_server() {
        let home = Home::new();
        let (sign_in, _github) = run_out(&home, []);
        let _held = FileLock::try_take(&home.0.join(LOCK_FILE))
            .unwrap()
            .unwrap();
        let clock = sign_in.clock.clone();
        let server = GitHubServer::of(sign_in).unwrap();
        let (started, ()) = tokio::join!(server.start(), clock.advance_through_sleep(SIGN_IN_WAIT));
        assert!(matches!(started, Err(NotStarted::OutOfReach(why)) if !why.is_empty()));
        // The renewal waits for its next try, which never comes, so it leaves the folder alone.
        clock.sleep_begins(Duration::from_millis(20)).await;
    }

    #[test]
    fn the_end_of_halter_waits_for_a_renewal_that_is_under_way() {
        let renewals = Renewals::none();
        assert!(renewals.finish(RENEWAL_LIMIT));
        let under_way = renewals.begin();
        assert!(!renewals.finish(Duration::ZERO));
        std::thread::scope(|threads| {
            threads.spawn(|| drop(under_way));
            assert!(renewals.finish(RENEWAL_LIMIT));
        });
    }

    #[tokio::test]
    async fn a_renewal_that_can_not_be_stored_says_so() {
        let home = Home::new();
        let (sign_in, _github) = run_out(&home, [renewal()]);
        let _busy = FileLock::try_take(&home.0.join("keys.lock"))
            .unwrap()
            .unwrap();
        let clock = sign_in.clock.clone();
        let time_passes = async {
            for _ in 0..SAVE_WAIT.as_millis() / SAVE_AGAIN.as_millis() {
                clock.advance_through_sleep(SAVE_AGAIN).await;
            }
        };
        let (renewed, ()) = tokio::join!(sign_in.current(), time_passes);
        let why = renewed.unwrap_err().to_string();
        assert!(why.contains("can't store it"), "{why}");
    }

    #[test]
    fn a_new_sign_in_is_stored_over_a_renewal_and_over_nothing_else() {
        let home = Home::new();
        let store = home.store();
        let stored = || Grant::stored(&store).unwrap().unwrap();
        grant_of(42).save(&store, None).unwrap();
        let before = stored();
        let mut renewed = grant_of(42);
        renewed.access_token = "ghu_anotheraccess".to_owned();
        renewed.save(&store, Some(&before.key)).unwrap();

        // The one that was there before is not brought back.
        grant_of(42).save_over(&store, Some(&before)).unwrap();
        assert_eq!(stored().grant, Some(renewed));
        for _ in 0..2 {
            grant_of(43).save_over(&store, Some(&before)).unwrap();
            assert_eq!(stored().grant, Some(grant_of(43)));
        }
        for before in [Some(&before), None] {
            let ended = grant_of(44).save_over(&store, before);
            assert!(matches!(ended, Err(KeyStoreError::Changed(_))));
        }
        grant_of(43).save(&store, Some(&stored().key)).unwrap();
        assert!(home.0.join(NOTE_FILE).exists());
        remove(&store, &stored().key).unwrap();
        assert!(!home.0.join(NOTE_FILE).exists());
        assert!(grant_of(42).save_over(&store, Some(&before)).is_err());
    }

    #[test]
    fn a_stored_sign_in_that_makes_no_sense_can_be_replaced() {
        let home = Home::new();
        let store = home.store();
        store.add(&KeyOwner::GitHub, "made up").unwrap();
        let stored = Grant::stored(&store).unwrap().unwrap();
        assert_eq!(stored.grant, None);
        grant_of(42).save(&store, Some(&stored.key)).unwrap();
        assert_eq!(stored_token(&home).unwrap(), "ghu_madeupaccess");
        let shown = format!("{:?}", grant_of(42));
        assert_eq!(shown, "GitHub sign-in (credentials hidden)");
    }

    #[test]
    fn a_stored_sign_in_counts_only_when_each_part_of_it_makes_sense() {
        assert!(grant_of(42).is_valid());
        let wrong: [fn(&mut Grant); 5] = [
            |grant| grant.access_token = "made up".to_owned(),
            |grant| grant.refresh_token = "made up".to_owned(),
            |grant| grant.connection = "0".repeat(31),
            |grant| grant.connection = "g".repeat(32),
            |grant| grant.account.login = "made up".to_owned(),
        ];
        for change in wrong {
            let mut grant = grant_of(42);
            change(&mut grant);
            assert!(!grant.is_valid());
        }
    }
}
