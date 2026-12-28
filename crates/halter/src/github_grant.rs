//! The stored GitHub sign-in, its renewal, and the hosted server that gets its access token.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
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
use crate::halter_home::halter_home;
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

/// The file in Halter's home folder that one renewal at a time holds.
const LOCK_FILE: &str = "github-refresh.lock";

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
    /// A sign-in that nothing was approved for yet.
    pub(crate) fn new(account: Account, tokens: &Tokens, now: Timestamp) -> Grant {
        Grant {
            connection: Uuid::new_v4().simple().to_string(),
            account,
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
        store.replace_if(&KeyOwner::GitHub, before, Some(&record))
    }

    fn lasts(&self, clock: &impl Clock) -> bool {
        self.expires_at > clock.now().as_second().saturating_add(KEEP_AT_LEAST)
    }

    pub(crate) fn access_token(&self) -> &str {
        &self.access_token
    }

    /// Whether GitHub still takes the access token. The user can take it back on GitHub at any time.
    pub(crate) async fn is_accepted(
        &self,
        app: &GitHubApp,
        refused_hosts: &[String],
    ) -> Result<bool, NoAnswer> {
        let (status, _) = app.get("/user", &self.access_token, refused_hosts).await?;
        Ok(status == 200)
    }

    /// GitHub's hosted server, which gets the access token.
    pub(crate) fn host(&self, refused_hosts: &[String]) -> Result<HostedServer, String> {
        HostedServer::new(GITHUB_MCP_URL, Some(&self.access_token), refused_hosts)
            .map_err(|problem| format!("Halter can't connect to GitHub: {problem}."))
    }
}

/// Finds the sign-in of one connection, and renews it when it runs out.
#[derive(Debug, Clone)]
pub(crate) struct SignIn<C> {
    connection: String,
    /// None in a build that names no app, which can use a sign-in and can't renew it.
    app: Option<GitHubApp>,
    store: KeyStore,
    lock: PathBuf,
    refused_hosts: Vec<String>,
    clock: C,
}

impl<C: Clock + Clone + 'static> SignIn<C> {
    /// The sign-in `connection` in `store`, renewed through `app` under a lock in the folder `home`.
    pub(crate) fn new(
        connection: &str,
        app: Option<GitHubApp>,
        store: KeyStore,
        home: &Path,
        refused_hosts: Vec<String>,
        clock: C,
    ) -> Self {
        Self {
            connection: connection.to_owned(),
            app,
            store,
            lock: home.join(LOCK_FILE),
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
    ) -> Result<Self, NoSignIn> {
        let home = halter_home().map_err(|why| NoSignIn::NotNow(why + "."))?;
        let app = GitHubApp::of_this_build();
        let refused = refused_hosts(policy);
        Ok(SignIn::new(
            connection,
            app,
            store.clone(),
            &home,
            refused,
            clock,
        ))
    }

    /// What is stored for the connection, whether or not it has run out.
    fn stored(&self) -> Result<(StoredKey, Grant), NoSignIn> {
        Grant::stored(&self.store)
            .map_err(|error| NoSignIn::NotNow(format!("Halter can't read the sign-in: {error}.")))?
            .and_then(|stored| Some((stored.key, stored.grant?)))
            .filter(|(_, grant)| grant.connection == self.connection)
            .ok_or(NoSignIn::SignedOut)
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
        let _lock = FileLock::take(&self.lock, LOCK_WAIT, &self.clock)
            .await
            .map_err(|_| not_now("Halter can't lock the GitHub sign-in to renew it."))?
            .ok_or_else(|| not_now("Another Halter is renewing the GitHub sign-in."))?;
        // Another Halter may have renewed it during the wait.
        let (before, mut grant) = self.stored()?;
        if grant.lasts(&self.clock) {
            return Ok((before, grant));
        }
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
        if status != 200 {
            return Err(NoSignIn::SignedOut);
        }
        Tokens::read(reply).ok_or(NoSignIn::SignedOut)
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
    used: Mutex<Option<StoredKey>>,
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
        let sign_in = SignIn::of_this_user(connection, policy, store, clock);
        GitHubServer::of(sign_in.map_err(LeftOut::GitHub)?)
    }

    fn of(sign_in: SignIn<C>) -> Result<Self, LeftOut> {
        HostedServer::new(GITHUB_MCP_URL, None, &sign_in.refused_hosts)
            .map_err(LeftOut::Address)?;
        sign_in.stored().map_err(LeftOut::GitHub)?;
        Ok(GitHubServer {
            sign_in,
            used: Mutex::new(None),
        })
    }
}

impl<C: Clock + Clone + fmt::Debug + 'static> StartServer for GitHubServer<C> {
    fn start(&self) -> StartingServer<'_> {
        Box::pin(async {
            let out_of_reach = |why: NoSignIn| NotStarted::OutOfReach(why.to_string());
            let (key, grant) = self.sign_in.current().await.map_err(out_of_reach)?;
            let host = grant
                .host(&self.sign_in.refused_hosts)
                .map_err(NotStarted::OutOfReach)?;
            *self.used.lock().unwrap_or_else(PoisonError::into_inner) = Some(key);
            Ok(StartedServer::Hosted(host))
        })
    }

    fn can_reuse(&self) -> Option<ReuseServer<'_>> {
        Some(Box::pin(async {
            let sign_in = self.sign_in.clone();
            let used = self.used.lock();
            let used = used.unwrap_or_else(PoisonError::into_inner).clone();
            aside(move || {
                sign_in.stored().is_ok_and(|(now, grant)| {
                    used.as_ref() == Some(&now) && grant.lasts(&sign_in.clock)
                })
            })
            .await
            .unwrap_or(false)
        }))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;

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
            access_token: "ghu_madeupaccess".to_owned(),
            refresh_token: "ghr_madeuprefresh".to_owned(),
            expires_at: now.as_second() + 3600,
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
        let sign_in = SignIn::new(CONNECTION, app, home.store(), &home.0, Vec::new(), clock);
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
        let lock = FileLock::try_take(&sign_in.lock).unwrap().unwrap();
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

        // The renewal lets go of the lock once it is done, and this waits for that.
        let freed = wait_here(async {
            while stored_token(&home).unwrap() != "ghu_anotheraccess" {
                tokio::task::yield_now().await;
            }
        });
        freed.unwrap();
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
        let refused = (200, json!({"error": "bad_refresh_token"}));
        let (sign_in, _github) = run_out(&home, [(502, json!({})), refused]);
        let not_now = sign_in.current().await.unwrap_err();
        assert!(matches!(&not_now, NoSignIn::NotNow(why) if why.contains("couldn't reach")));
        assert_eq!(sign_in.current().await.unwrap_err(), NoSignIn::SignedOut);
        assert_eq!(stored_token(&home).unwrap(), "ghu_madeupaccess");
    }

    #[tokio::test]
    async fn a_sign_in_that_was_forgotten_during_a_renewal_stays_forgotten() {
        let home = Home::new();
        let (sign_in, _github) = run_out(&home, [renewal()]);
        let before = Grant::stored(&home.store()).unwrap().unwrap().key;
        home.store()
            .replace_if(&KeyOwner::GitHub, Some(&before), None)
            .unwrap();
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

    #[test]
    fn a_stored_sign_in_that_makes_no_sense_can_be_replaced() {
        let home = Home::new();
        let store = home.store();
        store.add(&KeyOwner::GitHub, "made up").unwrap();
        let stored = Grant::stored(&store).unwrap().unwrap();
        assert_eq!(stored.grant, None);
        grant_of(42).save(&store, Some(&stored.key)).unwrap();
        assert_eq!(stored_token(&home).unwrap(), "ghu_madeupaccess");
        assert!(!format!("{:?}", grant_of(42)).contains("madeup"));
    }
}
