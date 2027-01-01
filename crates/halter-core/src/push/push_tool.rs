//! The tool with which the model has Halter push a branch.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::added_tool::{AddedTool, OwnTool, ToolRunner};
use crate::event::CalledServer;
use crate::push::push_server::PushServer;
use crate::tool::ToolSpec;
use crate::tool_word::ToolWord;
use crate::unseen_characters::first_unseen;

/// The name the model calls the tool by.
pub const PUSH: &str = "push";

/// How long the sending may take.
const CALL_LIMIT: Duration = Duration::from_mins(5);

/// The result of a call in a session where nobody can be asked about it.
pub(crate) const REFUSED_NOBODY_TO_PUSH: &str = "Halter refused this call: only the user can say \
    yes to this push, and nobody answers questions in this session. Nothing was sent. Leave the \
    commits on the branch and tell the user.";

/// A push as the model asks for it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PushInput {
    /// The branch, here and on GitHub.
    pub(crate) branch: String,
    /// The remote to push to.
    #[serde(default = "usual_remote")]
    pub(crate) remote: String,
    /// Whether commits on GitHub may be erased.
    #[serde(default)]
    pub(crate) force: bool,
}

/// What a call to the tool `name` with `input` did to GitHub, in the form of a call to a server, or none
/// when it is no push.
pub(crate) fn push_as_a_server_call(name: &str, input: &Value) -> Option<CalledServer> {
    let asked = (name == PUSH).then(|| PushInput::read(input).ok())??;
    Some(CalledServer {
        name: "GitHub".to_owned(),
        tool: format!("push of {} to {}", asked.branch, asked.remote),
        host: Some("github.com".to_owned()),
    })
}

fn usual_remote() -> String {
    "origin".to_owned()
}

impl PushInput {
    /// What `input` asks for, or what is wrong with it.
    pub(crate) fn read(input: &Value) -> Result<PushInput, String> {
        let asked = PushInput::deserialize(input).map_err(|error| error.to_string())?;
        for (what, name) in [("branch", &asked.branch), ("remote", &asked.remote)] {
            if !is_plain_name(name) {
                return Err(format!(
                    "`{what}` is {name:?}, and it has to be the plain name of a {what}"
                ));
            }
        }
        Ok(asked)
    }
}

/// Whether git takes `name` for a branch and a remote, and every character of it shows.
fn is_plain_name(name: &str) -> bool {
    let is_part = |part: &str| {
        let ending = Path::new(part).extension();
        let ends_well = !part.ends_with('.') && ending.is_none_or(|ending| ending != "lock");
        !part.is_empty() && !part.starts_with('.') && ends_well
    };
    name.len() <= 200
        && first_unseen(name).is_none()
        && !name.starts_with(['-', '+'])
        && !name.starts_with("refs/")
        && name != "HEAD"
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains([' ', '~', '^', ':', '?', '*', '[', '\\', '\n', '\t'])
        && name.split('/').all(is_part)
}

/// The repository on GitHub that `address` leads to, such as `acme/shop`, or none when it leads
/// elsewhere.
pub(crate) fn github_repository(address: &str) -> Option<String> {
    let rest = [
        "https://github.com/",
        "ssh://git@github.com/",
        "ssh://git@ssh.github.com:443/",
        "git@github.com:",
    ]
    .iter()
    .find_map(|start| address.strip_prefix(start))
    .or_else(|| {
        // A user's name before the host, as git's credential helpers want it.
        let (user, rest) = address.strip_prefix("https://")?.split_once('@')?;
        let rest = rest.strip_prefix("github.com/")?;
        (!user.contains('/')).then_some(rest)
    })?;
    let rest = rest.trim_end_matches('/');
    let (owner, name) = rest.strip_suffix(".git").unwrap_or(rest).split_once('/')?;
    let is_name = |name: &str| {
        !name.is_empty()
            && !matches!(name, "." | "..")
            && name.len() <= 100
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    (is_name(owner) && is_name(name)).then(|| format!("{owner}/{name}"))
}

/// What a session pushes with.
#[derive(Debug, Clone)]
pub struct Pusher {
    /// The git program that reads the project.
    pub git: PathBuf,
    /// The name of the MCP server whose sign-in it uses. Without that server it does not push.
    pub signed_in_by: String,
    /// The server, asked as the user's account.
    pub server: Arc<dyn PushServer>,
}

/// What the model is told of the tool.
pub(crate) fn tool_spec() -> ToolSpec {
    let mut input_schema = json!({
        "type": "object",
        "properties": {
            "branch": {
                "type": "string",
                "description": "The local branch. It gets the same name on GitHub."
            },
            "remote": {
                "type": "string",
                "description": "The Git remote that names the GitHub repository. Default: origin."
            },
            "force": {
                "type": "boolean",
                "description": "Whether the push may erase commits that are on GitHub and not in \
                    the local branch. Set it only when the user asked for a forced push."
            }
        },
        "required": ["branch"],
        "additionalProperties": false
    });
    // A request's hash covers the bytes of the specs, so their fields have one order.
    input_schema.sort_all_objects();
    ToolSpec {
        name: PUSH.to_owned(),
        description:
            "Push the commits of one local branch to GitHub. `git push` in the shell fails, \
            since commands never get the user's login. Use this when the user wants the commits on \
            GitHub. The user may be asked first. It runs no pre-push hook and sends no Git LFS \
            files."
                .to_owned(),
        input_schema,
    }
}

/// The tool for a session that pushes with `pusher`.
pub fn push_tool(pusher: Pusher) -> AddedTool {
    AddedTool {
        spec: tool_spec(),
        server: None,
        own: Some(OwnTool::Push),
        word: ToolWord::Ask,
        writes_workspace: false,
        limit: CALL_LIMIT,
        runner: ToolRunner::Push(Arc::new(pusher)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_leads_to_a_repository_on_github_or_to_none() {
        for address in [
            "https://github.com/acme/shop",
            "https://github.com/acme/shop.git",
            "https://github.com/acme/shop/",
            "https://sam@github.com/acme/shop.git",
            "git@github.com:acme/shop.git",
            "ssh://git@github.com/acme/shop.git",
            "ssh://git@ssh.github.com:443/acme/shop.git",
        ] {
            let repository = github_repository(address);
            assert_eq!(repository.as_deref(), Some("acme/shop"), "{address}");
        }
        let dotted = github_repository("https://github.com/acme/.github.git");
        assert_eq!(dotted.as_deref(), Some("acme/.github"));
        for address in [
            "https://gitlab.com/acme/shop.git",
            "https://github.com.example/acme/shop",
            "https://example.com/@github.com/acme/shop",
            "http://github.com/acme/shop",
            "https://github.com/acme",
            "https://github.com/acme/shop/issues",
            "https://github.com/acme/..",
            "https://github.com/acme/shop?x=1",
            "../shop",
        ] {
            assert_eq!(github_repository(address), None, "{address}");
        }
    }

    #[test]
    fn a_push_names_a_plain_branch() {
        let read = |branch: &str| PushInput::read(&json!({"branch": branch}));
        for branch in ["feature-x", "sam/fix-1.2", "main", "für-morgen"] {
            let asked = read(branch).unwrap();
            assert_eq!((asked.remote.as_str(), asked.force), ("origin", false));
        }
        for branch in [
            "",
            "-x",
            "a b",
            "x:main",
            "+main",
            "HEAD",
            "refs/heads/main",
            "a..b",
            "a//b",
            "a/.b",
            "a.lock",
            "main\u{200b}",
            "x\ny",
        ] {
            assert!(read(branch).is_err(), "{branch:?}");
        }
        assert!(PushInput::read(&json!({"branch": "x", "remote": "a b"})).is_err());
        assert!(PushInput::read(&json!({"branch": "x", "tags": true})).is_err());
    }
}
