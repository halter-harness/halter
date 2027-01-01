//! The GitHub App that Halter signs in through, and the requests it makes of GitHub.

use halter_core::policy::GITHUB_MCP_URL;
use halter_mcp::HostedServer;
use serde_json::Value;

/// The public ID of Halter's own app. It is no secret.
const CLIENT_ID: &str = "Iv23liOdYuzp0WHT2Cae";

/// The name of Halter's own app in the address of its page on GitHub.
const SLUG: &str = "halter-harness";

/// The ID and the name of another app, for a build that signs in through that one.
const OTHER_APP: (Option<&str>, Option<&str>) = (
    option_env!("HALTER_GITHUB_CLIENT_ID"),
    option_env!("HALTER_GITHUB_APP_SLUG"),
);

const SITE: &str = "https://github.com";
const API: &str = "https://api.github.com";

/// The app and the addresses of the GitHub it is registered at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitHubApp {
    client_id: String,
    slug: String,
    site: String,
    api: String,
}

/// GitHub could not answer, or not now. The same request may work later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NoAnswer;

impl GitHubApp {
    /// The app this build signs in through, or none when it was made with another one that can't be
    /// used.
    pub(crate) fn of_this_build() -> Option<GitHubApp> {
        GitHubApp::of_a_build(OTHER_APP)
    }

    /// The `other` app where a build names one, and else Halter's own. An ID without its name, or a
    /// name without its ID, is no app: the two would belong to different ones.
    fn of_a_build(other: (Option<&str>, Option<&str>)) -> Option<GitHubApp> {
        let (client_id, slug) = match other {
            (None, None) => (CLIENT_ID, SLUG),
            (client_id, slug) => (client_id?, slug?),
        };
        GitHubApp::at(client_id, slug, SITE, API)
    }

    /// The app at the GitHub whose pages are at `site` and whose API is at `api`.
    pub(crate) fn at(client_id: &str, slug: &str, site: &str, api: &str) -> Option<GitHubApp> {
        let is_made_of = |text: &str, marks: &[u8]| {
            (1..=128).contains(&text.len())
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || marks.contains(&byte))
        };
        (is_made_of(client_id, b".-_") && is_made_of(slug, b"-")).then(|| GitHubApp {
            client_id: client_id.to_owned(),
            slug: slug.to_owned(),
            site: site.to_owned(),
            api: api.to_owned(),
        })
    }

    /// The public ID of Halter's own app.
    pub(crate) fn own_client_id() -> String {
        CLIENT_ID.to_owned()
    }

    /// The public ID of this app.
    pub(crate) fn client_id(&self) -> &str {
        &self.client_id
    }

    /// The page where a user chooses the repositories the app may reach.
    pub(crate) fn installation_url(&self) -> String {
        format!("{}/apps/{}/installations/new", self.site, self.slug)
    }

    /// The address of the site's page at `path`, which starts with a `/`.
    pub(crate) fn page(&self, path: &str) -> String {
        format!("{}{path}", self.site)
    }

    /// The address of the API's answer at `path`, which starts with a `/`.
    pub(crate) fn api_address(&self, path: &str) -> String {
        format!("{}{path}", self.api)
    }

    /// Fails with the reason, in a whole sentence, when the user's settings refuse a host that a
    /// sign-in needs.
    pub(crate) fn check_hosts(&self, refused_hosts: &[String]) -> Result<(), String> {
        [self.site.as_str(), &self.api, GITHUB_MCP_URL]
            .into_iter()
            .try_for_each(|url| HostedServer::new(url, None, refused_hosts).map(|_| ()))
            .map_err(|problem| format!("Halter can't use GitHub: {problem}."))
    }

    /// Posts `fields` with the app's ID to `path` of the site, and returns the status and the
    /// answer. Nothing is posted while the user's settings refuse the host.
    pub(crate) async fn post(
        &self,
        path: &str,
        fields: &[(&str, &str)],
        refused_hosts: &[String],
    ) -> Result<(u16, Value), NoAnswer> {
        let host = HostedServer::new(&format!("{}{path}", self.site), None, refused_hosts)
            .map_err(|_| NoAnswer)?;
        let id = [("client_id", self.client_id.as_str())];
        let fields: Vec<_> = id.into_iter().chain(fields.iter().copied()).collect();
        answered(host.post_form(&fields).await)
    }

    /// Reads `path` of the API as the user whose access token this is.
    pub(crate) async fn get(
        &self,
        path: &str,
        access_token: &str,
        refused_hosts: &[String],
    ) -> Result<(u16, Value), NoAnswer> {
        let url = format!("{}{path}", self.api);
        let host =
            HostedServer::new(&url, Some(access_token), refused_hosts).map_err(|_| NoAnswer)?;
        answered(host.get_json().await)
    }
}

/// An answer that says something of the request. One of a server in trouble, or that wants fewer
/// requests, doesn't.
fn answered<E>(reply: Result<(u16, Value), E>) -> Result<(u16, Value), NoAnswer> {
    reply
        .ok()
        .filter(|(status, _)| *status < 500 && *status != 429)
        .ok_or(NoAnswer)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::VecDeque;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use serde_json::json;

    use super::*;

    /// A stand-in for GitHub on this machine. It gives its answers in order, one to each request.
    /// A request without one gets a status that says GitHub is in trouble.
    #[derive(Debug, Clone)]
    pub(crate) struct FakeGitHub {
        pub(crate) app: GitHubApp,
        asked: Arc<Mutex<Vec<String>>>,
        answers: Arc<Mutex<VecDeque<(u16, Value)>>>,
    }

    impl FakeGitHub {
        pub(crate) fn new(answers: impl IntoIterator<Item = (u16, Value)>) -> FakeGitHub {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let at = format!("http://{}", listener.local_addr().unwrap());
            let fake = FakeGitHub {
                app: GitHubApp::at("made-up-app", "halter-test", &at, &at).unwrap(),
                asked: Arc::default(),
                answers: Arc::new(Mutex::new(answers.into_iter().collect())),
            };
            let shared = fake.clone();
            thread::spawn(move || {
                for connection in listener.incoming() {
                    let mut reader = BufReader::new(connection.unwrap());
                    let mut first = String::new();
                    reader.read_line(&mut first).unwrap();
                    let (mut length, mut token) = (0, String::new());
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).unwrap();
                        let line = line.trim();
                        if line.is_empty() {
                            break;
                        }
                        let (name, value) = line.split_once(": ").unwrap();
                        match name {
                            "content-length" => length = value.parse().unwrap(),
                            "authorization" => token = format!(" {value}"),
                            _ => {}
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    let path = first.trim().trim_end_matches(" HTTP/1.1");
                    let body = String::from_utf8(body).unwrap();
                    let asked = format!("{path} {body}{token}");
                    shared.asked.lock().unwrap().push(asked);
                    let answer = shared.answers.lock().unwrap().pop_front();
                    let (status, answer) = answer.unwrap_or((503, json!({})));
                    let answer = answer.to_string();
                    write!(
                        reader.get_mut(),
                        "HTTP/1.1 {status} Made up\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{answer}",
                        answer.len()
                    )
                    .unwrap();
                }
            });
            fake
        }

        /// What was asked so far: the method, the path, the form and the bearer token.
        pub(crate) fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    #[test]
    fn the_installation_page_stays_on_the_apps_page_on_github() {
        let page = |slug: &str| GitHubApp::at("Iv23.made-up", slug, SITE, API);
        assert_eq!(
            page("halter-test").unwrap().installation_url(),
            "https://github.com/apps/halter-test/installations/new"
        );
        for slug in ["", "../login", "a?b", "a%2fb", "a\\b", "a/b"] {
            assert_eq!(page(slug), None, "{slug}");
        }
        assert_eq!(GitHubApp::at("made up", "halter-test", SITE, API), None);
    }

    #[test]
    fn a_build_signs_in_through_halters_own_app_unless_it_names_another() {
        let own = GitHubApp::of_a_build((None, None)).unwrap();
        assert_eq!(
            own.installation_url(),
            "https://github.com/apps/halter-harness/installations/new"
        );
        let other = GitHubApp::of_a_build((Some("made-up-app"), Some("halter-test")));
        assert_eq!(
            other,
            GitHubApp::at("made-up-app", "halter-test", SITE, API)
        );
        assert_ne!(other, Some(own));
        for half in [(Some("made-up-app"), None), (None, Some("halter-test"))] {
            assert_eq!(GitHubApp::of_a_build(half), None);
        }
    }

    #[tokio::test]
    async fn a_server_in_trouble_gives_no_answer_and_a_refused_host_is_never_asked() {
        let github = FakeGitHub::new([
            (500, json!({"error": "made up"})),
            (429, json!({})),
            (403, json!({})),
        ]);
        for expected in [Err(NoAnswer), Err(NoAnswer), Ok((403, json!({})))] {
            let answer = github.app.get("/user", "ghu_madeup", &[]).await;
            assert_eq!(answer, expected);
        }

        let app = GitHubApp::at("made-up-app", "halter-test", SITE, API).unwrap();
        let refused = ["*".to_owned() + ".github.com", "github.com".to_owned()];
        assert_eq!(app.post("/login", &[], &refused).await, Err(NoAnswer));
        assert_eq!(
            app.get("/user", "ghu_madeup", &refused).await,
            Err(NoAnswer)
        );
        assert_eq!(app.check_hosts(&[]), Ok(()));
        for host in ["github.com", "api.github.com", "api.githubcopilot.com"] {
            let why = app.check_hosts(&[host.to_owned()]).unwrap_err();
            assert!(why.ends_with(&format!("refuses {host}.")), "{why}");
        }
    }
}
