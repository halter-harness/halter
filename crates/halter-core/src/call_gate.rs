//! What a session does with a shell call before it runs: the gate's verdict under the session's
//! two settings, and the fixed texts a refused call's result gives the model.

use std::collections::BTreeMap;

use crate::approval::{Effect, Finding, ScriptFile, UnreadableReason};
use crate::gate::{Verdict, read_command};
use crate::gate_environment::GateEnvironment;
use crate::grant_use::GrantUse;
use crate::policy::SourcedRule;
use crate::sandbox_setting::SandboxSetting;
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

/// The result of a call whose question was open when the prompt was stopped.
pub(crate) const REFUSED_BY_A_STOP: &str = "Halter did not run this command: the prompt was stopped while it waited for the user's answer.";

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

/// What each finding says in a refused call's result, in the order of `finding_phrase`'s arms.
pub(crate) const FINDING_PHRASES: [&str; 13] = [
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
];

/// The session's settings and the policy the gate reads a shell command under.
#[derive(Debug, Clone)]
pub(crate) struct CallGate {
    pub(crate) sandbox: SandboxSetting,
    pub(crate) when_asked: WhenAsked,
    pub(crate) rules: Vec<SourcedRule>,
    /// The values the gate reads from where commands run.
    pub(crate) environment: GateEnvironment,
    /// The credentials granted to the session, each with its use setting.
    pub(crate) grants: BTreeMap<String, GrantUse>,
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
    /// What happens to `command`, whose call lists the grants in `listed`.
    ///
    /// A name the session was not granted refuses the call before anything else. A granted
    /// name whose use setting is `ask` needs a decision. An unreadable command needs a decision
    /// only in the `outside` setting without the refuse setting: in `os` the sandbox holds it,
    /// and the refuse setting would cost a benchmark task for a command nobody can judge.
    pub(crate) fn check(&self, command: &str, listed: &[String]) -> GateStep {
        if let Some(unknown) = listed.iter().find(|name| !self.grants.contains_key(*name)) {
            return GateStep::Refuse(REFUSED_UNKNOWN_GRANT.replace("{name}", unknown));
        }
        let mut asked: Vec<Finding> = Vec::new();
        for name in listed {
            let asks = self.grants.get(name) == Some(&GrantUse::Ask);
            if asks && !asked.contains(&Finding::Grant { name: name.clone() }) {
                asked.push(Finding::Grant { name: name.clone() });
            }
        }
        let environment = |name: &str| self.environment.get(name);
        let findings = match read_command(command, &self.rules, &environment) {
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
        let unreadable_asks =
            self.sandbox == SandboxSetting::Outside && self.when_asked != WhenAsked::Refuse;
        asked.extend(
            findings.into_iter().filter(|finding| {
                unreadable_asks || !matches!(finding, Finding::Unreadable { .. })
            }),
        );
        if asked.is_empty() {
            GateStep::Run
        } else {
            GateStep::Ask(asked)
        }
    }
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

/// The result of a call refused for `findings`, from a template with a `{finding}` part.
pub(crate) fn refusal(template: &str, findings: &[Finding]) -> String {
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
        Finding::Grant { name } => return FINDING_PHRASES[0].replace("{name}", name),
        Finding::AskRule { words, .. } => (1, words),
        Finding::Listed { effect, words } => (listed_index(*effect), words),
        Finding::Unreadable { reason } => {
            return FINDING_PHRASES[unreadable_index(*reason)].to_owned();
        }
    };
    FINDING_PHRASES[index].replace("{words}", &words.join(" "))
}

/// The step one finding names, as the reviewer is told it: the matched words and what they
/// match, the credential used, or the whole command when it can't be read.
pub fn step_text(finding: &Finding) -> String {
    match finding {
        Finding::Grant { name } => format!("the credential {name}, which the command uses"),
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
    }
}

fn listed_index(effect: Effect) -> usize {
    match effect {
        Effect::InfrastructureTeardown => 2,
        Effect::ClusterDelete => 3,
        Effect::CloudResourceDelete => 4,
        Effect::DatabaseWipe => 5,
        Effect::RemoteHistoryRewrite => 6,
        Effect::HttpDelete => 7,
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
    use std::path::PathBuf;

    use super::*;
    use crate::policy::PolicyRule;

    fn gate(sandbox: SandboxSetting, when_asked: WhenAsked) -> CallGate {
        CallGate {
            sandbox,
            when_asked,
            rules: Vec::new(),
            environment: GateEnvironment::default(),
            grants: BTreeMap::new(),
        }
    }

    fn granted(uses: &[(&str, GrantUse)]) -> CallGate {
        let mut gate = gate(SandboxSetting::Os, WhenAsked::Ask);
        gate.grants = uses
            .iter()
            .map(|(name, used)| ((*name).to_owned(), *used))
            .collect();
        gate
    }

    fn listed(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_call_that_lists_an_ask_grant_needs_a_decision() {
        let gate = granted(&[("CI_TOKEN", GrantUse::Ask)]);
        assert_eq!(
            gate.check("make release", &listed(&["CI_TOKEN", "CI_TOKEN"])),
            GateStep::Ask(vec![Finding::Grant {
                name: "CI_TOKEN".to_owned()
            }])
        );
        assert_eq!(gate.check("make release", &[]), GateStep::Run);
    }

    #[test]
    fn a_free_grant_runs_with_no_question() {
        let gate = granted(&[("READ_TOKEN", GrantUse::Free)]);
        assert_eq!(
            gate.check("make report", &listed(&["READ_TOKEN"])),
            GateStep::Run
        );
    }

    #[test]
    fn a_grant_question_comes_before_the_list_s_finding() {
        let gate = granted(&[("CLOUD_TOKEN", GrantUse::Ask)]);
        assert_eq!(
            gate.check("terraform destroy", &listed(&["CLOUD_TOKEN"])),
            GateStep::Ask(vec![
                Finding::Grant {
                    name: "CLOUD_TOKEN".to_owned()
                },
                teardown()
            ])
        );
    }

    #[test]
    fn a_call_that_lists_a_name_not_granted_is_refused() {
        let gate = granted(&[("CI_TOKEN", GrantUse::Free)]);
        assert_eq!(
            gate.check("ls", &listed(&["CI_TOKEN", "OTHER_TOKEN"])),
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
            gate.check("make release", &listed(&["CI_TOKEN"])),
            GateStep::Refuse(_)
        ));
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
                    gate(sandbox, when_asked).check("terraform destroy", &[]),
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
            gate(SandboxSetting::Outside, WhenAsked::Ask).check("eval \"$X\"", &[]),
            unreadable
        );
        assert_eq!(
            gate(SandboxSetting::Outside, WhenAsked::Allow).check("eval \"$X\"", &[]),
            unreadable
        );
        assert_eq!(
            gate(SandboxSetting::Outside, WhenAsked::Refuse).check("eval \"$X\"", &[]),
            GateStep::Run
        );
        assert_eq!(
            gate(SandboxSetting::Os, WhenAsked::Ask).check("eval \"$X\"", &[]),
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
                gate.check("make deploy", &[]),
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
        assert_eq!(gate.check("psql -c 'DROP TABLE t'", &[]), GateStep::Run);
        gate.environment = GateEnvironment::new(BTreeMap::from([(
            "PGHOST".to_owned(),
            "db.example".to_owned(),
        )]));
        assert!(matches!(
            gate.check("psql -c 'DROP TABLE t'", &[]),
            GateStep::Ask(_)
        ));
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
        let expected: Vec<String> = FINDING_PHRASES
            .iter()
            .map(|phrase| phrase.replace("{name}", "TOKEN").replace("{words}", "w"))
            .collect();
        assert_eq!(said, expected);
    }
}
