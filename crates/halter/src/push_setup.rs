//! Which sessions get the tool that pushes to GitHub.

use std::sync::Arc;

use halter_core::added_tool::{AddedTool, ToolRunner};
use halter_core::checkpoint_store::git_program::find_git;
use halter_core::clock::SystemClock;
use halter_core::extensions::OfferedServer;
use halter_core::person_at::PersonAt;
use halter_core::policy::{Policy, ServerPlace};
use halter_core::push::push_tool::{PUSH, Pusher, push_tool};
use halter_core::resume::{ResumeDecision, StoppedSession, allows_an_open_call};
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::credentials::Credentials;
use crate::github_app::GitHubApp;
use crate::github_grant::SignIn;
use crate::github_push::GitHubPushes;
use crate::hosted_servers::refused_hosts;
use crate::mcp_servers::is_switched_off;

/// The tool for a new session under `policy`, or none when Halter adds no sandbox, nobody is there who
/// can be asked about a push, or the project's GitHub server is not among the servers `offered` in the
/// session.
pub(crate) fn push_for_a_new_session(
    policy: &Policy,
    offered: &[OfferedServer],
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    person: &PersonAt,
) -> Option<AddedTool> {
    sandbox.filter(|_| can_be_asked(person))?;
    to_github(policy, offered, credentials)
}

/// Whether `tool` pushes with the sign-in of the MCP server `name`.
pub(crate) fn pushes_by(tool: &AddedTool, name: &str) -> bool {
    matches!(&tool.runner, ToolRunner::Push(pusher) if pusher.signed_in_by == name)
}

/// The tool that the session `stopped` can still use when it goes on with `decision`. One that began
/// without it gets none, since its model was never told of it. Neither does one whose GitHub server is
/// off now, so not among those `offered`.
pub(crate) fn push_for_a_resume(
    (policy, offered): (&Policy, &[OfferedServer]),
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    stopped: &StoppedSession,
    person: &PersonAt,
    decision: Option<&ResumeDecision>,
) -> Option<AddedTool> {
    let had_it = stopped
        .manifest()
        .tools
        .iter()
        .any(|spec| spec.name == PUSH);
    let is_used = can_be_asked(person) || allows_an_open_call(PUSH, stopped.lines(), decision);
    sandbox.filter(|_| had_it && is_used)?;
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

/// Whether `person` can be shown a question about a push.
fn can_be_asked(person: &PersonAt) -> bool {
    match person {
        PersonAt::Terminal | PersonAt::Editor(_) => true,
        PersonAt::Nowhere | PersonAt::PerhapsEditor(_) => false,
    }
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

    #[test]
    fn a_session_that_is_given_github_pushes_with_that_server_alone() {
        let home = Home::new();
        let credentials = Credentials::with_store(Some(home.store()));
        let policy = with_github(ToolWord::Free, &["github"]);
        // The user did not approve the server, or a change to it.
        assert!(to_github(&policy, &[], &credentials).is_none());
        let push = to_github(&policy, &offered(), &credentials).unwrap();
        assert!(pushes_by(&push, "github"));
        assert!(!pushes_by(&push, "docs"));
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
    async fn a_new_session_pushes_only_from_a_sandbox_and_with_somebody_to_ask() {
        let home = Home::new();
        let credentials = Credentials::with_store(Some(home.store()));
        let policy = with_github(ToolWord::Free, &["github"]);
        let sandbox = sandbox(&home);
        let has_it = |sandbox, person| {
            push_for_a_new_session(&policy, &offered(), sandbox, &credentials, person).is_some()
        };
        assert!(has_it(Some(&sandbox), &PersonAt::Terminal));
        assert!(!has_it(Some(&sandbox), &PersonAt::Nowhere));
        assert!(!has_it(None, &PersonAt::Terminal));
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
        let (yes, no) = (decided(Decision::Allowed), decided(Decision::Refused));
        let has_it = |stopped: &StoppedSession, person, decision| {
            let sandbox = Some(&sandbox);
            let policy = (&policy, &offered()[..]);
            push_for_a_resume(policy, sandbox, &credentials, stopped, person, decision).is_some()
        };
        let stopped = stopped_at_a_push(&home, &["shell", PUSH]);
        assert!(has_it(&stopped, &PersonAt::Terminal, None));
        assert!(has_it(&stopped, &PersonAt::Nowhere, Some(&yes)));
        assert!(!has_it(&stopped, &PersonAt::Nowhere, Some(&no)));
        assert!(!has_it(&stopped, &PersonAt::Nowhere, None));
        drop(stopped);
        let never_told = stopped_at_a_push(&home, &["shell"]);
        assert!(!has_it(&never_told, &PersonAt::Terminal, Some(&yes)));
    }

    #[test]
    fn an_editor_that_may_answer_by_itself_is_nobody_to_ask() {
        assert!(can_be_asked(&PersonAt::Terminal));
        assert!(!can_be_asked(&PersonAt::Nowhere));
        assert!(!can_be_asked(&PersonAt::PerhapsEditor(
            "an editor".to_owned()
        )));
    }
}
