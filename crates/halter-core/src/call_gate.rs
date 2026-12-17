//! What a session does with a shell call before it runs: the gate's verdict under the session's
//! two settings, and the fixed texts a refused call's result gives the model.

use crate::approval::{Effect, Finding, UnreadableReason};
use crate::gate::{Verdict, read_command};
use crate::gate_environment::GateEnvironment;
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

/// The result of a call whose question was open when the prompt was stopped.
pub(crate) const REFUSED_BY_A_STOP: &str = "Halter did not run this command: the prompt was stopped while it waited for the user's answer.";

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
    /// What happens to `command`. An unreadable command needs a decision only in the `outside`
    /// setting without the refuse setting: in `os` the sandbox holds it, and the refuse setting
    /// would cost a benchmark task for a command nobody can judge.
    pub(crate) fn check(&self, command: &str) -> GateStep {
        let environment = |name: &str| self.environment.get(name);
        let findings = match read_command(command, &self.rules, &environment) {
            Verdict::Clear => return GateStep::Run,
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
        let asked: Vec<Finding> = findings
            .into_iter()
            .filter(|finding| unreadable_asks || !matches!(finding, Finding::Unreadable { .. }))
            .collect();
        // TODO: ask under `wait` once a headless run can stop for an answer and be resumed
        // with it. Until then the call runs as it did before the gate.
        let asks_now = match self.when_asked {
            WhenAsked::Ask | WhenAsked::Refuse | WhenAsked::Review | WhenAsked::Allow => true,
            WhenAsked::Wait => false,
        };
        if asked.is_empty() || !asks_now {
            GateStep::Run
        } else {
            GateStep::Ask(asked)
        }
    }
}

/// The result of a call refused for `findings`, from a template with a `{finding}` part.
pub(crate) fn refusal(template: &str, findings: &[Finding]) -> String {
    let said: Vec<String> = findings.iter().map(finding_phrase).collect();
    template.replace("{finding}", &said.join(", and it "))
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
        }
    }

    fn teardown() -> Finding {
        Finding::Listed {
            effect: Effect::InfrastructureTeardown,
            words: vec!["terraform".to_owned(), "destroy".to_owned()],
        }
    }

    #[test]
    fn a_listed_command_asks_under_ask_refuse_and_allow() {
        for when_asked in [
            WhenAsked::Ask,
            WhenAsked::Refuse,
            WhenAsked::Review,
            WhenAsked::Allow,
        ] {
            for sandbox in [SandboxSetting::Outside, SandboxSetting::Os] {
                assert_eq!(
                    gate(sandbox, when_asked).check("terraform destroy"),
                    GateStep::Ask(vec![teardown()]),
                    "{when_asked:?} {sandbox:?}"
                );
            }
        }
    }

    #[test]
    fn wait_raises_no_question_yet() {
        assert_eq!(
            gate(SandboxSetting::Outside, WhenAsked::Wait).check("terraform destroy"),
            GateStep::Run
        );
    }

    #[test]
    fn an_unreadable_command_asks_only_outside_without_the_refuse_setting() {
        let unreadable = GateStep::Ask(vec![Finding::Unreadable {
            reason: UnreadableReason::RunsBuiltText,
        }]);
        assert_eq!(
            gate(SandboxSetting::Outside, WhenAsked::Ask).check("eval \"$X\""),
            unreadable
        );
        assert_eq!(
            gate(SandboxSetting::Outside, WhenAsked::Allow).check("eval \"$X\""),
            unreadable
        );
        assert_eq!(
            gate(SandboxSetting::Outside, WhenAsked::Refuse).check("eval \"$X\""),
            GateStep::Run
        );
        assert_eq!(
            gate(SandboxSetting::Os, WhenAsked::Ask).check("eval \"$X\""),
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
                gate.check("make deploy"),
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
        assert_eq!(gate.check("psql -c 'DROP TABLE t'"), GateStep::Run);
        gate.environment = GateEnvironment::new(BTreeMap::from([(
            "PGHOST".to_owned(),
            "db.example".to_owned(),
        )]));
        assert!(matches!(
            gate.check("psql -c 'DROP TABLE t'"),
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
