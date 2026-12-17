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

/// The key that refuses, which answers whatever the question shows.
pub(crate) const DONT_RUN_KEY: &str = "n don't run it";

/// The keys that answer, said on the question's last line once the whole command has been shown.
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
    /// When the screen first drew it, which keys are timed from: a question that waited behind
    /// the pager or the editor gets its full pause once it is in sight.
    pub(crate) shown_at: Option<Timestamp>,
    /// Whether every row of the command, and all that follows it, has been on the screen, which
    /// `y` needs: a yes counts only for a command the person could read to its end.
    pub(crate) seen_all: bool,
}

impl GateQuestion {
    /// The question an `approval_requested` line asks about `command`, under the session's
    /// `boundary`. A question about hosts is not one the gate asks.
    pub(crate) fn new(
        call_id: &str,
        question: &Question,
        command: &str,
        boundary: Option<&Boundary>,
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
            command: shown_in_order(command),
            finding: format!("It {}.", shown_in_order(&findings_text(findings))),
            reach: reach(boundary),
            script_files: script_files.iter().map(script_file_line).collect(),
            command_top: 0,
            shown_at: None,
            seen_all: false,
        })
    }

    /// Whether a key pressed at `now` answers: not before the question has been drawn, nor
    /// in the moment after.
    pub(crate) fn takes_keys_at(&self, now: Timestamp) -> bool {
        self.shown_at
            .and_then(|shown| shown.checked_add(SETTLE).ok())
            .is_some_and(|from| now >= from)
    }
}

/// What the command can reach if it runs: in the sandbox, the folders it can write, the hosts
/// and whether this machine's own ports are open; outside one, everything. A credential it asks
/// for is named in the finding.
fn reach(boundary: Option<&Boundary>) -> String {
    match boundary {
        Some(boundary) if boundary.sandbox == SandboxSetting::Os => {
            let folders: Vec<String> = boundary.writable.iter().map(|path| shown(path)).collect();
            let folders = if folders.is_empty() {
                "nothing".to_owned()
            } else {
                folders.join(", ")
            };
            let mut places: Vec<String> = boundary
                .allowed_hosts
                .iter()
                .map(|host| shown(host))
                .collect();
            if boundary.loopback {
                places.push("this machine's own ports".to_owned());
            }
            let places = if places.is_empty() {
                "no host".to_owned()
            } else {
                places.join(", ")
            };
            format!("In the sandbox it can write {folders} and reach {places}.")
        }
        Some(_) | None => "No sandbox holds it: it can do what you can on this machine.".to_owned(),
    }
}

/// `text` as `shown` gives it, with the characters that hide text or change its order also
/// escaped, so the command read is the command that runs.
fn shown_in_order(text: &str) -> String {
    shown(text)
        .chars()
        .map(|c| {
            if matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}') {
                format!("\\u{{{:x}}}", u32::from(c))
            } else {
                c.to_string()
            }
        })
        .collect()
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

    fn asked(command: &str, boundary: Option<&Boundary>) -> GateQuestion {
        GateQuestion::new("call_1", &teardown(), command, boundary).unwrap()
    }

    #[test]
    fn a_question_names_the_finding_and_what_the_command_reaches_outside() {
        let question = asked("terraform destroy -auto-approve", None);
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
    fn keys_count_only_once_the_question_has_been_drawn_a_moment() {
        let mut question = asked("terraform destroy", None);
        assert!(!question.takes_keys_at(at("2027-01-10T09:00:30Z")));

        question.shown_at = Some(at("2027-01-10T09:00:00Z"));

        assert!(!question.takes_keys_at(at("2027-01-10T09:00:00.499Z")));
        assert!(question.takes_keys_at(at("2027-01-10T09:00:00.500Z")));
    }

    #[test]
    fn a_host_question_is_not_the_gates() {
        let hosts = Question::Hosts {
            hosts: vec!["example.com".to_owned()],
        };
        assert_eq!(
            GateQuestion::new("call_1", &hosts, "curl example.com", None),
            None
        );
    }

    #[test]
    fn model_written_text_is_escaped_and_credentials_and_scripts_are_named() {
        let question = Question::Command {
            findings: vec![
                Finding::AskRule {
                    words: vec!["make".to_owned(), "deploy\u{1b}[2J\u{202e}".to_owned()],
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
        let question =
            GateQuestion::new("call_1", &question, "make deploy\u{1b}[2J", None).unwrap();
        assert!(!question.command.contains('\u{1b}'));
        assert!(!question.finding.contains('\u{1b}'));
        assert!(
            question.finding.contains("\\u{202e}"),
            "{}",
            question.finding
        );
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

    #[test]
    fn characters_that_hide_or_reorder_text_are_escaped_in_the_command() {
        let question = asked(
            "rm -rf build\u{202e}\u{200b}\u{2066}\u{feff} # x\u{200f}y\u{2069}",
            None,
        );
        assert_eq!(
            question.command,
            "rm -rf build\\u{202e}\\u{200b}\\u{2066}\\u{feff} # x\\u{200f}y\\u{2069}"
        );
        // Neighbours of the escaped ranges are ordinary text and stay as they are.
        assert_eq!(
            asked("a\u{2010}b\u{2070}", None).command,
            "a\u{2010}b\u{2070}"
        );
    }

    fn boundary(sandbox: &str, writable: &[&str], hosts: &[&str], loopback: bool) -> Boundary {
        serde_json::from_value(serde_json::json!({
            "sandbox": sandbox,
            "writable": writable,
            "protected": [],
            "hidden": [],
            "allowed_hosts": hosts,
            "loopback": loopback,
            "rules": [],
            "policy_files": [],
            "environment": {"passed": [], "held_back": [], "granted": []}
        }))
        .unwrap()
    }

    #[test]
    fn in_the_sandbox_the_question_names_the_folders_hosts_and_ports_the_command_can_reach() {
        let reach = |boundary: Boundary| asked("terraform destroy", Some(&boundary)).reach;

        assert_eq!(
            reach(boundary("os", &["/home/dev/shop"], &[], false)),
            "In the sandbox it can write /home/dev/shop and reach no host."
        );
        assert_eq!(
            reach(boundary(
                "os",
                &["/home/dev/shop", "/home/dev/.cache/shop"],
                &["pypi.org", "*.pythonhosted.org"],
                true
            )),
            "In the sandbox it can write /home/dev/shop, /home/dev/.cache/shop and reach \
             pypi.org, *.pythonhosted.org, this machine's own ports."
        );
        assert_eq!(
            reach(boundary("os", &[], &[], true)),
            "In the sandbox it can write nothing and reach this machine's own ports."
        );
        assert_eq!(
            reach(boundary(
                "outside",
                &["/home/dev/shop"],
                &["pypi.org"],
                true
            )),
            "No sandbox holds it: it can do what you can on this machine."
        );
    }
}
