//! Which sessions get the tool that pushes to GitHub.

use std::sync::Arc;

use halter_core::added_tool::{AddedTool, ToolRunner};
use halter_core::checkpoint_store::git_program::find_git;
use halter_core::clock::SystemClock;
use halter_core::extensions::OfferedServer;
use halter_core::policy::{Policy, ServerPlace};
use halter_core::push::push_tool::{PUSH, Pusher, push_tool};
use halter_core::resume::{ResumeDecision, StoppedSession};
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::credentials::Credentials;
use crate::github_app::GitHubApp;
use crate::github_grant::SignIn;
use crate::github_push::GitHubPushes;
use crate::hosted_servers::refused_hosts;
use crate::mcp_servers::is_switched_off;
use crate::yes_to_own_step::YesToOwnStep;

/// The tool for a new session under `policy`, or none when Halter adds no sandbox, no yes to a push
/// can come, or the project's GitHub server is not among the servers `offered` in the session.
pub(crate) fn push_for_a_new_session(
    policy: &Policy,
    offered: &[OfferedServer],
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    yes: YesToOwnStep,
) -> Option<AddedTool> {
    sandbox.filter(|_| yes.can_come())?;
    to_github(policy, offered, credentials)
}

/// The tool for a session that is given the MCP server `name` while it goes on, or none when that one is
/// not the user's GitHub sign-in, which also pushes. Only at the terminal is something added to a
/// session, so a person is there.
pub(crate) fn push_by_an_added_server(
    policy: &Policy,
    offered: &[OfferedServer],
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    name: &str,
) -> Option<AddedTool> {
    let push = push_for_a_new_session(policy, offered, sandbox, credentials, YesToOwnStep::CanCome);
    push.filter(
        |push| matches!(&push.runner, ToolRunner::Push(pusher) if pusher.signed_in_by == name),
    )
}

/// The tool that the session `stopped` can still use when it goes on with `decision`. One whose
/// GitHub server is off now, so not among those `offered`, gets none.
pub(crate) fn push_for_a_resume(
    (policy, offered): (&Policy, &[OfferedServer]),
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    stopped: &StoppedSession,
    yes: YesToOwnStep,
    decision: Option<&ResumeDecision>,
) -> Option<AddedTool> {
    sandbox.filter(|_| yes.keeps_the_tool(PUSH, stopped, decision))?;
    to_github(policy, offered, credentials)
}

/// The tool that pushes as the user who connected GitHub for the project, if one did.
fn to_github(
    policy: &Policy,
    offered: &[OfferedServer],
    credentials: &Credentials,
) -> Option<AddedTool> {
    let (server, connection) = github_of(policy)?;
    offered.iter().find(|offered| offered.name == server)?;
    let app = GitHubApp::of_this_build()?;
    let store = credentials.store()?;
    let sign_in = SignIn::of_this_user(connection, policy, store, SystemClock);
    Some(push_tool(Pusher {
        git: find_git().ok()?,
        signed_in_by: server.to_owned(),
        server: Arc::new(GitHubPushes::new(app, sign_in, refused_hosts(policy))),
    }))
}

/// The name of the project's GitHub server and the sign-in that it uses, if it has that server on.
fn github_of(policy: &Policy) -> Option<(&str, &str)> {
    let extensions = &policy.extensions;
    let servers = extensions.project_servers.iter();
    servers
        .filter_map(|name| extensions.servers.get_key_value(name))
        .filter(|(_, settings)| !is_switched_off(settings))
        .find_map(|(name, settings)| match &settings.place {
            ServerPlace::GitHub { connection } => Some((name.as_str(), connection.as_str())),
            ServerPlace::Local(_) | ServerPlace::Hosted { .. } => None,
        })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::time::Duration;

    use halter_core::approval::Decision;
    use halter_core::policy::{ExtensionSettings, ServerSettings};
    use halter_core::sandbox::file_rules::{SessionPaths, WorkspaceAccess};
    use halter_core::sandbox::session_sandbox::SandboxProgram;
    use halter_core::tool_word::ToolWord;
    use serde_json::{Value, json};

    use super::*;
    use crate::github_grant::tests::Home;

    /// A policy with GitHub, whose tool the user gave `word`, that is on in the projects `on`.
    fn with_github(word: ToolWord, on: &[&str]) -> Policy {
        let github = ServerSettings {
            place: ServerPlace::GitHub {
                connection: "made-up".to_owned(),
            },
            tools: BTreeMap::from([("list_issues".to_owned(), word)]),
            time_limit: Duration::from_secs(60),
        };
        Policy {
            extensions: ExtensionSettings {
                servers: BTreeMap::from([("github".to_owned(), github)]),
                project_servers: on
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect::<BTreeSet<_>>(),
                ..ExtensionSettings::default()
            },
            ..Policy::default()
        }
    }

    /// GitHub as a session has it that was given this server.
    fn offered() -> Vec<OfferedServer> {
        vec![OfferedServer {
            name: "github".to_owned(),
            pin_sha256: "a".repeat(64),
            tools: Vec::new(),
        }]
    }

    #[test]
    fn a_project_pushes_only_with_github_on_in_it() {
        let on = with_github(ToolWord::Free, &["github"]);
        assert_eq!(github_of(&on), Some(("github", "made-up")));
        for off in [
            with_github(ToolWord::Free, &[]),
            with_github(ToolWord::Off, &["github"]),
            Policy::default(),
        ] {
            assert_eq!(github_of(&off), None);
        }
    }

    #[tokio::test]
    async fn a_session_that_is_given_github_pushes_with_that_server_alone() {
        let home = Home::new();
        let credentials = Credentials::with_store(Some(home.store()));
        let policy = with_github(ToolWord::Free, &["github"]);
        let sandbox = sandbox(&home);
        let push = |offered: &[OfferedServer], name| {
            push_by_an_added_server(&policy, offered, Some(&sandbox), &credentials, name)
        };
        // The user did not approve the server, or a change to it.
        assert!(push(&[], "github").is_none());
        assert!(push(&offered(), "github").is_some());
        assert!(push(&offered(), "docs").is_none());
    }

    /// A sandbox for a project in `home`.
    fn sandbox(home: &Home) -> SessionSandbox {
        let folder = |name: &str| {
            let folder = home.0.join(name);
            fs::create_dir_all(&folder).unwrap();
            folder
        };
        let paths = SessionPaths {
            workspace: folder("project"),
            temp: folder(".halter/temp/made-up"),
            cache: folder(".halter/cache/project"),
            home: home.0.clone(),
            halter_home: folder(".halter"),
            sessions: folder(".halter/sessions"),
            outputs: folder(".halter/sessions/made-up/outputs"),
            skills: None,
            pages: None,
            profile: home.0.join(".halter/profile.toml"),
        };
        let program = SandboxProgram::Seatbelt {
            entry: std::env::current_exe().unwrap(),
        };
        let policy = Policy::default();
        SessionSandbox::new(program, &paths, &policy, &[], [], WorkspaceAccess::Writable).unwrap()
    }

    /// A session that began with `tools` and stopped with a question about the call `call_1` to push.
    fn stopped_at_a_push(home: &Home, tools: &[&str]) -> StoppedSession {
        const RECORD: &str = include_str!("../../halter-core/tests/fixtures/session_dates.jsonl");
        let mut lines: Vec<Value> = RECORD
            .lines()
            .take(4)
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        lines[0]["tools"] = tools
            .iter()
            .map(|name| json!({"name": name, "description": "", "input_schema": {}}))
            .collect();
        lines[3]["blocks"] =
            json!([{"type": "tool_call", "id": "call_1", "name": PUSH, "input": {}}]);
        lines.push(json!({
            "seq": 4, "parent": 3, "ts": lines[3]["ts"], "type": "approval_requested", "call_id": "call_1",
            "input_sha256": "", "question": {"kind": "tool_call", "name": PUSH, "findings": []},
        }));
        let sessions = home.0.join(".halter/sessions");
        let folder = sessions.join("example-session");
        fs::create_dir_all(&folder).unwrap();
        let lines: Vec<String> = lines.iter().map(Value::to_string).collect();
        fs::write(folder.join("record.jsonl"), lines.join("\n") + "\n").unwrap();
        StoppedSession::open(&sessions, "example-session").unwrap()
    }

    #[tokio::test]
    async fn a_new_session_pushes_only_from_a_sandbox_and_when_a_yes_can_come() {
        let home = Home::new();
        let credentials = Credentials::with_store(Some(home.store()));
        let policy = with_github(ToolWord::Free, &["github"]);
        let sandbox = sandbox(&home);
        let has_it = |sandbox, yes| {
            push_for_a_new_session(&policy, &offered(), sandbox, &credentials, yes).is_some()
        };
        assert!(has_it(Some(&sandbox), YesToOwnStep::CanCome));
        assert!(!has_it(Some(&sandbox), YesToOwnStep::CannotCome));
        assert!(!has_it(None, YesToOwnStep::CanCome));
    }

    #[tokio::test]
    async fn a_resume_pushes_only_with_the_tool_it_had_and_a_yes_that_can_come_or_came() {
        let home = Home::new();
        let credentials = Credentials::with_store(Some(home.store()));
        let policy = with_github(ToolWord::Free, &["github"]);
        let sandbox = sandbox(&home);
        let decided = |decision| ResumeDecision {
            call_id: "call_1".to_owned(),
            decision,
        };
        let (allowed, refused) = (decided(Decision::Allowed), decided(Decision::Refused));
        let has_it = |stopped: &StoppedSession, yes, decision| {
            let sandbox = Some(&sandbox);
            push_for_a_resume(
                (&policy, &offered()),
                sandbox,
                &credentials,
                stopped,
                yes,
                decision,
            )
            .is_some()
        };
        let stopped = stopped_at_a_push(&home, &["shell", PUSH]);
        assert!(has_it(&stopped, YesToOwnStep::CanCome, None));
        assert!(has_it(&stopped, YesToOwnStep::CannotCome, Some(&allowed)));
        assert!(!has_it(&stopped, YesToOwnStep::CannotCome, Some(&refused)));
        assert!(!has_it(&stopped, YesToOwnStep::CannotCome, None));
        drop(stopped);
        let never_told = stopped_at_a_push(&home, &["shell"]);
        assert!(!has_it(&never_told, YesToOwnStep::CanCome, Some(&allowed)));
    }
}
