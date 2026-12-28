//! GitHub's guided setup: review a draft in memory, then approve and activate it for the project.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::key_store::KeyStore;
use halter_core::pins::{ApprovedServer, Opening, Pin, PinnedTool, Pins};
use halter_core::policy::{
    ChangeOutcome, GITHUB_SERVER, Policy, PolicyChange, ServerPlace, ServerSettings,
    offered_tool_name,
};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::tool_word::ToolWord;
use halter_mcp::{NoOffer, Offer, ServerTool, first_look};

use crate::credentials::Credentials;
use crate::github_app::{GitHubApp, NoAnswer};
use crate::github_grant::{Grant, NoSignIn, SignIn, Stored, remove};
use crate::github_repositories::example_repository;
use crate::github_sign_in::UNREACHED;
use crate::hosted_servers::refused_hosts;
use crate::listed_servers::{ListedServer, listed_servers};
use crate::mcp_servers::{check_sizes, size};
use crate::page_lines::safe;
use crate::policy_settings::PolicySettings;

/// The policy and the sign-in as they were before the user signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Before {
    pub(crate) policy: Policy,
    workspace: PathBuf,
    stored: Option<Stored>,
    server: Option<ServerSettings>,
}

/// An account that is signed in and not yet enabled for this project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Connection {
    before: Before,
    grant: Grant,
}

/// What the user reviews before the model gets any tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Draft {
    grant: Grant,
    stored: Option<Stored>,
    server: Option<ServerSettings>,
    approved: Option<ApprovedServer>,
    pin: Pin,
    opening: Opening,
    permissions: BTreeMap<String, ToolWord>,
    /// The account whose sign-in this takes the place of.
    replaces: Option<String>,
    /// The folders of the other projects that have GitHub on.
    others: Vec<PathBuf>,
}

/// The policy, where the project's sessions run in Halter's sandbox, which GitHub needs.
fn sandboxed_policy(settings: &PolicySettings) -> Result<Policy, String> {
    let policy = settings.read().map_err(|error| error.to_string())?;
    if settings.sandbox == SandboxSetting::Outside
        || policy.sandbox == Some(SandboxSetting::Outside)
    {
        return Err("Set up GitHub from a project that runs in Halter's sandbox.".to_owned());
    }
    Ok(policy)
}

/// The GitHub server in the policy file, if there is one. Fails when it is one that the user set up.
fn managed_server(policy: &Policy) -> Result<Option<ServerSettings>, String> {
    let server = policy.extensions.servers.get(GITHUB_SERVER).cloned();
    let is_own = |server: &ServerSettings| !matches!(server.place, ServerPlace::GitHub { .. });
    if server.as_ref().is_some_and(is_own) {
        return Err(
            "GitHub is already configured. Open github under MCP servers to manage it.".to_owned(),
        );
    }
    Ok(server)
}

impl Before {
    /// Reads the policy and what `store` has for GitHub. No request is made.
    pub(crate) fn read(settings: &PolicySettings, store: &KeyStore) -> Result<Self, String> {
        let policy = sandboxed_policy(settings)?;
        let server = managed_server(&policy)?;
        let stored = Grant::stored(store)
            .map_err(|error| format!("Halter can't read the GitHub sign-in: {error}."))?;
        Ok(Self {
            policy,
            workspace: settings.workspace.clone(),
            stored,
            server,
        })
    }

    /// The sign-in that is stored already, renewed where it ran out, or none when the user has to
    /// sign in. Fails when that can't be told now.
    pub(crate) async fn reuse<C: Clock + Clone + 'static>(
        &mut self,
        app: &GitHubApp,
        sign_in: impl FnOnce(&str) -> SignIn<C>,
    ) -> Result<Option<Grant>, String> {
        let Some(grant) = self
            .stored
            .as_ref()
            .and_then(|stored| stored.grant.as_ref())
        else {
            return Ok(None);
        };
        app.check_hosts(&refused_hosts(&self.policy))?;
        let (key, grant) = match sign_in(&grant.connection).current().await {
            Ok(current) => current,
            Err(NoSignIn::SignedOut) => return Ok(None),
            Err(NoSignIn::NotNow(why)) => return Err(why),
        };
        self.stored = Some(Stored {
            key,
            grant: Some(grant.clone()),
        });
        let is_accepted = grant.is_accepted(app, &refused_hosts(&self.policy)).await;
        let is_accepted = is_accepted.map_err(|NoAnswer| UNREACHED.to_owned())?;
        Ok(is_accepted.then_some(grant))
    }

    fn account(&self) -> Option<&Grant> {
        self.stored.as_ref()?.grant.as_ref()
    }

    /// The account of `grant`. It goes on as the connection that is stored when that is of the same
    /// account. Another account starts anew, so that nothing approved for the old one holds for it.
    pub(crate) fn connected(self, mut grant: Grant) -> Connection {
        if let Some(prior) = self.account()
            && prior.account.id == grant.account.id
        {
            grant.connection.clone_from(&prior.connection);
        }
        Connection {
            before: self,
            grant,
        }
    }
}

impl Connection {
    pub(crate) fn login(&self) -> &str {
        &self.grant.account.login
    }

    /// Whether this is a new sign-in to the account that the policy file has already, through the
    /// same app. Another app reaches only the repositories that the user chooses for it.
    pub(crate) fn is_set_up(&self) -> bool {
        let prior = self.before.account();
        if !prior.is_some_and(|prior| prior.is_of_the_app_of(&self.grant)) {
            return false;
        }
        let place = self.before.server.as_ref().map(|server| &server.place);
        matches!(place, Some(ServerPlace::GitHub { connection })
            if *connection == self.grant.connection)
    }

    /// Stores the sign-in and changes no setting.
    pub(crate) fn save_sign_in(&self, store: &KeyStore) -> Result<(), String> {
        save_grant(&self.grant, store, self.before.stored.as_ref())
    }

    /// Takes in the policy as it is now, also after a try at saving that ended part way. Fails when
    /// the GitHub server in it is no longer one that Halter signs in to.
    pub(crate) fn update_policy(&mut self, settings: &PolicySettings) -> Result<(), String> {
        let policy = sandboxed_policy(settings)?;
        self.before.server = managed_server(&policy)?;
        self.before.policy = policy;
        Ok(())
    }

    /// A repository that the account and `app` can reach together, or none.
    pub(crate) async fn example_repository(
        &self,
        app: &GitHubApp,
    ) -> Result<Option<String>, String> {
        let refused = refused_hosts(&self.before.policy);
        example_repository(app, self.grant.access_token(), &refused).await
    }

    /// Looks at the account's tools. Nothing is saved or enabled. What the user approved so far is
    /// read from the file `pins`, and `listed` gives the servers that a policy has.
    pub(crate) async fn review(
        self,
        pins: &Path,
        clock: &impl Clock,
        listed: impl Fn(&Policy) -> Vec<ListedServer>,
    ) -> Result<Draft, String> {
        let host = self.grant.host(&refused_hosts(&self.before.policy))?;
        let offer = first_look(&host, clock).await.map_err(|why| match why {
            NoOffer::Failed(why) | NoOffer::NotStarted(why) | NoOffer::Changed(why) => safe(&why),
        })?;
        let policy = self.before.policy.clone();
        let draft = self.draft(&offer, approved(pins)?)?;
        draft.check_budget(&listed(&policy))?;
        Ok(draft)
    }

    fn draft(self, offer: &Offer, approved: Option<ApprovedServer>) -> Result<Draft, String> {
        let Connection { before, grant } = self;
        let words = before.server.as_ref().map(|server| &server.tools);
        let word_of = |tool: &ServerTool| {
            // The user's own word on a tool holds in every project.
            let given = words.and_then(|words| words.get(&tool.name)).copied();
            given.or_else(|| starter_permission(tool))
        };
        let permissions: BTreeMap<_, _> = offer
            .tools
            .iter()
            .filter_map(|tool| Some((tool.name.clone(), word_of(tool)?)))
            .collect();
        if permissions.values().all(|word| *word == ToolWord::Off) {
            return Err(
                "GitHub signed in but did not offer the starter tools. Check the app's repository \
                 access on GitHub."
                    .to_owned(),
            );
        }
        let settings = ServerSettings {
            place: ServerPlace::GitHub {
                connection: grant.connection.clone(),
            },
            tools: permissions.clone(),
            time_limit: Duration::from_secs(60),
        };
        let offered = offer.tools.iter();
        let offered: BTreeMap<_, _> = offered.map(|tool| (&tool.name, tool.pinned())).collect();
        // A yes to another connection says nothing of this one.
        let kept = approved.as_ref().map(|approved| &approved.pin);
        let kept = kept.filter(|pin| pin.settings == settings.pinned());
        if let Some(pin) = kept
            && pin
                .tools
                .iter()
                .any(|(name, tool)| offered.get(name) != Some(tool))
        {
            return Err(
                "GitHub's approved tools changed. Review github in MCP servers before enabling it \
                 here."
                    .to_owned(),
            );
        }
        // One that is off is not in the review, so the yes doesn't cover it.
        let is_shown = |name: &str| {
            let is_on = permissions
                .get(name)
                .is_some_and(|word| *word != ToolWord::Off);
            is_on || kept.is_some_and(|pin| pin.tools.contains_key(name))
        };
        let tools = offered.into_iter().filter(|(name, _)| is_shown(name));
        let pin = Pin {
            settings: settings.pinned(),
            tools: tools.map(|(name, tool)| (name.clone(), tool)).collect(),
            ..Pin::default()
        };
        let prior = before
            .account()
            .filter(|prior| prior.account.id != grant.account.id);
        let here = &before.policy.extensions;
        Ok(Draft {
            replaces: prior.map(|prior| prior.account.login.clone()),
            others: here
                .projects_with(GITHUB_SERVER)
                .filter(|folder| *folder != before.workspace)
                .map(Path::to_owned)
                .collect(),
            grant,
            stored: before.stored,
            server: before.server,
            approved,
            pin,
            opening: offer.opening,
            permissions,
        })
    }
}

/// What the user approved of the GitHub server, from the file `pins`.
fn approved(pins: &Path) -> Result<Option<ApprovedServer>, String> {
    let mut pins = Pins::read(pins).map_err(|error| error.to_string())?;
    Ok(pins.servers.remove(GITHUB_SERVER))
}

/// The servers that `policy` has, with what this user approved and stored for them.
pub(crate) fn listed_here(policy: &Policy) -> Vec<ListedServer> {
    listed_servers(policy, &[], &Credentials::of_this_user())
}

fn save_grant(grant: &Grant, store: &KeyStore, before: Option<&Stored>) -> Result<(), String> {
    grant
        .save_over(store, before)
        .map_err(|error| format!("Halter can't store the GitHub sign-in: {error}."))
}

/// Forgets the stored sign-in, and says what that means. The policy file stays as it is.
pub(crate) fn forget(store: &KeyStore) -> Result<&'static str, String> {
    let failed = |error| format!("Halter can't forget the GitHub sign-in: {error}.");
    let Some(stored) = Grant::stored(store).map_err(failed)? else {
        return Ok("No GitHub sign-in is stored.");
    };
    remove(store, &stored.key).map_err(failed)?;
    Ok("Halter forgot the GitHub sign-in. GitHub works in no project until you sign in again.")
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
                    "{name}: {}\n{}\n{}\n",
                    label(word),
                    safe(&tool.description),
                    safe(&tool.input_schema.to_string())
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Fails when the tools take more room in a request than a session gives, next to those of the
    /// project's other `servers`.
    fn check_budget(&self, servers: &[ListedServer]) -> Result<(), String> {
        let mut sizes: Vec<_> = servers
            .iter()
            .filter(|server| {
                server.name != GITHUB_SERVER && server.is_on && server.problem.is_none()
            })
            .flat_map(|server| {
                let offered = server.offered();
                offered.map(|(tool, definition)| {
                    (
                        offered_tool_name(&server.name, &tool.name),
                        definition.bytes,
                    )
                })
            })
            .collect();
        sizes.extend(self.tools().map(|(name, tool, _)| {
            let name = offered_tool_name(GITHUB_SERVER, name);
            let bytes = size(&name, &tool.description, &tool.input_schema);
            (name, bytes)
        }));
        let sizes: Vec<_> = sizes
            .iter()
            .map(|(name, bytes)| (name.as_str(), *bytes))
            .collect();
        check_sizes(&sizes)
    }

    fn tools(&self) -> impl Iterator<Item = (&str, &PinnedTool, ToolWord)> {
        self.pin.tools.iter().filter_map(|(name, tool)| {
            let word = *self.permissions.get(name)?;
            (word != ToolWord::Off).then_some((name.as_str(), tool, word))
        })
    }

    /// Whether this puts another connection in the place of one that the policy file has.
    pub(crate) fn is_another_connection(&self) -> bool {
        let connection = &self.grant.connection;
        let place = self.server.as_ref().map(|server| &server.place);
        matches!(place, Some(ServerPlace::GitHub { connection: before }) if before != connection)
    }

    /// What the yes does beyond this project, in whole sentences.
    pub(crate) fn beyond_this_project(&self) -> Option<String> {
        let folders = self.others.iter();
        let folders: Vec<_> = folders
            .map(|folder| safe(&folder.display().to_string()))
            .collect();
        let folders = folders.join(", ");
        match (&self.replaces, folders.as_str()) {
            (Some(login), "") => Some(format!("This replaces the sign-in of @{login}.")),
            (Some(login), folders) => Some(format!(
                "This replaces the sign-in of @{login}, also in the other projects that have \
                 GitHub on: {folders}."
            )),
            (None, folders) if self.is_another_connection() && !folders.is_empty() => {
                Some(format!(
                    "The other projects that have GitHub on also use @{} from now on: {folders}.",
                    self.login()
                ))
            }
            (None, _) => None,
        }
    }

    /// Saves the sign-in and the yes, and then switches GitHub on for the project. The yes is kept in
    /// the file `pins`, and `listed` gives the servers that a policy has. After a failure part way, going through the setup again does the rest.
    pub(crate) fn save(
        self,
        settings: &PolicySettings,
        store: &KeyStore,
        pins: &Path,
        clock: &impl Clock,
        listed: impl Fn(&Policy) -> Vec<ListedServer>,
    ) -> Result<(), String> {
        let mut policy = sandboxed_policy(settings)?;
        if policy.extensions.servers.get(GITHUB_SERVER) != self.server.as_ref()
            || approved(pins)? != self.approved
        {
            return Err(
                "GitHub's settings changed during the review. Open GitHub again.".to_owned(),
            );
        }
        self.check_budget(&listed(&policy))?;
        save_grant(&self.grant, store, self.stored.as_ref())?;
        let mut make = |change: PolicyChange| -> Result<(), String> {
            policy = changed(settings, &policy, &change, clock)?;
            Ok(())
        };
        let place = ServerPlace::GitHub {
            connection: self.grant.connection.clone(),
        };
        match &self.server {
            None => make(PolicyChange::NewServer {
                name: GITHUB_SERVER.to_owned(),
                place,
            })?,
            Some(server) if server.place != place => {
                make(PolicyChange::GitHubConnection(
                    self.grant.connection.clone(),
                ))?;
            }
            Some(_) => {}
        }
        let words = self.server.as_ref().map(|server| &server.tools);
        for (tool, word) in &self.permissions {
            if words.and_then(|words| words.get(tool)) != Some(word) {
                make(PolicyChange::Tool {
                    server: GITHUB_SERVER.to_owned(),
                    tool: tool.clone(),
                    word: *word,
                })?;
            }
        }
        keep_yes(pins, self.opening, self.pin, clock)?;
        if policy.extensions.project_servers.contains(GITHUB_SERVER) {
            return Ok(());
        }
        let on = PolicyChange::Server {
            name: GITHUB_SERVER.to_owned(),
            on: true,
        };
        changed(settings, &policy, &on, clock).map(|_| ())
    }
}

fn keep_yes(path: &Path, opening: Opening, pin: Pin, clock: &impl Clock) -> Result<(), String> {
    let mut pins = Pins::read(path).map_err(|error| error.to_string())?;
    let approved = ApprovedServer {
        approved_at: clock.now(),
        opening,
        pin,
    };
    pins.servers.insert(GITHUB_SERVER.to_owned(), approved);
    pins.write(path).map_err(|error| error.to_string())
}

fn label(word: ToolWord) -> &'static str {
    match word {
        ToolWord::Read => "Always allow",
        ToolWord::Ask => "Ask",
        ToolWord::Free => "Auto",
        ToolWord::Off => "Off",
    }
}

fn changed(
    settings: &PolicySettings,
    policy: &Policy,
    change: &PolicyChange,
    clock: &impl Clock,
) -> Result<Policy, String> {
    match settings.change(policy, change, clock)? {
        ChangeOutcome::Written(policy) => Ok(policy),
        ChangeOutcome::NotWritten(_) => {
            Err("policy.toml changed while GitHub was being saved. Open GitHub again.".to_owned())
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_core::clock::ManualClock;
    use serde_json::json;

    use super::*;
    use crate::github_app::tests::FakeGitHub;
    use crate::github_grant::tests::{Home, grant_of, through_another_app};
    use crate::listed_servers::tests::taking;
    use crate::listed_servers::{ProblemKind, ServerProblem};
    use crate::mcp_servers::{MOST_BYTES, MOST_TOOL_BYTES};

    pub(crate) fn signed_in_for_test(policy: Policy) -> Connection {
        let before = Before {
            policy,
            workspace: PathBuf::from("/made/up"),
            stored: None,
            server: None,
        };
        before.connected(grant_of(42))
    }

    pub(crate) fn draft_for_review() -> Draft {
        let offer = offer_of([offered("issue_read", true)]);
        signed_in_for_test(Policy::default())
            .draft(&offer, None)
            .unwrap()
    }

    fn offer_of(tools: impl IntoIterator<Item = ServerTool>) -> Offer {
        Offer {
            opening: Opening::Initialize,
            tools: tools.into_iter().collect(),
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

    /// A project and a home folder of Halter's, in which each step of the setup can be taken.
    struct Project {
        home: Home,
        settings: PolicySettings,
        clock: ManualClock,
    }

    impl Project {
        fn new() -> Project {
            let home = Home::new();
            Project {
                settings: PolicySettings::at(&home.0.join("policy.toml"), &home.0, &home.0),
                clock: ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap()),
                home,
            }
        }

        fn pins(&self) -> PathBuf {
            self.home.0.join("pins.json")
        }

        fn write(&self, policy: &str) {
            std::fs::write(&self.settings.file, policy).unwrap();
        }

        fn connected(&self, grant: Grant) -> Connection {
            let before = Before::read(&self.settings, &self.home.store()).unwrap();
            before.connected(grant)
        }

        /// What the user reviews once they signed in with `grant` and GitHub offers `tools`.
        fn draft(
            &self,
            grant: Grant,
            tools: impl IntoIterator<Item = ServerTool>,
        ) -> Result<Draft, String> {
            let approved = approved(&self.pins()).unwrap();
            self.connected(grant).draft(&offer_of(tools), approved)
        }

        fn save(&self, draft: Draft) -> Result<(), String> {
            let store = self.home.store();
            draft.save(&self.settings, &store, &self.pins(), &self.clock, |_| {
                Vec::new()
            })
        }

        fn server(&self) -> ServerSettings {
            let policy = self.settings.read().unwrap();
            assert!(policy.extensions.project_servers.contains(GITHUB_SERVER));
            policy.extensions.servers[GITHUB_SERVER].clone()
        }

        fn stored(&self) -> Grant {
            let stored = Grant::stored(&self.home.store()).unwrap().unwrap();
            stored.grant.unwrap()
        }
    }

    fn starter_tools() -> [ServerTool; 2] {
        [offered("issue_read", true), offered("issue_write", false)]
    }

    #[test]
    fn a_yes_keeps_the_sign_in_and_the_tools_and_turns_github_on_here() {
        let project = Project::new();
        let draft = project.draft(grant_of(42), starter_tools()).unwrap();
        assert!(!draft.is_another_connection());
        assert_eq!(draft.beyond_this_project(), None);
        project.save(draft).unwrap();

        let server = project.server();
        let words = [
            ("issue_read", ToolWord::Read),
            ("issue_write", ToolWord::Ask),
        ];
        assert_eq!(
            server.tools,
            words.map(|(tool, word)| (tool.to_owned(), word)).into()
        );
        assert_eq!(project.stored(), grant_of(42));
        let approved = approved(&project.pins()).unwrap().unwrap();
        assert_eq!(approved.pin.settings, server.pinned());
        assert_eq!(approved.approved_at, project.clock.now());
        assert!(approved.pin.tools.keys().eq(["issue_read", "issue_write"]));

        // Going through it again finds all of it there.
        let again = project.draft(grant_of(42), starter_tools()).unwrap();
        project.save(again).unwrap();
        assert_eq!(project.server(), server);
    }

    #[test]
    fn a_setup_that_was_cut_off_part_way_is_finished_by_the_next_one() {
        let project = Project::new();
        project.write(
            "[mcp.github]\ngithub_connection = \"0000000000000000000000000000002a\"\n\
             tools = { issue_read = \"ask\" }\n",
        );
        grant_of(42).save(&project.home.store(), None).unwrap();
        let draft = project.draft(grant_of(42), starter_tools()).unwrap();
        project.save(draft).unwrap();
        // The word that the user gave stays.
        assert_eq!(project.server().tools["issue_read"], ToolWord::Ask);
        assert_eq!(project.server().tools["issue_write"], ToolWord::Ask);
    }

    #[test]
    fn another_account_takes_over_under_a_connection_and_a_yes_of_its_own() {
        let project = Project::new();
        let first = project.draft(grant_of(42), starter_tools()).unwrap();
        project.save(first).unwrap();
        let before = project.server();
        project.write(&format!(
            "{}\n[[project]]\npath = \"/made/up\"\nmcp = [\"github\"]\n",
            std::fs::read_to_string(&project.settings.file).unwrap()
        ));

        let connection = project.connected(grant_of(43));
        assert!(!connection.is_set_up());
        let draft = project.draft(grant_of(43), starter_tools()).unwrap();
        assert!(draft.is_another_connection());
        let beyond = draft.beyond_this_project().unwrap();
        assert!(
            beyond.contains("replaces the sign-in of @example-42"),
            "{beyond}"
        );
        assert!(beyond.ends_with("have GitHub on: /made/up."), "{beyond}");
        project.save(draft).unwrap();

        let after = project.server();
        assert_ne!(after.place, before.place);
        assert_eq!(after.tools, before.tools);
        assert_eq!(project.stored().account.id, 43);
        let approved = approved(&project.pins()).unwrap().unwrap();
        assert_eq!(approved.pin.settings, after.pinned());
    }

    #[test]
    fn a_yes_covers_no_tool_that_is_off() {
        let project = Project::new();
        project.write(
            "[mcp.github]\ngithub_connection = \"0000000000000000000000000000002a\"\n\
             tools = { issue_read = \"off\" }\n",
        );
        let draft = project.draft(grant_of(42), starter_tools()).unwrap();
        assert!(!draft.details().contains("issue_read"));
        project.save(draft).unwrap();
        assert_eq!(project.server().tools["issue_read"], ToolWord::Off);
        let approved = approved(&project.pins()).unwrap().unwrap();
        assert!(approved.pin.tools.keys().eq(["issue_write"]));
    }

    #[test]
    fn a_yes_that_was_saved_only_in_part_can_be_given_again() {
        let project = Project::new();
        let mut connection = project.connected(grant_of(42));
        let review = |connection: &Connection| {
            let offer = offer_of(starter_tools());
            connection.clone().draft(&offer, None).unwrap()
        };
        // The approvals can't be written where a folder has their place.
        std::fs::create_dir(project.pins()).unwrap();
        assert!(project.save(review(&connection)).is_err());
        std::fs::remove_dir(project.pins()).unwrap();

        connection.update_policy(&project.settings).unwrap();
        project.save(review(&connection)).unwrap();
        assert_eq!(project.stored(), grant_of(42));
    }

    #[test]
    fn a_review_names_the_other_projects_that_a_new_account_reaches() {
        let project = Project::new();
        let first = project.draft(grant_of(42), starter_tools()).unwrap();
        project.save(first).unwrap();
        project.write(&format!(
            "{}\n[[project]]\npath = \"/made/up\"\nmcp = [\"github\"]\n",
            std::fs::read_to_string(&project.settings.file).unwrap()
        ));
        forget(&project.home.store()).unwrap();

        let draft = project.draft(grant_of(43), starter_tools()).unwrap();
        let beyond = draft.beyond_this_project().unwrap();
        assert!(beyond.contains("also use @example-43"), "{beyond}");
        assert!(beyond.ends_with(": /made/up."), "{beyond}");

        // The same account in one more project changes nothing for the others.
        let same = project.draft(grant_of(42), starter_tools()).unwrap();
        assert_eq!(same.beyond_this_project(), None);
    }

    #[test]
    fn a_new_sign_in_to_the_same_account_keeps_its_connection_and_changes_no_setting() {
        let project = Project::new();
        let first = project.draft(grant_of(42), starter_tools()).unwrap();
        project.save(first).unwrap();
        let policy = std::fs::read(&project.settings.file).unwrap();

        let mut newer = grant_of(42);
        newer.connection = "f".repeat(32);
        newer.account.login = "example-renamed".to_owned();
        let connection = project.connected(newer);
        assert_eq!(connection.login(), "example-renamed");
        assert!(connection.is_set_up());
        connection.save_sign_in(&project.home.store()).unwrap();
        assert_eq!(project.stored().connection, grant_of(42).connection);
        assert_eq!(project.stored().account.login, "example-renamed");
        assert_eq!(std::fs::read(&project.settings.file).unwrap(), policy);
    }

    #[test]
    fn a_new_sign_in_through_another_app_still_needs_its_repositories() {
        let project = Project::new();
        let first = project.draft(grant_of(42), starter_tools()).unwrap();
        project.save(first).unwrap();
        let connection = project.connected(through_another_app(grant_of(42)));
        assert!(!connection.is_set_up());
    }

    #[test]
    fn a_sign_in_that_is_gone_can_be_replaced_and_its_old_yes_does_not_hold() {
        let project = Project::new();
        let first = project.draft(grant_of(42), starter_tools()).unwrap();
        project.save(first).unwrap();
        assert!(forget(&project.home.store()).unwrap().contains("forgot"));
        assert!(Grant::stored(&project.home.store()).unwrap().is_none());
        assert!(forget(&project.home.store()).unwrap().contains("No GitHub"));

        let mut newer = grant_of(42);
        newer.connection = "f".repeat(32);
        let connection = project.connected(newer.clone());
        assert!(!connection.is_set_up());
        let draft = project.draft(newer.clone(), starter_tools()).unwrap();
        project.save(draft).unwrap();
        assert_eq!(project.stored(), newer);
        let ServerPlace::GitHub { connection } = project.server().place else {
            panic!("it is GitHub's own server");
        };
        assert_eq!(connection, newer.connection);
    }

    #[test]
    fn an_approved_tool_that_changed_is_reviewed_before_github_is_turned_on_elsewhere() {
        let project = Project::new();
        let first = project.draft(grant_of(42), starter_tools()).unwrap();
        project.save(first).unwrap();
        let [read, mut write] = starter_tools();
        write.description = Some("Does something else now.".to_owned());
        for tools in [vec![read.clone(), write], vec![read]] {
            let why = project.draft(grant_of(42), tools).unwrap_err();
            assert!(why.contains("approved tools changed"), "{why}");
        }
        // One that the user never approved can come and go.
        let more = starter_tools().into_iter().chain([offered("merge", false)]);
        assert!(project.draft(grant_of(42), more).is_ok());
    }

    #[test]
    fn nothing_is_saved_once_the_settings_or_the_sign_in_changed_during_the_review() {
        let project = Project::new();
        let draft = project.draft(grant_of(42), starter_tools()).unwrap();
        grant_of(43).save(&project.home.store(), None).unwrap();
        assert!(project.save(draft.clone()).is_err());
        assert_eq!(project.stored().account.id, 43);
        assert!(!project.settings.file.exists());

        project.write("[mcp.github]\nurl = \"https://mcp.example.com/a\"\n");
        let why = project.save(draft).unwrap_err();
        assert!(why.contains("changed during the review"), "{why}");
        assert_eq!(approved(&project.pins()).unwrap(), None);
    }

    #[test]
    fn a_server_of_the_users_own_or_a_project_outside_the_sandbox_gets_no_sign_in() {
        let project = Project::new();
        let store = project.home.store();
        project.write("[mcp.github]\nurl = \"https://mcp.example.com/a\"\n");
        let why = Before::read(&project.settings, &store).unwrap_err();
        assert!(why.contains("already configured"), "{why}");
        project.write("sandbox = \"outside\"\n");
        let why = Before::read(&project.settings, &store).unwrap_err();
        assert!(why.contains("runs in Halter's sandbox"), "{why}");
        project.write("");
        let mut connection = project.connected(grant_of(42));
        assert!(connection.update_policy(&project.settings).is_ok());
        project.write("[mcp.github]\nurl = \"https://mcp.example.com/a\"\n");
        assert!(connection.update_policy(&project.settings).is_err());
    }

    #[tokio::test]
    async fn a_stored_sign_in_is_used_again_only_while_github_takes_it() {
        let project = Project::new();
        let store = project.home.store();
        let mut nothing = Before::read(&project.settings, &store).unwrap();
        grant_of(42).save(&store, None).unwrap();
        let answers = [(200, json!({})), (401, json!({})), (503, json!({}))];
        let github = FakeGitHub::new(answers);
        let sign_in = |connection: &str| {
            let (app, clock) = (Some(github.app.clone()), project.clock.clone());
            SignIn::new(connection, app, store.clone(), Vec::new(), clock)
        };
        assert_eq!(nothing.reuse(&github.app, sign_in).await, Ok(None));
        let expected = [Ok(Some(grant_of(42))), Ok(None), Err(UNREACHED.to_owned())];
        for expected in expected {
            let mut before = Before::read(&project.settings, &store).unwrap();
            assert_eq!(before.reuse(&github.app, sign_in).await, expected);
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
        // One that doesn't say which repository it means is none of them.
        for missing in ["owner", "repo"] {
            let mut tool = offered("issue_read", true);
            let properties = tool.input_schema.get_mut("properties").unwrap();
            properties.as_object_mut().unwrap().remove(missing);
            assert_eq!(starter_permission(&tool), None);
        }
    }

    #[tokio::test]
    async fn the_check_for_a_repository_goes_by_the_new_sign_in() {
        let github = FakeGitHub::new([
            (200, json!({"total_count": 1, "installations": [{"id": 7}]})),
            (
                200,
                json!({"repositories": [{"full_name": "example/test"}]}),
            ),
        ]);
        let connection = signed_in_for_test(Policy::default());
        let found = connection.example_repository(&github.app).await;
        assert_eq!(found, Ok(Some("example/test".to_owned())));
        for asked in github.asked() {
            assert!(asked.ends_with("Bearer ghu_madeupaccess"), "{asked}");
        }
    }

    #[test]
    fn githubs_tools_have_to_fit_next_to_those_of_the_servers_that_are_in_use() {
        let draft = draft_for_review();
        assert_eq!(draft.summary(), "Tool approvals: Always allow: 1.");
        let full = |change: fn(&mut ListedServer)| {
            let mut servers: Vec<_> = (0..MOST_BYTES / MOST_TOOL_BYTES)
                .map(|number| taking(&format!("server{number}"), true, MOST_TOOL_BYTES))
                .collect();
            servers.iter_mut().for_each(change);
            draft.check_budget(&servers)
        };
        assert_eq!(draft.check_budget(&[]), Ok(()));
        assert!(full(|_| ()).is_err());
        assert_eq!(full(|server| server.is_on = false), Ok(()));
        let left_out = |server: &mut ListedServer| {
            server.problem = Some(ServerProblem {
                kind: ProblemKind::LeftOut,
                reason: String::new(),
            });
        };
        assert_eq!(full(left_out), Ok(()));
        assert_eq!(
            full(|server| server.name = GITHUB_SERVER.to_owned()),
            Ok(())
        );
    }
}
