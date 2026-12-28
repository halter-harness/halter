//! Signs the user in to GitHub with a short code that they enter in a browser.

use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::device_poll::DevicePoll;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::github_app::{GitHubApp, NoAnswer};
use crate::github_grant::Grant;

pub(crate) const TOKEN_PATH: &str = "/login/oauth/access_token";
const CODE_PATH: &str = "/login/device/code";
const VERIFICATION_PAGE: &str = "https://github.com/login/device";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const EXPIRED: &str = "That GitHub code expired. Start sign-in again.";
const UNEXPECTED: &str = "GitHub returned an unexpected sign-in answer. Try again.";
pub(crate) const UNREACHED: &str = "Halter couldn't reach GitHub to sign in. Try again.";

/// The longest token Halter takes. GitHub's own grow, so this only keeps nonsense out.
const LONGEST_TOKEN: usize = 8 * 1024;

/// A sign-in under way. It has stored nothing and enabled no tool.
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
            return Err(UNEXPECTED.to_owned());
        }
        let codes: Self = serde_json::from_value(reply).map_err(|_| UNEXPECTED.to_owned())?;
        let in_an_hour = |seconds: u64| (1..=3600).contains(&seconds);
        if codes.verification_uri != VERIFICATION_PAGE
            || !valid_user_code(&codes.user_code)
            || !is_token(&codes.device_code, "")
            || !in_an_hour(codes.expires_in)
            || !in_an_hour(codes.interval.unwrap_or(5))
        {
            return Err(UNEXPECTED.to_owned());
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

/// Whether `text` can be a token that starts with `prefix`. GitHub changes how the rest looks.
pub(crate) fn is_token(text: &str, prefix: &str) -> bool {
    text.starts_with(prefix)
        && (12..=LONGEST_TOKEN).contains(&text.len())
        && text.bytes().all(|byte| byte.is_ascii_graphic())
}

impl Pending {
    /// Asks GitHub for a code, once the user chose to sign in.
    pub(crate) async fn begin(
        app: &GitHubApp,
        refused_hosts: &[String],
        clock: &impl Clock,
    ) -> Result<Self, String> {
        app.check_hosts(refused_hosts)?;
        let (status, reply) = app
            .post(CODE_PATH, &[], refused_hosts)
            .await
            .map_err(|NoAnswer| UNREACHED.to_owned())?;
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

    /// The code that the user enters on [`Pending::URL`].
    pub(crate) fn code(&self) -> &str {
        &self.code
    }

    /// The page where the user enters the code.
    pub(crate) const URL: &'static str = VERIFICATION_PAGE;

    /// Asks GitHub until the user has approved, or the code expires. A request that gets no answer
    /// is made again after the usual wait. Dropping the future stops the asking and saves nothing.
    pub(crate) async fn finish(
        &self,
        app: &GitHubApp,
        refused_hosts: &[String],
        clock: &impl Clock,
    ) -> Result<Grant, String> {
        let mut polling = self.polling;
        let mut approved = None;
        while let Some(wait) = polling.wait(clock.awake()) {
            clock.sleep(wait).await;
            if !polling.ready(clock.awake()) {
                break;
            }
            if approved.is_none() {
                let fields = [
                    ("device_code", self.device_code.as_str()),
                    ("grant_type", DEVICE_GRANT),
                ];
                match app.post(TOKEN_PATH, &fields, refused_hosts).await {
                    Err(NoAnswer) => {}
                    Ok((status, reply)) => match PollAnswer::read(status, reply)? {
                        PollAnswer::Approved(tokens) => approved = Some(tokens),
                        PollAnswer::Pending => {}
                        PollAnswer::Slower(minimum) => {
                            polling.slow_down(clock.awake(), minimum);
                            continue;
                        }
                    },
                }
            }
            if let Some(tokens) = &approved
                && let Some(account) = tokens.account(app, refused_hosts).await?
            {
                return Ok(Grant::new(app, account, tokens, clock.now()));
            }
            polling.pending(clock.awake());
        }
        Err(EXPIRED.to_owned())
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
                Err(EXPIRED.to_owned())
            }
            Some("access_denied") => Err("GitHub sign-in was not authorized.".to_owned()),
            None if status == 200 && reply.get("error").is_none() => Tokens::read(reply)
                .map(Self::Approved)
                .ok_or_else(|| UNEXPECTED.to_owned()),
            _ => Err(UNEXPECTED.to_owned()),
        }
    }
}

/// An access token and the one that renews it, each of which GitHub takes back at the renewal.
#[derive(Deserialize)]
pub(crate) struct Tokens {
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) expires_in: u32,
}

/// Whom GitHub says a token belongs to.
#[derive(Deserialize, Serialize, Clone, PartialEq, Eq)]
pub(crate) struct Account {
    pub(crate) login: String,
    pub(crate) id: u64,
}

impl Account {
    pub(crate) fn is_valid(&self) -> bool {
        self.id != 0
            && (1..=64).contains(&self.login.len())
            && self
                .login
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    }
}

impl Tokens {
    /// The tokens in an answer of GitHub's, or none where it holds none that can be used.
    pub(crate) fn read(reply: Value) -> Option<Self> {
        let tokens: Self = serde_json::from_value(reply).ok()?;
        (is_token(&tokens.access_token, "ghu_")
            && is_token(&tokens.refresh_token, "ghr_")
            && (1..=86_400).contains(&tokens.expires_in))
        .then_some(tokens)
    }

    /// Whose they are, or none while GitHub gives no answer.
    async fn account(
        &self,
        app: &GitHubApp,
        refused_hosts: &[String],
    ) -> Result<Option<Account>, String> {
        let Ok((status, reply)) = app.get("/user", &self.access_token, refused_hosts).await else {
            return Ok(None);
        };
        serde_json::from_value(reply)
            .ok()
            .filter(|account: &Account| status == 200 && account.is_valid())
            .map(Some)
            .ok_or_else(|| UNEXPECTED.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use halter_core::clock::ManualClock;
    use serde_json::json;

    use super::*;
    use crate::github_app::tests::FakeGitHub;

    fn codes() -> Value {
        json!({
            "verification_uri": VERIFICATION_PAGE,
            "user_code": "AB12-CD34",
            "device_code": "made-up-device-code-not-real",
            "expires_in": 900,
            "interval": 5,
        })
    }

    fn tokens() -> Value {
        json!({
            "access_token": "ghu_made.up-access",
            "refresh_token": "ghr_madeuprefresh",
            "expires_in": 28800,
        })
    }

    fn error(name: &str) -> (u16, Value) {
        (200, json!({"error": name}))
    }

    /// What a sign-in comes to when GitHub gives `answers` once the code is there, and the clock runs
    /// through `waits`, in seconds.
    async fn signed_in(
        answers: impl IntoIterator<Item = (u16, Value)>,
        waits: &[u64],
    ) -> (Result<Grant, String>, FakeGitHub) {
        let github = FakeGitHub::new([(200, codes())].into_iter().chain(answers));
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
        let pending = Pending::begin(&github.app, &[], &clock).await.unwrap();
        assert_eq!(pending.code(), "AB12-CD34");
        let pass = async {
            for wait in waits {
                clock
                    .advance_through_sleep(Duration::from_secs(*wait))
                    .await;
            }
        };
        let (grant, ()) = tokio::join!(pending.finish(&github.app, &[], &clock), pass);
        (grant, github)
    }

    #[tokio::test]
    async fn a_sign_in_asks_at_githubs_pace_until_the_user_has_approved() {
        let slower = (200, json!({"error": "slow_down", "interval": 12}));
        let answers = [
            error("authorization_pending"),
            slower,
            (200, tokens()),
            (200, json!({"login": "example", "id": 42})),
        ];
        let (grant, github) = signed_in(answers, &[5, 5, 12]).await;

        let grant = grant.unwrap();
        assert_eq!(grant.account.login, "example");
        assert_eq!(grant.account.id, 42);
        let poll = "POST /login/oauth/access_token client_id=made-up-app&\
                    device_code=made-up-device-code-not-real&\
                    grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code";
        assert_eq!(
            github.asked(),
            [
                "POST /login/device/code client_id=made-up-app",
                poll,
                poll,
                poll,
                "GET /user  Bearer ghu_made.up-access",
            ]
        );
    }

    #[tokio::test]
    async fn trouble_at_github_ends_no_sign_in_and_loses_no_approval() {
        let answers = [
            (502, json!({})),
            (200, tokens()),
            (503, json!({})),
            (200, json!({"login": "example", "id": 42})),
        ];
        let (grant, github) = signed_in(answers, &[5, 5, 5]).await;
        assert!(grant.is_ok());
        let polls = github
            .asked()
            .iter()
            .filter(|asked| asked.contains(TOKEN_PATH))
            .count();
        assert_eq!(polls, 2);
    }

    #[tokio::test]
    async fn a_denied_or_expired_sign_in_says_so() {
        let (denied, _) = signed_in([error("access_denied")], &[5]).await;
        assert_eq!(denied.unwrap_err(), "GitHub sign-in was not authorized.");
        let (expired, _) = signed_in([error("expired_token")], &[5]).await;
        assert_eq!(expired.unwrap_err(), EXPIRED);

        let waits = [5; 180];
        let (never, github) = signed_in(vec![error("authorization_pending"); 180], &waits).await;
        assert_eq!(never.unwrap_err(), EXPIRED);
        // The last wait ends with the code, and no request is made for it.
        assert_eq!(github.asked().len(), 180);
    }

    #[tokio::test]
    async fn an_account_or_a_token_that_makes_no_sense_is_refused() {
        let no_account = [(200, tokens()), (200, json!({"login": "a b", "id": 42}))];
        let (grant, _) = signed_in(no_account, &[5]).await;
        assert_eq!(grant.unwrap_err(), UNEXPECTED);

        let mut lasting = tokens();
        lasting.as_object_mut().unwrap().remove("refresh_token");
        let (grant, _) = signed_in([(200, lasting)], &[5]).await;
        assert_eq!(grant.unwrap_err(), UNEXPECTED);
        let wrong = [
            ("access_token", json!("ghs_madeupaccess")),
            ("refresh_token", json!("ghu_madeuprefresh")),
            ("expires_in", json!(0)),
        ];
        for (field, value) in wrong {
            let mut tokens = tokens();
            tokens[field] = value;
            assert!(Tokens::read(tokens).is_none(), "{field}");
        }

        // Tokens beside a sign of trouble are not taken.
        let mut with_error = tokens();
        with_error["error"] = json!(5);
        assert!(PollAnswer::read(200, with_error).is_err());
        assert!(PollAnswer::read(400, tokens()).is_err());
        assert!(PollAnswer::read(200, tokens()).is_ok());
    }

    #[test]
    fn a_token_may_be_long_and_hold_any_mark_but_no_space() {
        let long = format!("ghu_{}.{}", "a".repeat(2000), "b-_~".repeat(100));
        assert!(is_token(&long, "ghu_"));
        for wrong in [
            "ghu_made up token",
            "ghs_madeuptoken",
            "ghu_short",
            "ghu_madeup\ntoken",
        ] {
            assert!(!is_token(wrong, "ghu_"), "{wrong}");
        }
        assert!(!is_token(
            &format!("ghu_{}", "a".repeat(LONGEST_TOKEN)),
            "ghu_"
        ));
    }

    #[test]
    fn only_githubs_verification_page_and_a_plain_user_code_are_accepted() {
        let with = |key: &str, value: Value| {
            let mut reply = codes();
            reply[key] = value;
            DeviceCodes::read(200, reply)
        };
        assert!(DeviceCodes::read(200, codes()).is_ok());
        assert!(DeviceCodes::read(404, codes()).is_err());
        for (key, value) in [
            (
                "verification_uri",
                json!("https://other.example/login/device"),
            ),
            ("user_code", json!("AB12-\x1b[0m")),
            ("expires_in", json!(0)),
            ("interval", json!(3601)),
        ] {
            assert!(with(key, value).is_err(), "{key}");
        }
    }

    #[test]
    fn githubs_own_words_about_an_error_are_not_shown() {
        let secret = json!({"error": "made-up-secret", "error_description": "made-up-secret"});
        assert!(matches!(PollAnswer::read(400, secret), Err(why) if why == UNEXPECTED));
        let off = json!({"error": "device_flow_disabled"});
        let why = DeviceCodes::read(400, off).err().unwrap();
        assert!(why.contains("disabled for the Halter GitHub App"), "{why}");
    }
}
