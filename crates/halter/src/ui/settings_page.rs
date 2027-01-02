//! The page of Halter's settings: one list of rows on each of its sheets, what the chosen row
//! does, and the second screen that asks before the agent gets more freedom.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;

use crate::pasted_key::PastedKey;
use halter_core::advisor::ASK_ADVISOR;
use halter_core::approval::Decision;
use halter_core::checkpoints::CheckpointsOff;
use halter_core::explorer::EXPLORE;
use halter_core::host_rule::{HostReach, HostRule};
use halter_core::key_address::KeyAddress;
use halter_core::key_store::valid_account_name;
use halter_core::notes::PROPOSE_NOTE;
use halter_core::policy::{
    CheckpointSettings, GITHUB_SERVER, OnlyLocal, Policy, PolicyChange, PolicyError,
};
use halter_core::profile::ModelSettings;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::session_skills::SessionSkill;
use halter_core::skills::FoundSkill;
use halter_core::tool_word::ToolWord;
use halter_core::unseen_characters::with_unseen_written_out;
use halter_core::web_tools::WebTool;
use halter_core::when_asked::WhenAsked;
use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::additions::Addition;
use crate::github_app::GitHubApp;
use crate::github_setup::Draft;
use crate::held_prompts::HeldPrompts;
use crate::listed_hooks::{ListedHook, SessionHook};
use crate::listed_servers::ListedServer;
use crate::listed_skills::ListedSkill;
use crate::server_config::ServerConfig;
use crate::server_review::{OfferingServer, ReadServer, Started};
use crate::server_setup::{Found, NewServer};
use crate::ui::checkpoint_words::{WHAT_THEY_DO, why_off};
use crate::ui::gate_question::{SETTLE, SETTLE_AFTER_THE_SAME_KEY, settled};
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, plain, wrap};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::layout::View;
use crate::ui::mode_switch::ReadyReviewer;
use crate::ui::settings::{Bell, OpenPages, StepTitles, bell_name, open_pages_name};
use crate::ui::slash_command::{SlashCommand, Then, choices};
use crate::ui::step_lines::cut;
use crate::ui::theme::{Theme, ThemeName, marks};
use crate::web_search_setup::SearchProblem;

mod add_server;
mod advisor;
mod allowed_hosts;
pub(crate) mod api_keys;
mod explorers;
mod github;
mod hooks;
mod joining;
mod local_models;
mod model_outages;
mod note_proposals;
mod reviewed;
mod server_steps;
mod servers;
mod shown_config;
mod skills;
mod step_display;
mod tool_permission;
mod tool_switch;
mod web_search;

use add_server::{AddServer, Stepped};
use advisor::advisor;
pub(crate) use advisor::advisor_named;
pub(crate) use allowed_hosts::taken_back;
use explorers::explorers;
use github::RepositoryAccess;
pub(crate) use github::{GitHubAsk, GitHubOutcome, GitHubStep, RepositoryStep};
use hooks::HookOff;
#[cfg(test)]
pub(crate) use hooks::tests as hook_examples;
pub(crate) use hooks::{NEW_ONES_RUN_IT, hook_stays_off, hook_switched_here};
use note_proposals::note_proposals;
pub(crate) use reviewed::{Reviewed, ToReview};
pub(crate) use server_steps::ApprovedServer;
#[cfg(test)]
pub(crate) use server_steps::tests as review_examples;
pub(crate) use servers::server_switched_here;
use servers::switched_here;
#[cfg(test)]
pub(crate) use servers::tests as server_examples;
#[cfg(test)]
pub(crate) use skills::tests as skill_examples;
pub(crate) use skills::{
    new_sessions_only, skill_not_shown, skill_not_switched, skill_switched_here,
};
use tool_permission::SetTool;
pub(crate) use tool_permission::set_here;
pub(crate) use tool_switch::words_for_a_tool;
pub(crate) use web_search::{search_switched_here, words_for_the_search};

/// The empty columns between two columns of a table.
const COLUMN_GAP: usize = 3;

/// The fewest columns in which the last cell of a table's rows says what it has to.
const LEAST_OF_THE_LAST_COLUMN: usize = 20;

/// The days of checkpoints the page offers to keep.
const DAYS_OFFERED: [u32; 5] = [7, 14, 30, 90, 365];

/// What Esc does to a server that is being reviewed.
const LEAVE_IT_OFF: &str = "leave it off";

/// What `e` does.
const OPEN_THE_FILE: &str = "open policy.toml in your editor";

/// What a broken file means for sessions.
const STOPS_NEW_SESSIONS: &str = "This session keeps the settings it started with. New sessions \
    won't start until the error is fixed.";

/// What the page says once `change` is in the policy file, which now holds `policy`, and the open
/// session goes by `in_force`. A flag Halter was started with wins over the file in each session
/// it starts.
pub(crate) fn saved(change: &PolicyChange, policy: &Policy, in_force: &InForce) -> String {
    let flag = match change {
        PolicyChange::WhenAsked(_) => in_force.when_asked_flag,
        PolicyChange::Checkpoints(_) | PolicyChange::CheckpointDays(_) => {
            (in_force.checkpoints_off == Some(CheckpointsOff::Flag)).then_some("--no-checkpoints")
        }
        PolicyChange::WaitForModel(_) => in_force
            .wait_for_model
            .is_a_flag
            .then_some("--wait-for-model-minutes"),
        PolicyChange::Host { host, allowed } => {
            return allowed_hosts::saved_host(host, *allowed, policy, in_force);
        }
        PolicyChange::Server { name, on } => return servers::saved_server(name, *on, in_force),
        // The review of a new server follows, which says what comes of it. The question about files
        // comes before a session, so it is not on this page. The choice of an advisor saves its model
        // too and says so itself.
        PolicyChange::NewServer { .. }
        | PolicyChange::NamedAdvisor(_)
        | PolicyChange::GitHubConnection(_)
        | PolicyChange::ToolsOff { .. }
        | PolicyChange::HideFiles { .. }
        | PolicyChange::LeaveReadable { .. } => None,
        PolicyChange::Skill { name, on } => return skills::saved_skill(name, *on, in_force),
        PolicyChange::Hook { hook, on } => return hooks::saved_hook(hook, *on, in_force),
        PolicyChange::Tool { server, tool, word } => {
            return tool_permission::saved_tool(server, tool, *word, in_force);
        }
        PolicyChange::Search(on) => return web_search::saved_search(*on, in_force),
        PolicyChange::OnlyLocal(on) => return local_models::saved_only_local(*on, in_force),
        PolicyChange::NoteProposals(on) => {
            return note_proposals(*on, in_force).saved(*on, in_force);
        }
        PolicyChange::Explorers(on) => return explorers(*on, in_force).saved(*on, in_force),
        PolicyChange::Advisor(on) => {
            return advisor(&Policy::default(), in_force).saved(*on, in_force);
        }
    };
    match flag {
        None => "Saved to policy.toml. This session stays as it is, and /new starts one that \
                 uses it."
            .to_owned(),
        Some(flag) => format!(
            "Saved to policy.toml. Halter was started with {flag}, so this session and those \
             /new starts keep to that. Start Halter without it to use the change."
        ),
    }
}

/// What the page says once `change` is made in the open session alone, which goes by `in_force`.
/// Only the switches of Halter's own tools are asked for like that.
pub(crate) fn own_tool_switched_here(change: &PolicyChange, in_force: &InForce) -> Option<String> {
    match change {
        PolicyChange::NoteProposals(on) => {
            Some(note_proposals(*on, in_force).switched_here(*on, in_force))
        }
        PolicyChange::Explorers(on) => Some(explorers(*on, in_force).switched_here(*on, in_force)),
        PolicyChange::Advisor(on) => {
            Some(advisor(&Policy::default(), in_force).switched_here(*on, in_force))
        }
        PolicyChange::NamedAdvisor(_)
        | PolicyChange::WhenAsked(_)
        | PolicyChange::Checkpoints(_)
        | PolicyChange::CheckpointDays(_)
        | PolicyChange::WaitForModel(_)
        | PolicyChange::Search(_)
        | PolicyChange::OnlyLocal(_)
        | PolicyChange::NewServer { .. }
        | PolicyChange::GitHubConnection(_)
        | PolicyChange::ToolsOff { .. }
        | PolicyChange::Server { .. }
        | PolicyChange::Skill { .. }
        | PolicyChange::Tool { .. }
        | PolicyChange::Hook { .. }
        | PolicyChange::Host { .. }
        | PolicyChange::HideFiles { .. }
        | PolicyChange::LeaveReadable { .. } => None,
    }
}

/// What the page says when the file held another value than the page showed.
pub(crate) const CHANGED_MEANWHILE: &str = "policy.toml was changed while this page was open, so \
    nothing was saved. The page shows the file as it is now.";

/// What the page knows of the policy file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PolicyFile {
    /// The policy as a new session would read it, or what is wrong with the file.
    pub(crate) policy: Result<Policy, BrokenFile>,
    /// The file it leads to, when it is a link, with the home folder written as `~`.
    pub(crate) leads_to: Option<String>,
    /// The MCP servers in it, with what the user has approved of each.
    pub(crate) servers: Vec<ListedServer>,
    /// The skills of the project and of the user, and those that only the open session has.
    pub(crate) skills: Vec<ListedSkill>,
    /// The hooks in it that count in the project, and those that only the open session has.
    pub(crate) hooks: Vec<ListedHook>,
    /// The model of the advisor in it, or why its profile can't be read. None where it names no
    /// advisor, or a profile that isn't there.
    pub(crate) advisor: Option<Result<ModelSettings, String>>,
    /// What would keep new sessions from the web search with it turned on.
    pub(crate) search_problem: Option<SearchProblem>,
    /// Where the keys that the user gives are stored, in words that follow "goes into".
    pub(crate) keys_go_to: String,
    /// The app that this build signs in to GitHub through, or none when it can't.
    pub(crate) github_app: Option<GitHubApp>,
}

/// A policy file that stops new sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrokenFile {
    /// Whether it is the user's own file. The project's one may come with the project, so the
    /// page never opens it: a link there could lead the user's editor to any file of theirs.
    pub(crate) is_own: bool,
    /// The line with the error, where it is known.
    pub(crate) line: Option<usize>,
    /// What is wrong.
    pub(crate) problem: String,
    /// Whether the user's editor can open the file at a line.
    pub(crate) opens_at_line: bool,
}

/// What the open session goes by, whatever the file says now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InForce {
    /// The session's project, with the home folder written as `~`.
    pub(crate) project: String,
    /// The rule for every host that its commands ask for, or none when it runs without Halter's
    /// sandbox, where they reach every host.
    pub(crate) host_rule: Option<HostRule>,
    /// The hosts that its policy lets its commands reach.
    pub(crate) policy_hosts: Vec<String>,
    /// The hosts that the user allowed for the session alone.
    pub(crate) session_hosts: Vec<String>,
    /// The MCP servers it has now, those that are switched off included.
    pub(crate) servers: Vec<String>,
    /// The MCP servers it had when it began. One that was off when the session was opened again
    /// is not there now.
    pub(crate) first_servers: Vec<String>,
    /// The MCP servers that the user switched off in it.
    pub(crate) servers_off: BTreeSet<String>,
    /// The MCP servers that the user approved in it.
    pub(crate) approved_anew: BTreeSet<String>,
    /// Whether it has read text from a website or an MCP server, after which its model can propose
    /// no notes.
    pub(crate) has_outside_text: bool,
    /// The tools that its model has been told of, by name, those that it can't use now included.
    pub(crate) told_of: BTreeSet<String>,
    /// What the user turned on in it that it has from its next prompt on.
    pub(crate) joining: BTreeSet<Addition>,
    /// What it has as it was before a change that it gets only once it is opened again, such as an
    /// advisor that the user has picked another one for.
    pub(crate) outdated: BTreeSet<Addition>,
    /// What a model call costs more once the conversation is read without the cache, in words, or
    /// none before there is a conversation.
    pub(crate) uncached_once: Option<String>,
    /// The skills that it was given, those that are off included.
    pub(crate) skills: Vec<SessionSkill>,
    /// Whether it has a place for skills, so it can be given more.
    pub(crate) may_get_skills: bool,
    /// The hooks that it was set up with, those that are switched off included.
    pub(crate) hooks: Vec<SessionHook>,
    /// The user's word on each of its MCP servers' tools and web tools, by the name the model
    /// calls it by.
    pub(crate) tools: BTreeMap<String, ToolWord>,
    /// What is around the session's commands.
    pub(crate) sandbox: SandboxSetting,
    /// Who answers a call that needs a decision.
    pub(crate) when_asked: WhenAsked,
    /// The flag that it was given as, if it was, which each session Halter starts goes by.
    pub(crate) when_asked_flag: Option<&'static str>,
    /// The model that can answer for the user, whether or not it does now, or why there is none, as
    /// the end of a sentence.
    pub(crate) reviewer_to_ask: Result<ReadyReviewer, String>,
    /// Why its model could not be set up as the session opened, when it couldn't.
    pub(crate) missing: Option<HeldPrompts>,
    /// Why the session takes no checkpoints, when it doesn't.
    pub(crate) checkpoints_off: Option<CheckpointsOff>,
    /// How many days it keeps checkpoints.
    pub(crate) keep_days: u32,
    /// How long it waits for a model that can't be reached.
    pub(crate) wait_for_model: WaitForModel,
    /// Whether it allows only models that run on this machine, and which files say so.
    pub(crate) only_local: OnlyLocal,
    /// The stored API keys, by provider.
    pub(crate) key_providers: Vec<api_keys::ProviderAccounts>,
    /// Why the account list or provider checks are unavailable.
    pub(crate) key_problem: Option<String>,
}

impl InForce {
    /// Replaces the old credential snapshot, or shows why it cannot be read.
    pub(crate) fn take_key_inventory(
        &mut self,
        inventory: Result<Vec<api_keys::ProviderAccounts>, String>,
    ) {
        match inventory {
            Ok(providers) => {
                self.key_providers = providers;
                self.key_problem = None;
            }
            Err(why) => {
                self.key_providers.clear();
                self.key_problem = Some(why);
            }
        }
    }

    /// The model that answers for the user now, when one does.
    pub(crate) fn answering_reviewer(&self) -> Option<&ModelSettings> {
        let ready = self.reviewer_to_ask.as_ref().ok();
        let answers = self.when_asked == WhenAsked::Review;
        ready.filter(|_| answers).map(|ready| &ready.model)
    }

    /// How much of `host` the session's commands reach without a question.
    fn reach_of(&self, host: &str) -> HostReach {
        self.host_rule
            .as_ref()
            .map_or(HostReach::Whole, |rule| rule.reach_of(host))
    }

    /// Whether the model can call the tools of the MCP server `name`.
    pub(crate) fn uses(&self, name: &str) -> bool {
        self.servers.iter().any(|server| server == name) && !self.servers_off.contains(name)
    }

    /// Whether the session was set up to let the model propose notes, also while the user has that
    /// off.
    pub(crate) fn can_propose_notes(&self) -> bool {
        self.tools.contains_key(PROPOSE_NOTE)
    }

    /// Whether the session was set up to let the model ask explorers, also while the user has that
    /// off.
    pub(crate) fn can_ask_explorers(&self) -> bool {
        self.tools.contains_key(EXPLORE)
    }

    /// Whether the session was set up to let the model ask the advisor, also while the user has that
    /// off.
    pub(crate) fn can_ask_the_advisor(&self) -> bool {
        self.tools.contains_key(ASK_ADVISOR)
    }

    /// Whether the session was set up with the web search, also while the user has it off.
    pub(crate) fn has_the_search(&self) -> bool {
        self.tools.contains_key(WebTool::Search.name())
    }

    /// Takes in what the user said when they were asked whether the search is on. It holds where
    /// the session asks first, since a policy file that says more was changed after it.
    pub(crate) fn search_was_asked_about(&mut self, choice: Option<Decision>) {
        if let Some(choice) = choice
            && self.tools.get(WebTool::Search.name()) == Some(&ToolWord::Ask)
        {
            let is_on = choice == Decision::Allowed;
            self.tools.extend(words_for_the_search(is_on));
        }
    }
}

/// How long the open session waits for a model that can't be reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WaitForModel {
    /// The minutes.
    pub(crate) minutes: u32,
    /// Whether they were given as a flag, which each session Halter starts goes by.
    pub(crate) is_a_flag: bool,
}

/// How the screen looks now.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Appearance {
    /// The theme.
    pub(crate) theme: ThemeName,
    /// How much of each step is shown.
    pub(crate) view: View,
    /// Whether the bell rings.
    pub(crate) bell: Bell,
    /// Who writes the titles of the parts of the work.
    pub(crate) step_titles: StepTitles,
    /// Whether a page opens in the browser by itself.
    pub(crate) open_pages: OpenPages,
}

/// What a key asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nothing outside the page.
    Nothing,
    /// To close the page.
    Close,
    /// To change this setting in the policy file, which held the policy given with it.
    Change(Box<Policy>, PolicyChange),
    /// To take back this host, which the user allowed for the session.
    TakeBack(String),
    /// To switch this MCP server on or off in the open session alone, since the policy file has
    /// it that way already.
    SwitchServer(String, bool),
    /// To switch this skill on or off in the open session alone, since the policy file has it that
    /// way already.
    SwitchSkill(String, bool),
    /// To show what a skill says to the model.
    ShowSkill(FoundSkill),
    /// To show all of this and ask whether the user approves it.
    Review(ToReview),
    /// To keep the user's yes to what they were shown and turn it on.
    Approve(Reviewed),
    /// To read the MCP server of this name for a review.
    ReadServer(String),
    /// To start a server for the second step of its review, with its credentials or without.
    StartServer(Box<ReadServer>, bool),
    /// To look for the MCP server of this config.
    FindServer(Box<ServerConfig>),
    /// To add this MCP server to the policy file and store its keys, those of the given names also
    /// in the place of other ones.
    AddServer(Box<NewServer>, BTreeSet<String>),
    /// To take a step in the setup of GitHub.
    GitHub(GitHubAsk),
    StartNewSession,
    /// To put this text on the clipboard. The second one says what it is, as in "the GitHub link".
    Copy(String, &'static str),
    /// To keep the user's yes to a server and turn it on.
    ApproveServer(Box<ApprovedServer>),
    /// To show all of what the sheet in sight is about.
    ShowInFull(String),
    /// To switch the hook with settings of this SHA-256 on or off in the open session alone, since
    /// the policy file has it that way already or no longer has it.
    SwitchHook(String, bool),
    /// To show the script of a hook with this command.
    ShowScript(Vec<String>),
    /// To give the tool that the model calls by this name another word in the open session alone,
    /// since the policy file has it that way already.
    SetToolHere(String, ToolWord),
    /// To turn the web search on or off in the open session alone, since the policy file has it
    /// that way already.
    SwitchSearch(bool),
    /// To make this change in the open session alone, since the policy file has it that way already.
    SwitchHere(PolicyChange),
    /// To choose the advisor's model.
    PickAdvisor,
    /// To change how the screen looks.
    Look(SlashCommand),
    /// To open the user's policy file in their editor, at this line where one is wrong.
    OpenFile(Option<usize>),
    /// A yes to a review that the window has no room to show whole.
    NotRead,
    /// A yes to a question that the window has no room to show whole.
    NotInSight,
    /// A request to the account manager.
    ApiKey(api_keys::Ask),
}

/// The page: the sheets the user went through to the one in sight, and the policy file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SettingsPage {
    file: PolicyFile,
    in_force: InForce,
    /// The sheets, the one in sight last. Never empty.
    open: Vec<OpenSheet>,
    /// What the last change came to, in a sentence that stands where the chosen row's words do.
    said: Option<String>,
}

/// A sheet and where the user is on it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenSheet {
    sheet: Sheet,
    chosen: usize,
    /// Since when it is in sight, which the yes of a question is timed from.
    shown_at: Option<Timestamp>,
    /// Whether the last draw had room for all of it.
    whole_in_sight: bool,
    /// Whether the user has had all that there is to it in their pager.
    was_read: bool,
}

impl OpenSheet {
    fn new(sheet: Sheet, chosen: usize) -> OpenSheet {
        OpenSheet {
            sheet,
            chosen,
            shown_at: None,
            whole_in_sight: false,
            was_read: false,
        }
    }
}

/// One screen of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sheet {
    /// Every setting.
    Settings,
    /// The MCP servers in the policy file.
    Servers,
    /// A step in adding one.
    AddServer(Box<AddServer>),
    /// The built-in servers and the manual setup path.
    ServerCatalog,
    /// A GitHub sign-in in progress, with a code and link that can be copied.
    GitHubWaiting(String, bool),
    GitHubRepositories(Box<RepositoryStep>),
    /// A GitHub connection whose tools are not enabled until the user approves them.
    GitHubReview(Box<Draft>),
    GitHubOutcome(GitHubOutcome),
    /// One of them.
    Server(String),
    /// What a server is, before it is started for a review.
    ReadServer(Box<ReadServer>),
    /// The server of this name while it starts for its review.
    StartingServer(String),
    /// The tools that it has, once it was started.
    OfferingServer(Box<OfferingServer>),
    /// The permission of a server's tool, by the names of both.
    Tool(String, String),
    /// The skills of the project, of the user and of the open session.
    Skills,
    /// The hooks that count in the project.
    Hooks,
    /// The hosts that commands may reach.
    Hosts,
    /// The text field for one more, with what is typed so far.
    AddHost(String),
    /// The settings of checkpoints.
    Checkpoints,
    /// How long checkpoints are kept.
    KeepDays,
    /// How long a session waits for a model that can't be reached.
    WaitForModel,
    /// Who answers a call that needs approval.
    Approvals,
    /// The API keys stored for model providers, by account name.
    ApiKeys,
    /// The accounts of one provider.
    ApiKeysProvider(String),
    /// The provider picker for adding a key.
    ApiKeysAdd,
    /// The text field for the name of a new key for this provider, and what has been typed.
    ApiKeysAddName {
        provider: String,
        typed: String,
    },
    /// The paste field for the key itself, with the provider name, the key name, and what has been
    /// typed.
    ApiKeysAddKey {
        provider: String,
        name: String,
        typed: PastedKey,
        testing: bool,
    },
    /// The text field for renaming a key of this provider.
    ApiKeysRename {
        provider: String,
        address: KeyAddress,
        old_name: String,
        typed: String,
    },
    /// How much of the steps shows, and who writes the titles over them.
    StepDisplay,
    /// The theme and the bell.
    Appearance,
    /// The choices of one of them, listed as after this command.
    Look(&'static str),
    /// The question before a change that gives the agent more freedom.
    Question(Question),
}

/// A question that only `y` says yes to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Question {
    /// Whether commands in this project may always reach this host.
    AllowHost(String),
    /// Whether a tool may run without a question.
    Unasked(SetTool),
    /// Whether the web search is turned on.
    SearchOn,
    /// Whether the web search is turned on in the open session alone.
    SearchOnHere,
    /// Whether the user approves what they were just shown.
    Approve(Reviewed),
    /// Whether a server may be started with its credentials, which did not list its tools without
    /// them for this reason.
    WithCredentials(Box<ReadServer>, String),
    /// Whether the keys of these names may take the place of others that are stored, for a server
    /// that is being added. The last one is the one that the question is about.
    ReplaceKey(Box<NewServer>, Vec<String>),
    /// Whether to retire an account name that earlier profiles may still select.
    RetireAccount {
        address: KeyAddress,
        name: String,
        rename: Option<String>,
    },
    /// Whether a hook that can block calls may be turned off.
    HookOff(HookOff),
    /// Whether models that run elsewhere may be used again.
    HostedModels,
    /// Whether checkpoints may be turned off.
    CheckpointsOff,
    /// Whether a model may answer approvals.
    ReviewerAnswers,
    /// Whether calls may be refused where no sandbox is around them, which also lets commands
    /// run that Halter can't read.
    UnreadableRuns,
}

/// Rows that stand together, under headings where they have any.
#[derive(Default)]
struct Table {
    headings: Vec<&'static str>,
    rows: Vec<Row>,
}

/// A row of a sheet's table.
struct Row {
    name: String,
    value: String,
    /// What stands in the columns after the value's.
    more: Vec<String>,
    /// What the row is or does, in full sentences.
    about: Vec<String>,
    /// What Return does on it.
    does: String,
    then: OnReturn,
    /// What `x` on it takes away, which is what the row stands for.
    removes: Option<Removal>,
}

impl Row {
    fn cells(&self) -> impl Iterator<Item = &str> {
        let first = [self.name.as_str(), self.value.as_str()];
        first
            .into_iter()
            .chain(self.more.iter().map(String::as_str))
    }
}

/// Something that `x` takes away.
enum Removal {
    /// A host of this project's list in the policy file.
    ProjectHost(String),
    /// A host that the user allowed for the session.
    SessionHost(String),
    /// Something that is on and waits for a review, from what the policy file has on. This turns it
    /// off.
    Unreviewed(Box<OnReturn>),
    /// A stored API key account for a provider.
    ApiKeyAccount(KeyAddress, String),
}

/// What Return on a row does.
#[derive(Clone)]
enum OnReturn {
    Open(Sheet),
    Change(PolicyChange),
    /// To switch an MCP server on or off in the open session alone.
    SwitchServer(String, bool),
    /// To switch a skill on or off in the open session alone.
    SwitchSkill(String, bool),
    /// To show all of this and ask whether the user approves it.
    Review(ToReview),
    /// To keep the user's yes to what they were shown and turn it on.
    Approve(Reviewed),
    /// To read the MCP server of this name for a review.
    ReadServer(String),
    /// To start a server for a review, with its credentials or without.
    StartServer(Box<ReadServer>, bool),
    /// To add a server, whose keys of these names also take the place of other ones.
    AddServer(Box<NewServer>, BTreeSet<String>),
    GitHub(GitHubAsk),
    StartNewSession,
    Back,
    /// To switch a hook on or off in the open session alone, by the SHA-256 of its settings.
    SwitchHook(String, bool),
    /// To give a tool another word in the open session alone, by the name the model calls it by.
    SetToolHere(String, ToolWord),
    /// To turn the web search on or off in the open session alone.
    SwitchSearch(bool),
    /// To make this change in the open session alone, since the policy file has it that way already.
    SwitchHere(PolicyChange),
    /// To choose the advisor's model.
    PickAdvisor,
    /// To confirm removing or renaming a saved account.
    RetireAccount {
        address: KeyAddress,
        name: String,
        rename: Option<String>,
    },
    Look(SlashCommand),
    /// The choice that holds already, kept for later sessions too.
    Keep(SlashCommand),
    /// Nothing, since the row is the choice that holds already.
    Stay,
    /// Nothing, since there is nothing more to choose.
    Nothing,
}

impl Question {
    fn title(&self) -> String {
        let title = match self {
            Question::Unasked(set) => return set.title(),
            Question::HookOff(hook) => return hook.title(),
            Question::Approve(reviewed) => return reviewed.title(),
            Question::WithCredentials(server, _) => {
                return format!("Start {} with its credentials?", server.name);
            }
            Question::ReplaceKey(_, names) => {
                return format!("Replace the stored {}?", last_of(names));
            }
            Question::RetireAccount { name, rename, .. } => {
                return match rename {
                    Some(new) => format!("Rename {name} to {new}?"),
                    None => format!("Remove {name}?"),
                };
            }
            Question::AllowHost(_) => "Allow this host in every session?",
            Question::SearchOn | Question::SearchOnHere => "Turn the web search on?",
            Question::HostedModels => "Allow hosted models?",
            Question::CheckpointsOff => "Turn checkpoints off?",
            Question::ReviewerAnswers => "Let the reviewer model answer?",
            Question::UnreadableRuns => "Let commands run that Halter can't read?",
        };
        title.to_owned()
    }

    fn words(&self, policy: &Policy, in_force: &InForce) -> String {
        match self {
            Question::AllowHost(host) => format!(
                "Commands in {} can then send data to {host} without asking.",
                in_force.project
            ),
            Question::Unasked(set) => set.words(policy, in_force),
            Question::HookOff(hook) => hook.words(),
            Question::Approve(reviewed) => reviewed.words(),
            Question::WithCredentials(server, why) => {
                server_steps::what_credentials_mean(server, why)
            }
            Question::ReplaceKey(server, names) => format!(
                "Another value is stored for {0} already. With the new one, every MCP server that \
                 gets {0} gets that. The old value is lost. {1} can't have a value of its own, \
                 since it looks for that name.",
                last_of(names),
                server.name
            ),
            Question::RetireAccount { address, name, .. } => format!(
                "This takes away {name} at {address}. Sessions and profiles that name it will need another account the next time they open. The old name can't be used for a different key."
            ),
            Question::SearchOn => web_search::what_turning_it_on_means(in_force),
            Question::SearchOnHere => web_search::what_turning_it_on_here_means(),
            Question::HostedModels => local_models::what_hosted_models_mean(policy),
            Question::CheckpointsOff => "New sessions won't save your files before they change \
                them, so /rewind can't bring files back in those sessions."
                .to_owned(),
            Question::ReviewerAnswers => {
                let profile = policy
                    .review
                    .as_ref()
                    .map(|review| review.profile.display());
                let model = profile.map_or_else(String::new, |path| format!(" in {path}"));
                let sent = match &policy.review {
                    Some(review) if review.send_files => {
                        " Its provider is sent the script files that such a call runs."
                    }
                    _ => "",
                };
                format!(
                    "In new sessions, the model{model} approves or refuses calls in your place. \
                     It can approve a command that you would refuse. You answer only when it \
                     can't decide.{sent}"
                )
            }
            Question::UnreadableRuns => "Your sandbox setting is outside, so Halter stops a \
                command it can't read, such as one put together while it runs. With this setting, \
                new sessions run it without asking. They refuse every other call that needs \
                approval."
                .to_owned(),
        }
    }

    /// What `y` does, in words and then for the page.
    fn yes(&self) -> (String, OnReturn) {
        let (words, change) = match self {
            Question::Unasked(set) => return (set.yes(), set.to_do()),
            Question::HookOff(hook) => return ("turn it off".to_owned(), hook.to_do()),
            Question::Approve(reviewed) => {
                let words = reviewed.yes().to_owned();
                return (words, OnReturn::Approve(reviewed.clone()));
            }
            Question::WithCredentials(server, _) => {
                let words = "start it with its credentials".to_owned();
                return (words, OnReturn::StartServer(server.clone(), true));
            }
            Question::ReplaceKey(server, names) => {
                let replace = names.iter().cloned().collect();
                let does = OnReturn::AddServer(server.clone(), replace);
                return ("replace it".to_owned(), does);
            }
            Question::RetireAccount {
                address,
                name,
                rename,
            } => {
                return (
                    if rename.is_some() {
                        "rename the account"
                    } else {
                        "remove the key"
                    }
                    .to_owned(),
                    OnReturn::RetireAccount {
                        address: address.clone(),
                        name: name.clone(),
                        rename: rename.clone(),
                    },
                );
            }
            Question::AllowHost(host) => (
                "allow it for this project",
                PolicyChange::Host {
                    host: host.clone(),
                    allowed: true,
                },
            ),
            Question::SearchOn => ("turn it on", PolicyChange::Search(true)),
            Question::SearchOnHere => {
                return ("turn it on".to_owned(), OnReturn::SwitchSearch(true));
            }
            Question::HostedModels => ("allow them", PolicyChange::OnlyLocal(false)),
            Question::CheckpointsOff => ("turn them off", PolicyChange::Checkpoints(false)),
            Question::ReviewerAnswers => {
                ("let it answer", PolicyChange::WhenAsked(WhenAsked::Review))
            }
            Question::UnreadableRuns => {
                ("let them run", PolicyChange::WhenAsked(WhenAsked::Refuse))
            }
        };
        (words.to_owned(), OnReturn::Change(change))
    }

    /// What Esc does.
    fn no(&self) -> &'static str {
        match self {
            Question::AllowHost(_) | Question::ReplaceKey(..) | Question::RetireAccount { .. } => {
                "go back"
            }
            Question::HookOff(_) => "keep it on",
            Question::Approve(reviewed) => reviewed.no(),
            Question::WithCredentials(..) => LEAVE_IT_OFF,
            Question::CheckpointsOff => "keep them on",
            Question::Unasked(_)
            | Question::HostedModels
            | Question::SearchOn
            | Question::SearchOnHere
            | Question::ReviewerAnswers
            | Question::UnreadableRuns => "keep it as it is",
        }
    }
}

impl SettingsPage {
    /// The page on its first row.
    pub(crate) fn new(file: PolicyFile, in_force: InForce) -> SettingsPage {
        SettingsPage {
            file,
            in_force,
            open: vec![OpenSheet::new(Sheet::Settings, 0)],
            said: None,
        }
    }

    /// Takes in the policy file and the session as they are now, and says `said` about them. The
    /// user stays on the row they are on, wherever it is by now, unless the file can't be used
    /// any more.
    pub(crate) fn file_is(
        &mut self,
        file: PolicyFile,
        in_force: InForce,
        said: Option<String>,
        look: Appearance,
    ) {
        let name = self
            .rows(look)
            .into_iter()
            .nth(self.sheet().chosen)
            .map(|row| row.name);
        self.file = file;
        self.in_force = in_force;
        self.said = said;
        if self.is_broken() {
            self.open.truncate(1);
        }
        let servers = &self.file.servers;
        let is_gone = |open: &OpenSheet| match &open.sheet {
            Sheet::Server(name) => servers.iter().all(|server| server.name != *name),
            // It was added. The list can also have a server that only the open session has.
            Sheet::AddServer(step) => {
                let policy = self.file.policy.as_ref();
                step.is_in(|name| {
                    policy.is_ok_and(|policy| policy.extensions.servers.contains_key(name))
                })
            }
            Sheet::ReadServer(read) => servers.iter().all(|server| server.name != read.name),
            // It is over once the page takes in the file again.
            Sheet::StartingServer(_) | Sheet::GitHubWaiting(..) => true,
            Sheet::OfferingServer(server) => {
                servers.iter().all(|other| other.name != server.read.name)
            }
            Sheet::Skills => self.file.skills.is_empty(),
            Sheet::Hooks => self.file.hooks.is_empty(),
            Sheet::Tool(name, tool) => {
                let tools = servers.iter().filter(|server| server.name == *name);
                tools
                    .flat_map(|server| &server.tools)
                    .all(|listed| listed.name != *tool)
            }
            _ => false,
        };
        if let Some(place) = self.open.iter().position(is_gone) {
            let was_added = matches!(self.open[place].sheet, Sheet::AddServer(_));
            self.open.truncate(place);
            // The new server is in the list below the servers that can be added.
            if was_added && matches!(self.sheet().sheet, Sheet::ServerCatalog) {
                self.open.pop();
            }
        }
        let rows = self.rows(look);
        let is_it = |row: &Row| Some(&row.name) == name.as_ref();
        // Two hooks or two skills can have one name, so the row in the same place comes first.
        let same_place = rows.get(self.sheet().chosen).is_some_and(is_it);
        let same_row = (!same_place).then(|| rows.iter().position(is_it)).flatten();
        let last = rows.len().saturating_sub(1);
        let sheet = self.sheet_mut();
        sheet.chosen = same_row.unwrap_or(sheet.chosen.min(last));
    }

    /// Whether the page shows only what is wrong with the policy file.
    pub(crate) fn is_broken(&self) -> bool {
        self.file.policy.is_err()
    }

    /// The rows of the sheet in sight, or none while the policy file can't be used.
    fn rows(&self, look: Appearance) -> Vec<Row> {
        self.file.policy.as_ref().map_or_else(
            |_| Vec::new(),
            |policy| {
                rows(
                    &self.sheet().sheet,
                    policy,
                    &self.file,
                    &self.in_force,
                    look,
                )
            },
        )
    }

    fn sheet(&self) -> &OpenSheet {
        self.open.last().expect("the first sheet is never closed")
    }

    fn sheet_mut(&mut self) -> &mut OpenSheet {
        self.open
            .last_mut()
            .expect("the first sheet is never closed")
    }

    /// Notes that the page is drawn at `now`, and whether all that counts was in sight.
    pub(crate) fn drawn_at(&mut self, now: Timestamp, whole_in_sight: bool) {
        let sheet = self.sheet_mut();
        sheet.shown_at.get_or_insert(now);
        sheet.whole_in_sight = whole_in_sight;
    }

    /// Whether the page takes a key pressed at `now`: the yes to a question or to a step of a
    /// review waits until that has been in sight a moment.
    pub(crate) fn takes_key_at(&mut self, code: KeyCode, now: Timestamp) -> bool {
        let sheet = self.sheet_mut();
        let is_yes = matches!(code, KeyCode::Char('y' | 'Y' | 'c' | 'C'));
        let follows_a_yes = matches!(
            sheet.sheet,
            Sheet::OfferingServer(_) | Sheet::Question(Question::WithCredentials(..))
        );
        if is_yes && follows_a_yes {
            let counts = settled(sheet.shown_at, SETTLE_AFTER_THE_SAME_KEY, now);
            if !counts {
                // A key that is held down never settles.
                sheet.shown_at = None;
            }
            return counts;
        }
        let waits = match &sheet.sheet {
            Sheet::Question(_) => code != KeyCode::Esc,
            Sheet::ReadServer(_) => is_yes,
            Sheet::AddServer(step) => step.follows() && code == KeyCode::Enter,
            Sheet::GitHubReview(_) | Sheet::GitHubOutcome(_) => code == KeyCode::Enter,
            _ => false,
        };
        !waits || settled(sheet.shown_at, SETTLE, now)
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode, look: Appearance) -> Asked {
        if code == KeyCode::Esc {
            if self.open.len() == 1 {
                return Asked::Close;
            }
            self.open.pop();
            self.said = None;
            return Asked::Nothing;
        }
        let policy = match &self.file.policy {
            Ok(policy) => policy.clone(),
            Err(broken) if broken.is_own && matches!(code, KeyCode::Char('e' | 'E')) => {
                return Asked::OpenFile(broken.line);
            }
            Err(_) => return Asked::Nothing,
        };
        if let Some(asked) = self.key_in_accounts(code, look) {
            return asked;
        }
        match &self.sheet().sheet {
            Sheet::Question(question) => {
                let then = question.yes().1;
                return self.answer(then, code, policy, look);
            }
            Sheet::AddHost(typed) => {
                let typed = typed.clone();
                self.key_in_text_field(typed, code, &policy);
                return Asked::Nothing;
            }
            Sheet::AddServer(step) => {
                let stepped = step.take_key(code, &policy);
                return self.step(stepped);
            }
            Sheet::ReadServer(_) => return self.key_in_a_review(code),
            Sheet::StartingServer(_) | Sheet::GitHubWaiting(..) => return Asked::Nothing,
            Sheet::OfferingServer(_) if matches!(code, KeyCode::Char(_)) => {
                return self.key_in_a_review(code);
            }
            Sheet::Settings
            | Sheet::OfferingServer(_)
            | Sheet::Servers
            | Sheet::ServerCatalog
            | Sheet::GitHubRepositories(_)
            | Sheet::GitHubReview(_)
            | Sheet::GitHubOutcome(_)
            | Sheet::Server(_)
            | Sheet::Tool(..)
            | Sheet::Skills
            | Sheet::Hooks
            | Sheet::Hosts
            | Sheet::Checkpoints
            | Sheet::KeepDays
            | Sheet::WaitForModel
            | Sheet::Approvals
            | Sheet::StepDisplay
            | Sheet::Appearance
            | Sheet::Look(_)
            | Sheet::ApiKeys
            | Sheet::ApiKeysProvider(_)
            | Sheet::ApiKeysAdd
            | Sheet::ApiKeysAddName { .. }
            | Sheet::ApiKeysAddKey { .. }
            | Sheet::ApiKeysRename { .. } => {}
        }
        if matches!(code, KeyCode::Char('c' | 'C'))
            && let Sheet::GitHubRepositories(step) = &self.sheet().sheet
        {
            return Asked::Copy(step.installation_url.clone(), "the GitHub link");
        }
        let rows = self.rows(look);
        let last = rows.len().saturating_sub(1);
        match code {
            KeyCode::Up => self.go_to(self.sheet().chosen.saturating_sub(1)),
            KeyCode::Down => self.go_to((self.sheet().chosen + 1).min(last)),
            KeyCode::Char('e' | 'E') => return Asked::OpenFile(None),
            KeyCode::Char('d' | 'D') => return self.shows(),
            KeyCode::Char('x' | 'X') => return self.remove_chosen(rows, policy, look),
            KeyCode::Enter => {
                let row = rows.get(self.sheet().chosen);
                return self.enter(row.map(|row| row.then.clone()), policy, look);
            }
            _ => {}
        }
        Asked::Nothing
    }

    fn remove_chosen(&mut self, rows: Vec<Row>, policy: Policy, look: Appearance) -> Asked {
        let row = rows.into_iter().nth(self.sheet().chosen);
        match row.and_then(|row| row.removes) {
            Some(Removal::ProjectHost(host)) => {
                let allowed = false;
                Asked::Change(Box::new(policy), PolicyChange::Host { host, allowed })
            }
            Some(Removal::SessionHost(host)) => Asked::TakeBack(host),
            Some(Removal::Unreviewed(off)) => self.enter(Some(*off), policy, look),
            Some(Removal::ApiKeyAccount(address, name)) => {
                let question = Question::RetireAccount {
                    address,
                    name,
                    rename: None,
                };
                self.open.push(OpenSheet::new(Sheet::Question(question), 0));
                Asked::Nothing
            }
            None => Asked::Nothing,
        }
    }

    /// Takes a letter on a step of a server's review. A yes counts once the user could see all
    /// there is.
    fn key_in_a_review(&mut self, code: KeyCode) -> Asked {
        let KeyCode::Char(letter) = code else {
            return Asked::Nothing;
        };
        let (in_full, yes, again) = match &self.sheet().sheet {
            Sheet::ReadServer(server) => {
                let starts = Asked::StartServer(server.clone(), false);
                (&server.in_full, Some(starts), None)
            }
            Sheet::OfferingServer(server) => {
                let approved = server_steps::approved(server, &self.file.servers);
                let again = Asked::StartServer(Box::new(server.read.clone()), true);
                (
                    &server.in_full,
                    approved.map(|approved| Asked::ApproveServer(Box::new(approved))),
                    server.lacks_credentials.then_some(again),
                )
            }
            _ => return Asked::Nothing,
        };
        let does = match letter.to_ascii_lowercase() {
            'd' => return Asked::ShowInFull(in_full.clone()),
            'e' => return Asked::OpenFile(None),
            'y' => yes,
            'c' => again,
            _ => None,
        };
        let Some(does) = does else {
            return Asked::Nothing;
        };
        if !(self.sheet().whole_in_sight || self.sheet().was_read) {
            return Asked::NotRead;
        }
        self.open.pop();
        self.said = None;
        does
    }

    /// Does what a key came to in a step that adds a server.
    fn step(&mut self, stepped: Stepped) -> Asked {
        self.said = None;
        match stepped {
            Stepped::Nothing => {}
            Stepped::To(step) => self.sheet_mut().sheet = Sheet::AddServer(Box::new(step)),
            Stepped::Next(step) => self.show_step(step),
            Stepped::Because(why) => self.said = Some(why),
            Stepped::Find(config) => return Asked::FindServer(Box::new(config)),
            Stepped::Add(server) => {
                return Asked::AddServer(Box::new(server), BTreeSet::new());
            }
            Stepped::Copy(text) => return Asked::Copy(text, "the install command"),
        }
        Asked::Nothing
    }

    /// Shows `step` in the place of the one before it.
    fn show_step(&mut self, step: AddServer) {
        let sheet = Sheet::AddServer(Box::new(step));
        *self.sheet_mut() = OpenSheet::new(sheet, 0);
    }

    /// Takes in what came of looking for the server of `config`, which is being added.
    pub(crate) fn show_found(&mut self, config: ServerConfig, found: Found) {
        let Sheet::AddServer(step) = &self.sheet().sheet else {
            return;
        };
        let stepped = match found {
            Found::Server(server) => add_server::next_after(server),
            Found::NotInstalled(command) => step.with_install(config, command),
        };
        self.step(stepped);
    }

    /// Asks whether the keys of `names` may take the place of the ones that are stored, for
    /// `server`. The last of them is the one that has not been asked about.
    pub(crate) fn ask_to_replace(&mut self, server: NewServer, names: Vec<String>) {
        let question = Question::ReplaceKey(Box::new(server), names);
        self.open.push(OpenSheet::new(Sheet::Question(question), 0));
        self.said = None;
    }

    /// Shows the first step of the review of `server`.
    pub(crate) fn show_server(&mut self, server: ReadServer) {
        let sheet = Sheet::ReadServer(Box::new(server));
        self.open.push(OpenSheet::new(sheet, 0));
        self.said = None;
    }

    /// Shows that the server `name` is being started for its review.
    pub(crate) fn show_starting(&mut self, name: &str) {
        let sheet = Sheet::StartingServer(name.to_owned());
        self.open.push(OpenSheet::new(sheet, 0));
        self.said = None;
    }

    /// Shows a cancellable GitHub sign-in, outside the saved settings.
    pub(crate) fn github_waiting(&mut self, message: &str, has_code: bool) {
        if matches!(self.sheet().sheet, Sheet::GitHubWaiting(..)) {
            self.open.pop();
        }
        self.open.push(OpenSheet::new(
            Sheet::GitHubWaiting(message.to_owned(), has_code),
            0,
        ));
        self.said = None;
    }

    /// Shows the next step in the setup of GitHub, which takes the place of the one it follows.
    pub(crate) fn show_github(&mut self, step: GitHubStep) {
        if self.is_broken() {
            return;
        }
        let (sheet, chosen) = match step {
            GitHubStep::Repositories(step) => {
                self.leave_github_repositories();
                let chosen = step.next_row();
                (Sheet::GitHubRepositories(step), chosen)
            }
            GitHubStep::Review(draft) => (Sheet::GitHubReview(draft), 0),
            GitHubStep::Outcome(outcome) => {
                if !outcome.failed() {
                    self.leave_github_repositories();
                    self.leave_the_catalog();
                }
                (Sheet::GitHubOutcome(outcome), 0)
            }
        };
        self.open.push(OpenSheet::new(sheet, chosen));
        self.said = None;
    }

    fn leave_github_repositories(&mut self) {
        if matches!(self.sheet().sheet, Sheet::GitHubRepositories(_)) {
            self.open.pop();
        }
    }

    /// Goes back from the servers that can be added to GitHub's row in the list of those there are.
    fn leave_the_catalog(&mut self) {
        if !matches!(self.sheet().sheet, Sheet::ServerCatalog) {
            return;
        }
        self.open.pop();
        let mut servers = self.file.servers.iter();
        if let Some(index) = servers.position(|server| server.name == GITHUB_SERVER) {
            self.sheet_mut().chosen = index;
        }
    }

    /// Whether Return on the chosen row takes a step in the setup of GitHub that keeps the user on
    /// this page until GitHub has answered.
    pub(crate) fn return_waits_for_github(&self, look: Appearance) -> bool {
        let row = self.rows(look).into_iter().nth(self.sheet().chosen);
        match row.map(|row| row.then) {
            Some(OnReturn::GitHub(ask)) => match ask {
                GitHubAsk::Connect
                | GitHubAsk::SignInAgain
                | GitHubAsk::CheckRepositories(_)
                | GitHubAsk::Review(_)
                | GitHubAsk::Enable(_) => true,
                GitHubAsk::ChooseRepositories(_) | GitHubAsk::Forget => false,
            },
            _ => false,
        }
    }

    /// Takes Return on a row of the setup.
    fn ask_github(&mut self, ask: GitHubAsk) -> Asked {
        let sheet = self.sheet_mut();
        match (&ask, &mut sheet.sheet) {
            (GitHubAsk::Enable(_), _) if !sheet.whole_in_sight => return Asked::NotInSight,
            (GitHubAsk::Enable(_), _) | (_, Sheet::GitHubOutcome(_)) => {
                self.open.pop();
            }
            (GitHubAsk::ChooseRepositories(_), Sheet::GitHubRepositories(step)) => {
                // What was found is out of date once the user has chosen others.
                step.access = RepositoryAccess::NotChecked;
                sheet.chosen = 1;
            }
            _ => {}
        }
        Asked::GitHub(ask)
    }

    /// Shows what came of starting a server for its review.
    pub(crate) fn show_started(&mut self, started: Started) {
        let sheet = match started {
            Started::Offers(server) => Sheet::OfferingServer(server),
            Started::WantsCredentials(server, why) => {
                Sheet::Question(Question::WithCredentials(server, why))
            }
        };
        self.open.push(OpenSheet::new(sheet, 0));
        self.said = None;
    }

    /// Notes that the user has had all of the sheet in sight in their pager.
    pub(crate) fn was_read(&mut self) {
        self.sheet_mut().was_read = true;
    }

    /// What `d` shows of the chosen row.
    fn shows(&self) -> Asked {
        let chosen = self.sheet().chosen;
        let shown = match self.sheet().sheet {
            Sheet::Skills => {
                let skill = self.file.skills.get(chosen);
                skill.map(|skill| Asked::ShowSkill(skill.found.clone()))
            }
            Sheet::Hooks => {
                let hook = self.file.hooks.get(chosen);
                hook.map(|hook| Asked::ShowScript(hook.command.clone()))
            }
            Sheet::GitHubReview(ref draft) => Some(Asked::ShowInFull(draft.details())),
            _ => None,
        };
        shown.unwrap_or(Asked::Nothing)
    }

    /// Takes a key where a host is typed, of which `typed` is there so far.
    fn key_in_text_field(&mut self, mut typed: String, code: KeyCode, policy: &Policy) {
        match code {
            KeyCode::Char(letter) => allowed_hosts::typed(&mut typed, letter),
            KeyCode::Backspace => {
                typed.pop();
            }
            KeyCode::Enter if !typed.is_empty() => {
                match allowed_hosts::new_host(&typed, policy) {
                    Ok(host) => {
                        let question = Sheet::Question(Question::AllowHost(host));
                        self.open.push(OpenSheet::new(question, 0));
                    }
                    Err(why) => self.said = Some(why),
                }
                return;
            }
            _ => return,
        }
        self.said = None;
        self.sheet_mut().sheet = Sheet::AddHost(typed);
    }

    /// Takes in pasted text, which counts only where a server is added, and where a host is typed
    /// up to its first space or line break. It presses no key, so it can change no setting.
    pub(crate) fn take_paste(&mut self, text: &str) {
        if let Sheet::AddServer(step) = &self.sheet().sheet {
            let stepped = step.with(text);
            self.step(stepped);
            return;
        }
        let pasted = text.split_whitespace().next().unwrap_or_default();
        if let Sheet::AddHost(typed) = &mut self.sheet_mut().sheet {
            for letter in pasted.chars() {
                allowed_hosts::typed(typed, letter);
            }
            self.said = None;
        }
        match &mut self.sheet_mut().sheet {
            Sheet::ApiKeysAddKey {
                typed,
                testing: false,
                ..
            } => {
                *typed = PastedKey::pasted(text);
                self.said = None;
            }
            Sheet::ApiKeysAddName { typed, .. } | Sheet::ApiKeysRename { typed, .. } => {
                if valid_account_name(text.trim()) {
                    text.trim().clone_into(typed);
                    self.said = None;
                } else {
                    self.said = Some(api_keys::NAME_RULE.to_owned());
                }
            }
            _ => {}
        }
    }

    /// Opens the manager without passing through the main list of settings.
    pub(crate) fn show_api_keys(&mut self) {
        if !self.is_broken() {
            self.open.truncate(1);
            self.open.push(OpenSheet::new(Sheet::ApiKeys, 0));
        }
    }

    /// Opens only the add form so Esc at the name field returns to the model picker.
    pub(crate) fn add_key_for_model(&mut self, provider: &str) -> bool {
        if self.is_broken()
            || self.in_force.only_local.is_on()
            || self.in_force.key_problem.is_some()
        {
            return false;
        }
        self.open.truncate(1);
        self.open[0] = OpenSheet::new(
            Sheet::ApiKeysAddName {
                provider: provider.to_owned(),
                typed: String::new(),
            },
            0,
        );
        true
    }

    /// Whether this form still waits for this account's check.
    pub(crate) fn waits_for_key(&self, provider: &str, name: &str) -> bool {
        matches!(&self.sheet().sheet, Sheet::ApiKeysAddKey {
            provider: from, name: account, testing: true, ..
        } if from == provider && account == name)
    }

    /// Refreshes the account list in place and shows the result of a management action.
    pub(crate) fn refresh_key_accounts(
        &mut self,
        inventory: Result<Vec<api_keys::ProviderAccounts>, String>,
        said: Option<String>,
    ) {
        self.in_force.take_key_inventory(inventory);
        if self.in_force.key_problem.is_none()
            && let Sheet::ApiKeysProvider(provider) = &self.sheet().sheet
        {
            if let Some(listed) = self
                .in_force
                .key_providers
                .iter()
                .find(|p| &p.name == provider)
            {
                let last = listed.accounts.len().saturating_sub(1);
                self.sheet_mut().chosen = self.sheet().chosen.min(last);
            } else {
                self.open.pop();
                let last = self.in_force.key_providers.len();
                self.sheet_mut().chosen = self.sheet().chosen.min(last);
            }
        }
        self.said = said;
    }

    /// Returns to the accounts after a rename, leaving the form open on failure.
    pub(crate) fn finish_key_rename(&mut self) {
        if matches!(self.sheet().sheet, Sheet::ApiKeysRename { .. }) {
            self.open.pop();
        }
    }

    /// Asks whether the user approves what they were just shown.
    pub(crate) fn ask_about(&mut self, reviewed: Reviewed) {
        let question = Sheet::Question(Question::Approve(reviewed));
        self.open.push(OpenSheet::new(question, 0));
    }

    fn go_to(&mut self, row: usize) {
        self.sheet_mut().chosen = row;
        self.said = None;
    }

    fn enter(&mut self, then: Option<OnReturn>, policy: Policy, look: Appearance) -> Asked {
        match then {
            Some(OnReturn::Open(sheet)) => {
                // A list of choices opens on the one that holds.
                let current = rows(&sheet, &policy, &self.file, &self.in_force, look)
                    .iter()
                    .position(|row| matches!(row.then, OnReturn::Stay | OnReturn::Keep(_)));
                self.open
                    .push(OpenSheet::new(sheet, current.unwrap_or_default()));
                self.said = None;
                Asked::Nothing
            }
            Some(OnReturn::Change(change)) => Asked::Change(Box::new(policy), change),
            Some(OnReturn::SwitchServer(name, on)) => Asked::SwitchServer(name, on),
            Some(OnReturn::SwitchSkill(name, on)) => Asked::SwitchSkill(name, on),
            Some(OnReturn::Review(it)) => Asked::Review(it),
            Some(OnReturn::Approve(reviewed)) => Asked::Approve(reviewed),
            Some(OnReturn::ReadServer(name)) => Asked::ReadServer(name),
            Some(OnReturn::StartServer(server, with_credentials)) => {
                Asked::StartServer(server, with_credentials)
            }
            Some(OnReturn::AddServer(server, replace)) => Asked::AddServer(server, replace),
            Some(OnReturn::GitHub(ask)) => self.ask_github(ask),
            Some(OnReturn::StartNewSession) => Asked::StartNewSession,
            Some(OnReturn::Back) => {
                self.open.pop();
                self.said = None;
                Asked::Nothing
            }
            Some(OnReturn::SwitchHook(hook, on)) => Asked::SwitchHook(hook, on),
            Some(OnReturn::SetToolHere(name, word)) => Asked::SetToolHere(name, word),
            Some(OnReturn::SwitchSearch(on)) => Asked::SwitchSearch(on),
            Some(OnReturn::SwitchHere(change)) => Asked::SwitchHere(change),
            Some(OnReturn::PickAdvisor) => Asked::PickAdvisor,
            Some(OnReturn::RetireAccount {
                address,
                name,
                rename,
            }) => match rename {
                Some(new_name) => Asked::ApiKey(api_keys::Ask::Rename {
                    address,
                    old_name: name,
                    new_name,
                }),
                None => Asked::ApiKey(api_keys::Ask::Remove { address, name }),
            },
            Some(OnReturn::Look(command) | OnReturn::Keep(command)) => Asked::Look(command),
            Some(OnReturn::Stay | OnReturn::Nothing) | None => Asked::Nothing,
        }
    }

    fn answer(&mut self, then: OnReturn, code: KeyCode, policy: Policy, look: Appearance) -> Asked {
        if !matches!(code, KeyCode::Char('y' | 'Y')) {
            return Asked::Nothing;
        }
        if !self.sheet().whole_in_sight {
            return Asked::NotInSight;
        }
        self.open.pop();
        // What was typed is dealt with, so the page goes back to the list it goes on.
        if matches!(self.sheet().sheet, Sheet::AddHost(_)) {
            self.open.pop();
        }
        self.enter(Some(then), policy, look)
    }

    /// What Esc does on the sheet in sight.
    pub(crate) fn escape(&self) -> &'static str {
        match &self.sheet().sheet {
            Sheet::Question(question) => question.no(),
            Sheet::ReadServer(_) | Sheet::OfferingServer(_) => LEAVE_IT_OFF,
            Sheet::StartingServer(_) => "stop it",
            Sheet::ApiKeysAddKey { testing: true, .. } => "cancel the check",
            Sheet::GitHubWaiting(..) | Sheet::GitHubRepositories(_) | Sheet::AddServer(_) => {
                "cancel"
            }
            _ if self.open.len() == 1 => "close",
            _ => "go back",
        }
    }

    /// The keys that act on the chosen one of `rows`, each with what it does.
    fn row_keys(&self, rows: &[Row], names: &KeyNames) -> Vec<KeyHint> {
        let mut keys = Vec::new();
        if !rows.is_empty() {
            keys.push(KeyHint::new("↑ ↓", "choose a row"));
        }
        if let Some(row) = rows.get(self.sheet().chosen) {
            if !matches!(row.then, OnReturn::Stay | OnReturn::Nothing) {
                keys.push(KeyHint::new(names.send, row.does.clone()));
            }
            match &row.removes {
                Some(Removal::Unreviewed(_)) => {
                    keys.push(KeyHint::new("x", format!("turn {} off", row.name)));
                }
                Some(
                    Removal::ProjectHost(_) | Removal::SessionHost(_) | Removal::ApiKeyAccount(..),
                ) => {
                    keys.push(KeyHint::new("x", "remove it"));
                }
                None => {}
            }
        }
        keys
    }

    /// The keys that act on the sheet in sight, each with what it does.
    pub(crate) fn keys(&self, names: &KeyNames, look: Appearance) -> Vec<KeyHint> {
        if let Err(broken) = &self.file.policy {
            let opens = broken.is_own.then(|| KeyHint::new("e", broken.opens()));
            return opens.into_iter().collect();
        }
        if let Sheet::Question(question) = &self.sheet().sheet {
            return vec![KeyHint::new("y", question.yes().0)];
        }
        if let Some(keys) = self.account_form_keys(names) {
            return keys;
        }
        if let Sheet::AddHost(_) = &self.sheet().sheet {
            return vec![KeyHint::new(names.send, "go on")];
        }
        if let Sheet::AddServer(step) = &self.sheet().sheet {
            return step.keys(names);
        }
        if let Sheet::GitHubWaiting(_, has_code) = &self.sheet().sheet {
            return if *has_code {
                vec![
                    KeyHint::new("c", "copy the code"),
                    KeyHint::new("l", "copy the GitHub link"),
                ]
            } else {
                Vec::new()
            };
        }
        if let Sheet::GitHubOutcome(outcome) = &self.sheet().sheet {
            return vec![KeyHint::new(names.send, outcome.action().does)];
        }
        if let Sheet::GitHubReview(_) = &self.sheet().sheet {
            return vec![
                KeyHint::new(names.send, "enable GitHub for this project"),
                KeyHint::new("d", "show tool details"),
            ];
        }
        if let Sheet::StartingServer(_) = &self.sheet().sheet {
            return Vec::new();
        }
        if let Sheet::ReadServer(server) = &self.sheet().sheet {
            return vec![
                KeyHint::new("y", server.next.clone()),
                KeyHint::new("d", "show all of it"),
                KeyHint::new("e", OPEN_THE_FILE),
            ];
        }
        let rows = self.rows(look);
        let mut keys = self.row_keys(&rows, names);
        match &self.sheet().sheet {
            Sheet::OfferingServer(server) => {
                if server_steps::approved(server, &self.file.servers).is_some() {
                    let approves = format!("approve {} and turn it on", server.read.name);
                    keys.push(KeyHint::new("y", approves));
                }
                keys.push(KeyHint::new("d", "show the full tool definitions"));
                if server.lacks_credentials {
                    let again = "start it with its credentials, which can list more tools";
                    keys.push(KeyHint::new("c", again));
                }
            }
            Sheet::GitHubRepositories(_) => {
                keys.push(KeyHint::new("c", "copy the GitHub link"));
                return keys;
            }
            Sheet::Skills => keys.push(KeyHint::new("d", "show SKILL.md")),
            Sheet::Hooks => keys.push(KeyHint::new("d", "show the script")),
            Sheet::ApiKeysProvider(_) => {
                Self::account_row_keys(rows.get(self.sheet().chosen), &mut keys);
            }
            _ => {}
        }
        if !matches!(
            self.sheet().sheet,
            Sheet::StepDisplay
                | Sheet::Appearance
                | Sheet::Look(_)
                | Sheet::ApiKeys
                | Sheet::ApiKeysProvider(_)
                | Sheet::ApiKeysAdd
        ) {
            keys.push(KeyHint::new("e", OPEN_THE_FILE));
        }
        keys
    }

    /// The sheet's lines for a window `width` columns wide. What the last change came to is what
    /// has to be in sight, where there is something to say of one, and else the chosen row with
    /// what is said of it.
    pub(crate) fn lines(&self, look: Appearance, width: usize, theme: &Theme) -> PageLines {
        let room = width.saturating_sub(TEXT_START + MARGIN).max(1);
        let policy = match &self.file.policy {
            Ok(policy) => policy,
            Err(broken) => {
                let mut lines = vec![title("Settings"), Line::default()];
                if let Some(said) = &self.said {
                    lines.extend(paragraph(said, room, theme.text));
                    lines.push(Line::default());
                }
                lines.extend(paragraph(&broken.heading(), room, theme.red));
                lines.push(Line::default());
                lines.extend(paragraph(&broken.problem, room, theme.quiet));
                lines.push(Line::default());
                lines.extend(paragraph(STOPS_NEW_SESSIONS, room, theme.quiet));
                let end = lines.len();
                return PageLines::all_in_sight(lines, 0..end);
            }
        };
        let sheet = self.sheet();
        if let Sheet::Question(question) = &sheet.sheet {
            let mut lines = vec![title(&question.title()), Line::default()];
            lines.extend(paragraph(
                &question.words(policy, &self.in_force),
                room,
                theme.text,
            ));
            let end = lines.len();
            return PageLines::all_in_sight(lines, 0..end);
        }
        if let Some(words) = sheet.sheet.while_it_waits() {
            let mut lines = vec![title(&sheet.sheet.title()), Line::default()];
            lines.extend(paragraph(&words, room, theme.quiet));
            let end = lines.len();
            return PageLines::all_in_sight(lines, 0..end);
        }
        if let Sheet::ReadServer(server) = &sheet.sheet {
            let mut lines = vec![title(&sheet.sheet.title()), Line::default()];
            lines.extend(server_steps::facts(server, room, theme));
            for note in &server.notes {
                lines.push(Line::default());
                lines.extend(paragraph(note, room, theme.quiet));
            }
            let end = lines.len();
            return PageLines::all_in_sight(lines, 0..end);
        }
        if let Sheet::AddServer(step) = &sheet.sheet {
            let keys_go_to = &self.file.keys_go_to;
            let said = self.said.as_deref();
            let (lines, acted_on) = step.lines(&self.in_force, said, keys_go_to, width, theme);
            let end = lines.len();
            return PageLines::all_in_sight(lines, acted_on..end);
        }
        if let Sheet::AddHost(typed) = &sheet.sheet {
            let (lines, field) = text_field(typed, self.said.as_deref(), width, room, theme);
            let end = lines.len();
            return PageLines::all_in_sight(lines, field..end);
        }
        if let Some(lines) = self.account_form_lines(width, room, theme) {
            return lines;
        }
        if sheet.sheet == Sheet::StepDisplay {
            let said = self.said.as_deref();
            return step_display::lines(look, sheet.chosen, said, width, theme);
        }
        let tables = tables(&sheet.sheet, policy, &self.file, &self.in_force, look);
        let mut lines = vec![sheet.sheet.heading(theme), Line::default()];
        if let Sheet::OfferingServer(server) = &sheet.sheet {
            lines.extend(server_steps::facts(&server.read, room, theme));
            lines.extend([Line::default(), Line::default()]);
        }
        let first_row = lines.len() + usize::from(!tables[0].headings.is_empty());
        let last_column = column_starts(&tables).last().copied().unwrap_or_default();
        let hides_a_column = last_column + LEAST_OF_THE_LAST_COLUMN > room;
        let chosen_row = push_tables(&mut lines, &tables, sheet.chosen, width, theme);
        let rows: Vec<Row> = tables.into_iter().flat_map(|table| table.rows).collect();
        lines.extend([Line::default(), Line::default()]);
        let words_from = lines.len();
        // What a server is was there to read in the first step.
        let tools_from = match &sheet.sheet {
            Sheet::OfferingServer(_) => Some(first_row - 1),
            _ => None,
        };
        for (index, words) in self.words_below(&rows).iter().enumerate() {
            if index > 0 {
                lines.push(Line::default());
            }
            lines.extend(paragraph(words, room, theme.quiet));
        }
        let shown_from = if self.said.is_some() {
            words_from
        } else {
            chosen_row
        };
        PageLines {
            yes_covers_from: tools_from.unwrap_or(shown_from),
            hides_a_column: tools_from.is_some() && hides_a_column,
            in_sight: shown_from..lines.len(),
            lines,
            first_row,
            words_from,
        }
    }

    /// What stands under the tables, whose rows are `rows`, in paragraphs.
    fn words_below(&self, rows: &[Row]) -> Vec<String> {
        let sheet = self.sheet();
        let said = self.said.iter().cloned();
        if let Sheet::OfferingServer(server) = &sheet.sheet {
            let means = server_steps::what_a_yes_means(server, &self.file.servers, &self.in_force);
            return said.chain(means).collect();
        }
        if self.said.is_some() {
            return said.collect();
        }
        let chosen = rows.get(sheet.chosen);
        let mut words = chosen.map_or_else(Vec::new, |row| row.about.clone());
        if let (Sheet::Settings, Some(target)) = (&sheet.sheet, &self.file.leads_to) {
            words.push(format!("policy.toml is a link, so changes go to {target}."));
        }
        words
    }
}

/// The lines of a sheet, and what a window that is too low for them has to show.
pub(crate) struct PageLines {
    /// All of them.
    pub(crate) lines: Vec<Line<'static>>,
    /// Which have to be in sight together.
    pub(crate) in_sight: Range<usize>,
    /// The line from which on all has to be in sight before a yes counts.
    yes_covers_from: usize,
    /// Whether the window is too narrow for something that a yes covers.
    hides_a_column: bool,
    /// The line of the first row, under its heading.
    pub(crate) first_row: usize,
    /// Where the words under the tables start while no row is folded.
    words_from: usize,
}

impl PageLines {
    /// The lines of a sheet that has no table.
    pub(crate) fn all_in_sight(lines: Vec<Line<'static>>, in_sight: Range<usize>) -> PageLines {
        PageLines {
            lines,
            yes_covers_from: in_sight.start,
            hides_a_column: false,
            in_sight,
            first_row: 0,
            words_from: 0,
        }
    }

    /// The lines of a page without a question, with a table whose first row is at `first_row` and the
    /// chosen one at `chosen`, and from `words_from` on the words about it, under two empty rows.
    pub(crate) fn with_words_about_a_row(
        lines: Vec<Line<'static>>,
        first_row: usize,
        chosen: usize,
        words_from: usize,
    ) -> PageLines {
        let end = lines.len();
        PageLines {
            first_row,
            words_from,
            ..PageLines::all_in_sight(lines, chosen..end)
        }
    }

    /// Whether a window with room for `rows` lines shows all that a yes covers.
    pub(crate) fn has_a_yes_in(&self, rows: usize) -> bool {
        self.all_fits_in(rows) && !self.hides_a_column
    }

    fn all_fits_in(&self, rows: usize) -> bool {
        self.lines.len() - self.yes_covers_from <= rows
    }

    /// The lines for a window with room for `rows` of them. All that a yes covers is in sight where
    /// it fits. Where the chosen row and the words about it don't both fit, a mark takes the place
    /// of the rows just above the words. Where a single row is missing for the whole page, one of the
    /// two empty rows above the words goes, rather than the title.
    pub(crate) fn folded_into(mut self, rows: usize) -> PageLines {
        if self.words_from > 0 && self.lines.len() == rows + 1 {
            self.words_from -= 1;
            self.lines.remove(self.words_from);
            let moved = |line: usize| {
                if line > self.words_from {
                    line - 1
                } else {
                    line
                }
            };
            self.in_sight = moved(self.in_sight.start)..moved(self.in_sight.end);
            self.yes_covers_from = moved(self.yes_covers_from);
        }
        if self.all_fits_in(rows) {
            self.in_sight.start = self.yes_covers_from;
            return self;
        }
        let too_many = self.in_sight.len().saturating_sub(rows);
        // One empty line stays above the words.
        let between = self.in_sight.start + 1..self.words_from.saturating_sub(1);
        if too_many == 0 || between.len() < 2 {
            return self;
        }
        // The mark takes a line too.
        let left_out = between.end - (too_many + 1).min(between.len())..between.end;
        let fewer = left_out.len() - 1;
        let mark = format!("{}{}", " ".repeat(TEXT_START), marks::FOLDED);
        self.lines.splice(left_out, [Line::from(mark)]);
        self.in_sight.end -= fewer;
        self
    }
}

/// Puts `tables` under `lines`, with their columns in line, and gives back which line the row
/// `chosen` is on, counted over all of them.
fn push_tables(
    lines: &mut Vec<Line<'static>>,
    tables: &[Table],
    chosen: usize,
    width: usize,
    theme: &Theme,
) -> usize {
    let starts = column_starts(tables);
    let mut chosen_line = lines.len();
    let mut before = 0;
    for (place, table) in tables.iter().enumerate() {
        if place > 0 {
            lines.push(Line::default());
            if !table.headings.is_empty() {
                lines.push(Line::default());
            }
        }
        let chosen = chosen.checked_sub(before);
        let line = push_table(lines, table, chosen, &starts, width, theme);
        chosen_line = line.unwrap_or(chosen_line);
        before += table.rows.len();
    }
    chosen_line
}

/// Puts `table` under `lines`, with its columns at `starts`, and gives back which line its row `chosen`
/// is on, if it has that one.
fn push_table(
    lines: &mut Vec<Line<'static>>,
    table: &Table,
    chosen: Option<usize>,
    starts: &[usize],
    width: usize,
    theme: &Theme,
) -> Option<usize> {
    let room = width.saturating_sub(TEXT_START + MARGIN).max(1);
    if !table.headings.is_empty() {
        let headings = table.headings.iter().copied();
        lines.push(cells(headings, starts, room, theme.faint, theme.faint));
    }
    let mut chosen_line = None;
    for (index, row) in table.rows.iter().enumerate() {
        let line = cells(row.cells(), starts, room, theme.text, theme.quiet);
        if chosen == Some(index) {
            chosen_line = Some(lines.len());
            lines.push(marked(line, width, theme));
        } else {
            lines.push(line);
        }
    }
    chosen_line
}

/// The column of the window's text that each column of `tables` starts at, with its widest cell
/// in all of them in sight. The last cell of a row is as wide as it likes.
fn column_starts(tables: &[Table]) -> Vec<usize> {
    let mut widths: Vec<usize> = Vec::new();
    let headings = tables.iter().map(|table| table.headings.clone());
    let rows = tables.iter().flat_map(|table| &table.rows);
    for row in headings.chain(rows.map(|row| row.cells().collect())) {
        let before_the_last = row.len().saturating_sub(1);
        for (column, cell) in row.iter().take(before_the_last).enumerate() {
            if column == widths.len() {
                widths.push(0);
            }
            widths[column] = widths[column].max(display_width(cell));
        }
    }
    let mut starts = vec![0];
    for width in widths {
        starts.push(starts[starts.len() - 1] + width + COLUMN_GAP);
    }
    starts
}

/// The text field a host is typed in, with what there is to say about it, and which line the
/// field is on.
fn text_field(
    typed: &str,
    said: Option<&str>,
    width: usize,
    room: usize,
    theme: &Theme,
) -> (Vec<Line<'static>>, usize) {
    let mut lines = vec![title("Add a host"), Line::default()];
    lines.extend(paragraph(allowed_hosts::what_to_type(), room, theme.quiet));
    lines.push(Line::default());
    // The end of a long name is the part being typed.
    let shown = with_unseen_written_out(typed);
    let mut end = shown.as_str();
    while display_width(end) > room.saturating_sub(1) {
        let mut letters = end.chars();
        letters.next();
        end = letters.as_str();
    }
    let field_line = lines.len();
    lines.push(writing_row(end, true, width, theme));
    if let Some(said) = said {
        lines.push(Line::default());
        lines.extend(paragraph(said, room, theme.text));
    }
    (lines, field_line)
}

/// A row of a text field that holds `text`, with the cursor after it where the user is there.
fn writing_row(text: &str, has_cursor: bool, width: usize, theme: &Theme) -> Line<'static> {
    let bar = format!("{}{}", " ".repeat(MARGIN), marks::BAR);
    let gap = " ".repeat(TEXT_START - display_width(&bar));
    let mut row = Line::from(vec![
        Span::styled(bar + &gap, Style::new().fg(theme.green)),
        Span::styled(text.to_owned(), Style::new().fg(theme.text)),
    ]);
    if has_cursor {
        let cursor = Style::new().add_modifier(Modifier::REVERSED);
        row.push_span(Span::styled(" ", cursor));
    }
    row.push_span(Span::raw(" ".repeat(width.saturating_sub(row.width()))));
    row.style(Style::new().bg(theme.writing_fill))
}

/// The name that a question about several of them is about now.
fn last_of(names: &[String]) -> &str {
    names.last().map_or("", String::as_str)
}

impl Sheet {
    /// The title as the page shows it over its tables. An outcome's says whether it went well.
    fn heading(&self, theme: &Theme) -> Line<'static> {
        let Sheet::GitHubOutcome(outcome) = self else {
            return title(&self.title());
        };
        let (mark, colour) = if outcome.failed() {
            (marks::FAILED, theme.red)
        } else {
            (marks::PASSED, theme.green)
        };
        title(&format!("{mark} {}", outcome.title())).style(Style::new().fg(colour))
    }

    /// What a sheet says that only waits for something, or none for the others.
    fn while_it_waits(&self) -> Option<String> {
        match self {
            Sheet::GitHubWaiting(message, _) => Some(message.clone()),
            Sheet::StartingServer(name) => Some(server_steps::while_it_starts(name)),
            _ => None,
        }
    }

    fn title(&self) -> String {
        let title = match self {
            Sheet::Server(name) => return format!("MCP server {name}"),
            Sheet::Tool(_, tool) => return format!("Permission for {tool}"),
            Sheet::Question(question) => return question.title(),
            Sheet::ReadServer(server) => return server_steps::first_title(server),
            Sheet::OfferingServer(server) => return server_steps::second_title(server),
            Sheet::StartingServer(name) => return format!("Starting MCP server {name}"),
            Sheet::Settings => "Settings",
            Sheet::Servers => "MCP servers",
            Sheet::ServerCatalog | Sheet::AddServer(_) => "Add an MCP server",
            Sheet::GitHubWaiting(..) => "Sign in with GitHub",
            Sheet::GitHubRepositories(_) => "Choose GitHub repositories",
            Sheet::GitHubReview(_) => "Enable GitHub",
            Sheet::GitHubOutcome(outcome) => outcome.title(),
            Sheet::Skills => "Skills",
            Sheet::Hooks => "Hooks",
            Sheet::Hosts => "Allowed hosts",
            Sheet::AddHost(_) => "Add a host",
            Sheet::Checkpoints => "Checkpoints",
            Sheet::KeepDays => "How long to keep checkpoints",
            Sheet::WaitForModel => "How long to wait for a model",
            Sheet::Approvals => "Approvals",
            Sheet::StepDisplay => "Step display",
            Sheet::Appearance => "Appearance",
            Sheet::Look("/theme") => "Theme",
            Sheet::Look("/open-pages") => "Open pages in the browser",
            Sheet::Look(_) => "Bell",
            Sheet::ApiKeys => "API keys",
            Sheet::ApiKeysProvider(name) => return format!("API keys / {name}"),
            Sheet::ApiKeysAdd => "Add a key",
            Sheet::ApiKeysAddName { provider, .. } => return format!("Add a key for {provider}"),
            Sheet::ApiKeysAddKey { provider, name, .. } => {
                return format!("Add a key for {provider}, named {name}");
            }
            Sheet::ApiKeysRename {
                provider, old_name, ..
            } => return format!("Rename {old_name} for {provider}"),
        };
        title.to_owned()
    }
}

/// The rows of a sheet, from the first table to the last.
fn rows(
    sheet: &Sheet,
    policy: &Policy,
    file: &PolicyFile,
    in_force: &InForce,
    look: Appearance,
) -> Vec<Row> {
    let tables = tables(sheet, policy, file, in_force, look);
    tables.into_iter().flat_map(|table| table.rows).collect()
}

/// The tables of a sheet. There is at least one.
fn tables(
    sheet: &Sheet,
    policy: &Policy,
    file: &PolicyFile,
    in_force: &InForce,
    look: Appearance,
) -> Vec<Table> {
    let servers = file.servers.as_slice();
    let table = |headings: [&'static str; 2], rows| Table {
        headings: headings.to_vec(),
        rows,
    };
    match sheet {
        Sheet::Settings => vec![
            table(
                ["This project", "Now"],
                vec![
                    servers::settings_row(servers, in_force),
                    skills::settings_row(&file.skills, in_force),
                    hooks::settings_row(&file.hooks, in_force),
                    allowed_hosts::settings_row(policy, in_force),
                ],
            ),
            table(
                ["All projects", "Now"],
                settings_rows(policy, file, in_force, look),
            ),
        ],
        Sheet::Servers => {
            let add = github::table_of(add_row(file.github_app.is_some()));
            let listed = !servers.is_empty();
            let listed = listed.then(|| servers::servers_table(servers, in_force));
            listed.into_iter().chain(add).collect()
        }
        Sheet::ServerCatalog => {
            let mut custom = add_server::add_row();
            "Custom server".clone_into(&mut custom.name);
            vec![Table {
                headings: Vec::new(),
                rows: vec![github::picker_row(policy), custom],
            }]
        }
        Sheet::GitHubRepositories(step) => vec![Table {
            headings: Vec::new(),
            rows: step.rows(),
        }],
        Sheet::GitHubReview(draft) => github::table_of(github::review_row(draft, in_force)),
        Sheet::GitHubOutcome(outcome) => github::table_of(outcome.action()),
        Sheet::Server(name) => {
            let server = servers.iter().find(|server| server.name == *name);
            let mut tables = server.map_or_else(
                || vec![Table::default()],
                |server| servers::server_tables(server, servers, in_force),
            );
            tables.extend(github::sign_in_table(
                policy,
                name,
                file.github_app.as_ref(),
            ));
            tables
        }
        Sheet::Tool(name, tool) => {
            let server = servers.iter().find(|server| server.name == *name);
            vec![server.map_or_else(Table::default, |server| {
                tool_permission::choices(server, tool, servers, in_force)
            })]
        }
        Sheet::Skills => vec![skills::skills_table(&file.skills, in_force)],
        Sheet::Hooks => vec![hooks::hooks_table(&file.hooks, in_force)],
        Sheet::Hosts => host_tables(policy, in_force),
        Sheet::Checkpoints => vec![table(
            ["Setting", "Now"],
            checkpoint_rows(policy.checkpoints, in_force),
        )],
        Sheet::KeepDays => vec![table(
            ["Time", "policy.toml"],
            day_rows(policy.checkpoints.keep_days),
        )],
        Sheet::WaitForModel => vec![table(
            ["Time", "policy.toml"],
            model_outages::choices(policy.wait_for_model()),
        )],
        Sheet::Approvals => vec![table(
            ["Who answers", "policy.toml"],
            approval_rows(policy, in_force),
        )],
        Sheet::StepDisplay => step_display::tables(look).into(),
        Sheet::Appearance => vec![table(["Setting", "Now"], appearance_rows(look))],
        Sheet::Look(command) => vec![table(["Choice", "What it does"], look_rows(command, look))],
        Sheet::OfferingServer(server) => {
            vec![server_steps::tools_table(server, servers)]
        }
        Sheet::AddHost(_)
        | Sheet::AddServer(_)
        | Sheet::Question(_)
        | Sheet::ReadServer(_)
        | Sheet::StartingServer(_)
        | Sheet::GitHubWaiting(..)
        | Sheet::ApiKeysAddName { .. }
        | Sheet::ApiKeysAddKey { .. }
        | Sheet::ApiKeysRename { .. } => vec![Table::default()],
        Sheet::ApiKeys | Sheet::ApiKeysProvider(_) | Sheet::ApiKeysAdd => {
            vec![api_keys::table(sheet, in_force)]
        }
    }
}

fn host_tables(policy: &Policy, in_force: &InForce) -> Vec<Table> {
    let add = Table {
        headings: Vec::new(),
        rows: vec![allowed_hosts::add_row(in_force)],
    };
    let rows = allowed_hosts::host_rows(policy, in_force);
    if rows.is_empty() {
        return vec![add];
    }
    let headings = vec!["Host", "Scope"];
    vec![Table { headings, rows }, add]
}

/// The row that leads to adding a server, by way of the ones Halter sets up itself where there are
/// some.
fn add_row(has_a_catalog: bool) -> Row {
    let mut add = add_server::add_row();
    if has_a_catalog {
        add.about = vec!["Choose a server or add a custom one.".to_owned()];
        add.then = OnReturn::Open(Sheet::ServerCatalog);
    }
    add
}

fn settings_rows(
    policy: &Policy,
    file: &PolicyFile,
    in_force: &InForce,
    look: Appearance,
) -> Vec<Row> {
    let mut rows = vec![
        web_search::settings_row(policy, file.search_problem.as_ref(), in_force),
        note_proposals(policy.extensions.notes.propose, in_force).settings_row(policy, in_force),
        Row {
            name: "Checkpoints".to_owned(),
            value: checkpoints_now(policy.checkpoints, in_force),
            about: checkpoints_about(in_force),
            does: "open checkpoints".to_owned(),
            then: OnReturn::Open(Sheet::Checkpoints),
            more: Vec::new(),
            removes: None,
        },
        Row {
            name: "Approvals".to_owned(),
            value: approvals_now(new_sessions_ask(policy), in_force.when_asked),
            about: vec![
                "Halter stops some commands before they run, such as git push --force, and needs \
                 a yes. This sets who gives it."
                    .to_owned(),
            ],
            does: "choose who answers".to_owned(),
            then: OnReturn::Open(Sheet::Approvals),
            more: Vec::new(),
            removes: None,
        },
        api_keys::settings_row(&in_force.key_providers, in_force),
        step_display::settings_row(look),
        Row {
            name: "Appearance".to_owned(),
            value: format!(
                "{} theme, bell {}",
                capitalized(look.theme.name()),
                bell_name(look.bell)
            ),
            about: vec![
                "The theme and the bell. /theme and /bell change the same settings.".to_owned(),
            ],
            does: "open appearance".to_owned(),
            then: OnReturn::Open(Sheet::Appearance),
            more: Vec::new(),
            removes: None,
        },
        model_outages::settings_row(policy, in_force),
        local_models::settings_row(policy, in_force),
        explorers(policy.explore, in_force).settings_row(policy, in_force),
    ];
    rows.extend(advisor::settings_rows(
        policy,
        file.advisor.as_ref(),
        in_force,
    ));
    rows
}

/// Whether checkpoints are on in the open session, and in new ones where they differ.
fn checkpoints_now(new: CheckpointSettings, in_force: &InForce) -> String {
    let here = in_force.checkpoints_off.is_none();
    let now = if here {
        format!("On, kept for {}", days(in_force.keep_days))
    } else {
        "Off".to_owned()
    };
    match (here, new.enabled) {
        (true, true) if new.keep_days != in_force.keep_days => {
            format!("{now}. New sessions keep them for {}.", days(new.keep_days))
        }
        (true, false) => format!("{now}. New sessions take none."),
        (false, true) if switched_off(in_force) => format!("{now}. New sessions take them."),
        (true, true) | (false, _) => now,
    }
}

/// Whether the user switched the open session's checkpoints off, so that a new session can take
/// them where the file says so.
fn switched_off(in_force: &InForce) -> bool {
    matches!(
        in_force.checkpoints_off,
        Some(CheckpointsOff::Flag | CheckpointsOff::Policy)
    )
}

fn checkpoints_about(in_force: &InForce) -> Vec<String> {
    let mut about = vec![WHAT_THEY_DO.to_owned()];
    if let Some(reason) = &in_force.checkpoints_off {
        about.push(format!("This session takes none. {}.", why_off(reason)));
    }
    about
}

fn checkpoint_rows(new: CheckpointSettings, in_force: &InForce) -> Vec<Row> {
    let (does, then) = if new.enabled {
        (
            "turn checkpoints off",
            OnReturn::Open(Sheet::Question(Question::CheckpointsOff)),
        )
    } else {
        (
            "turn checkpoints on",
            OnReturn::Change(PolicyChange::Checkpoints(true)),
        )
    };
    let here = in_force.checkpoints_off.is_none();
    let status = match (here, new.enabled) {
        (true, true) => "On",
        (true, false) => "On. New sessions take none.",
        (false, true) if switched_off(in_force) => "Off. New sessions take them.",
        (false, _) => "Off",
    };
    vec![
        Row {
            name: "Status".to_owned(),
            value: status.to_owned(),
            about: checkpoints_about(in_force),
            does: does.to_owned(),
            then,
            more: Vec::new(),
            removes: None,
        },
        Row {
            name: "Kept for".to_owned(),
            value: days(new.keep_days),
            about: vec![
                "Halter deletes a session's checkpoints this long after its last one.".to_owned(),
            ],
            does: "choose how long to keep them".to_owned(),
            then: OnReturn::Open(Sheet::KeepDays),
            more: Vec::new(),
            removes: None,
        },
    ]
}

fn day_rows(current: u32) -> Vec<Row> {
    let mut offered = DAYS_OFFERED.to_vec();
    if !offered.contains(&current) {
        offered.push(current);
        offered.sort_unstable();
    }
    offered
        .into_iter()
        .map(|kept| {
            let then = if kept == current {
                OnReturn::Stay
            } else {
                OnReturn::Change(PolicyChange::CheckpointDays(kept))
            };
            Row {
                name: days(kept),
                value: kept.to_string(),
                about: vec![format!(
                    "Halter deletes a session's checkpoints {} after its last one.",
                    days(kept)
                )],
                does: format!("keep checkpoints for {}", days(kept)),
                then,
                more: Vec::new(),
                removes: None,
            }
        })
        .map(marked_as_current)
        .collect()
}

/// Who answers in a new terminal session. Waiting and asking are the same there.
fn new_sessions_ask(policy: &Policy) -> WhenAsked {
    match policy.when_asked {
        None | Some(WhenAsked::Ask | WhenAsked::Wait) => WhenAsked::Ask,
        Some(other) => other,
    }
}

/// Who answers in the open session, and in new ones where they differ.
fn approvals_now(new: WhenAsked, here: WhenAsked) -> String {
    let now = match here {
        WhenAsked::Ask | WhenAsked::Wait => "Ask me",
        WhenAsked::Refuse => "Refuse the call",
        WhenAsked::Review => "Ask the reviewer model",
        WhenAsked::Allow => "Allow every call",
        WhenAsked::Bypass => "Ask nothing (bypass mode)",
    };
    if new == here {
        return now.to_owned();
    }
    let later = match new {
        WhenAsked::Ask | WhenAsked::Wait => "ask you",
        WhenAsked::Refuse => "refuse the call",
        WhenAsked::Review => "ask the reviewer model",
        WhenAsked::Allow => "allow every call",
        WhenAsked::Bypass => "ask nothing",
    };
    format!("{now}. New sessions {later}.")
}

fn approval_rows(policy: &Policy, in_force: &InForce) -> Vec<Row> {
    let current = new_sessions_ask(policy);
    let no_sandbox =
        [policy.sandbox, Some(in_force.sandbox)].contains(&Some(SandboxSetting::Outside));
    let refuse = if no_sandbox {
        (
            "A call that needs approval never runs. A command that Halter can't read runs without \
             a question, since your sandbox setting is outside.",
            OnReturn::Open(Sheet::Question(Question::UnreadableRuns)),
        )
    } else {
        (
            "The call never runs. The model gets the reason and can try something else. A new host \
             stays blocked without a question too.",
            OnReturn::Change(PolicyChange::WhenAsked(WhenAsked::Refuse)),
        )
    };
    let row = |who: WhenAsked, name: &str, value: &str, about: String, does: &str, then| Row {
        name: name.to_owned(),
        value: value.to_owned(),
        about: vec![about],
        does: does.to_owned(),
        then: if who == current { OnReturn::Stay } else { then },
        more: Vec::new(),
        removes: None,
    };
    let mut rows = vec![
        row(
            WhenAsked::Ask,
            "Ask me",
            "ask",
            "Halter asks you before the call runs. A headless run stops there and waits for your \
             answer."
                .to_owned(),
            "ask me",
            OnReturn::Change(PolicyChange::WhenAsked(WhenAsked::Ask)),
        ),
        row(
            WhenAsked::Refuse,
            "Refuse the call",
            "refuse",
            refuse.0.to_owned(),
            "refuse the call",
            refuse.1,
        ),
    ];
    if let Some(review) = &policy.review {
        let profile = review.profile.display();
        rows.push(row(
            WhenAsked::Review,
            "Ask the reviewer model",
            "review",
            format!("The model in {profile} answers. Halter asks you when it can't decide."),
            "let the reviewer model answer",
            OnReturn::Open(Sheet::Question(Question::ReviewerAnswers)),
        ));
    }
    rows.into_iter().map(marked_as_current).collect()
}

fn appearance_rows(look: Appearance) -> Vec<Row> {
    let row = |name: &str, value: String, about: &str, command| Row {
        name: name.to_owned(),
        value,
        about: vec![about.to_owned()],
        does: format!("choose the {}", name.to_lowercase()),
        then: OnReturn::Open(Sheet::Look(command)),
        more: Vec::new(),
        removes: None,
    };
    vec![
        row(
            "Theme",
            capitalized(look.theme.name()),
            "The colours of the screen.",
            "/theme",
        ),
        Row {
            does: "choose whether the bell rings".to_owned(),
            ..row(
                "Bell",
                capitalized(bell_name(look.bell)),
                "The terminal's bell rings when Halter waits for your answer, and when a prompt \
                 of more than a minute ends. Many terminals show it as a badge.",
                "/bell",
            )
        },
        Row {
            does: "choose whether a new page opens by itself".to_owned(),
            ..row(
                "Open pages in the browser",
                capitalized(open_pages_name(look.open_pages)),
                "A page opens by itself the first time a session shows it. When this is off, it \
                 waits for your key.",
                "/open-pages",
            )
        },
    ]
}

/// The choices that stand after a command such as `/theme`.
fn look_rows(command: &str, look: Appearance) -> Vec<Row> {
    choices(&format!("{command} "), &[])
        .into_iter()
        .filter_map(|choice| {
            let Then::Run(run) = choice.then else {
                return None;
            };
            let holds = run == SlashCommand::Theme(look.theme)
                || run == SlashCommand::Bell(look.bell)
                || run == SlashCommand::OpenPages(look.open_pages);
            Some(Row {
                name: capitalized(&choice.label),
                value: capitalized(&choice.about),
                about: if holds {
                    Vec::new()
                } else {
                    vec!["It changes at once, and new sessions start with it.".to_owned()]
                },
                does: format!("use {}", choice.label),
                then: if holds {
                    OnReturn::Stay
                } else {
                    OnReturn::Look(run)
                },
                more: Vec::new(),
                removes: None,
            })
        })
        .map(marked_as_current)
        .collect()
}

/// Says on the choice that holds that it does.
fn marked_as_current(mut row: Row) -> Row {
    if matches!(row.then, OnReturn::Stay) {
        row.about.push("This is the current setting.".to_owned());
    }
    row
}

fn days(count: u32) -> String {
    match count {
        1 => "1 day".to_owned(),
        more => format!("{more} days"),
    }
}

/// `words` with a capital first letter.
pub(crate) fn capitalized(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

impl BrokenFile {
    /// What `error` says of the policy, where the user's own file is `own` and `opens_at_line`
    /// says whether their editor can open a file at a line.
    pub(crate) fn new(error: &PolicyError, own: &Path, opens_at_line: bool) -> BrokenFile {
        let problem = match error {
            PolicyError::NotValid { problem, .. } => problem.clone(),
            PolicyError::Unreadable { error, .. } => error.to_string(),
            PolicyError::BadValue { key, problem, .. } => format!("{key}: {problem}"),
            PolicyError::ProjectFileAllows { key, .. } => {
                format!("It may hold only the [rules] table, and it holds {key:?}.")
            }
        };
        BrokenFile {
            is_own: error.path() == own,
            line: error.line(),
            problem: with_unseen_written_out(&problem),
            opens_at_line,
        }
    }

    fn heading(&self) -> String {
        let name = if self.is_own {
            "policy.toml"
        } else {
            "The project's .halter/policy.toml"
        };
        match self.line {
            Some(line) => {
                format!("{name} has an error on line {line}, so Halter can't change your settings.")
            }
            None => format!("{name} can't be used, so Halter can't change your settings."),
        }
    }

    /// What the key that opens the user's own file does.
    fn opens(&self) -> String {
        match self.line {
            Some(line) if self.opens_at_line => format!("open policy.toml at line {line}"),
            _ => "open policy.toml in your editor".to_owned(),
        }
    }
}

fn title(words: &str) -> Line<'static> {
    Line::from(vec![
        Span::raw(" ".repeat(TEXT_START)),
        Span::styled(words.to_owned(), Style::new().add_modifier(Modifier::BOLD)),
    ])
}

/// `words` in as many lines of `room` columns as they take.
fn paragraph(words: &str, room: usize, colour: Color) -> Vec<Line<'static>> {
    wrap(&plain(words), room)
        .into_iter()
        .map(|row| {
            Line::from(vec![
                Span::raw(" ".repeat(TEXT_START)),
                Span::styled(row, Style::new().fg(colour)),
            ])
        })
        .collect()
}

/// A table's row, with each cell where `starts` says and cut where the next one or the end of the
/// window is.
fn cells<'a>(
    row: impl Iterator<Item = &'a str>,
    starts: &[usize],
    room: usize,
    first_colour: Color,
    other_colour: Color,
) -> Line<'static> {
    let mut spans = vec![Span::raw(" ".repeat(TEXT_START))];
    let mut row = row.enumerate().peekable();
    let mut filled = 0;
    while let Some((column, cell)) = row.next() {
        let start = starts[column];
        if start >= room {
            break;
        }
        let end = match row.peek() {
            Some(_) => starts[column + 1].min(room).saturating_sub(COLUMN_GAP),
            None => room,
        };
        let cell = cut(cell, end.saturating_sub(start));
        spans.push(Span::raw(" ".repeat(start - filled)));
        filled = start + display_width(&cell);
        let colour = if column == 0 {
            first_colour
        } else {
            other_colour
        };
        spans.push(Span::styled(cell, Style::new().fg(colour)));
    }
    Line::from(spans)
}

/// The chosen row, with its mark and a fill to the edge of the window.
fn marked(mut line: Line<'static>, width: usize, theme: &Theme) -> Line<'static> {
    let mark = format!("{}{}", " ".repeat(MARGIN), marks::CHOSEN);
    let gap = " ".repeat(TEXT_START - display_width(&mark));
    line.spans[0] = Span::styled(mark + &gap, Style::new().fg(theme.amber));
    let rest = " ".repeat(width.saturating_sub(line.width()));
    line.push_span(Span::raw(rest));
    line.style(Style::new().bg(theme.chosen_fill))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;

    use halter_core::policy::read_policy;

    use super::*;
    use crate::ui::key_names::MAC;
    use crate::ui::theme::DARK;

    #[test]
    fn github_device_sign_in_shows_a_copyable_code_until_cancelled() {
        let mut page = SettingsPage::new(file(""), in_force());
        page.github_waiting(
            "Enter AB12-CD34 on GitHub.\nhttps://github.com/login/device",
            true,
        );

        assert!(text(&page).contains("AB12-CD34"));
        assert_eq!(
            page.keys(&MAC, LOOK),
            [
                KeyHint::new("c", "copy the code"),
                KeyHint::new("l", "copy the GitHub link"),
            ]
        );
        assert_eq!(page.escape(), "cancel");
        assert_eq!(press(&mut page, KeyCode::Esc), Asked::Nothing);
        assert!(!text(&page).contains("AB12-CD34"));
    }

    fn github_picker() -> SettingsPage {
        let mut page = SettingsPage::new(file(""), in_force());
        page.open.extend([
            OpenSheet::new(Sheet::Servers, 0),
            OpenSheet::new(Sheet::ServerCatalog, 0),
        ]);
        page
    }

    pub(crate) fn repository_step() -> RepositoryStep {
        let connection = crate::github_setup::tests::signed_in_for_test(Policy::default());
        RepositoryStep::new(
            connection,
            "https://github.com/apps/example/installations/new".to_owned(),
        )
    }

    #[test]
    fn github_needs_a_verified_repository_before_project_review() {
        let mut page = github_picker();
        let mut step = repository_step();
        let shows = |page: &mut SettingsPage, step: &RepositoryStep| {
            page.show_github(GitHubStep::Repositories(Box::new(step.clone())));
        };
        let choose = Asked::GitHub(GitHubAsk::ChooseRepositories(step.installation_url.clone()));
        step.access = RepositoryAccess::NotFound;
        shows(&mut page, &step);

        assert!(text(&page).contains("Choose repositories on GitHub"));
        assert!(!text(&page).contains("Continue"));
        assert_eq!(
            press(&mut page, KeyCode::Char('c')),
            Asked::Copy(step.installation_url.clone(), "the GitHub link")
        );
        assert_eq!(press(&mut page, RETURN), choose);
        assert!(matches!(
            press(&mut page, RETURN),
            Asked::GitHub(GitHubAsk::CheckRepositories(_))
        ));

        step.access = RepositoryAccess::CheckFailed("GitHub could not check access.".to_owned());
        shows(&mut page, &step);
        assert!(text(&page).contains("GitHub could not check access."));
        assert!(!text(&page).contains("Continue"));

        step.access = RepositoryAccess::Verified("example/private-test".to_owned());
        shows(&mut page, &step);
        assert!(text(&page).contains("example/private-test"));
        assert_eq!(
            press(&mut page, RETURN),
            Asked::GitHub(GitHubAsk::Review(Box::new(step)))
        );

        assert_eq!(press(&mut page, KeyCode::Up), Asked::Nothing);
        assert_eq!(press(&mut page, RETURN), choose);
        assert!(!text(&page).contains("Continue"));
        assert_eq!(press(&mut page, KeyCode::Esc), Asked::Nothing);
        assert!(matches!(page.sheet().sheet, Sheet::ServerCatalog));
    }

    #[test]
    fn the_github_review_has_one_action_that_counts_only_once_all_of_it_is_in_sight() {
        let mut page = github_picker();
        let draft = crate::github_setup::tests::draft_for_review();
        page.show_github(GitHubStep::Repositories(Box::new(repository_step())));
        page.show_github(GitHubStep::Review(Box::new(draft.clone())));

        assert_eq!(page.rows(LOOK).len(), 1);
        assert!(text(&page).contains("Signed in as @example"));
        assert!(text(&page).contains("Always allow: 1"));
        assert!(!text(&page).contains("issue_read"));
        assert!(
            page.keys(&MAC, LOOK)
                .contains(&KeyHint::new("d", "show tool details"))
        );
        assert!(
            matches!(press(&mut page, KeyCode::Char('d')), Asked::ShowInFull(details) if details.contains("issue_read"))
        );
        page.drawn_at(at(0), false);
        assert_eq!(page.take_key(RETURN, LOOK), Asked::NotInSight);
        assert_eq!(
            press(&mut page, RETURN),
            Asked::GitHub(GitHubAsk::Enable(Box::new(draft)))
        );

        // After a failure the user is still signed in, a step back.
        let why = "Could not save policy.toml.".to_owned();
        page.show_github(GitHubStep::Outcome(GitHubOutcome::EnableFailed(why)));
        assert!(text(&page).contains("✗ Could not enable GitHub"));
        assert!(text(&page).contains("Could not save policy.toml."));
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(matches!(page.sheet().sheet, Sheet::GitHubRepositories(_)));
    }

    #[test]
    fn github_success_does_not_send_the_user_back_to_the_picker() {
        let mut page = github_picker();
        page.show_github(GitHubStep::Repositories(Box::new(repository_step())));
        page.show_github(GitHubStep::Outcome(GitHubOutcome::NeedsNewSession(None)));

        assert!(text(&page).contains("✓ GitHub enabled"));
        assert_eq!(
            page.lines(LOOK, 100, &DARK).lines[0].style.fg,
            Some(DARK.green)
        );
        assert_eq!(press(&mut page, RETURN), Asked::StartNewSession);
        assert_eq!(press(&mut page, KeyCode::Esc), Asked::Nothing);
        assert!(matches!(page.sheet().sheet, Sheet::Servers));

        let mut page = github_picker();
        page.show_github(GitHubStep::Outcome(GitHubOutcome::Ready));
        assert!(text(&page).contains("ready to use in this session"));
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(matches!(page.sheet().sheet, Sheet::Servers));
    }

    /// A page whose policy file has GitHub on, in a build that signs in through a made-up app.
    fn with_github_on() -> PolicyFile {
        let mut configured =
            file("[mcp.github]\ngithub_connection = \"0123456789abcdef0123456789abcdef\"\n");
        let policy = configured.policy.as_mut().unwrap();
        policy
            .extensions
            .project_servers
            .insert("github".to_owned());
        configured
            .servers
            .push(server_examples::server("github", true));
        let site = "https://github.com";
        configured.github_app = GitHubApp::at("made-up-app", "halter-test", site, site);
        configured
    }

    #[test]
    fn the_picker_manages_github_once_it_is_enabled_for_the_project() {
        let mut page = github_picker();
        page.file_is(with_github_on(), in_force(), None, LOOK);

        assert_eq!(page.rows(LOOK)[0].value, "Enabled");
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(matches!(&page.sheet().sheet, Sheet::Server(name) if name == "github"));
    }

    #[test]
    fn a_github_sign_in_can_be_replaced_or_forgotten_on_the_servers_page() {
        let asks = |file: PolicyFile| {
            let mut page = SettingsPage::new(file, in_force());
            let sheet = Sheet::Server("github".to_owned());
            page.open.push(OpenSheet::new(sheet, 0));
            let rows = page.rows(LOOK).into_iter();
            rows.filter_map(|row| match row.then {
                OnReturn::GitHub(ask) => Some(ask),
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        let url = "https://github.com/apps/halter-test/installations/new".to_owned();
        let all = [
            GitHubAsk::ChooseRepositories(url),
            GitHubAsk::SignInAgain,
            GitHubAsk::Forget,
        ];
        assert_eq!(asks(with_github_on()), all);

        // A build without an app can only forget what another one stored.
        let mut without = with_github_on();
        without.github_app = None;
        assert_eq!(asks(without), [GitHubAsk::Forget]);

        // A server of the user's own by that name has no such sign-in.
        let mut own = with_github_on();
        own.policy = file("[mcp.github]\nurl = \"https://mcp.example.com/a\"\n").policy;
        assert_eq!(asks(own), []);
    }

    #[test]
    fn only_a_build_that_can_sign_in_to_github_offers_it() {
        for (app, has_a_catalog) in [(with_github_on().github_app, true), (None, false)] {
            let with_app = PolicyFile {
                github_app: app,
                ..file("")
            };
            let mut page = SettingsPage::new(with_app, in_force());
            page.open.push(OpenSheet::new(Sheet::Servers, 0));
            press(&mut page, RETURN);
            let is_catalog = matches!(page.sheet().sheet, Sheet::ServerCatalog);
            assert_eq!(is_catalog, has_a_catalog);
        }
    }

    #[test]
    fn a_failed_github_sign_in_says_why_and_is_tried_again_as_it_was_asked() {
        for retry in [GitHubAsk::Connect, GitHubAsk::SignInAgain] {
            let mut page = github_picker();
            page.github_waiting("Waiting for GitHub", false);
            page.file_is(file(""), in_force(), None, LOOK);
            page.show_github(GitHubStep::Outcome(GitHubOutcome::SignInFailed {
                why: "The code expired.".to_owned(),
                retry: retry.clone(),
            }));

            assert!(text(&page).contains("✗ Could not connect to GitHub"));
            assert!(text(&page).contains("The code expired."));
            assert_eq!(
                page.lines(LOOK, 100, &DARK).lines[0].style.fg,
                Some(DARK.red)
            );
            assert_eq!(press(&mut page, RETURN), Asked::GitHub(retry));
            assert!(matches!(page.sheet().sheet, Sheet::ServerCatalog));
        }
    }

    #[test]
    fn a_page_that_lacks_one_row_gives_up_an_empty_one_above_the_words() {
        let page = |yes_covers_from| PageLines {
            lines: (0..10).map(|line| Line::from(line.to_string())).collect(),
            in_sight: 4..8,
            yes_covers_from,
            hides_a_column: false,
            first_row: 0,
            words_from: 6,
        };
        // What stands under the row that goes moves up by one, and that row's own place stays.
        for (yes_covers_from, moved) in [(0, 0), (4, 4), (5, 5), (6, 5), (7, 6)] {
            let folded = page(yes_covers_from).folded_into(9);
            assert_eq!(folded.lines.len(), 9);
            assert_eq!(folded.lines[5], Line::from("6"));
            assert_eq!(folded.yes_covers_from, moved);
            assert_eq!(folded.in_sight, moved..7);
        }
        assert_eq!(page(0).folded_into(10).lines.len(), 10);
        let without_a_table = PageLines {
            words_from: 0,
            ..page(1)
        };
        assert_eq!(without_a_table.folded_into(9).lines.len(), 10);
    }

    /// What the page knows of a policy file that holds `text`, where `/project` stands for the
    /// session's project. A table counts only for a folder that is there.
    pub(crate) fn file(text: &str) -> PolicyFile {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let folder = std::env::temp_dir().join(format!(
            "halter-settings-page-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(folder.join("project")).unwrap();
        let project = folder.join("project").canonicalize().unwrap();
        let path = folder.join("policy.toml");
        let named = text.replace("/project", project.to_str().unwrap());
        fs::write(&path, named).unwrap();
        let policy = read_policy(Some(&path), &project, Some(Path::new("/home/dev")));
        fs::remove_dir_all(&folder).unwrap();
        PolicyFile {
            github_app: None,
            policy: policy.map_err(|error| BrokenFile::new(&error, &path, true)),
            leads_to: None,
            servers: Vec::new(),
            skills: Vec::new(),
            hooks: Vec::new(),
            advisor: None,
            search_problem: None,
            keys_go_to: "the key store".to_owned(),
        }
    }

    /// What a session goes by that nobody set up.
    pub(crate) fn in_force() -> InForce {
        InForce {
            project: "~/code/dates".to_owned(),
            host_rule: Some(HostRule::new(&[], &[]).unwrap()),
            policy_hosts: Vec::new(),
            session_hosts: Vec::new(),
            servers: Vec::new(),
            first_servers: Vec::new(),
            servers_off: BTreeSet::new(),
            approved_anew: BTreeSet::new(),
            has_outside_text: false,
            told_of: BTreeSet::new(),
            joining: BTreeSet::new(),
            outdated: BTreeSet::new(),
            uncached_once: None,
            skills: Vec::new(),
            may_get_skills: true,
            hooks: Vec::new(),
            tools: BTreeMap::new(),
            sandbox: SandboxSetting::Os,
            when_asked: WhenAsked::Ask,
            when_asked_flag: None,
            reviewer_to_ask: Err("no reviewer is named".to_owned()),
            missing: None,
            checkpoints_off: None,
            keep_days: 30,
            wait_for_model: WaitForModel {
                minutes: 60,
                is_a_flag: false,
            },
            only_local: OnlyLocal::default(),
            key_providers: Vec::new(),
            key_problem: None,
        }
    }

    pub(crate) const LOOK: Appearance = Appearance {
        theme: ThemeName::Dark,
        view: View::Summary,
        bell: Bell::On,
        step_titles: StepTitles::Descriptive,
        open_pages: OpenPages::On,
    };

    pub(crate) fn at(milliseconds: i64) -> Timestamp {
        let opened: Timestamp = "2026-12-23T07:05:00Z".parse().unwrap();
        opened + jiff::SignedDuration::from_millis(milliseconds)
    }

    /// Presses a key long after the page was drawn whole.
    pub(crate) fn press(page: &mut SettingsPage, code: KeyCode) -> Asked {
        page.drawn_at(at(0), true);
        assert!(page.takes_key_at(code, at(1_000)));
        page.take_key(code, LOOK)
    }

    pub(crate) fn press_all(page: &mut SettingsPage, codes: &[KeyCode]) -> Asked {
        codes.iter().map(|code| press(page, *code)).last().unwrap()
    }

    /// Moves to a row by name so tests of its action do not depend on unrelated settings.
    pub(crate) fn choose_row(page: &mut SettingsPage, name: &str) {
        let to = page
            .rows(LOOK)
            .iter()
            .position(|row| row.name == name)
            .unwrap_or_else(|| panic!("no setting named {name} in:\n{}", text(page)));
        let from = page.sheet().chosen;
        let code = if to < from { KeyCode::Up } else { DOWN };
        for _ in 0..from.abs_diff(to) {
            assert_eq!(press(page, code), Asked::Nothing);
        }
        assert_eq!(page.sheet().chosen, to);
    }

    fn on_checkpoints(file: PolicyFile, in_force: InForce) -> SettingsPage {
        let mut page = SettingsPage::new(file, in_force);
        choose_row(&mut page, "Checkpoints");
        page
    }

    pub(crate) fn text(page: &SettingsPage) -> String {
        text_with(page, LOOK)
    }

    fn text_with(page: &SettingsPage, look: Appearance) -> String {
        let PageLines { lines, .. } = page.lines(look, 100, &DARK);
        let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
        lines.join("\n")
    }

    const DOWN: KeyCode = KeyCode::Down;
    const RETURN: KeyCode = KeyCode::Enter;
    const Y: KeyCode = KeyCode::Char('y');

    #[test]
    fn the_account_manager_lists_set_up_providers_even_without_a_saved_key() {
        let mut settings = in_force();
        for (name, accounts) in [
            ("Anthropic", vec!["personal", "work"]),
            ("OpenAI", vec![]),
            ("DeepSeek", vec![]),
            ("Mistral", vec!["default"]),
        ] {
            let catalog = halter_models::KNOWN_PROVIDERS
                .iter()
                .find(|p| p.name == name)
                .unwrap();
            settings.key_providers.push(api_keys::ProviderAccounts {
                name: name.to_owned(),
                address: KeyAddress::of(catalog.base_url).unwrap(),
                catalog: Some(catalog),
                accounts: accounts.into_iter().map(str::to_owned).collect(),
                in_use: Vec::new(),
            });
        }
        let row = api_keys::settings_row(&settings.key_providers, &settings);
        assert_eq!(row.value, "Anthropic 2, Mistral 1");
        let unsaved = api_keys::settings_row(&settings.key_providers[1..3], &settings);
        assert_eq!(unsaved.value, "None");
        let mut page = SettingsPage::new(file(""), settings);
        page.show_api_keys();
        let shown = text(&page);
        assert!(
            shown
                .lines()
                .any(|line| line.contains("Anthropic") && line.contains("personal, work"))
        );
        for provider in ["OpenAI", "DeepSeek"] {
            assert!(
                shown
                    .lines()
                    .any(|line| line.contains(provider) && line.contains("Not saved"))
            );
        }
        press_all(&mut page, &[DOWN, RETURN]);
        assert!(text(&page).contains("API keys / OpenAI"));
        assert!(text(&page).contains("Add a key"));
    }

    fn editing_a_key() -> SettingsPage {
        let mut page = SettingsPage::new(file(""), in_force());
        page.show_api_keys();
        press(&mut page, RETURN);
        assert!(text(&page).contains("Make a key at"));
        press_all(&mut page, &[DOWN, KeyCode::Up, RETURN]);
        page.take_paste("personal");
        press(&mut page, RETURN);
        page
    }

    #[test]
    fn a_named_key_is_masked_replaces_a_paste_and_waits_for_its_own_result() {
        let mut page = editing_a_key();
        let first = "made-up-paste-one";
        let second = "made-up-paste-two";
        page.take_paste(first);
        page.take_paste(second);
        assert!(!text(&page).contains(second));
        assert!(!format!("{page:?}").contains(second));
        assert!(
            matches!(press(&mut page, RETURN), Asked::ApiKey(api_keys::Ask::Add { provider_name, account_name, key })
            if provider_name == "Anthropic" && account_name == "personal" && key.expose() == second)
        );
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(text(&page).contains("Testing the key"));
        assert_eq!(page.escape(), "cancel the check");
        page.key_add_result(
            "Anthropic",
            "another",
            Err("wrong form".to_owned()),
            Ok(Vec::new()),
        );
        assert!(page.waits_for_key("Anthropic", "personal"));
        page.key_add_result(
            "Anthropic",
            "personal",
            Err("The provider rejected this key.".to_owned()),
            Ok(Vec::new()),
        );
        assert!(text(&page).contains("The provider rejected this key."));
        page.take_paste(first);
        assert!(
            matches!(press(&mut page, RETURN), Asked::ApiKey(api_keys::Ask::Add { key, .. }) if key.expose() == first)
        );
        press(&mut page, KeyCode::Esc);
        assert!(!page.waits_for_key("Anthropic", "personal"));
        assert!(text(&page).contains("personal"));
    }

    #[test]
    fn a_key_in_use_says_what_uses_it_and_cannot_be_removed_or_renamed() {
        let provider = &halter_models::KNOWN_PROVIDERS[0];
        let helper = api_keys::KeyUser::Helper {
            role: "advisor",
            profile: "/home/made-up/advisor.toml".into(),
        };
        for (by, says) in [
            (api_keys::KeyUser::Session, "Choose another key in /model"),
            (helper, "Name another key in /home/made-up/advisor.toml"),
        ] {
            let mut settings = in_force();
            settings.key_providers = vec![api_keys::ProviderAccounts {
                name: provider.name.to_owned(),
                address: KeyAddress::of(provider.base_url).unwrap(),
                catalog: Some(provider),
                accounts: vec!["free".to_owned(), "work".to_owned()],
                in_use: vec![api_keys::KeyUse {
                    name: "work".to_owned(),
                    by,
                }],
            }];
            let mut page = SettingsPage::new(file(""), settings);
            page.show_api_keys();
            press_all(&mut page, &[RETURN, DOWN]);
            let shown = text(&page);
            let shown = shown.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(shown.contains(says), "{shown}");
            let before = page.open.len();
            press_all(&mut page, &[KeyCode::Char('x'), KeyCode::Char('r')]);
            assert_eq!(page.open.len(), before);
            press_all(&mut page, &[KeyCode::Up, KeyCode::Char('r')]);
            page.take_paste("my_key");
            press(&mut page, RETURN);
            assert!(text(&page).contains("free"), "{}", text(&page));
            assert_eq!(page.open.len(), before + 2, "a name with _ is taken");
        }
    }

    #[test]
    fn a_saved_key_returns_to_the_selected_account_in_the_fresh_list() {
        let mut page = editing_a_key();
        page.take_paste("made-up-key");
        press(&mut page, RETURN);
        let provider = &halter_models::KNOWN_PROVIDERS[0];
        let address = KeyAddress::of(provider.base_url).unwrap();
        let accounts = api_keys::ProviderAccounts {
            name: provider.name.to_owned(),
            address,
            catalog: Some(provider),
            accounts: vec!["default".to_owned(), "personal".to_owned()],
            in_use: vec![api_keys::KeyUse {
                name: "default".to_owned(),
                by: api_keys::KeyUser::Session,
            }],
        };
        page.key_add_result("Anthropic", "personal", Ok(()), Ok(vec![accounts]));
        assert!(text(&page).contains("Saved personal"));
        assert!(text(&page).contains("default"));
        assert_eq!(page.sheet().chosen, 1);
        assert_eq!(press(&mut page, KeyCode::Char('x')), Asked::Nothing);
        assert!(text(&page).contains("Remove personal?"));
        press(&mut page, KeyCode::Esc);
        assert_eq!(press(&mut page, KeyCode::Char('s')), Asked::Nothing);
        assert_eq!(press(&mut page, KeyCode::Enter), Asked::Nothing);
    }

    #[test]
    fn turning_checkpoints_off_needs_a_yes_on_a_second_screen_and_turning_them_on_does_not() {
        let mut page = on_checkpoints(file(""), in_force());
        assert_eq!(press_all(&mut page, &[RETURN, RETURN]), Asked::Nothing);
        assert!(text(&page).contains("Turn checkpoints off?"));
        assert_eq!(page.escape(), "keep them on");
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        let shown = Box::new(file("").policy.unwrap());
        assert!(
            matches!(press(&mut page, Y), Asked::Change(policy, PolicyChange::Checkpoints(false)) if policy.when_asked == shown.when_asked)
        );

        let mut page = on_checkpoints(file("[checkpoints]\nenabled = false\n"), in_force());
        assert!(matches!(
            press_all(&mut page, &[RETURN, RETURN]),
            Asked::Change(_, PolicyChange::Checkpoints(true))
        ));
    }

    #[test]
    fn a_rows_name_stands_out_from_what_it_says() {
        let page = SettingsPage::new(file(""), in_force());
        let lines = page.lines(LOOK, 80, &DARK).lines;
        let colour_of = |words: &str| {
            let mut spans = lines.iter().flat_map(|line| &line.spans);
            spans.find(|span| span.content == words).unwrap().style.fg
        };
        assert_eq!(colour_of("Checkpoints"), Some(DARK.text));
        assert_eq!(colour_of("On, kept for 30 days"), Some(DARK.quiet));
    }

    #[test]
    fn esc_on_the_second_screen_changes_nothing() {
        let mut page = on_checkpoints(file(""), in_force());
        let asked = press_all(&mut page, &[RETURN, RETURN, KeyCode::Esc]);
        assert_eq!(asked, Asked::Nothing);
        assert!(text(&page).contains("Status"));
        assert_eq!(press(&mut page, KeyCode::Esc), Asked::Nothing);
        assert_eq!(page.escape(), "close");
        assert_eq!(press(&mut page, KeyCode::Esc), Asked::Close);
    }

    #[test]
    fn a_yes_counts_once_the_whole_question_was_in_sight_a_moment() {
        let mut page = on_checkpoints(file(""), in_force());
        press_all(&mut page, &[RETURN, RETURN]);
        assert!(!page.takes_key_at(Y, at(0)));
        page.drawn_at(at(0), false);
        assert!(!page.takes_key_at(Y, at(499)));
        assert!(page.takes_key_at(KeyCode::Esc, at(0)));
        assert!(page.takes_key_at(Y, at(500)));
        assert_eq!(page.take_key(Y, LOOK), Asked::NotInSight);
        page.drawn_at(at(600), true);
        assert!(matches!(page.take_key(Y, LOOK), Asked::Change(..)));
    }

    #[test]
    fn a_list_opens_on_the_choice_that_holds_and_return_there_changes_nothing() {
        let text_of = "when_asked = \"refuse\"\n[checkpoints]\nkeep_days = 45\n";
        let mut page = on_checkpoints(file(text_of), in_force());
        press_all(&mut page, &[DOWN, RETURN]);
        assert!(text(&page).contains("This is the current setting."));
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert_eq!(page.keys(&MAC, LOOK).len(), 2, "return does nothing here");
        assert!(matches!(
            press_all(&mut page, &[KeyCode::Up, RETURN]),
            Asked::Change(_, PolicyChange::WhenAsked(WhenAsked::Ask))
        ));

        let mut page = on_checkpoints(file(text_of), in_force());
        press_all(&mut page, &[RETURN, DOWN, RETURN]);
        assert!(text(&page).contains("45 days"));
        assert!(matches!(
            press_all(&mut page, &[DOWN, RETURN]),
            Asked::Change(_, PolicyChange::CheckpointDays(90))
        ));
    }

    #[test]
    fn a_reviewer_model_is_offered_once_the_file_names_one_and_needs_a_yes() {
        let mut page = on_checkpoints(file(""), in_force());
        press_all(&mut page, &[DOWN, RETURN]);
        assert!(!text(&page).contains("reviewer"));

        let named = file("[review]\nprofile = \"/home/dev/reviewer.toml\"\n");
        let mut page = on_checkpoints(named, in_force());
        press_all(&mut page, &[DOWN, RETURN, DOWN, DOWN, DOWN, RETURN]);
        assert!(text(&page).contains("the model in /home/dev/reviewer.toml approves or refuses"));
        assert!(text(&page).contains("is sent the script files"));
        assert!(matches!(
            press(&mut page, Y),
            Asked::Change(_, PolicyChange::WhenAsked(WhenAsked::Review))
        ));

        let named = file("[review]\nprofile = \"/home/dev/reviewer.toml\"\nsend_files = false\n");
        let mut page = on_checkpoints(named, in_force());
        press_all(&mut page, &[DOWN, RETURN, DOWN, DOWN, RETURN]);
        assert!(!text(&page).contains("is sent the script files"));
    }

    #[test]
    fn a_row_says_what_holds_here_and_what_new_sessions_do_where_they_differ() {
        let off = |reason| InForce {
            checkpoints_off: Some(reason),
            ..in_force()
        };
        for (text_of, here, words) in [
            ("", in_force(), "On, kept for 30 days"),
            (
                "[checkpoints]\nkeep_days = 1\n",
                in_force(),
                "On, kept for 30 days. New sessions keep them for 1 day.",
            ),
            (
                "[checkpoints]\nenabled = false\nkeep_days = 1\n",
                in_force(),
                "On, kept for 30 days. New sessions take none.",
            ),
            (
                "",
                off(CheckpointsOff::Flag),
                "Off. New sessions take them.",
            ),
            ("", off(CheckpointsOff::GitMissing), "Off"),
            (
                "[checkpoints]\nenabled = false\n",
                off(CheckpointsOff::Policy),
                "Off",
            ),
            ("when_asked = \"wait\"\n", in_force(), "Ask me"),
            (
                "when_asked = \"refuse\"\n",
                in_force(),
                "Ask me. New sessions refuse the call.",
            ),
            (
                "",
                InForce {
                    when_asked: WhenAsked::Allow,
                    ..in_force()
                },
                "Allow every call. New sessions ask you.",
            ),
        ] {
            let page = on_checkpoints(file(text_of), here);
            let shown = text(&page);
            let is_there = shown
                .lines()
                .any(|line| line.split_once("   ").is_some() && line.trim_end().ends_with(words));
            assert!(is_there, "{words:?} is not in:\n{shown}");
        }
    }

    #[test]
    fn the_status_of_checkpoints_says_what_new_sessions_do_where_that_differs() {
        for (text_of, reason, words) in [
            ("", CheckpointsOff::Policy, "Off. New sessions take them."),
            ("", CheckpointsOff::GitMissing, "Off"),
            (
                "[checkpoints]\nenabled = false\n",
                CheckpointsOff::Policy,
                "Off",
            ),
        ] {
            let here = InForce {
                checkpoints_off: Some(reason),
                ..in_force()
            };
            let mut page = on_checkpoints(file(text_of), here);
            press(&mut page, RETURN);
            let shown = text(&page);
            let status = shown.lines().find(|line| line.contains("Status "));
            let status = status.unwrap_or_else(|| panic!("no status in:\n{shown}"));
            assert!(
                status.trim_end().ends_with(&format!("  {words}")),
                "{status:?}"
            );
        }
    }

    #[test]
    fn the_look_that_holds_is_marked_in_each_list_and_return_on_it_changes_nothing() {
        let quiet = Appearance {
            bell: Bell::Off,
            open_pages: OpenPages::Off,
            ..LOOK
        };
        // Each list opens on the choice that holds, and the one above it can be asked for.
        for (row, above) in [
            (0, SlashCommand::Theme(ThemeName::Auto)),
            (1, SlashCommand::Bell(Bell::On)),
            (2, SlashCommand::OpenPages(OpenPages::On)),
        ] {
            let mut page = SettingsPage::new(file(""), in_force());
            choose_row(&mut page, "Appearance");
            let mut press = |code| page.take_key(code, quiet);
            press(RETURN);
            for _ in 0..row {
                press(DOWN);
            }
            press(RETURN);
            assert_eq!(press(RETURN), Asked::Nothing, "{above:?}");
            press(KeyCode::Up);
            assert_eq!(press(RETURN), Asked::Look(above));
        }
    }

    #[test]
    fn the_step_display_marks_what_holds_and_return_uses_a_choice() {
        let look = Appearance {
            view: View::Steps,
            step_titles: StepTitles::FileNames,
            ..LOOK
        };
        let mut page = SettingsPage::new(file(""), in_force());
        choose_row(&mut page, "Step display");
        let mut press = |code| page.take_key(code, look);
        // The sheet opens on the detail level that holds, the second one.
        press(RETURN);
        press(KeyCode::Up);
        let asked = [(); 5].map(|()| {
            let asked = press(RETURN);
            press(DOWN);
            asked
        });
        assert_eq!(
            asked,
            [
                Asked::Look(SlashCommand::View(View::Summary)),
                // A key can have chosen it for this session only.
                Asked::Look(SlashCommand::View(View::Steps)),
                Asked::Look(SlashCommand::View(View::Full)),
                Asked::Look(SlashCommand::StepTitles(StepTitles::Descriptive)),
                Asked::Nothing,
            ]
        );
        let shown = text_with(&page, look);
        let marked = shown
            .lines()
            .filter(|line| line.trim_end().ends_with("current"));
        let marked: Vec<_> = marked
            .filter_map(|line| line.trim_start_matches([' ', '❯']).split("  ").next())
            .collect();
        assert_eq!(marked, ["Steps", "File names"]);
    }

    #[test]
    fn the_step_display_tells_where_its_first_row_is_and_ends_with_words() {
        for chosen in 0..5 {
            let page = step_display::lines(LOOK, chosen, None, 80, &DARK);
            let first = page.lines[page.first_row].to_string();
            assert!(first.contains("Summary"), "{chosen}: {first}");
            let last = page.lines.last().unwrap().to_string();
            assert!(!last.trim().is_empty(), "{chosen}");
        }
    }

    #[test]
    fn a_change_that_a_flag_overrules_is_said_to_wait_for_a_start_without_it() {
        let policy = file("").policy.unwrap();
        let plain = in_force();
        let flags = InForce {
            when_asked_flag: Some("--mode"),
            missing: None,
            checkpoints_off: Some(CheckpointsOff::Flag),
            ..in_force()
        };
        for (change, flag) in [
            (PolicyChange::WhenAsked(WhenAsked::Ask), "--mode,"),
            (PolicyChange::Checkpoints(true), "--no-checkpoints,"),
            (PolicyChange::CheckpointDays(7), "--no-checkpoints,"),
        ] {
            assert!(saved(&change, &policy, &plain).ends_with("/new starts one that uses it."));
            let held = saved(&change, &policy, &flags);
            assert!(held.contains(flag), "{held}");
            assert!(!held.contains("uses it"), "{held}");
        }
    }

    #[test]
    fn e_opens_the_file_whether_or_not_the_editor_takes_a_line() {
        let mut page = on_checkpoints(file(""), in_force());
        let asked = press(&mut page, KeyCode::Char('e'));
        assert_eq!(asked, Asked::OpenFile(None));

        let mut broken = file("wrong\n").policy.unwrap_err();
        broken.opens_at_line = false;
        let policy = Err(broken);
        let page = SettingsPage::new(PolicyFile { policy, ..file("") }, in_force());
        assert_eq!(page.keys(&MAC, LOOK), [KeyHint::new("e", OPEN_THE_FILE)]);
    }

    #[test]
    fn a_choice_of_looks_asks_for_the_command_that_sets_it() {
        let mut page = SettingsPage::new(file(""), in_force());
        choose_row(&mut page, "Appearance");
        let asked = press_all(&mut page, &[RETURN, RETURN, DOWN, RETURN]);
        assert_eq!(asked, Asked::Look(SlashCommand::Theme(ThemeName::Light)));
    }

    #[test]
    fn a_file_with_an_error_shows_only_the_error_and_opens_at_its_line() {
        let mut page = on_checkpoints(file(""), in_force());
        press(&mut page, RETURN);
        page.file_is(
            file("[network]\nalowed_hosts = []\n"),
            in_force(),
            None,
            LOOK,
        );
        let shown = text(&page);
        assert!(
            shown.contains("policy.toml has an error on line 2"),
            "{shown}"
        );
        assert!(shown.contains("unknown field `alowed_hosts`"), "{shown}");
        assert!(!shown.contains("Checkpoints"), "{shown}");
        assert_eq!(page.escape(), "close");
        assert_eq!(
            page.keys(&MAC, LOOK),
            [KeyHint::new("e", "open policy.toml at line 2")]
        );
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        let asked = press(&mut page, KeyCode::Char('e'));
        assert_eq!(asked, Asked::OpenFile(Some(2)));

        let why = "Your editor could not start.";
        page.file_is(page.file.clone(), in_force(), Some(why.to_owned()), LOOK);
        assert!(text(&page).contains(why));
    }

    #[test]
    fn an_error_shows_the_characters_that_would_turn_its_text_around() {
        let page = SettingsPage::new(file("\"a\u{202e}b\" = 1\n"), in_force());
        let shown = text(&page);
        assert!(shown.contains("unknown field"), "{shown}");
        assert!(!shown.contains('\u{202e}'), "{shown}");
    }

    #[test]
    fn the_projects_own_file_is_never_opened_from_the_page() {
        let mut broken = file("wrong\n").policy.unwrap_err();
        broken.is_own = false;
        let policy = Err(broken);
        let mut page = SettingsPage::new(PolicyFile { policy, ..file("") }, in_force());
        assert!(text(&page).contains("The project's .halter/policy.toml has an error on line 1"));
        assert_eq!(page.keys(&MAC, LOOK), []);
        assert_eq!(press(&mut page, KeyCode::Char('e')), Asked::Nothing);
    }

    #[test]
    fn after_a_change_the_same_row_is_still_chosen() {
        let days = |kept: u32| file(&format!("[checkpoints]\nkeep_days = {kept}\n"));
        let mut page = on_checkpoints(days(45), in_force());
        let asked = press_all(&mut page, &[RETURN, DOWN, RETURN, DOWN, DOWN, RETURN]);
        assert!(matches!(
            asked,
            Asked::Change(_, PolicyChange::CheckpointDays(365))
        ));
        page.file_is(days(365), in_force(), None, LOOK);
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(text(&page).contains("This is the current setting."));

        // The row the user was on is gone, so the last one is chosen.
        let review = file("[review]\nprofile = \"/home/dev/reviewer.toml\"\n");
        let mut page = on_checkpoints(review, in_force());
        press_all(&mut page, &[DOWN, RETURN, DOWN, DOWN]);
        page.file_is(file(""), in_force(), None, LOOK);
        assert!(text(&page).contains("The call never runs."));
    }

    #[test]
    fn refusing_calls_needs_a_yes_where_it_lets_unreadable_commands_run() {
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        for (policy, here) in [
            ("sandbox = \"outside\"\n", in_force()),
            ("sandbox = \"os\"\n", outside),
        ] {
            let mut page = on_checkpoints(file(policy), here);
            assert_eq!(
                press_all(&mut page, &[DOWN, RETURN, DOWN, RETURN]),
                Asked::Nothing
            );
            assert!(text(&page).contains("new sessions run it without asking"));
            assert_eq!(page.escape(), "keep it as it is");
            assert!(matches!(
                press(&mut page, Y),
                Asked::Change(_, PolicyChange::WhenAsked(WhenAsked::Refuse))
            ));
        }
    }

    #[test]
    fn what_a_change_came_to_is_said_until_the_user_moves_on() {
        let mut page = on_checkpoints(file(""), in_force());
        page.file_is(
            file(""),
            in_force(),
            Some(saved(
                &PolicyChange::Checkpoints(true),
                &file("").policy.unwrap(),
                &in_force(),
            )),
            LOOK,
        );
        let PageLines {
            lines, in_sight, ..
        } = page.lines(LOOK, 40, &DARK);
        let seen: String = lines[in_sight].iter().map(ToString::to_string).collect();
        assert!(seen.contains("Saved to policy.toml."), "{seen}");
        press(&mut page, KeyCode::Up);
        assert!(!text(&page).contains("Saved to policy.toml."));
    }
}
