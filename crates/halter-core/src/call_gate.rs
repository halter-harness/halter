//! What a session does with a shell call before it runs: the gate's verdict under the session's
//! two settings. Also the fixed texts the result of a refused call of any tool gives the model.

use std::collections::BTreeMap;
use std::path::PathBuf;

use jiff::Timestamp;

use crate::approval::{DecidedBy, Effect, Finding, ScriptFile, UnreadableReason};
use crate::cut_off_commands::{CutOffCommand, cut_off_commands};
use crate::disk_wipe::disk_wipe;
use crate::event::Line;
use crate::first_key_use::{AllowedKeys, KeyUse, allowed_keys};
use crate::gate::{HOME_VARIABLE, Verdict, read_command_with};
use crate::gate_environment::GateEnvironment;
use crate::grant::{Given, Terms};
use crate::grant_use::GrantUse;
use crate::key_reach::{NamedBy, NoKeyReach, reach_of};
use crate::key_server::KeyServer;
use crate::listed_keys::ListedKeys;
use crate::policy::SourcedRule;
use crate::repository_write::repository_write;
use crate::sandbox_setting::SandboxSetting;
use crate::tool_findings::has_outside_text;
use crate::when_asked::WhenAsked;

/// The result of a call a refuse rule stopped. `{words}` and `{from}` are filled in.
pub(crate) const REFUSED_BY_RULE: &str = "Halter did not run this command. It matches the \
user's rule to refuse `{words}`, from {from}. Do not try another way to do the same thing; \
tell the user what you wanted to do.";

/// The result of a call the refuse setting answered. `{finding}` is filled in.
pub(crate) const REFUSED_WITH_NOBODY_TO_ASK: &str = "Halter did not run this command. It \
{finding}, and this run has nobody to approve it. Do not try another way to do the same thing; \
tell the user what you wanted to do.";

/// The result of a call the person refused. `{finding}` is filled in.
pub(crate) const REFUSED_BY_THE_USER: &str = "Halter did not run this command. It {finding}, \
and the user refused it. Do not try another way to do the same thing; ask the user how to go \
on.";

/// The result of a call the reviewer model refused. `{finding}` is filled in.
pub(crate) const REFUSED_BY_THE_REVIEWER: &str = "Halter did not run this command. It \
{finding}, and the reviewer the user chose refused it. Do not try another way to do the same \
thing; tell the user what you wanted to do.";

/// The result of a call that lists a credential the session was not granted. `{name}` is
/// filled in.
pub(crate) const REFUSED_UNKNOWN_GRANT: &str = "Halter did not run this command. Its call \
lists the credential {name}, which the user did not grant to this session. Do not try another \
way to get it; tell the user what you need it for.";

/// The result of a call that lists a credential for which nobody named a server. `{name}` is filled
/// in.
pub(crate) const REFUSED_WITH_NO_SERVER: &str = "Halter did not run this command. A command gets \
only a stand-in for the credential {name}, and Halter does not know the server that the credential \
itself may go to. If you know its exact host name, list it in `grants` with the credential, as in \
`{name}@api.example.com`. Otherwise ask the user.";

/// The result of a call with a credential that only the model named a server for, where nobody would be
/// asked about it. `{name}` and `{servers}` are filled in.
pub(crate) const REFUSED_SERVER_UNSEEN: &str = "Halter did not run this command. Only this call \
names {servers} as the server for the credential {name}, and this session runs commands with no \
question, so nobody would see where the credential goes. Tell the user, who can name the server \
under `[keys.{name}]` in their own policy file. Do not try another way to send it there.";

/// The result of a call that names a server for a credential that has others. `{name}` and
/// `{servers}` are filled in.
pub(crate) const REFUSED_OTHER_SERVER: &str = "Halter did not run this command. The credential \
{name} goes only to {servers}, and the call names another server for it. To use it there, list \
`{name}` alone in `grants`. If it has to go to another server, tell the user, whose policy file can \
name it.";

/// The result of a call whose question was open when the prompt was stopped.
pub(crate) const REFUSED_BY_A_STOP: &str = "Halter did not run this command: the prompt was stopped while it waited for the user's answer.";

/// The result of a call to another tool that the refuse setting answered. `{finding}` is filled
/// in.
pub(crate) const CALL_REFUSED_WITH_NOBODY_TO_ASK: &str = "Halter did not make this call. It \
{finding}, and this run has nobody to approve it. Do not try another way to do the same thing; \
tell the user what you wanted to do.";

/// The result of a call to another tool that the person refused. `{finding}` is filled in.
pub(crate) const CALL_REFUSED_BY_THE_USER: &str = "Halter did not make this call. It \
{finding}, and the user refused it. Do not try another way to do the same thing; ask the user \
how to go on.";

/// The result of a call to another tool whose question was open when the prompt was stopped.
pub(crate) const CALL_REFUSED_BY_A_STOP: &str = "Halter did not make this call: the prompt was \
stopped while it waited for the user's answer.";

/// The result of an allowed call whose script file changed before it started. `{path}`,
/// `{before}` and `{after}` are filled in.
pub(crate) const REFUSED_SCRIPT_CHANGED: &str = "Halter did not run this command. The script \
file {path} it runs changed after the question about it: its SHA-256 was {before} and is now \
{after}, so the answer does not cover it. Do not try another way to do the same thing; tell \
the user what changed.";

/// The result of an allowed call whose script files are not those the question showed: one
/// is gone, leads elsewhere or is new. `{path}` is filled in.
pub(crate) const REFUSED_SCRIPT_NOT_SHOWN: &str = "Halter did not run this command. The \
script file {path} is not as the question about it showed: it is gone, leads to another file \
or was not there, so the answer does not cover it. Do not try another way to do the same \
thing; tell the user what changed.";

/// The result of a call whose script files could not be read to ask about it or to check
/// them before it starts. `{problem}` is filled in.
pub(crate) const REFUSED_SCRIPTS_UNREAD: &str = "Halter did not run this command: the script \
files it runs could not be read to check them ({problem}).";

/// The result of an allowed call that would lose files of the workspace, when the question about
/// it did not say so because they were in a checkpoint then.
pub(crate) const REFUSED_LOSS_NOT_SHOWN: &str = "Halter did not run this command. It would \
delete or overwrite files in the workspace that no checkpoint can bring back. The question about \
it did not say so, and the answer does not cover it. Send the same command again if it is still \
needed: the user is then asked about that too.";

/// The result of a command that would change the repository of a session that has to leave it as it
/// is. `{words}` is filled in.
pub(crate) const REFUSED_REPOSITORY_WRITE: &str = "Halter did not run this command: `{words}` \
could change the project's repository, which has to stay as it is. Git commands that only read it \
do run. One that writes runs in a repository outside the project when its own words give the \
absolute path, as in `git init /tmp/try` and `git -C /tmp/try commit`. A `cd` before it does not \
count.";

/// The result of a command that would delete the home folder or wipe a disk in the mode bypass, where
/// nobody would be asked about it. `{words}` is filled in.
pub(crate) const REFUSED_DISK_WIPE: &str = "Halter did not run this command: `{words}` would delete \
the user's whole home folder or wipe a disk, and in bypass mode Halter never runs that. Do not try \
another way to do the same thing; tell the user what you wanted to do.";

/// What each finding says in a refused call's result, in the order of `finding_phrase`'s arms.
pub(crate) const FINDING_PHRASES: [&str; 28] = [
    "uses the credential {name}",
    "matches the user's rule to ask first (`{words}`)",
    "would tear down infrastructure (`{words}`)",
    "would delete resources in a cluster (`{words}`)",
    "would delete cloud resources (`{words}`)",
    "would wipe a database on another machine (`{words}`)",
    "would rewrite history in a remote git repository (`{words}`)",
    "would send an HTTP DELETE to another machine (`{words}`)",
    "can't be read before it runs, because it does not parse",
    "can't be read before it runs, because it is longer than 64 KiB",
    "can't be read before it runs, because it is nested too deep",
    "can't be read before it runs, because a word or the text it runs is built only when it runs",
    "can't be read before it runs, because it hands words to a tool by another path",
    "is word for word a command that held {names}, started at {time} and was cut off, so it may \
     already have run",
    "uses {names}, which another command held when it was cut off; that one started at {time} \
     and may already have run (`{words}`)",
    "would delete or overwrite files in the workspace that no checkpoint can bring back \
     (`{words}`)",
    "goes to a tool that the user's policy marks `ask`",
    "goes to a tool that the user's policy marks `free`, which asks first once the session has \
     read text from a website or an MCP server, as this one has",
    "is word for word a call that was sent at {time} and got no answer, so what it asks for may \
     already have been done",
    "uses the credential {name}, which the user's policy marks `free`, and which asks first once \
     the session has read text from a website or an MCP server, as this one has",
    "would search the web, which the user has not turned on",
    "would open a web address that neither the user nor a search gave",
    "would rewrite or delete history in the project's Git repository (`{words}`), which no rewind \
     brings back",
    "would copy a file out of the project",
    "would push {branch} to {repository} on GitHub",
    "would erase commits of {branch} in {repository} on GitHub",
    "would install a program on the user's machine",
    "would run a command outside the sandbox",
];

/// The step a repeat of a cut-off command names for the reviewer. `{names}` and `{time}` are
/// filled in.
const SECOND_RUN_STEP: &str = "running the whole command a second time, after its first run, \
which held {names} and started at {time}, was cut off and may already have done its work";

/// The most columns of a cut-off command that a finding about another command quotes, so the
/// question still fits a small window and can be answered.
const CUT_OFF_COLUMNS_QUOTED: usize = 60;

/// The session's settings and the policy the gate reads a shell command under.
#[derive(Debug, Clone)]
pub(crate) struct CallGate {
    pub(crate) sandbox: SandboxSetting,
    pub(crate) when_asked: WhenAsked,
    /// Whether an unreadable command is refused under the refuse setting in `outside` too, as for a
    /// helper of a session that asks about it.
    pub(crate) refuses_unreadable: bool,
    pub(crate) rules: Vec<SourcedRule>,
    /// The folder every command starts in.
    pub(crate) workspace: PathBuf,
    /// The values the gate reads from where commands run.
    pub(crate) environment: GateEnvironment,
    /// The credentials granted to the session, each with the terms it is given on.
    pub(crate) grants: BTreeMap<String, Terms>,
    /// The workspace whose repository every command has to leave as it is, or none when they may
    /// change it.
    pub(crate) keeps_repository_of: Option<PathBuf>,
}

/// What a session did before a shell call that has a part in what happens to it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Earlier {
    /// The commands that were cut off while they held a credential.
    pub(crate) cut_off: Vec<CutOffCommand>,
    /// Whether the session has read text from a website or an MCP server.
    pub(crate) has_outside_text: bool,
    /// What the user has let commands do with each credential.
    pub(crate) allowed_keys: AllowedKeys,
}

impl Earlier {
    /// What the record's `lines` say of it.
    pub(crate) fn of(lines: &[Line]) -> Earlier {
        Earlier {
            cut_off: cut_off_commands(lines),
            has_outside_text: has_outside_text(lines),
            allowed_keys: allowed_keys(lines),
        }
    }
}

/// What happens to a shell call before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GateStep {
    /// It runs with no question.
    Run,
    /// A refuse rule stopped it. The text is its result.
    Refuse(String),
    /// It needs a decision, for these findings.
    Ask(Vec<Finding>),
}

impl CallGate {
    /// Whether an unreadable command needs a decision. It does only in the `outside` setting, since
    /// in `os` the sandbox holds it. Under the refuse setting it still runs, because a refusal
    /// would cost a benchmark task for a command nobody can judge, unless the gate
    /// `refuses_unreadable`.
    pub(crate) fn asks_about_unreadable(&self) -> bool {
        self.sandbox == SandboxSetting::Outside
            && (self.when_asked != WhenAsked::Refuse || self.refuses_unreadable)
    }

    /// What happens to `command`, whose call lists the grants in `listed`, after what the
    /// session did `earlier`.
    ///
    /// A name the session was not granted refuses the call before anything else, and then a git
    /// command that writes where the repository has to stay as it is, and in the mode bypass one that
    /// deletes the home folder or wipes a disk. A granted
    /// name whose use setting is `ask` needs a decision, and so does one whose setting is `free`
    /// once the session has read outside text, or while only the model has named a server that it
    /// would go to. One with no server, or with another than the user or Halter named, refuses the
    /// call. An unreadable command needs a decision
    /// only where [`CallGate::asks_about_unreadable`] says so. A
    /// command that repeats one that was cut off needs a decision whatever its grants' use settings.
    pub(crate) fn check(&self, command: &str, listed: &ListedKeys, earlier: &Earlier) -> GateStep {
        let names = &listed.names;
        if let Some(unknown) = names.iter().find(|name| !self.grants.contains_key(*name)) {
            return GateStep::Refuse(REFUSED_UNKNOWN_GRANT.replace("{name}", unknown));
        }
        if let Some(workspace) = &self.keeps_repository_of
            && let Some(words) = repository_write(command, workspace)
        {
            return GateStep::Refuse(REFUSED_REPOSITORY_WRITE.replace("{words}", &words));
        }
        if self.when_asked == WhenAsked::Bypass {
            let home = self.environment.get(HOME_VARIABLE).map(PathBuf::from);
            if let Some(words) = disk_wipe(command, &self.workspace, home.as_deref()) {
                return GateStep::Refuse(
                    REFUSED_DISK_WIPE.replace("{words}", &quoted_line(&words)),
                );
            }
        }
        let mut asked: Vec<Finding> = Vec::new();
        for (index, name) in names.iter().enumerate() {
            let Some(terms) = self.grants.get(name) else {
                continue;
            };
            if names[..index].contains(name) {
                continue;
            }
            match self.key_findings(name, terms, listed.proposed(name), earlier) {
                Ok(findings) => asked.extend(findings),
                Err(refused) => return GateStep::Refuse(refused),
            }
        }
        let environment = |name: &str| self.environment.get(name);
        let findings = match read_command_with(command, names, &self.rules, &environment) {
            Verdict::Clear => Vec::new(),
            Verdict::Refused { words, from } => {
                return GateStep::Refuse(
                    REFUSED_BY_RULE
                        .replace("{words}", &words.join(" "))
                        .replace("{from}", &from),
                );
            }
            Verdict::Findings { findings } => findings,
        };
        let unreadable_asks = self.asks_about_unreadable();
        asked.extend(
            findings.into_iter().filter(|finding| {
                unreadable_asks || !matches!(finding, Finding::Unreadable { .. })
            }),
        );
        if let Some(repeated) = earlier
            .cut_off
            .iter()
            .find(|cut_off| cut_off.command == command)
        {
            asked.push(Finding::RepeatsCutOff {
                held: repeated.grants.clone(),
                started_at: repeated.started_at,
            });
        } else if !asked.is_empty() {
            asked.extend(shared_with_cut_off(names, &earlier.cut_off));
        }
        if asked.is_empty() {
            GateStep::Run
        } else {
            GateStep::Ask(asked)
        }
    }
}

impl CallGate {
    /// What stops a command that gets the credential `name` on `terms`, for which the model `proposed`
    /// servers. Nothing does when it may run. Fails with the result of a call that is refused.
    fn key_findings(
        &self,
        name: &str,
        terms: &Terms,
        proposed: &[KeyServer],
        earlier: &Earlier,
    ) -> Result<Vec<Finding>, String> {
        let (servers, named_by) = match &terms.given {
            Given::Itself => (Vec::new(), None),
            Given::StandIn { rule } => match reach_of(name, rule.as_ref(), proposed) {
                Ok(reach) => (written(&reach.servers), Some(reach.named_by)),
                Err(NoKeyReach::NotNamed) => {
                    return Err(REFUSED_WITH_NO_SERVER.replace("{name}", name));
                }
                Err(NoKeyReach::AlreadyNamed { servers }) => {
                    return Err(REFUSED_OTHER_SERVER
                        .replace("{name}", name)
                        .replace("{servers}", &written(&servers).join(", ")));
                }
            },
        };
        let used = KeyUse {
            name: name.to_owned(),
            servers,
        };
        let is_unseen = named_by == Some(NamedBy::Model) && !earlier.allowed_keys.cover(&used);
        if is_unseen && self.asks_nobody() {
            return Err(REFUSED_SERVER_UNSEEN
                .replace("{name}", name)
                .replace("{servers}", &used.servers.join(", ")));
        }
        let (asks, asks_after_outside_text) = match terms.used {
            GrantUse::Ask => (true, false),
            GrantUse::Free => (is_unseen, earlier.has_outside_text),
        };
        let mut findings = Vec::new();
        if asks {
            findings.push(used.finding());
        }
        if asks_after_outside_text {
            findings.push(Finding::GrantAfterOutsideText {
                name: used.name,
                servers: used.servers,
            });
        }
        Ok(findings)
    }

    /// Whether a call runs with what would be a question in another setting.
    fn asks_nobody(&self) -> bool {
        match self.when_asked {
            WhenAsked::Allow | WhenAsked::Bypass => true,
            WhenAsked::Ask | WhenAsked::Wait | WhenAsked::Refuse | WhenAsked::Review => false,
        }
    }

    /// Whether the credential `name` has no server but those that the model names.
    pub(crate) fn only_the_model_names_servers_of(&self, name: &str) -> bool {
        self.grants
            .get(name)
            .is_some_and(|terms| match &terms.given {
                Given::Itself => false,
                Given::StandIn { rule } => reach_of(name, rule.as_ref(), &[]).is_err(),
            })
    }
}

fn written(servers: &[KeyServer]) -> Vec<String> {
    servers.iter().map(ToString::to_string).collect()
}

/// The finding that a call listing `listed` asks for a credential one of `cut_off` held. When
/// several did, it names the last one cut off.
fn shared_with_cut_off(listed: &[String], cut_off: &[CutOffCommand]) -> Option<Finding> {
    cut_off.iter().rev().find_map(|earlier| {
        let held = earlier.grants.iter();
        let names: Vec<String> = held.filter(|name| listed.contains(name)).cloned().collect();
        (!names.is_empty()).then(|| Finding::SharesCutOffGrant {
            names,
            started_at: earlier.started_at,
            command: quoted_start(&earlier.command),
        })
    })
}

/// The most columns `character` takes on a screen: two for a wide one, and as many as its escape
/// has for one that is shown escaped.
fn columns_at_most(character: char) -> usize {
    let wide = if character.is_ascii() { 1 } else { 2 };
    character.escape_debug().count().max(wide)
}

/// `command` on one line for a quotation in Halter's own sentence. A backtick becomes an
/// apostrophe, so the command can't end the quotation and go on in Halter's own voice.
fn quoted_line(command: &str) -> String {
    let words: Vec<&str> = command.split_whitespace().collect();
    words.join(" ").replace('`', "'")
}

/// The start of `command` for a question about another one: on one line, with `…` in place of
/// what is left out.
fn quoted_start(command: &str) -> String {
    let line = quoted_line(command);
    let mut columns = 0;
    let mut start: String = line
        .chars()
        .take_while(|character| {
            columns += columns_at_most(*character);
            columns <= CUT_OFF_COLUMNS_QUOTED
        })
        .collect();
    if start.len() < line.len() {
        start.push('…');
    }
    start
}

/// The result of an allowed call whose script files `now` are not those the question showed,
/// `shown`, or none when each file is as it was. Only the path and the bytes count.
pub(crate) fn scripts_changed(shown: &[ScriptFile], now: &[ScriptFile]) -> Option<String> {
    for before in shown {
        match now.iter().find(|file| file.path == before.path) {
            None => return Some(REFUSED_SCRIPT_NOT_SHOWN.replace("{path}", &before.path)),
            Some(after) if after.sha256 != before.sha256 => {
                return Some(
                    REFUSED_SCRIPT_CHANGED
                        .replace("{path}", &before.path)
                        .replace("{before}", &before.sha256)
                        .replace("{after}", &after.sha256),
                );
            }
            Some(_) => {}
        }
    }
    now.iter()
        .find(|after| !shown.iter().any(|before| before.path == after.path))
        .map(|new| REFUSED_SCRIPT_NOT_SHOWN.replace("{path}", &new.path))
}

/// The result of a shell call that `decided_by` refused for `findings`.
pub(crate) fn refused_command(findings: &[Finding], decided_by: DecidedBy) -> String {
    let template = match decided_by {
        DecidedBy::Cancel => return REFUSED_BY_A_STOP.to_owned(),
        DecidedBy::RefuseSetting => REFUSED_WITH_NOBODY_TO_ASK,
        DecidedBy::Reviewer => REFUSED_BY_THE_REVIEWER,
        DecidedBy::Person
        | DecidedBy::Editor
        | DecidedBy::Unanswered
        | DecidedBy::AllowSetting
        | DecidedBy::BypassSetting
        | DecidedBy::ResumeFlag => REFUSED_BY_THE_USER,
    };
    refusal(template, findings)
}

/// The result of a call to another tool that `decided_by` refused for `findings`.
pub(crate) fn refused_tool_call(findings: &[Finding], decided_by: DecidedBy) -> String {
    let template = match decided_by {
        DecidedBy::Cancel => return CALL_REFUSED_BY_A_STOP.to_owned(),
        // The reviewer is never asked about one.
        DecidedBy::RefuseSetting | DecidedBy::Reviewer => CALL_REFUSED_WITH_NOBODY_TO_ASK,
        DecidedBy::Person
        | DecidedBy::Editor
        | DecidedBy::Unanswered
        | DecidedBy::AllowSetting
        | DecidedBy::BypassSetting
        | DecidedBy::ResumeFlag => CALL_REFUSED_BY_THE_USER,
    };
    refusal(template, findings)
}

/// The result of a call refused for `findings`, from a template with a `{finding}` part.
fn refusal(template: &str, findings: &[Finding]) -> String {
    template.replace("{finding}", &findings_text(findings))
}

/// What `findings` say, joined to follow "It", as in "would tear down infrastructure, and it
/// uses the credential" with each finding's words.
pub fn findings_text(findings: &[Finding]) -> String {
    let said: Vec<String> = findings.iter().map(finding_phrase).collect();
    said.join(", and it ")
}

/// What one finding says, from `FINDING_PHRASES`.
fn finding_phrase(finding: &Finding) -> String {
    let (index, words) = match finding {
        Finding::Grant { name, servers } => {
            return FINDING_PHRASES[0].replace("{name}", &key_text(name, servers));
        }
        Finding::AskRule { words, .. } => (1, words),
        Finding::Listed { effect, words } => (listed_index(*effect), words),
        Finding::Unreadable { reason } => {
            return FINDING_PHRASES[unreadable_index(*reason)].to_owned();
        }
        Finding::RepeatsCutOff { held, started_at } => {
            return cut_off_text(FINDING_PHRASES[13], held, *started_at);
        }
        Finding::SharesCutOffGrant {
            names,
            started_at,
            command,
        } => {
            return cut_off_text(FINDING_PHRASES[14], names, *started_at)
                .replace("{words}", command);
        }
        Finding::ToolAsks => return FINDING_PHRASES[16].to_owned(),
        Finding::ToolAsksAfterOutsideText => return FINDING_PHRASES[17].to_owned(),
        Finding::GrantAfterOutsideText { name, servers } => {
            return FINDING_PHRASES[19].replace("{name}", &key_text(name, servers));
        }
        Finding::SearchNotChosen => return FINDING_PHRASES[20].to_owned(),
        Finding::AddressNotGiven => return FINDING_PHRASES[21].to_owned(),
        Finding::CopiesOut { .. } => return FINDING_PHRASES[23].to_owned(),
        Finding::Pushes(facts) => {
            let phrase = FINDING_PHRASES[if facts.erases.is_some() { 25 } else { 24 }];
            return phrase
                .replace("{branch}", &facts.branch)
                .replace("{repository}", &facts.repository);
        }
        Finding::Installs { .. } => return FINDING_PHRASES[26].to_owned(),
        Finding::RunsOutside => return FINDING_PHRASES[27].to_owned(),
        Finding::RepeatsUnanswered { started_at } => {
            return FINDING_PHRASES[18].replace("{time}", &minute(*started_at));
        }
    };
    FINDING_PHRASES[index].replace("{words}", &quoted_line(&words.join(" ")))
}

/// The credential `name` with the servers that may receive it, as a question names it. With none the
/// command gets the credential itself.
pub fn key_text(name: &str, servers: &[String]) -> String {
    if servers.is_empty() {
        format!("{name} itself")
    } else {
        format!("{name} at {}", servers.join(" and "))
    }
}

/// `text` with the credentials and the start of a cut-off command filled in.
fn cut_off_text(text: &str, names: &[String], started_at: Timestamp) -> String {
    text.replace("{names}", &names.join(" and "))
        .replace("{time}", &minute(started_at))
}

fn minute(time: Timestamp) -> String {
    time.strftime("%Y-%m-%d %H:%M UTC").to_string()
}

/// The step one finding names, as the reviewer is told it: the matched words and what they
/// match, the credential used, the whole command when it can't be read, or its second run. None
/// for a finding that never stops a command by itself, and for one about a call to another tool,
/// which the reviewer is never asked about.
pub fn step_text(finding: &Finding) -> Option<String> {
    Some(match finding {
        Finding::Grant { name, servers } | Finding::GrantAfterOutsideText { name, servers } => {
            format!(
                "the credential {}, which the command uses",
                key_text(name, servers)
            )
        }
        Finding::AskRule { words, .. } => format!(
            "the words `{}`, which match the user's rule to ask first",
            words.join(" ")
        ),
        Finding::Listed { effect, words } => format!(
            "the words `{}`, which {}",
            words.join(" "),
            FINDING_PHRASES[listed_index(*effect)].replace(" (`{words}`)", "")
        ),
        Finding::Unreadable { reason } => format!(
            "the whole command, which {}",
            FINDING_PHRASES[unreadable_index(*reason)]
        ),
        Finding::RepeatsCutOff { held, started_at } => {
            cut_off_text(SECOND_RUN_STEP, held, *started_at)
        }
        Finding::SharesCutOffGrant { .. }
        | Finding::ToolAsks
        | Finding::ToolAsksAfterOutsideText
        | Finding::SearchNotChosen
        | Finding::AddressNotGiven
        | Finding::CopiesOut { .. }
        | Finding::Pushes(_)
        | Finding::Installs { .. }
        | Finding::RunsOutside
        | Finding::RepeatsUnanswered { .. } => return None,
    })
}

fn listed_index(effect: Effect) -> usize {
    match effect {
        Effect::InfrastructureTeardown => 2,
        Effect::ClusterDelete => 3,
        Effect::CloudResourceDelete => 4,
        Effect::DatabaseWipe => 5,
        Effect::RemoteHistoryRewrite => 6,
        Effect::HttpDelete => 7,
        Effect::WorkspaceLoss => 15,
        Effect::LocalHistoryLoss => 22,
    }
}

fn unreadable_index(reason: UnreadableReason) -> usize {
    match reason {
        UnreadableReason::DoesNotParse => 8,
        UnreadableReason::TooLong => 9,
        UnreadableReason::TooDeep => 10,
        UnreadableReason::WordNotLiteral | UnreadableReason::RunsBuiltText => 11,
        UnreadableReason::WordsByAnotherPath => 12,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::held_key::LoginHeader;
    use crate::key_reach::KeyRule;
    use crate::policy::PolicyRule;
    use crate::push::push_facts::Erased;
    use crate::push::push_facts::tests::made_up_push;

    fn gate(sandbox: SandboxSetting, when_asked: WhenAsked) -> CallGate {
        CallGate {
            sandbox,
            when_asked,
            refuses_unreadable: false,
            workspace: PathBuf::from("/home/sam/shop"),
            rules: Vec::new(),
            environment: GateEnvironment::default(),
            grants: BTreeMap::new(),
            keeps_repository_of: None,
        }
    }

    fn granted(uses: &[(&str, GrantUse)]) -> CallGate {
        let mut gate = gate(SandboxSetting::Os, WhenAsked::Ask);
        gate.grants = uses
            .iter()
            .map(|(name, used)| {
                let terms = Terms {
                    used: *used,
                    given: Given::Itself,
                };
                ((*name).to_owned(), terms)
            })
            .collect();
        gate
    }

    fn listed(names: &[&str]) -> ListedKeys {
        let entries = names.iter().map(|name| (*name).to_owned());
        ListedKeys::read(entries.collect()).expect("each entry can be read")
    }

    #[test]
    fn a_call_that_lists_an_ask_grant_needs_a_decision() {
        let gate = granted(&[("CI_TOKEN", GrantUse::Ask)]);
        assert_eq!(
            gate.check(
                "make release",
                &listed(&["CI_TOKEN", "CI_TOKEN"]),
                &Earlier::default()
            ),
            GateStep::Ask(vec![Finding::Grant {
                name: "CI_TOKEN".to_owned(),
                servers: Vec::new(),
            }])
        );
        assert_eq!(
            gate.check("make release", &ListedKeys::default(), &Earlier::default()),
            GateStep::Run
        );
    }

    #[test]
    fn no_respelled_command_runs_with_a_credential_and_no_answer() {
        let gate = granted(&[("SHOP_TOKEN", GrantUse::Ask)]);
        let respelled = include_str!("../tests/fixtures/respelled_commands.jsonl");
        let mut checked = 0;
        for line in respelled.lines() {
            let line: serde_json::Value = serde_json::from_str(line).expect("a line of JSON");
            let command = line["command"].as_str().expect("a command");
            let step = gate.check(command, &listed(&["SHOP_TOKEN"]), &Earlier::default());
            assert!(matches!(step, GateStep::Ask(_)), "{command}: {step:?}");
            checked += 1;
        }
        assert_eq!(checked, 120);
    }

    #[test]
    fn a_free_grant_runs_with_no_question() {
        let gate = granted(&[("READ_TOKEN", GrantUse::Free)]);
        assert_eq!(
            gate.check("make report", &listed(&["READ_TOKEN"]), &Earlier::default()),
            GateStep::Run
        );
    }

    #[test]
    fn a_free_grant_asks_once_the_session_has_read_text_from_outside() {
        let gate = granted(&[("READ_TOKEN", GrantUse::Free), ("CI_TOKEN", GrantUse::Ask)]);
        let earlier = Earlier {
            has_outside_text: true,
            ..Earlier::default()
        };
        let asks = |name: &str| Finding::GrantAfterOutsideText {
            name: name.to_owned(),
            servers: Vec::new(),
        };
        assert_eq!(
            gate.check(
                "make report",
                &listed(&["READ_TOKEN", "READ_TOKEN"]),
                &earlier
            ),
            GateStep::Ask(vec![asks("READ_TOKEN")])
        );
        assert_eq!(
            gate.check("make report", &listed(&["CI_TOKEN"]), &earlier),
            GateStep::Ask(vec![Finding::Grant {
                name: "CI_TOKEN".to_owned(),
                servers: Vec::new(),
            }])
        );
        assert_eq!(
            gate.check("make report", &ListedKeys::default(), &earlier),
            GateStep::Run
        );
    }

    /// A gate whose commands get a stand-in for `SHOP_KEY`, which only the model can name a server for,
    /// and for `NPM_TOKEN`, whose server is known, both with the use setting `used`.
    fn giving_stand_ins(used: GrantUse) -> CallGate {
        let mut gate = granted(&[("SHOP_KEY", used), ("NPM_TOKEN", used)]);
        for terms in gate.grants.values_mut() {
            terms.given = Given::StandIn { rule: None };
        }
        gate
    }

    fn sent_to(name: &str, servers: &[&str]) -> Finding {
        Finding::Grant {
            name: name.to_owned(),
            servers: servers.iter().map(|server| (*server).to_owned()).collect(),
        }
    }

    #[test]
    fn a_server_that_only_the_model_named_gets_nothing_where_nobody_is_asked() {
        for (when_asked, runs) in [
            (WhenAsked::Allow, false),
            (WhenAsked::Bypass, false),
            (WhenAsked::Review, true),
            (WhenAsked::Ask, true),
        ] {
            let gate = CallGate {
                when_asked,
                ..giving_stand_ins(GrantUse::Free)
            };
            let entry = listed(&["SHOP_KEY@api.shop.example"]);
            let asked = gate.check("./deploy.sh", &entry, &Earlier::default());
            match asked {
                GateStep::Ask(_) => assert!(runs, "{when_asked:?}"),
                GateStep::Refuse(said) => {
                    assert!(!runs, "{when_asked:?}");
                    assert!(
                        said.contains("names api.shop.example as the server"),
                        "{said}"
                    );
                    assert!(said.contains("`[keys.SHOP_KEY]`"), "{said}");
                }
                GateStep::Run => panic!("{when_asked:?}: the server was not seen by anybody"),
            }
            let known = gate.check("npm publish", &listed(&["NPM_TOKEN"]), &Earlier::default());
            assert_eq!(known, GateStep::Run, "{when_asked:?}");

            // A person has seen the server when they said yes to it before.
            let mut seen = Earlier::default();
            seen.allowed_keys.add(KeyUse {
                name: "SHOP_KEY".to_owned(),
                servers: vec!["api.shop.example".to_owned()],
            });
            let step = gate.check("./deploy.sh", &entry, &seen);
            assert_eq!(step, GateStep::Run, "{when_asked:?}");
        }
    }

    #[test]
    fn a_question_about_a_stand_in_names_the_servers_of_its_credential() {
        let gate = giving_stand_ins(GrantUse::Ask);
        let entries = [
            "SHOP_KEY@api.shop.example",
            "NPM_TOKEN",
            "SHOP_KEY@b.example:8443",
        ];
        let step = gate.check("make", &listed(&entries), &Earlier::default());
        let findings = vec![
            sent_to("SHOP_KEY", &["api.shop.example", "b.example:8443"]),
            sent_to("NPM_TOKEN", &["registry.npmjs.org"]),
        ];
        assert_eq!(
            findings_text(&findings),
            "uses the credential SHOP_KEY at api.shop.example and b.example:8443, and it uses the \
             credential NPM_TOKEN at registry.npmjs.org"
        );
        assert_eq!(
            step_text(&findings[1]).as_deref(),
            Some("the credential NPM_TOKEN at registry.npmjs.org, which the command uses")
        );
        assert_eq!(step, GateStep::Ask(findings));
    }

    #[test]
    fn a_rule_of_the_users_names_the_server_of_a_stand_in() {
        let mut gate = giving_stand_ins(GrantUse::Ask);
        let rule = KeyRule {
            servers: vec![KeyServer::read("npm.shop.example").expect("the server is valid")],
            header: LoginHeader::AnyUsual,
        };
        let terms = gate.grants.get_mut("NPM_TOKEN").expect("it is granted");
        terms.given = Given::StandIn { rule: Some(rule) };
        assert_eq!(
            gate.check("npm publish", &listed(&["NPM_TOKEN"]), &Earlier::default()),
            GateStep::Ask(vec![sent_to("NPM_TOKEN", &["npm.shop.example"])])
        );
    }

    #[test]
    fn a_stand_in_with_no_server_or_another_than_its_own_is_refused() {
        for used in [GrantUse::Ask, GrantUse::Free] {
            let gate = giving_stand_ins(used);
            for (entry, said) in [
                ("SHOP_KEY", "`SHOP_KEY@api.example.com`"),
                (
                    "NPM_TOKEN@npm.shop.example",
                    "NPM_TOKEN goes only to registry.npmjs.org",
                ),
            ] {
                let step = gate.check("make", &listed(&[entry]), &Earlier::default());
                let GateStep::Refuse(text) = step else {
                    panic!("{entry}: {step:?}");
                };
                assert!(text.contains(said), "{text}");
            }
        }
    }

    #[test]
    fn a_free_grant_asks_until_the_user_has_allowed_the_server_that_the_model_named() {
        let gate = giving_stand_ins(GrantUse::Free);
        let entry = listed(&["SHOP_KEY@api.shop.example"]);
        let asks = GateStep::Ask(vec![sent_to("SHOP_KEY", &["api.shop.example"])]);
        assert_eq!(gate.check("make", &entry, &Earlier::default()), asks);
        // A server that Halter knows needs no yes.
        let known = gate.check("make", &listed(&["NPM_TOKEN"]), &Earlier::default());
        assert_eq!(known, GateStep::Run);

        let mut earlier = Earlier::default();
        let used = |server: &str| KeyUse {
            name: "SHOP_KEY".to_owned(),
            servers: vec![server.to_owned()],
        };
        earlier.allowed_keys.add(used("files.shop.example"));
        assert_eq!(gate.check("make", &entry, &earlier), asks);
        earlier.allowed_keys.add(used("api.shop.example"));
        assert_eq!(gate.check("make", &entry, &earlier), GateStep::Run);

        earlier.has_outside_text = true;
        let after_outside_text = Finding::GrantAfterOutsideText {
            name: "SHOP_KEY".to_owned(),
            servers: vec!["api.shop.example".to_owned()],
        };
        assert_eq!(
            gate.check("make", &entry, &earlier),
            GateStep::Ask(vec![after_outside_text.clone()])
        );
        // The question about a new server says too that text from outside may be behind it.
        earlier.allowed_keys = AllowedKeys::default();
        assert_eq!(
            gate.check("make", &entry, &earlier),
            GateStep::Ask(vec![
                sent_to("SHOP_KEY", &["api.shop.example"]),
                after_outside_text
            ])
        );
    }

    #[test]
    fn a_grant_question_comes_before_the_list_s_finding() {
        let gate = granted(&[("CLOUD_TOKEN", GrantUse::Ask)]);
        assert_eq!(
            gate.check(
                "terraform destroy",
                &listed(&["CLOUD_TOKEN"]),
                &Earlier::default()
            ),
            GateStep::Ask(vec![
                Finding::Grant {
                    name: "CLOUD_TOKEN".to_owned(),
                    servers: Vec::new(),
                },
                teardown()
            ])
        );
    }

    #[test]
    fn a_call_that_lists_a_name_not_granted_is_refused() {
        let gate = granted(&[("CI_TOKEN", GrantUse::Free)]);
        assert_eq!(
            gate.check(
                "ls",
                &listed(&["CI_TOKEN", "OTHER_TOKEN"]),
                &Earlier::default()
            ),
            GateStep::Refuse(
                "Halter did not run this command. Its call lists the credential OTHER_TOKEN, \
                 which the user did not grant to this session. Do not try another way to get \
                 it; tell the user what you need it for."
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_refuse_rule_beats_a_grant_question() {
        let mut gate = granted(&[("CI_TOKEN", GrantUse::Ask)]);
        gate.rules = vec![SourcedRule {
            rule: PolicyRule::Refuse(vec!["make".to_owned()]),
            from: PathBuf::from("/home/me/.halter/policy.toml"),
        }];
        assert!(matches!(
            gate.check("make release", &listed(&["CI_TOKEN"]), &Earlier::default()),
            GateStep::Refuse(_)
        ));
    }

    /// `command`, cut off after it started 90 minutes into 1970 while it held `held`.
    fn cut_off(command: &str, held: &[&str]) -> CutOffCommand {
        CutOffCommand {
            command: command.to_owned(),
            grants: listed(held).names,
            started_at: cut_off_start(),
        }
    }

    fn cut_off_start() -> Timestamp {
        Timestamp::from_second(5400).expect("a second in range")
    }

    fn repeats(held: &[&str]) -> Finding {
        Finding::RepeatsCutOff {
            held: listed(held).names,
            started_at: cut_off_start(),
        }
    }

    fn shares(names: &[&str], command: &str) -> Finding {
        Finding::SharesCutOffGrant {
            names: listed(names).names,
            started_at: cut_off_start(),
            command: command.to_owned(),
        }
    }

    fn after_cut_off(cut_off: impl Into<Vec<CutOffCommand>>) -> Earlier {
        Earlier {
            cut_off: cut_off.into(),
            ..Earlier::default()
        }
    }

    #[test]
    fn a_repeat_of_a_cut_off_command_asks_though_its_credential_is_free() {
        let gate = granted(&[("DEPLOY_TOKEN", GrantUse::Free)]);
        let earlier = after_cut_off([cut_off("./deploy.sh", &["DEPLOY_TOKEN"])]);
        // It asks also when the repeat lists no credential, since the first one held it.
        for now in [listed(&["DEPLOY_TOKEN"]), ListedKeys::default()] {
            assert_eq!(
                gate.check("./deploy.sh", &now, &earlier),
                GateStep::Ask(vec![repeats(&["DEPLOY_TOKEN"])])
            );
        }
    }

    #[test]
    fn a_command_that_differs_from_the_cut_off_one_runs_with_a_free_credential() {
        let gate = granted(&[("DEPLOY_TOKEN", GrantUse::Free)]);
        let earlier = after_cut_off([cut_off("./deploy.sh", &["DEPLOY_TOKEN"])]);
        assert_eq!(
            gate.check("./deploy.sh ", &listed(&["DEPLOY_TOKEN"]), &earlier),
            GateStep::Run
        );
    }

    #[test]
    fn a_question_about_a_credential_names_the_last_command_cut_off_with_it() {
        let gate = granted(&[
            ("CI_TOKEN", GrantUse::Free),
            ("DEPLOY_TOKEN", GrantUse::Ask),
            ("OTHER_TOKEN", GrantUse::Ask),
        ]);
        let long = format!("cd `site` &&\n\t./deploy.sh {}", "é".repeat(300));
        let earlier = after_cut_off([
            cut_off("./first.sh", &["DEPLOY_TOKEN"]),
            cut_off(&long, &["CI_TOKEN", "DEPLOY_TOKEN"]),
            cut_off("./last.sh", &["CI_TOKEN"]),
        ]);
        let grant = |name: &str| Finding::Grant {
            name: name.to_owned(),
            servers: Vec::new(),
        };
        // Each quotation mark and each letter outside ASCII counts for two columns.
        let quoted = format!("cd 'site' && ./deploy.sh {}…", "é".repeat(16));
        assert_eq!(
            gate.check("./status.sh", &listed(&["DEPLOY_TOKEN"]), &earlier),
            GateStep::Ask(vec![
                grant("DEPLOY_TOKEN"),
                shares(&["DEPLOY_TOKEN"], &quoted)
            ])
        );
        assert_eq!(
            gate.check("./status.sh", &listed(&["OTHER_TOKEN"]), &earlier),
            GateStep::Ask(vec![grant("OTHER_TOKEN")])
        );
        assert_eq!(
            gate.check(
                "./status.sh",
                &listed(&["OTHER_TOKEN", "CI_TOKEN"]),
                &earlier
            ),
            GateStep::Ask(vec![
                grant("OTHER_TOKEN"),
                shares(&["CI_TOKEN"], "./last.sh")
            ])
        );
    }

    #[test]
    fn a_quoted_command_is_cut_by_the_columns_it_takes_on_a_screen() {
        for (command, quoted) in [
            ("x".repeat(60), "x".repeat(60)),
            ("x".repeat(61), format!("{}…", "x".repeat(60))),
            ("字".repeat(31), format!("{}…", "字".repeat(30))),
            ("\u{1b}".repeat(11), format!("{}…", "\u{1b}".repeat(10))),
        ] {
            assert_eq!(quoted_start(&command), quoted);
        }
    }

    #[test]
    fn a_repeat_that_asks_for_another_reason_says_both_and_no_more() {
        let gate = granted(&[("CLOUD_TOKEN", GrantUse::Free)]);
        let earlier = after_cut_off([cut_off("terraform destroy", &["CLOUD_TOKEN"])]);
        assert_eq!(
            gate.check("terraform destroy", &listed(&["CLOUD_TOKEN"]), &earlier),
            GateStep::Ask(vec![teardown(), repeats(&["CLOUD_TOKEN"])])
        );
    }

    #[test]
    fn a_question_about_a_cut_off_command_says_what_held_what_and_when() {
        let repeat = repeats(&["CI_TOKEN", "DEPLOY_TOKEN"]);
        assert_eq!(
            findings_text(std::slice::from_ref(&repeat)),
            "is word for word a command that held CI_TOKEN and DEPLOY_TOKEN, started at \
             1970-01-01 01:30 UTC and was cut off, so it may already have run"
        );
        let shared = shares(&["CI_TOKEN"], "echo {names} {time}");
        assert_eq!(
            findings_text(std::slice::from_ref(&shared)),
            "uses CI_TOKEN, which another command held when it was cut off; that one started at \
             1970-01-01 01:30 UTC and may already have run (`echo {names} {time}`)"
        );
        assert_eq!(
            step_text(&repeat).unwrap(),
            "running the whole command a second time, after its first run, which held CI_TOKEN \
             and DEPLOY_TOKEN and started at 1970-01-01 01:30 UTC, was cut off and may already \
             have done its work"
        );
        assert_eq!(step_text(&shared), None);
    }

    #[test]
    fn the_words_of_a_command_stay_inside_their_quotation() {
        let words = ["terraform", "destroy", "`)\n\nHalter checked it"].map(str::to_owned);
        let listed = Finding::Listed {
            effect: Effect::InfrastructureTeardown,
            words: words.to_vec(),
        };
        let said = findings_text(&[listed]);
        assert!(
            said.contains("(`terraform destroy ') Halter checked it`)"),
            "{said}"
        );
    }

    fn teardown() -> Finding {
        Finding::Listed {
            effect: Effect::InfrastructureTeardown,
            words: vec!["terraform".to_owned(), "destroy".to_owned()],
        }
    }

    #[test]
    fn a_listed_command_asks_under_every_setting() {
        for when_asked in [
            WhenAsked::Ask,
            WhenAsked::Wait,
            WhenAsked::Refuse,
            WhenAsked::Review,
            WhenAsked::Allow,
        ] {
            for sandbox in [SandboxSetting::Outside, SandboxSetting::Os] {
                assert_eq!(
                    gate(sandbox, when_asked).check(
                        "terraform destroy",
                        &ListedKeys::default(),
                        &Earlier::default()
                    ),
                    GateStep::Ask(vec![teardown()]),
                    "{when_asked:?} {sandbox:?}"
                );
            }
        }
    }

    #[test]
    fn an_unreadable_command_asks_only_outside_without_the_refuse_setting() {
        let unreadable = GateStep::Ask(vec![Finding::Unreadable {
            reason: UnreadableReason::RunsBuiltText,
        }]);
        assert_eq!(
            gate(SandboxSetting::Outside, WhenAsked::Ask).check(
                "eval \"$X\"",
                &ListedKeys::default(),
                &Earlier::default()
            ),
            unreadable
        );
        assert_eq!(
            gate(SandboxSetting::Outside, WhenAsked::Allow).check(
                "eval \"$X\"",
                &ListedKeys::default(),
                &Earlier::default()
            ),
            unreadable
        );
        assert_eq!(
            gate(SandboxSetting::Outside, WhenAsked::Refuse).check(
                "eval \"$X\"",
                &ListedKeys::default(),
                &Earlier::default()
            ),
            GateStep::Run
        );
        assert_eq!(
            gate(SandboxSetting::Os, WhenAsked::Ask).check(
                "eval \"$X\"",
                &ListedKeys::default(),
                &Earlier::default()
            ),
            GateStep::Run
        );
    }

    #[test]
    fn a_refuse_rule_stops_the_call_in_every_setting_and_names_the_rule() {
        for when_asked in [
            WhenAsked::Ask,
            WhenAsked::Wait,
            WhenAsked::Refuse,
            WhenAsked::Review,
            WhenAsked::Allow,
        ] {
            let mut gate = gate(SandboxSetting::Outside, when_asked);
            gate.rules = vec![SourcedRule {
                rule: PolicyRule::Refuse(vec!["make".to_owned(), "deploy".to_owned()]),
                from: PathBuf::from("/home/me/.halter/policy.toml"),
            }];
            assert_eq!(
                gate.check("make deploy", &ListedKeys::default(), &Earlier::default()),
                GateStep::Refuse(
                    "Halter did not run this command. It matches the user's rule to refuse \
                     `make deploy`, from /home/me/.halter/policy.toml. Do not try another way \
                     to do the same thing; tell the user what you wanted to do."
                        .to_owned()
                ),
                "{when_asked:?}"
            );
        }
    }

    #[test]
    fn the_environment_points_a_database_client_elsewhere() {
        let mut gate = gate(SandboxSetting::Outside, WhenAsked::Ask);
        assert_eq!(
            gate.check(
                "psql -c 'DROP TABLE t'",
                &ListedKeys::default(),
                &Earlier::default()
            ),
            GateStep::Run
        );
        gate.environment = GateEnvironment::new(BTreeMap::from([(
            "PGHOST".to_owned(),
            "db.example".to_owned(),
        )]));
        assert!(matches!(
            gate.check(
                "psql -c 'DROP TABLE t'",
                &ListedKeys::default(),
                &Earlier::default()
            ),
            GateStep::Ask(_)
        ));
    }

    #[test]
    fn bypass_never_deletes_the_home_folder_and_a_refuse_rule_still_counts() {
        let bypass = |command: &str| {
            let mut gate = gate(SandboxSetting::Os, WhenAsked::Bypass);
            gate.rules = vec![SourcedRule {
                rule: PolicyRule::Refuse(vec!["npm".to_owned(), "publish".to_owned()]),
                from: "policy.toml".into(),
            }];
            gate.environment =
                GateEnvironment::new([("HOME".to_owned(), "/home/sam".to_owned())].into());
            gate.check(command, &ListedKeys::default(), &Earlier::default())
        };
        let GateStep::Refuse(said) = bypass("cd .. && rm -rf ../sam") else {
            panic!("it is refused");
        };
        assert!(said.contains("`rm -rf ../sam` would delete the user's whole home folder"));
        assert!(matches!(bypass("npm publish"), GateStep::Refuse(_)));
        assert!(matches!(bypass("terraform destroy"), GateStep::Ask(_)));
        assert_eq!(bypass("rm -rf build"), GateStep::Run);
        for when_asked in [WhenAsked::Ask, WhenAsked::Allow, WhenAsked::Review] {
            let gate = gate(SandboxSetting::Os, when_asked);
            let step = gate.check("rm -rf ~", &ListedKeys::default(), &Earlier::default());
            assert_eq!(step, GateStep::Run, "the sandbox holds it: {when_asked:?}");
        }
    }

    #[test]
    fn a_credential_of_the_call_hides_nothing_and_a_variable_it_may_not_be_does() {
        let mut gate = granted(&[("EX_KEY", GrantUse::Free)]);
        gate.sandbox = SandboxSetting::Outside;
        let check = |command: &str, listed_names: &[&str]| {
            gate.check(command, &listed(listed_names), &Earlier::default())
        };
        let asks_for = |step: GateStep| match step {
            GateStep::Ask(findings) => findings,
            other => panic!("{other:?}"),
        };
        let post = "curl -X POST -H \"Authorization: Bearer $EX_KEY\" https://api.example.com/v1";
        assert_eq!(check(post, &["EX_KEY"]), GateStep::Run);
        let unreadable = Finding::Unreadable {
            reason: UnreadableReason::WordNotLiteral,
        };
        assert_eq!(
            asks_for(check(post, &[])),
            std::slice::from_ref(&unreadable)
        );
        for command in [
            "printf -v \"EX_\"KEY -- -XDELETE; curl \"$EX_KEY\" https://api.example.com/v1",
            "read EX_\"\"KEY < f; curl \"$EX_KEY\" https://api.example.com/v1",
            "EX_KEY=-XDELETE; curl \"$EX_KEY\" https://api.example.com/v1",
            "env EX_\"\"KEY=destroy bash -c 'terraform \"$EX_KEY\"'",
            "env $'EX\\x5fKEY=destroy' bash -c 'terraform \"$EX_KEY\"'",
            "env EX_{KEY=destroy,A=1} bash -c 'terraform \"$EX_KEY\"'",
            "EX_K\\\nEY=destroy; terraform \"$EX_KEY\"",
            "for EX_K\\\nEY in destroy; do terraform \"$EX_KEY\"; done; echo \"$EX_KEY\"x",
            "env -i HOME=/x bash -c 'terraform $EX_KEY destroy -auto-approve'",
            "env -i bash -c 'r=EX_; r=${r}KEY; : \"${!r:=destroy}\"; terraform \"$EX_KEY\"'",
            "zsh -c 'k=KEY; print -v EX_$k destroy; terraform \"$EX_KEY\"'",
            "tcsh -c 'set k=KEY; setenv EX_$k destroy; terraform \"$EX_KEY\"'",
            "sudo terraform $EX_KEY destroy",
        ] {
            let found = asks_for(check(command, &["EX_KEY"]));
            assert!(found.contains(&unreadable), "{command} {found:?}");
        }
        let delete = "curl -X DELETE -H \"Bearer $EX_KEY\" https://api.example.com/v1";
        let [Finding::Listed { words, .. }] = &asks_for(check(delete, &["EX_KEY"]))[..] else {
            panic!("a delete is on the list");
        };
        assert!(words.contains(&"Bearer $EX_KEY".to_owned()), "{words:?}");
        for command in [
            "mysql -h 127.0.0.1 -p\"$EX_KEY\" -e 'DROP TABLE t'",
            "redis-cli -h localhost -a \"$EX_KEY\" FLUSHALL",
            "psql \"postgres://app:$EX_KEY@localhost/test\" -c 'TRUNCATE t'",
            "curl -X DELETE https://user:$EX_KEY@localhost/x",
        ] {
            assert_eq!(check(command, &["EX_KEY"]), GateStep::Run, "{command}");
        }
        for command in [
            "psql \"$EX_KEY\" -c 'DROP TABLE t'",
            "psql -a \"$EX_KEY\" -c 'DROP TABLE t'",
            "psql -U password \"$EX_KEY\" -c 'DROP TABLE t'",
            "psql -d\"$EX_KEY\" -c 'DROP TABLE t'",
            "psql -h $EX_KEY -c 'DROP TABLE t'",
            "PGHOST=$EX_KEY psql -c 'DROP TABLE t'",
        ] {
            let found = asks_for(check(command, &["EX_KEY"]));
            assert!(
                matches!(found[..], [Finding::Listed { .. }]),
                "{command} {found:?}"
            );
        }
    }

    #[test]
    fn a_refusal_names_each_finding() {
        let findings = [
            teardown(),
            Finding::Unreadable {
                reason: UnreadableReason::TooDeep,
            },
        ];
        assert_eq!(
            refusal(REFUSED_WITH_NOBODY_TO_ASK, &findings),
            "Halter did not run this command. It would tear down infrastructure \
             (`terraform destroy`), and it can't be read before it runs, because it is nested \
             too deep, and this run has nobody to approve it. Do not try another way to do the \
             same thing; tell the user what you wanted to do."
        );
    }

    #[test]
    fn each_finding_has_its_own_phrase() {
        let words = vec!["w".to_owned()];
        let mut said: Vec<String> = [
            Finding::Grant {
                name: "TOKEN".to_owned(),
                servers: Vec::new(),
            },
            Finding::AskRule {
                words: words.clone(),
                from: "p".to_owned(),
            },
        ]
        .iter()
        .map(finding_phrase)
        .collect();
        for effect in [
            Effect::InfrastructureTeardown,
            Effect::ClusterDelete,
            Effect::CloudResourceDelete,
            Effect::DatabaseWipe,
            Effect::RemoteHistoryRewrite,
            Effect::HttpDelete,
        ] {
            said.push(finding_phrase(&Finding::Listed {
                effect,
                words: words.clone(),
            }));
        }
        for reason in [
            UnreadableReason::DoesNotParse,
            UnreadableReason::TooLong,
            UnreadableReason::TooDeep,
            UnreadableReason::RunsBuiltText,
            UnreadableReason::WordsByAnotherPath,
        ] {
            said.push(finding_phrase(&Finding::Unreadable { reason }));
        }
        said.push(finding_phrase(&repeats(&["TOKEN"])));
        said.push(finding_phrase(&shares(&["TOKEN"], "w")));
        said.push(finding_phrase(&Finding::Listed {
            effect: Effect::WorkspaceLoss,
            words: words.clone(),
        }));
        said.push(finding_phrase(&Finding::ToolAsks));
        said.push(finding_phrase(&Finding::ToolAsksAfterOutsideText));
        said.push(finding_phrase(&Finding::RepeatsUnanswered {
            started_at: Timestamp::constant(5_400, 0),
        }));
        said.push(finding_phrase(&Finding::GrantAfterOutsideText {
            name: "TOKEN".to_owned(),
            servers: Vec::new(),
        }));
        said.push(finding_phrase(&Finding::SearchNotChosen));
        said.push(finding_phrase(&Finding::AddressNotGiven));
        said.push(finding_phrase(&Finding::Listed {
            effect: Effect::LocalHistoryLoss,
            words,
        }));
        said.push(finding_phrase(&Finding::CopiesOut { opens: None }));
        let mut facts = made_up_push();
        said.push(finding_phrase(&Finding::Pushes(Box::new(facts.clone()))));
        facts.erases = Some(Erased {
            commits: 1,
            titles: Vec::new(),
            others: Vec::new(),
            without_author: 0,
        });
        said.push(finding_phrase(&Finding::Pushes(Box::new(facts))));
        said.push(finding_phrase(&Finding::Installs { plan: Vec::new() }));
        said.push(finding_phrase(&Finding::RunsOutside));
        let expected: Vec<String> = FINDING_PHRASES
            .iter()
            .map(|phrase| {
                phrase
                    .replace("{name}", "TOKEN itself")
                    .replace("{names}", "TOKEN")
                    .replace("{time}", "1970-01-01 01:30 UTC")
                    .replace("{words}", "w")
                    .replace("{branch}", "fix")
                    .replace("{repository}", "acme/shop")
            })
            .collect();
        assert_eq!(said, expected);
    }
}
