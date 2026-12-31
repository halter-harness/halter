//! What the settings page shows of GitHub's guided setup and of the sign-in it keeps.

use halter_core::policy::{GITHUB_SERVER, Policy, ServerPlace};
use halter_core::when_asked::WhenAsked;

use super::{InForce, OnReturn, Row, Sheet, Table};
use crate::github_app::GitHubApp;
use crate::github_setup::{Connection, Draft};
use crate::page_lines::safe;

/// What a key on the page asks of the GitHub setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitHubAsk {
    /// To use the stored sign-in, or to sign in where there is none that works.
    Connect,
    /// To sign in anew, also while a sign-in is stored.
    SignInAgain,
    /// To forget the stored sign-in.
    Forget,
    /// To open the page at this address, where the user chooses repositories.
    ChooseRepositories(String),
    /// To look whether the account and the app can reach a repository together.
    CheckRepositories(Box<RepositoryStep>),
    /// To look at the account's tools.
    Review(Box<RepositoryStep>),
    /// To keep the user's yes to these tools and turn them on in this project.
    Enable(Box<Draft>),
}

/// What the page shows next in the setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitHubStep {
    Repositories(Box<RepositoryStep>),
    Review(Box<Draft>),
    Outcome(GitHubOutcome),
}

/// The step in which the user lets the app reach repositories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepositoryStep {
    pub(crate) connection: Connection,
    pub(crate) installation_url: String,
    pub(crate) access: RepositoryAccess,
}

/// What is known of the repositories that the account and the app can reach together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RepositoryAccess {
    NotChecked,
    NotFound,
    Verified(String),
    CheckFailed(String),
}

impl From<Result<Option<String>, String>> for RepositoryAccess {
    fn from(result: Result<Option<String>, String>) -> Self {
        match result {
            Ok(Some(repository)) => Self::Verified(repository),
            Ok(None) => Self::NotFound,
            Err(why) => Self::CheckFailed(why),
        }
    }
}

impl RepositoryStep {
    pub(crate) fn new(connection: Connection, installation_url: String) -> Self {
        Self {
            connection,
            installation_url,
            access: RepositoryAccess::NotChecked,
        }
    }

    pub(super) fn next_row(&self) -> usize {
        usize::from(matches!(self.access, RepositoryAccess::Verified(_)))
    }

    pub(super) fn rows(&self) -> Vec<Row> {
        let about = self.words();
        let choose = repository_link_row(about.clone(), self.installation_url.clone());
        let verified = matches!(self.access, RepositoryAccess::Verified(_));
        let (name, does, then) = if verified {
            (
                "Continue",
                "continue to project setup",
                GitHubAsk::Review(Box::new(self.clone())),
            )
        } else {
            (
                "Check repository access",
                "check access on GitHub",
                GitHubAsk::CheckRepositories(Box::new(self.clone())),
            )
        };
        vec![choose, row(name, about, does, OnReturn::GitHub(then))]
    }

    fn words(&self) -> Vec<String> {
        let status = match &self.access {
            RepositoryAccess::NotChecked => {
                "After saving on GitHub, come back and choose Check repository access.".to_owned()
            }
            RepositoryAccess::NotFound => {
                "GitHub hasn't granted access to any repositories yet.".to_owned()
            }
            RepositoryAccess::Verified(name) => format!(
                "Repository access verified, for example: {}. If you need another repo, choose it \
                 on GitHub first.",
                safe(name)
            ),
            RepositoryAccess::CheckFailed(why) => safe(why),
        };
        vec![
            format!("Signed in as @{}. {status}", self.connection.login()),
            "On GitHub, choose your account or organization, pick Only select repositories, and \
             save. An organization owner may need to approve the request."
                .to_owned(),
            self.installation_url.clone(),
        ]
    }
}

fn repository_link_row(about: Vec<String>, installation_url: String) -> Row {
    row(
        "Choose repositories on GitHub",
        about,
        "open GitHub in your browser",
        OnReturn::GitHub(GitHubAsk::ChooseRepositories(installation_url)),
    )
}

fn row(name: &str, about: Vec<String>, does: &str, then: OnReturn) -> Row {
    Row {
        name: name.to_owned(),
        value: String::new(),
        more: Vec::new(),
        about,
        does: does.to_owned(),
        then,
        removes: None,
    }
}

pub(super) fn table_of(row: Row) -> Vec<Table> {
    vec![Table {
        headings: Vec::new(),
        rows: vec![row],
    }]
}

/// What the setup came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitHubOutcome {
    /// The open session can use it.
    Ready,
    /// The open session gets it with its next prompt.
    NextPrompt,
    /// Only a new session gets it, for this reason where there is one to tell.
    NeedsNewSession(Option<String>),
    /// There is no sign-in, for the reason `why`. Return tries `retry`.
    SignInFailed { why: String, retry: GitHubAsk },
    /// The user is signed in and GitHub is not on, for this reason.
    EnableFailed(String),
}

impl GitHubOutcome {
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Ready | Self::NextPrompt | Self::NeedsNewSession(_) => "GitHub enabled",
            Self::SignInFailed { .. } => "Could not connect to GitHub",
            Self::EnableFailed(_) => "Could not enable GitHub",
        }
    }

    pub(super) fn failed(&self) -> bool {
        matches!(self, Self::SignInFailed { .. } | Self::EnableFailed(_))
    }

    pub(super) fn action(&self) -> Row {
        let done = |words: &str| row("Done", vec![words.to_owned()], "go back", OnReturn::Back);
        match self {
            Self::Ready => {
                done("GitHub is enabled for this project and ready to use in this session.")
            }
            Self::NextPrompt => done(
                "GitHub is enabled for this project. It will be available on your next prompt.",
            ),
            Self::NeedsNewSession(why) => {
                let words = "GitHub is enabled for this project. Start a new session to use it.";
                let why = why.iter().map(|why| safe(why));
                row(
                    "Start a new session",
                    [words.to_owned()].into_iter().chain(why).collect(),
                    "start a new session",
                    OnReturn::StartNewSession,
                )
            }
            Self::SignInFailed { why, retry } => row(
                "Try again",
                vec![safe(why)],
                "try to sign in again",
                OnReturn::GitHub(retry.clone()),
            ),
            Self::EnableFailed(why) => row(
                "Try again",
                vec![safe(why)],
                "go back a step",
                OnReturn::Back,
            ),
        }
    }
}

/// Whether the policy file has GitHub's server with a sign-in that Halter keeps.
fn is_managed(policy: &Policy, name: &str) -> bool {
    let server = policy.extensions.servers.get(name);
    server.is_some_and(|server| matches!(server.place, ServerPlace::GitHub { .. }))
}

/// What the page of the server `name` has besides what every server's has: nothing, unless it is
/// GitHub's. A sign-in that is gone or no longer works can be replaced here.
pub(super) fn sign_in_table(policy: &Policy, name: &str, app: Option<&GitHubApp>) -> Option<Table> {
    if !is_managed(policy, name) {
        return None;
    }
    let mut rows = Vec::new();
    if let Some(url) = app.map(GitHubApp::installation_url) {
        let about = "Manage the repositories the app can access on GitHub.".to_owned();
        rows.push(repository_link_row(vec![about, url.clone()], url));
        rows.push(row(
            "Sign in again",
            vec![
                "Signs in to GitHub anew, for when GitHub no longer takes the sign-in or you want \
                 another account. It holds in every project."
                    .to_owned(),
            ],
            "sign in to GitHub again",
            OnReturn::GitHub(GitHubAsk::SignInAgain),
        ));
    }
    rows.push(row(
        "Forget GitHub sign-in",
        vec![
            "Halter deletes the sign-in from this machine. GitHub then works in no project until \
             you sign in again. To take the app's access away as well, remove it in your settings \
             on GitHub."
                .to_owned(),
        ],
        "forget the GitHub sign-in",
        OnReturn::GitHub(GitHubAsk::Forget),
    ));
    Some(Table {
        headings: Vec::new(),
        rows,
    })
}

/// GitHub's row where the user picks a server to add.
pub(super) fn picker_row(policy: &Policy) -> Row {
    let is_on = policy.extensions.project_servers.contains(GITHUB_SERVER);
    if is_on && is_managed(policy, GITHUB_SERVER) {
        let about = "GitHub is already enabled for this project. Manage it under MCP servers.";
        let manage = OnReturn::Open(Sheet::Server(GITHUB_SERVER.to_owned()));
        let mut enabled = row("GitHub", vec![about.to_owned()], "manage GitHub", manage);
        "Enabled".clone_into(&mut enabled.value);
        return enabled;
    }
    row(
        "GitHub",
        vec![
            "Read and update issues and pull requests. Halter opens GitHub to sign in.".to_owned(),
        ],
        "sign in with GitHub",
        OnReturn::GitHub(GitHubAsk::Connect),
    )
}

/// The one row of the review, with what a yes to `draft` means.
pub(super) fn review_row(draft: &Draft, in_force: &InForce) -> Row {
    let mut words = vec![format!(
        "Signed in as @{}. GitHub controls which repositories and actions this account can access.",
        draft.login()
    )];
    words.extend(draft.beyond_this_project());
    words.push(draft.summary());
    words.push("Tool arguments go to GitHub. Tool results can be read by the model.".to_owned());
    if matches!(in_force.when_asked, WhenAsked::Allow | WhenAsked::Bypass) {
        words.push("This session allows gated calls without asking you.".to_owned());
    } else if in_force.when_asked == WhenAsked::Refuse {
        words.push("This session refuses gated calls without asking you.".to_owned());
    }
    if let Some(cost) = &in_force.uncached_once {
        words.push(format!(
            "One model request may read the conversation without the cache: {cost}."
        ));
    }
    row(
        "Enable for this project",
        words,
        "enable GitHub for this project",
        OnReturn::GitHub(GitHubAsk::Enable(Box::new(draft.clone()))),
    )
}
