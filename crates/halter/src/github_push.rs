//! GitHub as the server that a session's pushes go to, reached with the user's GitHub sign-in.

use std::fmt::Debug;
use std::time::Duration;

use futures_util::future::try_join_all;
use halter_core::clock::Clock;
use halter_core::push::push_server::{
    Asking, OnlyThere, PushOrder, PushServer, Pushed, ServerCommit, ServerView,
};
use halter_mcp::{HostedServer, NoReply, PlainRequest};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::git_wire::{Offer, order_bytes, read_offer, read_report};
use crate::github_app::GitHubApp;
use crate::github_grant::{Grant, SignIn};

/// How long GitHub may take to answer a question.
const ASK_LIMIT: Duration = Duration::from_secs(20);

/// How long GitHub may take for a push, which can send up to 100 MiB.
const PUSH_LIMIT: Duration = Duration::from_mins(5);

/// The longest answer to a question. A repository can have many thousand branches, and a comparison
/// lists the changed lines of up to 300 files.
const MOST_BYTES: usize = 64 * 1024 * 1024;

/// The longest report of a push.
const MOST_REPORT_BYTES: usize = 1024 * 1024;

/// How many commits of a comparison are on one page, which is the most that GitHub gives.
const COMMITS_ON_A_PAGE: u32 = 100;

/// The most pages of a comparison that are read.
const MOST_PAGES: u32 = 10;

/// The name that goes with an access token as the password.
const LOGIN_NAME: &str = "x-access-token";

/// GitHub, asked as the user who signed in.
#[derive(Debug)]
pub(crate) struct GitHubPushes<C> {
    app: GitHubApp,
    sign_in: SignIn<C>,
    refused_hosts: Vec<String>,
}

#[derive(Deserialize)]
struct Repository {
    full_name: String,
    default_branch: String,
}

#[derive(Deserialize)]
struct Comparison {
    ahead_by: u32,
    commits: Vec<ComparedCommit>,
}

#[derive(Deserialize)]
struct ComparedCommit {
    sha: String,
    /// The account on GitHub, where the commit's address belongs to one.
    author: Option<Author>,
    commit: CommitText,
}

#[derive(Deserialize)]
struct Author {
    id: Option<u64>,
    login: Option<String>,
}

#[derive(Deserialize)]
struct CommitText {
    message: String,
    author: Option<NamedAuthor>,
}

#[derive(Deserialize)]
struct NamedAuthor {
    name: String,
}

impl<C: Clock + Clone + Debug + 'static> GitHubPushes<C> {
    /// The pushes through `app` as `sign_in`. Nothing is sent to the `refused_hosts`.
    pub(crate) fn new(
        app: GitHubApp,
        sign_in: SignIn<C>,
        refused_hosts: Vec<String>,
    ) -> GitHubPushes<C> {
        GitHubPushes {
            app,
            sign_in,
            refused_hosts,
        }
    }

    async fn grant(&self) -> Result<Grant, String> {
        let current = self.sign_in.current().await;
        current
            .map(|(_, grant)| grant)
            .map_err(|why| why.to_string())
    }

    fn at(&self, address: &str, key: Option<&str>) -> Result<HostedServer, String> {
        HostedServer::new(address, key, &self.refused_hosts)
            .map_err(|problem| format!("Halter can't use GitHub: {problem}."))
    }

    /// What the API says at `path`, or none when there is nothing there.
    async fn read<T: DeserializeOwned>(
        &self,
        grant: &Grant,
        path: &str,
    ) -> Result<Option<T>, String> {
        let address = self.app.api_address(path);
        let host = self.at(&address, Some(grant.access_token()))?;
        let request = PlainRequest {
            login: None,
            accept: "application/vnd.github+json",
            body: None,
            limit: ASK_LIMIT,
            most_bytes: MOST_BYTES,
        };
        match host.ask(request).await.map_err(no_reply)? {
            (200, bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| "GitHub's answer can't be read.".to_owned()),
            (404, _) => Ok(None),
            (status, _) => Err(refusal(status)),
        }
    }

    async fn offer(&self, grant: &Grant, repository: &str) -> Result<Offer, String> {
        let path = format!("/{repository}.git/info/refs?service=git-receive-pack");
        let request = PlainRequest {
            login: Some((LOGIN_NAME, grant.access_token().to_owned())),
            accept: "application/x-git-receive-pack-advertisement",
            body: None,
            limit: ASK_LIMIT,
            most_bytes: MOST_BYTES,
        };
        let host = self.at(&self.app.page(&path), None)?;
        let (status, bytes) = host.ask(request).await.map_err(no_reply)?;
        if status != 200 {
            return Err(refusal(status));
        }
        read_offer(&bytes)
            .filter(|offer| offer.reports)
            .ok_or_else(|| "GitHub's list of branches can't be read.".to_owned())
    }

    async fn sent(&self, order: PushOrder) -> Pushed {
        let ready = self.grant().await.and_then(|grant| {
            let path = format!("/{}.git/git-receive-pack", order.repository);
            Ok((self.at(&self.app.page(&path), None)?, grant))
        });
        let (host, grant) = match ready {
            Ok(ready) => ready,
            Err(why) => return Pushed::NotSent { why },
        };
        let request = PlainRequest {
            login: Some((LOGIN_NAME, grant.access_token().to_owned())),
            accept: "application/x-git-receive-pack-result",
            body: Some((
                "application/x-git-receive-pack-request",
                order_bytes(&order),
            )),
            limit: PUSH_LIMIT,
            most_bytes: MOST_REPORT_BYTES,
        };
        match host.ask(request).await {
            Ok((200, bytes)) => read_report(&bytes, &order.branch),
            Ok((status @ 300..500, _)) => Pushed::Refused {
                why: refusal(status),
            },
            Err(why @ NoReply::NotConnected) => Pushed::NotSent { why: no_reply(why) },
            Ok(_) | Err(NoReply::Lost) => Pushed::NoAnswer {
                why: "GitHub gave no answer to the push.".to_owned(),
            },
        }
    }
}

/// Why GitHub answers a question about a push with `status`, as a sentence.
fn refusal(status: u16) -> String {
    match status {
        301 | 302 | 307 | 308 => {
            "The repository has another name on GitHub by now. Give the remote its new address."
                .to_owned()
        }
        401 => {
            "GitHub no longer takes the sign-in. The user can sign in again: open MCP servers in \
             /settings, then github."
                .to_owned()
        }
        403 => "GitHub doesn't let Halter write there. The account needs write access to the \
             repository, and Halter's app needs the permission to write contents, which the user \
             gives at https://github.com/settings/installations."
            .to_owned(),
        404 => NOT_REACHED.to_owned(),
        413 => "GitHub says the push is too large.".to_owned(),
        _ => format!("GitHub answered with the status {status}. Try again later."),
    }
}

const NOT_REACHED: &str = "GitHub shows Halter no such repository. It may be private, and then the \
    user has to choose it for Halter's app at https://github.com/settings/installations.";

fn no_reply(why: NoReply) -> String {
    match why {
        NoReply::NotConnected => "Halter couldn't connect to GitHub.".to_owned(),
        NoReply::Lost => "GitHub gave no whole answer.".to_owned(),
    }
}

fn server_commit(compared: ComparedCommit, user: u64) -> ServerCommit {
    let ComparedCommit {
        sha,
        author: account,
        commit,
    } = compared;
    let account = account.unwrap_or(Author {
        id: None,
        login: None,
    });
    let named = commit.author.map(|author| author.name);
    ServerCommit {
        id: sha,
        is_by_the_user: account.id == Some(user),
        author: account
            .login
            .or(named)
            .unwrap_or_else(|| "someone unnamed".to_owned()),
        title: commit.message.lines().next().unwrap_or_default().to_owned(),
    }
}

impl<C: Clock + Clone + Debug + 'static> PushServer for GitHubPushes<C> {
    fn view<'a>(&'a self, repository: &'a str) -> Asking<'a, Result<ServerView, String>> {
        Box::pin(async move {
            let grant = self.grant().await?;
            let path = format!("/repos/{repository}");
            let found: Option<Repository> = self.read(&grant, &path).await?;
            let Repository {
                full_name,
                default_branch,
            } = found.ok_or(NOT_REACHED)?;
            let offer = self.offer(&grant, &full_name).await?;
            Ok(ServerView {
                repository: full_name,
                default_branch,
                branches: offer.branches,
            })
        })
    }

    fn only_there<'a>(
        &'a self,
        repository: &'a str,
        there: &'a str,
        here: &'a str,
    ) -> Asking<'a, Result<Option<OnlyThere>, String>> {
        Box::pin(async move {
            let grant = self.grant().await?;
            let page = |number: u32| {
                let path = format!(
                    "/repos/{repository}/compare/{here}...{there}\
                     ?per_page={COMMITS_ON_A_PAGE}&page={number}"
                );
                let grant = &grant;
                async move { self.read::<Comparison>(grant, &path).await }
            };
            // It answers so for two commits that share none.
            let Some(Comparison {
                ahead_by,
                mut commits,
            }) = page(1).await?
            else {
                return Ok(None);
            };
            let pages = ahead_by.div_ceil(COMMITS_ON_A_PAGE).min(MOST_PAGES);
            // All at once, so that a long list takes no longer than the limit of one question.
            for more in try_join_all((2..=pages).map(page)).await? {
                commits.extend(more.into_iter().flat_map(|more| more.commits));
            }
            let user = grant.account.id;
            let commits = commits.into_iter();
            Ok(Some(OnlyThere {
                count: ahead_by,
                commits: commits.map(|commit| server_commit(commit, user)).collect(),
            }))
        })
    }

    fn push(&self, order: PushOrder) -> Asking<'_, Pushed> {
        Box::pin(self.sent(order))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::thread;

    use base64::Engine;
    use base64::prelude::BASE64_STANDARD;
    use halter_core::clock::ManualClock;
    use serde_json::{Value, json};

    use super::*;
    use crate::github_grant::tests::{Home, grant_of};

    /// GitHub on this machine: git itself takes the pushes to one repository, and the API says what a
    /// test gives it.
    #[derive(Clone)]
    struct GitServer {
        repository: PathBuf,
        api: Arc<Mutex<BTreeMap<String, (u16, Value)>>>,
        /// The status that a push gets in place of git's answer.
        refuses: Arc<Mutex<Option<u16>>>,
        at: String,
    }

    fn git(folder: &Path, arguments: &[&str], input: &[u8]) -> Vec<u8> {
        let mut child = Command::new("git")
            .current_dir(folder)
            .args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"])
            .args(arguments)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap().stdout
    }

    fn id(folder: &Path, name: &str) -> String {
        let printed = git(folder, &["rev-parse", "--verify", "-q", name], b"");
        String::from_utf8(printed).unwrap().trim().to_owned()
    }

    impl GitServer {
        fn new(folder: &Path) -> GitServer {
            let repository = folder.join("shop.git");
            fs::create_dir(&repository).unwrap();
            git(&repository, &["init", "-q", "--bare"], b"");
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let server = GitServer {
                repository,
                api: Arc::default(),
                refuses: Arc::default(),
                at: format!("http://{}", listener.local_addr().unwrap()),
            };
            let answering = server.clone();
            thread::spawn(move || {
                for connection in listener.incoming() {
                    answering.answer(connection.unwrap());
                }
            });
            server.says(
                "/repos/acme/shop",
                200,
                json!({"full_name": "acme/shop", "default_branch": "main"}),
            );
            server
        }

        fn says(&self, path: &str, status: u16, answer: Value) {
            self.api
                .lock()
                .unwrap()
                .insert(path.to_owned(), (status, answer));
        }

        fn answer(&self, connection: TcpStream) {
            let mut reader = BufReader::new(connection);
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let (mut length, mut login) = (0, String::new());
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                match line.trim().split_once(": ") {
                    Some(("content-length", value)) => length = value.parse().unwrap(),
                    Some(("authorization", value)) => login = value.to_owned(),
                    Some(_) => {}
                    None => break,
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let mut words = first.split(' ').skip(1);
            let path = words.next().unwrap();
            let basic = BASE64_STANDARD.encode("x-access-token:ghu_madeupaccess");
            let (status, answer) = if path.starts_with("/acme/shop.git/") {
                if login == format!("Basic {basic}") {
                    self.of_git(path, &body)
                } else {
                    (401, Vec::new())
                }
            } else if login == "Bearer ghu_madeupaccess" {
                let api = self.api.lock().unwrap();
                let (status, answer) = api.get(path).cloned().unwrap_or((404, json!({})));
                (status, answer.to_string().into_bytes())
            } else {
                (401, Vec::new())
            };
            let head = format!(
                "HTTP/1.1 {status} Made up\r\nconnection: close\r\ncontent-length: {}\r\n\r\n",
                answer.len()
            );
            let mut answered = head.into_bytes();
            answered.extend(answer);
            // The other side may have given up.
            let _ = reader.get_mut().write_all(&answered);
        }

        fn of_git(&self, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
            if path.ends_with("/info/refs?service=git-receive-pack") {
                let arguments = ["receive-pack", "--stateless-rpc", "--advertise-refs", "."];
                let mut answer = b"001f# service=git-receive-pack\n0000".to_vec();
                answer.extend(git(&self.repository, &arguments, b""));
                return (200, answer);
            }
            if let Some(status) = *self.refuses.lock().unwrap() {
                return (status, Vec::new());
            }
            let arguments = ["receive-pack", "--stateless-rpc", "."];
            (200, git(&self.repository, &arguments, body))
        }

        fn pushes(&self, home: &Home) -> GitHubPushes<ManualClock> {
            let app = GitHubApp::at("made-up-app", "halter-test", &self.at, &self.at).unwrap();
            let grant = grant_of(42);
            grant.save(&home.store(), None).unwrap();
            let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
            let sign_in = SignIn::new(
                &grant.connection,
                Some(app.clone()),
                home.store(),
                Vec::new(),
                clock,
            );
            GitHubPushes::new(app, sign_in, Vec::new())
        }
    }

    /// A project with two commits, and the pack that holds the `new` ones.
    struct Project(PathBuf);

    impl Project {
        fn new(folder: &Path) -> Project {
            let project = folder.join("project");
            fs::create_dir(&project).unwrap();
            git(&project, &["init", "-q", "-b", "fix"], b"");
            for title in ["Start", "Go on"] {
                let commit = ["commit", "-q", "--allow-empty", "-m", title];
                git(&project, &commit, b"");
            }
            Project(project)
        }

        fn order(&self, from: Option<String>, to: &str) -> PushOrder {
            let to = id(&self.0, to);
            let wanted = match &from {
                Some(from) => format!("{to}\n^{from}\n"),
                None => format!("{to}\n"),
            };
            PushOrder {
                repository: "acme/shop".to_owned(),
                branch: "fix".to_owned(),
                from,
                to,
                pack: git(
                    &self.0,
                    &["pack-objects", "--revs", "--stdout", "-q"],
                    wanted.as_bytes(),
                ),
            }
        }
    }

    #[tokio::test]
    async fn a_push_moves_the_branch_and_the_next_view_shows_it() {
        let home = Home::new();
        let server = GitServer::new(&home.0);
        let project = Project::new(&home.0);
        let pushes = server.pushes(&home);
        assert_eq!(pushes.view("acme/shop").await.unwrap().branches.len(), 0);

        let first = project.order(None, "fix~1");
        assert_eq!(pushes.push(first.clone()).await, Pushed::Done);
        let view = pushes.view("acme/shop").await.unwrap();
        assert_eq!(view.default_branch, "main");
        assert_eq!(
            view.branches,
            BTreeMap::from([("fix".to_owned(), first.to.clone())])
        );

        let second = project.order(Some(first.to), "fix");
        assert_eq!(pushes.push(second.clone()).await, Pushed::Done);
        assert_eq!(id(&server.repository, "refs/heads/fix"), second.to);
    }

    #[tokio::test]
    async fn a_push_from_an_old_view_of_the_branch_changes_nothing() {
        let home = Home::new();
        let server = GitServer::new(&home.0);
        let project = Project::new(&home.0);
        let pushes = server.pushes(&home);
        let newest = project.order(None, "fix");
        assert_eq!(pushes.push(newest.clone()).await, Pushed::Done);

        let late = PushOrder {
            from: Some(id(&project.0, "fix~1")),
            ..project.order(None, "fix~1")
        };
        let ended = pushes.push(late).await;

        assert!(matches!(ended, Pushed::Refused { .. }), "{ended:?}");
        assert_eq!(id(&server.repository, "refs/heads/fix"), newest.to);
    }

    #[tokio::test]
    async fn a_push_that_may_have_arrived_is_never_said_to_be_unsent() {
        let home = Home::new();
        let server = GitServer::new(&home.0);
        let project = Project::new(&home.0);
        let pushes = server.pushes(&home);
        let order = project.order(None, "fix");
        for (status, refused_since) in [
            (403, Some("write contents")),
            (404, Some("no such repository")),
            (413, Some("too large")),
            (500, None),
            (200, None),
        ] {
            *server.refuses.lock().unwrap() = Some(status);
            let ended = pushes.push(order.clone()).await;
            let fits = match &ended {
                Pushed::Refused { why } => refused_since.is_some_and(|says| why.contains(says)),
                Pushed::NoAnswer { .. } => refused_since.is_none(),
                Pushed::Done | Pushed::NotSent { .. } => false,
            };
            assert!(fits, "{status}: {ended:?}");
        }
    }

    #[tokio::test]
    async fn a_push_with_no_way_to_github_is_unsent() {
        let home = Home::new();
        let server = GitServer::new(&home.0);
        let project = Project::new(&home.0);
        let order = project.order(None, "fix");
        let mut pushes = server.pushes(&home);
        pushes.refused_hosts = vec!["127.0.0.1".to_owned()];
        let ended = pushes.push(order.clone()).await;
        assert!(matches!(ended, Pushed::NotSent { .. }), "{ended:?}");
        // Nothing listens there once the listener is gone.
        let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
        let gone = format!("http://{}", gone.unwrap());
        pushes.refused_hosts.clear();
        pushes.app = GitHubApp::at("made-up-app", "halter-test", &gone, &gone).unwrap();
        let ended = pushes.push(order).await;
        let Pushed::NotSent { why } = &ended else {
            panic!("{ended:?}");
        };
        assert!(why.contains("couldn't connect"), "{why}");
        assert!(!format!("{ended:?} {pushes:?}").contains("ghu_"));
    }

    #[tokio::test]
    async fn a_comparison_says_whose_commits_only_one_side_has() {
        let home = Home::new();
        let server = GitServer::new(&home.0);
        let pushes = server.pushes(&home);
        let commit = |sha: &str, account: Value, name: &str| {
            json!({
                "sha": sha,
                "author": account,
                "commit": {"message": "Add the cart\n\nWith a test.", "author": {"name": name}}
            })
        };
        let first_page = [
            commit("a", json!({"id": 42, "login": "example-42"}), "Example"),
            commit("b", json!({"id": 7, "login": "ana"}), "Ana"),
            commit("c", json!(null), "Ben"),
        ];
        let second_page = [commit("d", json!({}), "Cleo")];
        let compared = "/repos/acme/shop/compare/1111...2222?per_page=100";
        for (page, commits) in [(1, &first_page[..]), (2, &second_page)] {
            let answer = json!({"ahead_by": 120, "commits": commits});
            server.says(&format!("{compared}&page={page}"), 200, answer);
        }

        let found = pushes.only_there("acme/shop", "2222", "1111").await;

        let found = found.unwrap().unwrap();
        assert_eq!(found.count, 120);
        let said: Vec<_> = found
            .commits
            .iter()
            .map(|commit| {
                (
                    commit.id.as_str(),
                    commit.author.as_str(),
                    commit.is_by_the_user,
                )
            })
            .collect();
        let expected = [
            ("a", "example-42", true),
            ("b", "ana", false),
            ("c", "Ben", false),
            ("d", "Cleo", false),
        ];
        assert_eq!(said, expected);
        assert_eq!(found.commits[0].title, "Add the cart");
        // Two histories with nothing in common.
        let apart = pushes.only_there("acme/shop", "3333", "1111").await;
        assert_eq!(apart, Ok(None));
    }

    #[tokio::test]
    async fn a_repository_that_cannot_be_used_says_what_to_do() {
        let home = Home::new();
        let server = GitServer::new(&home.0);
        let pushes = server.pushes(&home);
        for (status, says) in [
            (301, "another name"),
            (401, "sign in again"),
            (403, "write contents"),
            (404, "no such repository"),
            (500, "status 500"),
        ] {
            server.says("/repos/acme/shop", status, json!({}));
            let why = pushes.view("acme/shop").await.unwrap_err();
            assert!(why.contains(says), "{status}: {why}");
        }
    }
}
