//! GitHub's guided setup: review a draft in memory, then approve and activate it for the project.

use std::collections::BTreeMap;
use std::sync::Arc;

use halter_core::clock::Clock;
use halter_core::key_store::StoredKey;
use halter_core::pins::{Opening, Pin, PinnedTool};
use halter_core::policy::{
    ChangeOutcome, Policy, PolicyChange, ServerPlace, ServerSettings, offered_tool_name,
};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::tool_word::ToolWord;
use halter_mcp::{NoOffer, ServerTool, first_look};

use crate::credentials::Credentials;
use crate::github_sign_in::{GitHubServer, Grant};
use crate::listed_servers::listed_servers;
use crate::mcp_review::keep_yes;
use crate::mcp_servers::{check_sizes, size};
use crate::page_lines::safe;
use crate::pins_file::read_pins;
use crate::policy_settings::PolicySettings;

pub(crate) const NAME: &str = "github";

/// The policy and sign-in as they were before looking at the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Before {
    pub(crate) policy: Policy,
    previous: Option<(StoredKey, Grant)>,
    server: Option<ServerSettings>,
}

/// A signed-in account that has not yet been enabled for this project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Connection {
    before: Before,
    grant: Grant,
}

impl Connection {
    pub(crate) fn login(&self) -> &str {
        &self.grant.account.login
    }

    pub(crate) fn update_policy(&mut self, settings: &PolicySettings) -> Result<(), String> {
        let policy = settings.read().map_err(|error| error.to_string())?;
        if settings.sandbox == SandboxSetting::Outside
            || policy.sandbox == Some(SandboxSetting::Outside)
        {
            return Err("Set up GitHub from a project that runs in Halter's sandbox.".to_owned());
        }
        if policy.extensions.servers.get(NAME) != self.before.server.as_ref() {
            return Err(
                "The GitHub settings changed. Press Esc and open GitHub setup again.".to_owned(),
            );
        }
        self.before.policy = policy;
        Ok(())
    }

    pub(crate) async fn example_repository(&self) -> Result<Option<String>, String> {
        self.grant.example_repository(&self.before.policy).await
    }

    pub(crate) async fn review(self, clock: &impl Clock) -> Result<Draft, String> {
        self.before.review(self.grant, clock).await
    }
}

/// What the user reviews before giving the model any tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Draft {
    grant: Grant,
    previous: Option<StoredKey>,
    expected: Option<ServerSettings>,
    pin: Pin,
    opening: Opening,
    permissions: BTreeMap<String, ToolWord>,
}

impl Before {
    /// Resolves the project and managed credential without making a request or saving one.
    pub(crate) fn read(
        settings: &PolicySettings,
        credentials: &Credentials,
    ) -> Result<Self, String> {
        let policy = settings.read().map_err(|error| error.to_string())?;
        if settings.sandbox == SandboxSetting::Outside
            || policy.sandbox == Some(SandboxSetting::Outside)
        {
            return Err("Sign in from a project that runs in Halter's sandbox.".to_owned());
        }
        let server = policy.extensions.servers.get(NAME).cloned();
        if server
            .as_ref()
            .is_some_and(|server| !matches!(server.place, ServerPlace::GitHub { .. }))
        {
            return Err(
                "GitHub is already configured. Open github under MCP servers to manage it."
                    .to_owned(),
            );
        }
        let store = credentials
            .store()
            .cloned()
            .ok_or("Halter has nowhere to store the GitHub sign-in.")?;
        let previous = Grant::stored(&store)?;
        if let Some(ServerSettings {
            place: ServerPlace::GitHub { connection },
            ..
        }) = &server
        {
            if previous
                .as_ref()
                .is_none_or(|(_, grant)| &grant.connection != connection)
            {
                return Err("The saved GitHub connection is missing. Remove its old setup before connecting another account.".to_owned());
            }
        }
        Ok(Self {
            policy,
            previous,
            server,
        })
    }

    /// Reuses a valid sign-in from another project, refreshing it when necessary.
    pub(crate) async fn reuse(&mut self, credentials: &Credentials) -> Option<Grant> {
        let (_, grant) = self.previous.as_ref()?;
        let server = GitHubServer::new(
            &grant.connection,
            Arc::new(self.policy.clone()),
            credentials,
        )
        .ok()?;
        let (key, grant) = server.get().await.ok()?;
        self.previous = Some((key, grant.clone()));
        Some(grant)
    }

    pub(crate) fn connected(self, mut grant: Grant) -> Result<Connection, String> {
        if let Some((_, prior)) = &self.previous {
            if grant.account.id != prior.account.id {
                return Err("The browser authorized a different GitHub account. Sign in with the account already connected to Halter.".to_owned());
            }
            grant.connection.clone_from(&prior.connection);
        }
        Ok(Connection {
            before: self,
            grant,
        })
    }

    /// Looks at this account's tools without saving a credential or enabling anything.
    async fn review(self, grant: Grant, clock: &impl Clock) -> Result<Draft, String> {
        let host = grant.host(&self.policy)?;
        let offer = first_look(&host, clock).await.map_err(|why| match why {
            NoOffer::Failed(why) | NoOffer::NotStarted(why) | NoOffer::Changed(why) => safe(&why),
        })?;
        let mut permissions = BTreeMap::new();
        let mut tools = BTreeMap::new();
        for tool in offer.tools {
            if let Some(word) = starter_permission(&tool) {
                permissions.insert(tool.name.clone(), word);
                tools.insert(tool.name.clone(), tool.pinned());
            }
        }
        if permissions.is_empty() {
            return Err("GitHub signed in but did not offer the starter tools. Check the app's repository access on GitHub.".to_owned());
        }
        let place = ServerPlace::GitHub {
            connection: grant.connection.clone(),
        };
        let settings = ServerSettings {
            place,
            tools: permissions.clone(),
            time_limit: std::time::Duration::from_secs(60),
        };
        let mut pin = Pin {
            settings: settings.pinned(),
            tools,
            ..Pin::default()
        };
        if let Some(expected) = &self.server {
            // A second project must not change the other projects' approvals or tool preferences.
            let pins = read_pins().map_err(|why| why.status_and_last_line().1)?;
            if let Some(approved) = pins.servers.get(NAME) {
                if approved.pin.settings != pin.settings
                    || approved
                        .pin
                        .tools
                        .iter()
                        .any(|(name, shown)| pin.tools.get(name) != Some(shown))
                {
                    return Err("GitHub's approved tools changed. Review github in MCP servers before enabling it here.".to_owned());
                }
                pin = approved.pin.clone();
                permissions.clone_from(&expected.tools);
            } else if !expected.tools.is_empty() && expected.tools != permissions {
                return Err(
                    "The GitHub tools in policy.toml changed. Review github before enabling it."
                        .to_owned(),
                );
            }
        }
        check_budget(
            &self.policy,
            &permissions,
            &pin,
            &Credentials::of_this_user(),
        )?;
        Ok(Draft {
            grant,
            previous: self.previous.map(|(key, _)| key),
            expected: self.server,
            pin,
            opening: offer.opening,
            permissions,
        })
    }
}

fn starter_permission(tool: &ServerTool) -> Option<ToolWord> {
    let has_target = tool
        .input_schema
        .get("properties")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|properties| {
            properties.contains_key("owner") && properties.contains_key("repo")
        });
    if !has_target {
        return None;
    }
    match tool.name.as_str() {
        "issue_read" | "pull_request_read" if tool.claims_read_only => Some(ToolWord::Read),
        "issue_write" | "add_issue_comment" | "create_pull_request" => Some(ToolWord::Ask),
        _ => None,
    }
}

fn check_budget(
    policy: &Policy,
    permissions: &BTreeMap<String, ToolWord>,
    pin: &Pin,
    credentials: &Credentials,
) -> Result<(), String> {
    let mut sizes: Vec<_> = listed_servers(policy, &[], credentials)
        .into_iter()
        .filter(|server| server.name != NAME && server.is_on && server.problem.is_none())
        .flat_map(|server| {
            let name = server.name.clone();
            server.tools.into_iter().filter_map(move |tool| {
                (tool.word != ToolWord::Off)
                    .then_some(tool.definition)
                    .flatten()
                    .map(|definition| (offered_tool_name(&name, &tool.name), definition.bytes))
            })
        })
        .collect();
    sizes.extend(pin.tools.iter().filter_map(|(name, tool)| {
        permissions
            .get(name)
            .filter(|word| **word != ToolWord::Off)?;
        let name = offered_tool_name(NAME, name);
        let bytes = size(&name, &tool.description, &tool.input_schema);
        Some((name, bytes))
    }));
    check_sizes(
        &sizes
            .iter()
            .map(|(name, bytes)| (name.as_str(), *bytes))
            .collect::<Vec<_>>(),
    )
}

impl Draft {
    pub(crate) fn login(&self) -> &str {
        &self.grant.account.login
    }

    pub(crate) fn summary(&self) -> String {
        let counts: Vec<_> = [ToolWord::Read, ToolWord::Ask, ToolWord::Free]
            .into_iter()
            .filter_map(|word| {
                let count = self
                    .tools()
                    .filter(|(_, _, granted)| *granted == word)
                    .count();
                (count > 0).then(|| format!("{}: {count}", label(word)))
            })
            .collect();
        if counts.is_empty() {
            "No tools are enabled.".to_owned()
        } else {
            format!("Tool approvals: {}.", counts.join(" · "))
        }
    }

    pub(crate) fn details(&self) -> String {
        self.tools()
            .map(|(name, tool, word)| {
                format!(
                    "{name}: {}\n{}\n{}\n\n",
                    label(word),
                    safe(&tool.description),
                    safe(&tool.input_schema.to_string())
                )
            })
            .collect()
    }

    fn tools(&self) -> impl Iterator<Item = (&str, &PinnedTool, ToolWord)> {
        self.pin.tools.iter().filter_map(|(name, tool)| {
            let word = *self.permissions.get(name)?;
            (word != ToolWord::Off).then_some((name.as_str(), tool, word))
        })
    }

    /// Saves the credential and approval before switching the project on.
    pub(crate) fn save(
        self,
        settings: &PolicySettings,
        clock: &impl Clock,
    ) -> Result<Policy, String> {
        let credentials = Credentials::of_this_user();
        let mut policy = settings.read().map_err(|error| error.to_string())?;
        if settings.sandbox == SandboxSetting::Outside
            || policy.sandbox == Some(SandboxSetting::Outside)
        {
            return Err("Enable GitHub in a project that runs in Halter's sandbox.".to_owned());
        }
        if policy.extensions.servers.get(NAME) != self.expected.as_ref() {
            return Err(
                "policy.toml changed while GitHub was being reviewed. Open GitHub again."
                    .to_owned(),
            );
        }
        check_budget(&policy, &self.permissions, &self.pin, &credentials)?;
        let store = credentials
            .store()
            .ok_or("Halter has nowhere to store the GitHub sign-in.")?;
        self.grant.save(store, self.previous.as_ref())?;
        if self.expected.is_none() {
            let place = ServerPlace::GitHub {
                connection: self.grant.connection.clone(),
            };
            policy = change(
                settings,
                &policy,
                PolicyChange::NewServer {
                    name: NAME.to_owned(),
                    place,
                },
                clock,
            )?;
        }
        for (tool, word) in &self.permissions {
            if policy.extensions.servers[NAME].tools.get(tool) != Some(word) {
                policy = change(
                    settings,
                    &policy,
                    PolicyChange::Tool {
                        server: NAME.to_owned(),
                        tool: tool.clone(),
                        word: *word,
                    },
                    clock,
                )?;
            }
        }
        keep_yes(NAME, self.opening, self.pin, clock)
            .map_err(|why| why.status_and_last_line().1)?;
        if !policy.extensions.project_servers.contains(NAME) {
            policy = change(
                settings,
                &policy,
                PolicyChange::Server {
                    name: NAME.to_owned(),
                    on: true,
                },
                clock,
            )?;
        }
        Ok(policy)
    }
}

fn label(word: ToolWord) -> &'static str {
    match word {
        ToolWord::Read => "Always allow",
        ToolWord::Ask => "Ask",
        ToolWord::Free => "Auto",
        ToolWord::Off => "Off",
    }
}

fn change(
    settings: &PolicySettings,
    policy: &Policy,
    change: PolicyChange,
    clock: &impl Clock,
) -> Result<Policy, String> {
    match settings.change(policy, &change, clock)? {
        ChangeOutcome::Written(policy) => Ok(policy),
        ChangeOutcome::NotWritten(_) => {
            Err("policy.toml changed while GitHub was being saved. Open GitHub again.".to_owned())
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    fn fake_grant() -> Grant {
        serde_json::from_value(json!({
            "connection": "0123456789abcdef0123456789abcdef",
            "account": {"login": "example", "id": 42},
            "access_token": "fake access token",
            "refresh_token": "fake refresh token",
            "expires_at": 1,
        }))
        .unwrap()
    }

    pub(crate) fn signed_in_for_test(policy: Policy) -> Connection {
        Before {
            policy,
            previous: None,
            server: None,
        }
        .connected(fake_grant())
        .unwrap()
    }

    pub(crate) fn draft_for_review() -> Draft {
        let grant = fake_grant();
        let tool = offered("issue_read", true);
        let pin = Pin {
            tools: [(tool.name.clone(), tool.pinned())].into(),
            ..Pin::default()
        };
        Draft {
            grant,
            previous: None,
            expected: None,
            pin,
            opening: Opening::Initialize,
            permissions: [(tool.name, ToolWord::Read)].into(),
        }
    }

    fn offered(name: &str, claims_read_only: bool) -> ServerTool {
        ServerTool {
            name: name.to_owned(),
            description: None,
            input_schema: [(
                "properties".to_owned(),
                json!({"owner": {"type": "string"}, "repo": {"type": "string"}}),
            )]
            .into_iter()
            .collect(),
            claims_read_only,
        }
    }

    #[test]
    fn github_reads_are_quiet_writes_ask_and_unlisted_tools_are_ignored() {
        assert_eq!(
            starter_permission(&offered("issue_read", true)),
            Some(ToolWord::Read)
        );
        assert_eq!(starter_permission(&offered("issue_read", false)), None);
        assert_eq!(
            starter_permission(&offered("add_issue_comment", true)),
            Some(ToolWord::Ask)
        );
        assert_eq!(
            starter_permission(&offered("create_pull_request", false)),
            Some(ToolWord::Ask)
        );
        assert_eq!(
            starter_permission(&offered("merge_pull_request", true)),
            None
        );
    }
}
