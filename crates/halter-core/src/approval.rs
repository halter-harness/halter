//! The questions a session asks before a call runs or a refused host is allowed, the
//! reviewer's answers and the decisions, as the record keeps them.

use std::collections::BTreeMap;

use jiff::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::event::CalledServer;
use crate::push::push_facts::PushFacts;
use crate::when_asked::WhenAsked;

/// What a session asks about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Question {
    /// Whether to run a command the gate stopped. Asked before the call starts.
    Command {
        /// What the gate found, at least one finding.
        findings: Vec<Finding>,
        /// The script files the command runs, as they were when the question was asked.
        script_files: Vec<ScriptFile>,
        /// Up to five other files and folders in the script files' folders that changed in
        /// this session, which an import could load, a folder's path ending in `/`. Shown, not
        /// tied to the answer.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changed_beside: Vec<String>,
        /// How many more changed beside them than are listed.
        #[serde(default, skip_serializing_if = "is_zero")]
        more_changed_beside: u64,
        /// Whether the command also runs project code no word of it points at, such as a
        /// Makefile's recipes, a package's scripts or a Python module.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        runs_unshown_code: bool,
    },
    /// Whether commands of this session may be given these credentials, before the first command that
    /// needs them. What the command does with them is a question of its own.
    Keys {
        /// The credentials' variable names, each once. Never their values.
        names: Vec<String>,
        /// The servers that may receive each credential, by its name. One that is missing here goes to
        /// the command itself.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        servers: BTreeMap<String, Vec<String>>,
    },
    /// Whether to allow, for the rest of the session, hosts the proxy refused while the call
    /// ran. Asked after the command ended and before its result is written.
    Hosts {
        /// The refused hosts, each named once.
        hosts: Vec<String>,
    },
    /// Whether to let commands write in a folder outside the project for the rest of the session,
    /// since one named a file there that it could not write. Asked after the command ended and before
    /// its result is written.
    Folder {
        /// The folder's path, which goes through no link.
        folder: String,
    },
    /// Whether to make a call to a tool beyond the shell and the edit tool. Asked before the
    /// call starts.
    ToolCall {
        /// The name the model calls the tool by.
        name: String,
        /// The MCP server the tool belongs to and its name there, or none for one of Halter's
        /// own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "CalledServer")]
        server: Option<CalledServer>,
        /// Why the call needs an answer, at least one finding.
        findings: Vec<Finding>,
    },
}

impl Question {
    /// Whether only a person can answer it, and no program that says yes by itself: it is about
    /// the web search, or an address nobody gave.
    #[must_use]
    pub fn needs_a_certain_person(&self) -> bool {
        match self {
            Question::Command { findings, .. } | Question::ToolCall { findings, .. } => {
                need_a_certain_person(findings)
            }
            Question::Hosts { .. } | Question::Folder { .. } => true,
            Question::Keys { .. } => false,
        }
    }
}

/// Whether one of the `findings` needs an answer that only a person can give.
pub(crate) fn need_a_certain_person(findings: &[Finding]) -> bool {
    findings.iter().any(|finding| {
        matches!(
            finding,
            Finding::SearchNotChosen
                | Finding::AddressNotGiven
                | Finding::CopiesOut { .. }
                | Finding::Pushes(_)
                | Finding::Installs { .. }
                | Finding::RunsOutside
        )
    })
}

/// One thing the gate found in a command or in a call to another tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "finding", rename_all = "snake_case")]
pub enum Finding {
    /// The call asks for a granted credential whose use setting is `ask`.
    Grant {
        /// The credential's variable name. Never its value.
        name: String,
        /// The servers that may receive it, while the command holds a stand-in. Empty when the command
        /// gets the credential itself.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        servers: Vec<String>,
    },
    /// The command matches one of the user's or the project's ask rules.
    AskRule {
        /// The rule's words, which the command starts with.
        words: Vec<String>,
        /// The policy file that holds the rule.
        from: String,
    },
    /// The command reads as one of the destructive commands on the built-in list.
    Listed {
        /// What the matched words would do.
        effect: Effect,
        /// The words of the command that matched, as the gate read them.
        words: Vec<String>,
    },
    /// The gate could not read the command.
    Unreadable {
        /// Why it could not.
        reason: UnreadableReason,
    },
    /// The command is word for word one that was cut off while it held a credential, so it may
    /// already have run.
    RepeatsCutOff {
        /// The variable names of the credentials the cut-off command held.
        held: Vec<String>,
        /// When the cut-off command started.
        #[serde(with = "crate::event::millisecond_time")]
        #[schemars(with = "String", extend("format" = "date-time"))]
        started_at: Timestamp,
    },
    /// The call asks for a credential that another command held when it was cut off, and that
    /// command may already have run. It comes only beside another finding.
    SharesCutOffGrant {
        /// The variable names of the credentials both ask for.
        names: Vec<String>,
        /// When the cut-off command started.
        #[serde(with = "crate::event::millisecond_time")]
        #[schemars(with = "String", extend("format" = "date-time"))]
        started_at: Timestamp,
        /// The start of the cut-off command on one line, 60 columns at most, with `…` after it
        /// when more was left out.
        command: String,
    },
    /// The user's word on the tool is `ask`.
    ToolAsks,
    /// The user's word on the tool is `free`, and the session has read text from outside.
    ToolAsksAfterOutsideText,
    /// The call asks for a granted credential whose use setting is `free`, and the session has
    /// read text from outside.
    GrantAfterOutsideText {
        /// The credential's variable name. Never its value.
        name: String,
        /// The servers that may receive it, as in [`Finding::Grant`].
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        servers: Vec<String>,
    },
    /// The call is to a web tool, and the user has not said yet whether the web search is on.
    SearchNotChosen,
    /// The call would open a web address that neither the user nor a search gave.
    AddressNotGiven,
    /// The call would copy a file out of the project.
    CopiesOut {
        /// The folder that the user could open to commands instead, or none when it is never opened.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        opens: Option<String>,
    },
    /// The call would push a branch to GitHub.
    Pushes(Box<PushFacts>),
    /// The call would install a program on the user's machine with Homebrew.
    Installs {
        /// What it would bring, in Homebrew's words, one row each.
        plan: Vec<String>,
    },
    /// The call would run a command outside the sandbox.
    RunsOutside,
    /// The call is word for word one that was sent and got no answer, so what it asks for may
    /// have been done.
    RepeatsUnanswered {
        /// When the call with no answer started.
        #[serde(with = "crate::event::millisecond_time")]
        #[schemars(with = "String", extend("format" = "date-time"))]
        started_at: Timestamp,
    },
}

/// What a command on the built-in list would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Tear down infrastructure, such as `terraform destroy`.
    InfrastructureTeardown,
    /// Delete something from a cluster, such as `kubectl delete`.
    ClusterDelete,
    /// Delete a cloud resource, such as `aws s3 rm`.
    CloudResourceDelete,
    /// Wipe a database that is not on this machine, such as `DROP TABLE`.
    DatabaseWipe,
    /// Rewrite or delete history on a remote Git repository, such as `git push --force`.
    RemoteHistoryRewrite,
    /// Send an HTTP DELETE to a host that is not this machine.
    HttpDelete,
    /// Delete or overwrite files of the workspace, such as `rm -rf src`. Found only when no
    /// checkpoint could be taken to undo it.
    WorkspaceLoss,
    /// Rewrite or delete history of the project's own Git repository, such as
    /// `git gc --prune=now`. No checkpoint holds it.
    LocalHistoryLoss,
}

/// Why the gate could not read a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnreadableReason {
    /// The command does not parse as bash.
    DoesNotParse,
    /// The command is longer than the gate parses.
    TooLong,
    /// Shells and substitutions are nested too deep.
    TooDeep,
    /// A command name or a word after it comes from a variable, a substitution, a wildcard or a
    /// brace pattern.
    WordNotLiteral,
    /// The command runs text it builds itself, with `eval` or a shell that reads its script
    /// from a pipe or a file.
    RunsBuiltText,
    /// A tool on the list gets its words by another path, through `xargs`, `find -exec`,
    /// `watch` or `parallel`.
    WordsByAnotherPath,
}

/// A script file a questioned command runs. Its content never enters the record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptFile {
    /// The file's path, inside the workspace or absolute.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
    /// The SHA-256 of its bytes, in lowercase hex. An approval holds for these bytes only.
    pub sha256: String,
    /// Whether a call in this session wrote the file.
    pub changed_in_session: bool,
}

/// The reviewer's answer to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum ReviewAnswer {
    /// Run the command once.
    Allow,
    /// Don't run the command.
    Deny,
    /// No answer, so the question goes to the session's fallback.
    None {
        /// Why there was no answer.
        reason: NoAnswerReason,
    },
}

/// Why the reviewer gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoAnswerReason {
    /// The reviewer did not answer in time.
    TimedOut,
    /// The call to the reviewer's model failed.
    ModelFailed,
    /// The reply was neither allow nor deny.
    NotAnAnswer,
    /// The reply allowed with no quote, or with a quote that is not in the user's words.
    QuoteNotFound,
    /// The reply allowed something that can't be undone with words of the user that already backed
    /// another one.
    QuoteUsedBefore,
    /// The review was dropped before it ended: the prompt was stopped, or the person answered
    /// first.
    Dropped,
}

/// The answer to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// Run the command or make the call once, or allow the hosts for the rest of the session.
    Allowed,
    /// Don't run the command or make the call, or keep refusing the hosts.
    Refused,
}

/// Which check settled that a command may start. They come in this order, and the first that
/// settles it is the last one made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettledBy {
    /// Nothing in the command needs a decision, so it runs in what the session's sandbox setting
    /// allows.
    NothingToDecide,
    /// It needs only what the user's policy settled before the session: the credentials it asks for
    /// are marked `free`.
    EarlierAnswer,
    /// It was asked about. The line with the decision says who answered.
    Question,
}

/// Who or what answered a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DecidedBy {
    /// A person, at the terminal.
    Person,
    /// An editor that runs Halter, for the person who uses it.
    Editor,
    /// Nobody. The person closed the question in their editor, or the editor could not ask it.
    Unanswered,
    /// The reviewer model. Its review line comes just before.
    Reviewer,
    /// The session's refuse setting.
    RefuseSetting,
    /// The session's allow setting.
    AllowSetting,
    /// The mode bypass, in which nobody is asked.
    BypassSetting,
    /// A flag given to `halter resume`.
    ResumeFlag,
    /// A cancel while the question was open, or a resume that closed its call without an answer.
    Cancel,
}

/// Whether a yes from `decided_by` to open a host or a folder counts in a session that `when_asked`
/// answers now. What the mode bypass opened nobody said yes to, so it is closed again when the
/// session is resumed in another mode.
pub(crate) fn still_opens(decided_by: DecidedBy, when_asked: WhenAsked) -> bool {
    decided_by != DecidedBy::BypassSetting || when_asked == WhenAsked::Bypass
}

// serde's `skip_serializing_if` passes the field by reference.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes the field by reference"
)]
pub(crate) fn is_zero(count: &u64) -> bool {
    *count == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_could_send_text_anywhere_or_write_outside_needs_a_certain_person() {
        let about = |finding| Question::ToolCall {
            name: "made_up".to_owned(),
            server: None,
            findings: vec![Finding::ToolAsks, finding],
        };
        let copy = Finding::CopiesOut { opens: None };
        for finding in [Finding::SearchNotChosen, Finding::AddressNotGiven, copy] {
            assert!(
                about(finding.clone()).needs_a_certain_person(),
                "{finding:?}"
            );
        }
        assert!(!about(Finding::ToolAsks).needs_a_certain_person());
        let folder = "/home/sam/Desktop".to_owned();
        assert!(Question::Folder { folder }.needs_a_certain_person());
    }
}
