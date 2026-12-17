//! The questions a session asks before a call runs or a refused host is allowed, and their
//! decisions, as the record keeps them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What a session asks about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Question {
    /// Whether to run a command the gate stopped. Asked before the call starts.
    Command {
        /// What the gate found, at least one finding.
        findings: Vec<Finding>,
    },
    /// Whether to allow, for the rest of the session, hosts the proxy refused while the call
    /// ran. Asked after the command ended and before its result is written.
    Hosts {
        /// The refused hosts, each named once.
        hosts: Vec<String>,
    },
}

/// One thing the gate found in a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Finding {
    /// What the matched words would do.
    #[serde(flatten)]
    pub effect: Effect,
    /// The words of the command that matched, as the gate read them. Empty when the command
    /// as a whole could not be read.
    pub words: Vec<String>,
}

/// What a finding says a command would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "effect", rename_all = "snake_case")]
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
    /// Match one of the user's or the project's ask rules.
    AskRule,
    /// Do something the gate could not read, in a session that holds a credential.
    Unreadable {
        /// Why the gate could not read it.
        reason: UnreadableReason,
    },
}

/// Why the gate could not read a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnreadableReason {
    /// The command does not parse as bash.
    DoesNotParse,
    /// The command is too long to be parsed.
    TooLong,
    /// Shells and substitutions are nested too deep.
    TooDeep,
    /// A command name or a word after it comes from a variable, a substitution, a wildcard or a
    /// brace pattern.
    WordNotLiteral,
    /// The command runs text it builds itself, with `eval` or a shell that reads its script
    /// from a pipe or a file.
    RunsBuiltText,
    /// `xargs` hands words from its input to a tool on the list.
    WordsFromInput,
}

/// The answer to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// Run the command once, or allow the hosts for the rest of the session.
    Allowed,
    /// Don't run the command, or keep refusing the hosts.
    Refused,
}

/// Who or what answered a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DecidedBy {
    /// A person, at the terminal.
    Person,
    /// The refuse setting, which a run with nobody to ask is started with.
    RefuseSetting,
    /// A flag given to `halter resume`.
    ResumeFlag,
    /// A cancel of the prompt while the question was open.
    Cancel,
}
