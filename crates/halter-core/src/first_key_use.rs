//! Which of the user's credentials they let this session's commands have, and for which servers, as its
//! record tells.

use std::collections::{BTreeMap, BTreeSet};

use crate::active_path::active_path;
use crate::approval::{Decision, Finding, Question};
use crate::earlier_no::{answered_by_a_person, since_the_user_wrote};
use crate::event::Line;

/// The result of a call that needs a credential the user just said no to. `{names}` is filled in.
pub(crate) const REFUSED_KEY: &str = "Halter did not run this command. The user said no to giving \
{names} to the commands of this session, and has written nothing since. Go on without it, or ask the \
user how to go on.";

/// One credential that a command uses, and the servers that may receive it meanwhile. With no servers
/// the command gets the credential itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyUse {
    pub(crate) name: String,
    pub(crate) servers: Vec<String>,
}

impl KeyUse {
    /// The finding that stops a command for it.
    pub(crate) fn finding(&self) -> Finding {
        Finding::Grant {
            name: self.name.clone(),
            servers: self.servers.clone(),
        }
    }
}

/// What a yes, or several, let commands do with one credential.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Allowed {
    itself: bool,
    servers: BTreeSet<String>,
}

/// What the answers so far let commands do with each credential, by its name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AllowedKeys(BTreeMap<String, Allowed>);

impl AllowedKeys {
    pub(crate) fn add(&mut self, used: KeyUse) {
        let allowed = self.0.entry(used.name).or_default();
        allowed.itself |= used.servers.is_empty();
        allowed.servers.extend(used.servers);
    }

    /// Whether a yes named this credential with each of these servers, or gave it out itself if that
    /// is what the command gets now.
    pub(crate) fn cover(&self, used: &KeyUse) -> bool {
        self.0.get(&used.name).is_some_and(|allowed| {
            if used.servers.is_empty() {
                allowed.itself
            } else {
                let mut servers = used.servers.iter();
                servers.all(|server| allowed.servers.contains(server))
            }
        })
    }
}

/// What the user lets this session's commands do with each credential, as `lines` tell. A yes on a
/// branch that they rewound away from does not count.
pub(crate) fn allowed_keys(lines: &[Line]) -> AllowedKeys {
    let mut allowed = AllowedKeys::default();
    for answered in answered_by_a_person(active_path(lines)) {
        if answered.decision == Decision::Allowed {
            for used in used_by(answered.question) {
                allowed.add(used);
            }
        }
    }
    allowed
}

/// The credentials among `findings` whose first use in the session of `lines` this would be: no person
/// has said yes to one of them for all the servers that may receive it now, nor to a command that was
/// given it that way.
pub(crate) fn first_used(lines: &[Line], findings: &[Finding]) -> Vec<KeyUse> {
    let allowed = allowed_keys(lines);
    let mut first = Vec::new();
    for used in used_in(findings) {
        if !allowed.cover(&used) && !first.contains(&used) {
            first.push(used);
        }
    }
    first
}

/// Whether a yes to a question that showed the findings `shown` covers each credential that
/// `findings` name, with the servers that may receive it now.
pub(crate) fn shown_keys_cover(shown: &[Finding], findings: &[Finding]) -> bool {
    let mut allowed = AllowedKeys::default();
    for used in shown.iter().filter_map(named_in) {
        allowed.add(used);
    }
    findings
        .iter()
        .filter_map(named_in)
        .all(|used| allowed.cover(&used))
}

/// Those of `keys` that the user said no to since they last wrote, by name. Another server makes no
/// new question of it.
pub(crate) fn just_refused(lines: &[Line], keys: &[KeyUse]) -> Vec<String> {
    let mut refused = BTreeSet::new();
    for answered in since_the_user_wrote(lines) {
        if let (Decision::Refused, Question::Keys { names, .. }) =
            (answered.decision, answered.question)
        {
            refused.extend(names);
        }
    }
    keys.iter()
        .filter(|used| refused.contains(&used.name))
        .map(|used| used.name.clone())
        .collect()
}

/// The question whether commands may use `keys`.
pub(crate) fn question_about(keys: &[KeyUse]) -> Question {
    let servers = keys
        .iter()
        .filter(|used| !used.servers.is_empty())
        .map(|used| (used.name.clone(), used.servers.clone()))
        .collect();
    Question::Keys {
        names: keys.iter().map(|used| used.name.clone()).collect(),
        servers,
    }
}

/// The uses that a question about the credentials `names`, with their `servers`, stands for.
pub(crate) fn uses_of(names: &[String], servers: &BTreeMap<String, Vec<String>>) -> Vec<KeyUse> {
    names
        .iter()
        .map(|name| KeyUse {
            name: name.clone(),
            servers: servers.get(name).cloned().unwrap_or_default(),
        })
        .collect()
}

/// The credentials that a yes to `question` gives to a command.
pub(crate) fn used_by(question: &Question) -> Vec<KeyUse> {
    match question {
        Question::Keys { names, servers } => uses_of(names, servers),
        Question::Command { findings, .. } => used_in(findings),
        Question::Hosts { .. } | Question::Folder { .. } | Question::ToolCall { .. } => Vec::new(),
    }
}

/// The credential that `finding` names with its servers, also one whose use the user's policy allows
/// until the session has read text from outside.
fn named_in(finding: &Finding) -> Option<KeyUse> {
    let (Finding::Grant { name, servers } | Finding::GrantAfterOutsideText { name, servers }) =
        finding
    else {
        return None;
    };
    Some(KeyUse {
        name: name.clone(),
        servers: servers.clone(),
    })
}

/// The credentials whose use `findings` ask about for its own sake.
fn used_in(findings: &[Finding]) -> Vec<KeyUse> {
    findings
        .iter()
        .filter(|finding| matches!(finding, Finding::Grant { .. }))
        .filter_map(named_in)
        .collect()
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;
    use crate::approval::DecidedBy;
    use crate::event::Entry;

    fn grant(name: &str) -> Finding {
        Finding::Grant {
            name: name.to_owned(),
            servers: Vec::new(),
        }
    }

    fn about_the_key() -> Question {
        Question::Keys {
            names: vec!["KEY".to_owned()],
            servers: BTreeMap::new(),
        }
    }

    fn used(name: &str, servers: &[&str]) -> KeyUse {
        KeyUse {
            name: name.to_owned(),
            servers: servers.iter().map(|server| (*server).to_owned()).collect(),
        }
    }

    fn names(keys: &[KeyUse]) -> Vec<&str> {
        keys.iter().map(|used| used.name.as_str()).collect()
    }

    fn yes_to(question: Question) -> [Entry; 2] {
        answered(question, Decision::Allowed, DecidedBy::Person)
    }

    fn about_a_command_with_it() -> Question {
        Question::Command {
            findings: vec![Finding::ToolAsks, grant("KEY")],
            script_files: Vec::new(),
            changed_beside: Vec::new(),
            more_changed_beside: 0,
            runs_unshown_code: false,
        }
    }

    fn answered(question: Question, decision: Decision, decided_by: DecidedBy) -> [Entry; 2] {
        [
            Entry::ApprovalRequested {
                call_id: "c".to_owned(),
                input_sha256: "0".repeat(64),
                question,
            },
            Entry::ApprovalDecided {
                call_id: "c".to_owned(),
                decision,
                decided_by,
                waited_ms: 0,
                editor: None,
            },
        ]
    }

    fn recorded(entries: impl IntoIterator<Item = Entry>) -> Vec<Line> {
        (0..)
            .zip(entries)
            .map(|(seq, entry): (u64, Entry)| Line {
                seq,
                parent: seq.checked_sub(1),
                ts: Timestamp::UNIX_EPOCH,
                entry,
            })
            .collect()
    }

    #[test]
    fn a_persons_yes_to_the_key_or_to_a_command_with_it_is_the_first_use() {
        let findings = [
            grant("KEY"),
            Finding::ToolAsks,
            grant("OTHER"),
            grant("KEY"),
        ];
        let (yes, no) = (Decision::Allowed, Decision::Refused);
        for (question, decision, by, first) in [
            (about_the_key(), yes, DecidedBy::Person, &["OTHER"][..]),
            (
                about_a_command_with_it(),
                yes,
                DecidedBy::Editor,
                &["OTHER"],
            ),
            (about_the_key(), no, DecidedBy::Person, &["KEY", "OTHER"]),
            (
                about_a_command_with_it(),
                yes,
                DecidedBy::Reviewer,
                &["KEY", "OTHER"],
            ),
        ] {
            let lines = recorded(answered(question, decision, by));
            assert_eq!(names(&first_used(&lines, &findings)), first, "{lines:?}");
        }
    }

    #[test]
    fn a_yes_to_a_key_holds_only_for_the_servers_it_named() {
        let yes_to_two = question_about(&[used("KEY", &["a.example", "b.example"])]);
        let with_the_command = Question::Command {
            findings: vec![used("KEY", &["c.example"]).finding()],
            script_files: Vec::new(),
            changed_beside: Vec::new(),
            more_changed_beside: 0,
            runs_unshown_code: false,
        };
        let lines = recorded(
            yes_to(yes_to_two)
                .into_iter()
                .chain(yes_to(with_the_command)),
        );
        for (servers, is_first) in [
            (&["a.example"][..], false),
            (&["b.example", "a.example"], false),
            (&["a.example", "c.example"], false),
            (&["d.example"], true),
            (&["a.example", "d.example"], true),
            (&["a.example:8443"], true),
            // The command would get the key itself.
            (&[], true),
        ] {
            let now = used("KEY", servers);
            let first = first_used(&lines, &[now.finding()]);
            assert_eq!(first, if is_first { vec![now] } else { Vec::new() });
        }
    }

    #[test]
    fn a_yes_to_giving_out_a_key_itself_names_no_server() {
        let lines = recorded(yes_to(about_the_key()));
        assert_eq!(first_used(&lines, &[grant("KEY")]), []);
        let now = used("KEY", &["a.example"]);
        assert_eq!(first_used(&lines, &[now.finding()]), [now]);
    }

    #[test]
    fn what_a_question_showed_covers_the_same_keys_and_servers_only() {
        let shown = [
            Finding::ToolAsks,
            used("KEY", &["a.example"]).finding(),
            grant("OTHER"),
        ];
        for (now, covered) in [
            (&[][..], true),
            (&[used("KEY", &["a.example"]), used("OTHER", &[])], true),
            (&[used("KEY", &["b.example"])], false),
            (&[used("KEY", &["a.example"]), used("THIRD", &[])], false),
        ] {
            let findings: Vec<_> = now.iter().map(KeyUse::finding).collect();
            assert_eq!(shown_keys_cover(&shown, &findings), covered, "{now:?}");
        }
    }

    #[test]
    fn a_yes_that_a_rewind_left_does_not_count() {
        let mut lines = recorded(answered(
            about_the_key(),
            Decision::Allowed,
            DecidedBy::Person,
        ));
        let again = Entry::UserMessage {
            prompt: 1,
            text: "again".to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        };
        lines.push(Line {
            seq: 2,
            parent: Some(0),
            ts: Timestamp::UNIX_EPOCH,
            entry: again,
        });
        assert_eq!(first_used(&lines, &[grant("KEY")]), [used("KEY", &[])]);
    }

    #[test]
    fn only_a_no_to_the_key_since_the_user_wrote_holds() {
        let keys = [used("KEY", &["a.example"]), used("OTHER", &[])];
        let no = |question| recorded(answered(question, Decision::Refused, DecidedBy::Person));
        assert_eq!(just_refused(&no(about_the_key()), &keys), ["KEY"]);
        assert_eq!(just_refused(&no(about_a_command_with_it()), &keys), [""; 0]);
        let written = Entry::UserMessage {
            prompt: 1,
            text: "use it".to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        };
        let asked = answered(about_the_key(), Decision::Refused, DecidedBy::Person);
        let then_wrote = recorded(asked.into_iter().chain([written]));
        assert_eq!(just_refused(&then_wrote, &keys), [""; 0]);
    }
}
