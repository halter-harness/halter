//! The question the screen shows in place of the writing area when the gate stops a command:
//! what was stopped, why, and what the command could reach.

use halter_core::approval::{Question, ScriptFile};
use halter_core::boundary::Boundary;
use halter_core::call_gate::findings_text;
use halter_core::sandbox_setting::SandboxSetting;
use jiff::{SignedDuration, Timestamp};

use crate::text_log::shown;

/// How long after a question appears its keys start to count. A `y` typed in the middle of a
/// word as the question arrives must not approve it.
pub(crate) const SETTLE: SignedDuration = SignedDuration::from_millis(500);

/// The first line, which says what Halter stopped in words that carry the meaning in a theme
/// without colour.
pub(crate) const STOPPED: &str = "Halter stopped this command before it ran:";

/// The keys that answer, said on the question's last line.
pub(crate) const ANSWER_KEYS: &str = "y run it once · n don't run it";

/// A command the gate stopped, waiting for the person's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GateQuestion {
    /// The call the question is about.
    pub(crate) call_id: String,
    /// The command in full, with control characters escaped.
    pub(crate) command: String,
    /// Why it stopped, in plain words with the command's words that matched.
    pub(crate) finding: String,
    /// What the command can reach if it runs.
    pub(crate) reach: String,
    /// One line for each script file the command runs.
    pub(crate) script_files: Vec<String>,
    /// The first row of the command shown, for a command longer than its rows.
    pub(crate) command_top: usize,
    /// When keys start to answer it.
    pub(crate) answerable_from: Timestamp,
}

impl GateQuestion {
    /// The question an `approval_requested` line written at `asked_at` asks about `command`,
    /// under the session's `boundary`. A question about hosts is not one the gate asks.
    pub(crate) fn new(
        call_id: &str,
        question: &Question,
        command: &str,
        boundary: Option<&Boundary>,
        asked_at: Timestamp,
    ) -> Option<GateQuestion> {
        let Question::Command {
            findings,
            script_files,
        } = question
        else {
            return None;
        };
        Some(GateQuestion {
            call_id: call_id.to_owned(),
            command: shown(command),
            finding: format!("It {}.", shown(&findings_text(findings))),
            reach: reach(boundary),
            script_files: script_files.iter().map(script_file_line).collect(),
            command_top: 0,
            answerable_from: asked_at.saturating_add(SETTLE).unwrap_or(asked_at),
        })
    }

    /// Whether a key pressed at `now` answers, or comes too soon after the question appeared.
    pub(crate) fn takes_keys_at(&self, now: Timestamp) -> bool {
        now >= self.answerable_from
    }
}

/// What the command can reach if it runs: the sandbox's hosts, or everything outside one. A
/// credential it asks for is named in the finding.
fn reach(boundary: Option<&Boundary>) -> String {
    match boundary {
        Some(boundary) if boundary.sandbox == SandboxSetting::Os => {
            if boundary.allowed_hosts.is_empty() {
                "In the sandbox it can write the workspace and reach no host.".to_owned()
            } else {
                let hosts: Vec<String> = boundary
                    .allowed_hosts
                    .iter()
                    .map(|host| shown(host))
                    .collect();
                format!(
                    "In the sandbox it can write the workspace and reach {}.",
                    hosts.join(", ")
                )
            }
        }
        Some(_) | None => "No sandbox holds it: it can do what you can on this machine.".to_owned(),
    }
}

fn script_file_line(file: &ScriptFile) -> String {
    let changed = if file.changed_in_session {
        ", changed in this session"
    } else {
        ""
    };
    format!(
        "It runs {} ({} bytes{changed}).",
        shown(&file.path),
        file.size
    )
}

#[cfg(test)]
mod tests {
    use halter_core::approval::{Effect, Finding};

    use super::*;

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn teardown() -> Question {
        Question::Command {
            findings: vec![Finding::Listed {
                effect: Effect::InfrastructureTeardown,
                words: vec!["terraform".to_owned(), "destroy".to_owned()],
            }],
            script_files: Vec::new(),
        }
    }

    #[test]
    fn a_question_names_the_finding_and_what_the_command_reaches_outside() {
        let question = GateQuestion::new(
            "call_1",
            &teardown(),
            "terraform destroy -auto-approve",
            None,
            at("2027-01-10T09:00:00Z"),
        )
        .unwrap();
        assert_eq!(question.command, "terraform destroy -auto-approve");
        assert_eq!(
            question.finding,
            "It would tear down infrastructure (`terraform destroy`)."
        );
        assert_eq!(
            question.reach,
            "No sandbox holds it: it can do what you can on this machine."
        );
    }

    #[test]
    fn keys_count_only_once_the_question_has_settled() {
        let question = GateQuestion::new(
            "call_1",
            &teardown(),
            "terraform destroy",
            None,
            at("2027-01-10T09:00:00Z"),
        )
        .unwrap();
        assert!(!question.takes_keys_at(at("2027-01-10T09:00:00.499Z")));
        assert!(question.takes_keys_at(at("2027-01-10T09:00:00.500Z")));
    }

    #[test]
    fn a_host_question_is_not_the_gates() {
        let hosts = Question::Hosts {
            hosts: vec!["example.com".to_owned()],
        };
        assert_eq!(
            GateQuestion::new(
                "call_1",
                &hosts,
                "curl example.com",
                None,
                Timestamp::UNIX_EPOCH
            ),
            None
        );
    }

    #[test]
    fn model_written_text_is_escaped_and_credentials_and_scripts_are_named() {
        let question = Question::Command {
            findings: vec![
                Finding::AskRule {
                    words: vec!["make".to_owned(), "deploy\u{1b}[2J".to_owned()],
                    from: "/home/example/.halter/policy.toml".to_owned(),
                },
                Finding::Grant {
                    name: "DEPLOY_TOKEN".to_owned(),
                },
            ],
            script_files: vec![ScriptFile {
                path: "Makefile".to_owned(),
                size: 412,
                sha256: "9".repeat(64),
                changed_in_session: true,
            }],
        };
        let question = GateQuestion::new(
            "call_1",
            &question,
            "make deploy\u{1b}[2J",
            None,
            Timestamp::UNIX_EPOCH,
        )
        .unwrap();
        assert!(!question.command.contains('\u{1b}'));
        assert!(!question.finding.contains('\u{1b}'));
        assert!(
            question
                .finding
                .ends_with("it uses the credential DEPLOY_TOKEN.")
        );
        assert_eq!(
            question.script_files,
            ["It runs Makefile (412 bytes, changed in this session)."]
        );
    }

    fn boundary(sandbox: &str, hosts: &[&str]) -> Boundary {
        serde_json::from_value(serde_json::json!({
            "sandbox": sandbox,
            "writable": [],
            "protected": [],
            "hidden": [],
            "allowed_hosts": hosts,
            "loopback": false,
            "rules": [],
            "policy_files": [],
            "environment": {"passed": [], "held_back": [], "granted": []}
        }))
        .unwrap()
    }

    #[test]
    fn in_the_sandbox_the_question_names_the_hosts_the_command_can_reach() {
        let asked = |boundary: Boundary| {
            GateQuestion::new(
                "call_1",
                &teardown(),
                "terraform destroy",
                Some(&boundary),
                Timestamp::UNIX_EPOCH,
            )
            .unwrap()
            .reach
        };

        assert_eq!(
            asked(boundary("os", &[])),
            "In the sandbox it can write the workspace and reach no host."
        );
        assert_eq!(
            asked(boundary("os", &["pypi.org", "*.pythonhosted.org"])),
            "In the sandbox it can write the workspace and reach pypi.org, *.pythonhosted.org."
        );
        assert_eq!(
            asked(boundary("outside", &["pypi.org"])),
            "No sandbox holds it: it can do what you can on this machine."
        );
    }
}
