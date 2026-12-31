//! What a push asks of the server that holds the repository, which is GitHub.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::future::Future;
use std::pin::Pin;

/// A question to the server that is under way.
pub type Asking<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A repository as the server has it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerView {
    /// Its owner and name, such as `acme/shop`, as the server writes them.
    pub repository: String,
    /// The branch that the server shows first, such as `main`.
    pub default_branch: String,
    /// The commit that each branch is at.
    pub branches: BTreeMap<String, String>,
}

/// The commits that one side of a comparison has and the other has not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlyThere {
    /// How many there are.
    pub count: u32,
    /// The ones that the server listed, which are not all when there are many.
    pub commits: Vec<ServerCommit>,
}

/// A commit on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerCommit {
    /// Its id.
    pub id: String,
    /// Who wrote it, by the name that the server knows or the one in the commit.
    pub author: String,
    /// Whether that is the account that Halter pushes as.
    pub is_by_the_user: bool,
    /// The first line of its message.
    pub title: String,
}

/// One branch to move, with the objects that the server lacks for it.
#[derive(Clone, PartialEq, Eq)]
pub struct PushOrder {
    /// The repository, as [`ServerView::repository`] gives it.
    pub repository: String,
    /// The branch.
    pub branch: String,
    /// The commit that the branch is at, or none when it is new. The server refuses the push when that
    /// is no longer so.
    pub from: Option<String>,
    /// The commit that the branch is to be at.
    pub to: String,
    /// The objects, in git's own format.
    pub pack: Vec<u8>,
}

impl Debug for PushOrder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut shown = formatter.debug_struct("PushOrder");
        shown
            .field("repository", &self.repository)
            .field("branch", &self.branch)
            .field("from", &self.from)
            .field("to", &self.to)
            .finish_non_exhaustive()
    }
}

/// How a push ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pushed {
    /// The branch is at the new commit.
    Done,
    /// The server left everything as it was.
    Refused {
        /// What it said, as a sentence.
        why: String,
    },
    /// Nothing reached the server.
    NotSent {
        /// The reason as a sentence.
        why: String,
    },
    /// The server may have moved the branch.
    NoAnswer {
        /// The reason as a sentence.
        why: String,
    },
}

/// The server, asked as the account that the user signed in with.
///
/// A push relies on this:
/// - No error text and no `Debug` output holds the sign-in.
/// - Every question ends by itself within a minute, and a push within five.
/// - A push that may have reached the server is never answered as [`Pushed::NotSent`]. It is sent
///   once.
/// - Dropping a future gives the question up.
pub trait PushServer: Debug + Send + Sync {
    /// The repository `repository` as it is now. Fails with the reason as a sentence.
    fn view<'a>(&'a self, repository: &'a str) -> Asking<'a, Result<ServerView, String>>;

    /// The commits below `there` that are not below `here`, both commits that the server has, or none
    /// when the two share no commit at all. The oldest comes first. Fails with the reason as a
    /// sentence.
    fn only_there<'a>(
        &'a self,
        repository: &'a str,
        there: &'a str,
        here: &'a str,
    ) -> Asking<'a, Result<Option<OnlyThere>, String>>;

    /// Moves the branch of `order`.
    fn push(&self, order: PushOrder) -> Asking<'_, Pushed>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_debug_text_of_a_push_leaves_the_files_out() {
        let order = PushOrder {
            repository: "acme/shop".to_owned(),
            branch: "fix".to_owned(),
            from: None,
            to: "a".repeat(40),
            pack: b"what the files hold".to_vec(),
        };
        let shown = format!("{order:?}");
        assert!(shown.contains("acme/shop"), "{shown}");
        assert!(!shown.contains("pack"), "{shown}");
    }
}
