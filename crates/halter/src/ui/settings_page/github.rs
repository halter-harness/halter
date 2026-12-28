//! What GitHub setup shows after sign-in or project activation finishes.

use super::{OnReturn, Row};
use crate::github_setup::Connection;
use crate::page_lines::safe;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepositoryStep {
    pub(crate) connection: Connection,
    pub(crate) installation_url: String,
    pub(crate) access: RepositoryAccess,
}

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
        let choose = repository_link_row(about.clone());
        let verified = matches!(self.access, RepositoryAccess::Verified(_));
        let (name, does, then) = if verified {
            (
                "Continue",
                "continue to project setup",
                OnReturn::ReviewGitHub,
            )
        } else {
            (
                "Check repository access",
                "check access on GitHub",
                OnReturn::CheckGitHubRepositories,
            )
        };
        vec![
            choose,
            Row {
                name: name.to_owned(),
                value: String::new(),
                more: Vec::new(),
                about,
                does: does.to_owned(),
                then,
                removes: None,
            },
        ]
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
                "Repository access verified, for example: {}. If you need another repo, choose it on GitHub first.",
                safe(name)
            ),
            RepositoryAccess::CheckFailed(why) => safe(why),
        };
        vec![
            format!("Signed in as @{}. {status}", self.connection.login()),
            "On GitHub, choose your account or organization, pick Only select repositories, and save. An organization owner may need to approve the request.".to_owned(),
            self.installation_url.clone(),
        ]
    }
}

pub(super) fn repository_link_row(about: Vec<String>) -> Row {
    Row {
        name: "Choose repositories on GitHub".to_owned(),
        value: String::new(),
        more: Vec::new(),
        about,
        does: "open GitHub in your browser".to_owned(),
        then: OnReturn::OpenGitHubInstallation,
        removes: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitHubOutcome {
    Ready,
    NextPrompt,
    NeedsNewSession(Option<String>),
    SignInFailed(String),
    EnableFailed(String),
}

impl GitHubOutcome {
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Ready | Self::NextPrompt | Self::NeedsNewSession(_) => "GitHub enabled",
            Self::SignInFailed(_) => "Could not connect to GitHub",
            Self::EnableFailed(_) => "Could not enable GitHub",
        }
    }

    pub(super) fn failed(&self) -> bool {
        matches!(self, Self::SignInFailed(_) | Self::EnableFailed(_))
    }

    pub(super) fn action(&self) -> Row {
        let (name, does, then, about) = match self {
            Self::Ready => (
                "Done",
                "back to MCP servers",
                OnReturn::Back,
                vec![
                    "GitHub is enabled for this project and ready to use in this session."
                        .to_owned(),
                ],
            ),
            Self::NextPrompt => (
                "Done",
                "back to MCP servers",
                OnReturn::Back,
                vec![
                    "GitHub is enabled for this project. It will be available on your next prompt."
                        .to_owned(),
                ],
            ),
            Self::NeedsNewSession(why) => {
                let mut about = vec![
                    "GitHub is enabled for this project. Start a new session to use it.".to_owned(),
                ];
                about.extend(why.iter().map(|why| safe(why)));
                (
                    "Start a new session",
                    "start a new session",
                    OnReturn::StartNewSession,
                    about,
                )
            }
            Self::SignInFailed(why) | Self::EnableFailed(why) => (
                "Try again",
                "retry GitHub setup",
                OnReturn::SignInGitHub,
                vec![safe(why)],
            ),
        };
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
}
