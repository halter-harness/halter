//! Signs in directly with GitHub's OAuth device flow and renews the resulting credentials.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_core::clock::{Clock, SystemClock};
use halter_core::device_poll::DevicePoll;
use halter_core::file_lock::FileLock;
use halter_core::key_store::{KeyOwner, KeyStore, StoredKey};
use halter_core::policy::{GITHUB_MCP_URL, Policy};
use halter_mcp::{HostedServer, NotStarted, StartServer, StartedServer, StartingServer};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::credentials::Credentials;
use crate::halter_home::halter_home;
use crate::hosted_servers::refused_hosts;

const CLIENT_ID: Option<&str> = option_env!("HALTER_GITHUB_CLIENT_ID");
const DEVICE_ENDPOINT: &str = "https://github.com/login/device/code";
const TOKEN_ENDPOINT: &str = "https://github.com/login/oauth/access_token";
const VERIFICATION_PAGE: &str = "https://github.com/login/device";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const USER_ENDPOINT: &str = "https://api.github.com/user";
const SIGN_IN_NEEDED: &str = "Sign in to GitHub again in /settings.";
const SIGN_IN_EXPIRED: &str = "That GitHub code expired. Start sign-in again.";
const KEEP_AT_LEAST: i64 = 30;

/// Whether this build can sign in and direct users to the app's installation page.
pub(crate) fn configured() -> bool {
    client_id().is_ok() && crate::github_repositories::installation_url().is_some()
}

fn client_id() -> Result<&'static str, String> {
    CLIENT_ID
        .filter(|id| {
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
        })
        .ok_or_else(|| "This build does not have a GitHub App client ID.".to_owned())
}

/// A device attempt that has not stored a credential or enabled any tools.
pub(crate) struct Pending {
    code: String,
    device_code: String,
    polling: DevicePoll,
}

#[derive(Deserialize)]
struct DeviceCodes {
    verification_uri: String,
    user_code: String,
    device_code: String,
    expires_in: u64,
    interval: Option<u64>,
}

impl DeviceCodes {
    fn read(status: u16, reply: Value) -> Result<Self, String> {
        if reply["error"].as_str() == Some("device_flow_disabled") {
            return Err("GitHub device sign-in is disabled for the Halter GitHub App.".to_owned());
        }
        if status != 200 || reply.get("error").is_some() {
            return Err(bad_sign_in());
        }
        let codes: Self = serde_json::from_value(reply).map_err(|_| bad_sign_in())?;
        if codes.verification_uri != VERIFICATION_PAGE
            || !valid_user_code(&codes.user_code)
            || !(16..=512).contains(&codes.device_code.len())
            || !codes
                .device_code
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || !(1..=3600).contains(&codes.expires_in)
            || !(1..=3600).contains(&codes.interval.unwrap_or(5))
        {
            return Err(bad_sign_in());
        }
        Ok(codes)
    }
}

fn valid_user_code(code: &str) -> bool {
    code.split_once('-').is_some_and(|(first, last)| {
        [first, last]
            .iter()
            .all(|part| part.len() == 4 && part.bytes().all(|c| c.is_ascii_alphanumeric()))
    })
}

impl Pending {
    /// Requests a device code after an explicit sign-in action.
    pub(crate) async fn begin(policy: &Policy, clock: &impl Clock) -> Result<Self, String> {
        let id = client_id()?;
        let host = oauth_host(DEVICE_ENDPOINT, policy)?;
        let (status, reply) = host
            .post_form(&[("client_id", id)])
            .await
            .map_err(|_| unavailable())?;
        let codes = DeviceCodes::read(status, reply)?;
        Ok(Self {
            code: codes.user_code,
            device_code: codes.device_code,
            polling: DevicePoll::new(
                clock.awake(),
                Duration::from_secs(codes.expires_in),
                Duration::from_secs(codes.interval.unwrap_or(5)),
            ),
        })
    }

    pub(crate) fn code(&self) -> &str {
        &self.code
    }

    pub(crate) fn url(&self) -> &'static str {
        VERIFICATION_PAGE
    }

    /// Polls until approval or expiry. Dropping the future stops polling and saves nothing.
    pub(crate) async fn finish(
        &self,
        policy: &Policy,
        clock: &impl Clock,
    ) -> Result<Grant, String> {
        let id = client_id()?;
        let host = oauth_host(TOKEN_ENDPOINT, policy)?;
        let mut polling = self.polling;
        while let Some(wait) = polling.wait(clock.awake()) {
            clock.sleep(wait).await;
            if !polling.ready(clock.awake()) {
                break;
            }
            let (status, reply) = host
                .post_form(&[
                    ("client_id", id),
                    ("device_code", self.device_code.as_str()),
                    ("grant_type", DEVICE_GRANT),
                ])
                .await
                .map_err(|_| unavailable())?;
            let now = clock.awake();
            if !polling.ready(now) {
                break;
            }
            match PollAnswer::read(status, reply)? {
                PollAnswer::Approved(tokens) => return tokens.for_user(policy, clock).await,
                PollAnswer::Pending => polling.pending(now),
                PollAnswer::Slower(minimum) => polling.slow_down(now, minimum),
            }
        }
        Err(SIGN_IN_EXPIRED.to_owned())
    }
}

enum PollAnswer {
    Approved(Tokens),
    Pending,
    Slower(Duration),
}

impl PollAnswer {
    fn read(status: u16, reply: Value) -> Result<Self, String> {
        match reply.get("error").and_then(Value::as_str) {
            Some("authorization_pending") => Ok(Self::Pending),
            Some("slow_down") => Ok(Self::Slower(Duration::from_secs(
                reply["interval"].as_u64().unwrap_or(0),
            ))),
            Some("expired_token" | "token_expired" | "incorrect_device_code") => {
                Err(SIGN_IN_EXPIRED.to_owned())
            }
            Some("access_denied") => Err("GitHub sign-in was not authorized.".to_owned()),
            None if status == 200 && reply.get("error").is_none() => {
                Tokens::read(reply).map(Self::Approved)
            }
            _ => Err(bad_sign_in()),
        }
    }
}

fn bad_sign_in() -> String {
    "GitHub returned an unexpected sign-in answer. Try again.".to_owned()
}

fn unavailable() -> String {
    "Halter couldn't reach GitHub to sign in. Try again.".to_owned()
}

fn oauth_host(url: &str, policy: &Policy) -> Result<HostedServer, String> {
    HostedServer::new(url, None, &refused_hosts(policy))
        .map_err(|problem| format!("Halter can't connect to GitHub to sign in: {problem}."))
}

async fn refresh(token: &str, policy: &Policy) -> Result<Tokens, String> {
    let id = client_id()?;
    let host = oauth_host(TOKEN_ENDPOINT, policy)?;
    let (status, reply) = host
        .post_form(&[
            ("client_id", id),
            ("grant_type", "refresh_token"),
            ("refresh_token", token),
        ])
        .await
        .map_err(|_| unavailable())?;
    if status != 200 || reply.get("error").is_some() {
        return Err(SIGN_IN_NEEDED.to_owned());
    }
    Tokens::read(reply)
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_in: u32,
}

#[derive(Deserialize, Serialize, Clone, PartialEq, Eq)]
pub(crate) struct Account {
    pub(crate) login: String,
    pub(crate) id: u64,
}

/// One sign-in and its rotating tokens, written to the store as a single secret.
#[derive(Deserialize, Serialize, Clone, PartialEq, Eq)]
pub(crate) struct Grant {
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

impl Tokens {
    fn read(reply: Value) -> Result<Self, String> {
        let tokens: Self = serde_json::from_value(reply).map_err(|_| bad_sign_in())?;
        if !tokens.valid() {
            return Err(bad_sign_in());
        }
        Ok(tokens)
    }

    fn valid(&self) -> bool {
        valid_token(&self.access_token, "ghu_")
            && valid_token(&self.refresh_token, "ghr_")
            && (1..=86_400).contains(&self.expires_in)
    }

    async fn for_user(self, policy: &Policy, clock: &impl Clock) -> Result<Grant, String> {
        let host = HostedServer::new(
            USER_ENDPOINT,
            Some(&self.access_token),
            &refused_hosts(policy),
        )
        .map_err(|problem| format!("Halter can't check the GitHub account: {problem}."))?;
        let (status, reply) = host.get_json().await.map_err(|_| bad_sign_in())?;
        let account: Account = serde_json::from_value(reply).map_err(|_| bad_sign_in())?;
        if status != 200 || account.id == 0 || !github_login(&account.login) {
            return Err(bad_sign_in());
        }
        Ok(Grant {
            connection: Uuid::new_v4().simple().to_string(),
            account,
            access_token: self.access_token,
            refresh_token: self.refresh_token,
            expires_at: clock.now().as_second() + i64::from(self.expires_in),
        })
    }
}

fn valid_token(token: &str, prefix: &str) -> bool {
    token.starts_with(prefix)
        && (12..=512).contains(&token.len())
        && token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn github_login(login: &str) -> bool {
    (1..=64).contains(&login.len())
        && login
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

impl Grant {
    fn with_room(&self, clock: &impl Clock) -> bool {
        self.expires_at > clock.now().as_second().saturating_add(KEEP_AT_LEAST)
    }

    pub(crate) async fn example_repository(
        &self,
        policy: &Policy,
    ) -> Result<Option<String>, String> {
        crate::github_repositories::example_repository(policy, &self.access_token).await
    }

    pub(crate) fn host(&self, policy: &Policy) -> Result<HostedServer, String> {
        HostedServer::new(
            GITHUB_MCP_URL,
            Some(&self.access_token),
            &refused_hosts(policy),
        )
        .map_err(|problem| format!("Halter can't connect to GitHub: {problem}."))
    }

    pub(crate) fn save(&self, store: &KeyStore, before: Option<&StoredKey>) -> Result<(), String> {
        let record = serde_json::to_string(self)
            .map_err(|_| "Halter can't save this GitHub sign-in.".to_owned())?;
        store
            .replace_if(&KeyOwner::GitHub, before, Some(&record))
            .map_err(|error| error.to_string())
    }

    /// Reads the current grant, without any environment fallback or network request.
    pub(crate) fn stored(store: &KeyStore) -> Result<Option<(StoredKey, Self)>, String> {
        store
            .key_of(&KeyOwner::GitHub)
            .map_err(|error| error.to_string())?
            .map(|key| {
                let grant: Self =
                    serde_json::from_str(key.expose()).map_err(|_| SIGN_IN_NEEDED.to_owned())?;
                if !valid_token(&grant.access_token, "ghu_")
                    || !valid_token(&grant.refresh_token, "ghr_")
                    || grant.connection.len() != 32
                    || !grant.connection.bytes().all(|c| c.is_ascii_hexdigit())
                    || !github_login(&grant.account.login)
                    || grant.account.id == 0
                {
                    return Err(SIGN_IN_NEEDED.to_owned());
                }
                Ok((key, grant))
            })
            .transpose()
    }
}

/// Opens GitHub with the current credential for the reviewed connection, not a session snapshot.
#[derive(Debug)]
pub(crate) struct GitHubServer {
    connection: String,
    path: PathBuf,
    policy: Arc<Policy>,
    store: KeyStore,
    used: Mutex<Option<StoredKey>>,
}

impl GitHubServer {
    pub(crate) fn new(
        connection: &str,
        policy: Arc<Policy>,
        credentials: &Credentials,
    ) -> Result<Self, String> {
        let store = credentials
            .store()
            .cloned()
            .ok_or_else(|| SIGN_IN_NEEDED.to_owned())?;
        Self::present(&store, connection)?;
        let path = halter_home()?.join("github-refresh.lock");
        Ok(Self {
            connection: connection.to_owned(),
            path,
            policy,
            store,
            used: Mutex::new(None),
        })
    }

    pub(crate) fn present(
        store: &KeyStore,
        connection: &str,
    ) -> Result<(StoredKey, Grant), String> {
        Grant::stored(store)?
            .filter(|(_, grant)| grant.connection == connection)
            .ok_or_else(|| SIGN_IN_NEEDED.to_owned())
    }

    pub(crate) async fn get(&self) -> Result<(StoredKey, Grant), String> {
        let store = self.store.clone();
        let connection = self.connection.clone();
        let path = self.path.clone();
        let policy = Arc::clone(&self.policy);
        let runtime = tokio::runtime::Handle::current();
        // This lock is across processes, so refresh runs off the session thread from read to write.
        tokio::task::spawn_blocking(move || {
            let clock = SystemClock;
            let found = Self::present(&store, &connection)?;
            if found.1.with_room(&clock) {
                return Ok(found);
            }
            let _lock = FileLock::try_take(&path)
                .map_err(|_| "Halter can't lock the GitHub sign-in for refresh.".to_owned())?
                .ok_or_else(|| {
                    "Another Halter is refreshing GitHub. Try again in a moment.".to_owned()
                })?;
            let (before, mut grant) = Self::present(&store, &connection)?;
            if !grant.with_room(&clock) {
                let tokens = runtime.block_on(refresh(&grant.refresh_token, &policy))?;
                grant.access_token = tokens.access_token;
                grant.refresh_token = tokens.refresh_token;
                grant.expires_at = clock.now().as_second() + i64::from(tokens.expires_in);
                grant.save(&store, Some(&before))?;
            }
            Self::present(&store, &connection)
        })
        .await
        .map_err(|_| "Halter couldn't read the GitHub sign-in.".to_owned())?
    }
}

impl StartServer for GitHubServer {
    fn start(&self) -> StartingServer<'_> {
        Box::pin(async {
            let (key, grant) = self.get().await.map_err(NotStarted::Failed)?;
            let host = grant.host(&self.policy).map_err(NotStarted::Failed)?;
            *self
                .used
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(key);
            Ok(StartedServer::Hosted(host))
        })
    }

    fn can_reuse(&self) -> Option<halter_mcp::ReuseServer<'_>> {
        Some(Box::pin(async {
            let store = self.store.clone();
            let connection = self.connection.clone();
            let used = self
                .used
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            tokio::task::spawn_blocking(move || {
                Self::present(&store, &connection).is_ok_and(|(now, grant)| {
                    used.as_ref() == Some(&now) && grant.with_room(&SystemClock)
                })
            })
            .await
            .unwrap_or(false)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_githubs_verification_page_and_a_plain_user_code_are_accepted() {
        let reply = |url, code| {
            json!({
                "verification_uri": url,
                "user_code": code,
                "device_code": "made-up-device-code-not-real",
                "expires_in": 900,
                "interval": 5,
            })
        };
        assert!(DeviceCodes::read(200, reply(VERIFICATION_PAGE, "AB12-CD34")).is_ok());
        assert!(
            DeviceCodes::read(
                200,
                reply("https://other.example/login/device", "AB12-CD34")
            )
            .is_err()
        );
        assert!(DeviceCodes::read(200, reply(VERIFICATION_PAGE, "AB12-\x1b[0m")).is_err());
    }

    #[test]
    fn oauth_errors_change_polling_or_stop_without_showing_githubs_payload() {
        assert!(matches!(
            PollAnswer::read(200, json!({"error": "authorization_pending"})),
            Ok(PollAnswer::Pending)
        ));
        assert!(
            matches!(PollAnswer::read(400, json!({"error": "slow_down", "interval": 15})), Ok(PollAnswer::Slower(wait)) if wait == Duration::from_secs(15))
        );
        assert!(
            matches!(PollAnswer::read(400, json!({"error": "expired_token"})), Err(why) if why == SIGN_IN_EXPIRED)
        );
        assert!(
            matches!(PollAnswer::read(403, json!({"error": "access_denied", "error_description": "made-up-secret"})), Err(why) if why == "GitHub sign-in was not authorized.")
        );
        assert!(
            matches!(PollAnswer::read(400, json!({"error": "made-up-secret"})), Err(why) if why == bad_sign_in())
        );
    }
}
