//! The gate's reading of a shell command before it runs: clear, refused by a rule, or a question
//! with what was found.

use serde::Serialize;

use crate::approval::{Finding, UnreadableReason};
use crate::command_walk::{Call, walk_command};
use crate::database_wipe::CallText;
use crate::destructive_list::{LISTED_PROGRAMS, ListMatch, ListedCall, match_list, verb_rules_out};
use crate::granted_words::{as_written, keeps_its_variables, with_granted_words};
use crate::policy::{PolicyRule, SourcedRule};
use crate::rule_match::matches_rule;
use crate::shell_invocation::CallInput;
use crate::wrapper_command::{Word, program_name};

/// What the gate makes of a command. A reading never fails: a command it can't read gets the
/// unreadable finding, and the setting decides what that finding does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum Verdict {
    /// Nothing in the command needs a decision.
    Clear,
    /// A refuse rule matches. The call is refused with no question.
    Refused {
        /// The rule's words.
        words: Vec<String>,
        /// The policy file that holds the rule.
        from: String,
    },
    /// The command needs a decision, or the setting decides what an unreadable command does.
    Findings {
        /// What was found, each once, in the order the command holds them.
        findings: Vec<Finding>,
    },
}

/// The variables whose values the gate asks for: the ones that point a database client at a server,
/// which `read_command` asks its `environment` for, and the one that names the user's home folder.
pub fn variables_read() -> impl Iterator<Item = &'static str> {
    let servers = crate::database_wipe::SERVER_VARIABLES.iter().copied();
    servers.chain([HOME_VARIABLE])
}

/// The variable that names the user's home folder.
pub(crate) const HOME_VARIABLE: &str = "HOME";

/// The programs a command starts, as the gate reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramReading {
    /// Each program's words, the program first. A word bash builds at run time is `None`.
    pub programs: Vec<Vec<Option<String>>>,
    /// Why parts of the command could not be read.
    pub unreadable: Vec<UnreadableReason>,
}

/// Reads the programs a command starts, behind wrappers and inside substitutions and scripts
/// written for a shell. The verdict comes from this reading; it is public so that tests can
/// set it beside what bash really starts.
pub fn read_programs(command: &str) -> ProgramReading {
    let walk = walk_command(command);
    ProgramReading {
        programs: walk.calls.into_iter().map(|call| call.words).collect(),
        unreadable: walk.unreadable,
    }
}

/// Reads a command as [`read_command`] does, when it was given the credentials named in `granted`.
/// Their variables count as known words where nothing in the command can have changed them.
pub(crate) fn read_command_with(
    command: &str,
    granted: &[String],
    rules: &[SourcedRule],
    environment: &dyn Fn(&str) -> Option<String>,
) -> Verdict {
    let Some(known) = with_granted_words(command, granted) else {
        return read_command(command, rules, environment);
    };
    if !keeps_its_variables(&walk_command(&known)) {
        return read_command(command, rules, environment);
    }
    match read_command(&known, rules, environment) {
        Verdict::Findings { findings } => Verdict::Findings {
            findings: findings
                .into_iter()
                .map(|finding| match finding {
                    Finding::Listed { effect, words } => Finding::Listed {
                        effect,
                        words: as_written(&words, granted),
                    },
                    other => other,
                })
                .collect(),
        },
        other => other,
    }
}

/// Reads a command under the policy's ask and refuse rules. `environment` gives the value a
/// variable has where the command runs; the gate uses it to tell whether a database client
/// that names no host reaches this machine.
pub fn read_command(
    command: &str,
    rules: &[SourcedRule],
    environment: &dyn Fn(&str) -> Option<String>,
) -> Verdict {
    let walk = walk_command(command);
    let mut findings: Vec<Finding> = walk
        .unreadable
        .iter()
        .map(|&reason| Finding::Unreadable { reason })
        .collect();
    let refused = walk
        .calls
        .iter()
        .find_map(|call| matching_rule(call, rules, Rule::Refuse));
    if let Some(refused) = refused {
        return Verdict::Refused {
            words: refused.words,
            from: refused.from,
        };
    }
    let watched = watched_programs(rules);
    for call in &walk.calls {
        let variable =
            |variable: &str| variable_values(call, &walk.set_variables, environment, variable);
        for finding in call_findings(call, rules, &watched, &variable) {
            if !findings.contains(&finding) {
                findings.push(finding);
            }
        }
    }
    if findings.is_empty() {
        Verdict::Clear
    } else {
        Verdict::Findings { findings }
    }
}

/// What one call raises: an ask rule it matches, a word the gate can't read that could still
/// decide a match, words handed on to a watched program, and a row of the list.
fn call_findings(
    call: &Call,
    rules: &[SourcedRule],
    watched: &[&str],
    variable: &dyn Fn(&str) -> Vec<Word>,
) -> Vec<Finding> {
    let mut found = Vec::new();
    if let Some(rule) = matching_rule(call, rules, Rule::Ask) {
        found.push(Finding::AskRule {
            words: rule.words,
            from: rule.from,
        });
    }
    let Some(name) = call.words.first().and_then(Option::as_deref) else {
        return found;
    };
    if watched.contains(&program_name(name))
        && call.words[1..].iter().any(Option::is_none)
        && unread_word_matters(name, &call.words[1..], rules)
    {
        found.push(Finding::Unreadable {
            reason: UnreadableReason::WordNotLiteral,
        });
    }
    if passes_words_on(&call.words, watched) {
        found.push(Finding::Unreadable {
            reason: UnreadableReason::WordsByAnotherPath,
        });
    }
    let text = match &call.input {
        CallInput::Text(Some(text)) => CallText::Written(text),
        CallInput::Inherited => CallText::None,
        CallInput::Text(None) | CallInput::Pipe | CallInput::File => CallText::Unseen,
    };
    let listed = ListedCall {
        arguments: &call.words[1..],
        text,
        variable,
    };
    match match_list(name, &listed) {
        ListMatch::Listed(effect) => found.push(Finding::Listed {
            effect,
            words: shown_words(&call.words),
        }),
        ListMatch::StatementUnseen => found.push(Finding::Unreadable {
            reason: UnreadableReason::RunsBuiltText,
        }),
        ListMatch::NotListed => {}
    }
    found
}

/// Whether a word the gate can't read in a call to `program`, a watched program, could still
/// make the call a listed command or match a rule. Only a listed program's reading verb rules
/// that out. A program a rule names anywhere, also behind a wrapper as in `sudo kubectl get`,
/// stays unreadable whatever its verb, since the gate knows nothing of what the rule is after.
fn unread_word_matters(program: &str, arguments: &[Word], rules: &[SourcedRule]) -> bool {
    let named_by_rule = rules.iter().any(|sourced| match &sourced.rule {
        PolicyRule::Ask(rule) | PolicyRule::Refuse(rule) => rule
            .iter()
            .any(|word| program_name(word) == program_name(program)),
        PolicyRule::Frozen(_) | PolicyRule::RefusedHost(_) => false,
    });
    named_by_rule || !verb_rules_out(program, arguments)
}

/// Which kind of rule to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    Ask,
    Refuse,
}

/// A rule that matched, as the record names it.
struct MatchedRule {
    words: Vec<String>,
    from: String,
}

/// The first rule of the kind that names the call, as written or behind any of its wrappers.
fn matching_rule(call: &Call, rules: &[SourcedRule], kind: Rule) -> Option<MatchedRule> {
    let stages: Vec<&Vec<Word>> = call.wrapped.iter().chain([&call.words]).collect();
    stages.iter().enumerate().find_map(|(at, words)| {
        let started = stages.get(at + 1).filter(|next| words.ends_with(next));
        rule_for(words, started.map_or(0, |next| next.len()), rules, kind)
    })
}

/// The first rule of the kind that names the call of `words`, the last `handed_on` of which are
/// another command's.
fn rule_for(
    words: &[Word],
    handed_on: usize,
    rules: &[SourcedRule],
    kind: Rule,
) -> Option<MatchedRule> {
    rules.iter().find_map(|sourced| {
        let rule_words = match (&sourced.rule, kind) {
            (PolicyRule::Ask(words), Rule::Ask) | (PolicyRule::Refuse(words), Rule::Refuse) => {
                words
            }
            (
                PolicyRule::Ask(_)
                | PolicyRule::Refuse(_)
                | PolicyRule::Frozen(_)
                | PolicyRule::RefusedHost(_),
                _,
            ) => return None,
        };
        matches_rule(words, handed_on, rule_words).then(|| MatchedRule {
            words: rule_words.clone(),
            from: sourced.from.display().to_string(),
        })
    })
}

/// The programs the list names, and the first word of each ask and refuse rule.
fn watched_programs(rules: &[SourcedRule]) -> Vec<&str> {
    let mut watched: Vec<&str> = LISTED_PROGRAMS.to_vec();
    for sourced in rules {
        match &sourced.rule {
            PolicyRule::Ask(words) | PolicyRule::Refuse(words) => {
                if let Some(first) = words.first() {
                    watched.push(program_name(first));
                }
            }
            PolicyRule::Frozen(_) | PolicyRule::RefusedHost(_) => {}
        }
    }
    watched
}

/// Whether `xargs`, `find -exec`, `watch` or `parallel` hands its words to a watched program,
/// which the gate then can't read. Any word that starts with a watched program counts, so a
/// shell or a wrapper in between does not hide it.
fn passes_words_on(words: &[Word], watched: &[&str]) -> bool {
    let Some(name) = words.first().and_then(Option::as_deref) else {
        return false;
    };
    let names_watched = |word: &&String| {
        let first = word.split_whitespace().next().unwrap_or_default();
        watched.contains(&program_name(first))
    };
    match program_name(name) {
        "xargs" | "watch" | "parallel" => {
            words[1..].iter().flatten().any(|word| names_watched(&word))
        }
        "find" => {
            // The words from `-exec` to its closing `;` or `+` are one command.
            let mut running = false;
            words[1..].iter().flatten().any(|word| match word.as_str() {
                "-exec" | "-execdir" | "-ok" | "-okdir" => {
                    running = true;
                    false
                }
                ";" | "+" => {
                    running = false;
                    false
                }
                _ => running && names_watched(&word),
            })
        }
        _ => false,
    }
}

/// The values a variable may hold when the call starts: the call's own setting, or every value
/// that the command or what starts the call sets it to, and the environment's.
fn variable_values(
    call: &Call,
    set_variables: &[(String, Word)],
    environment: &dyn Fn(&str) -> Option<String>,
    name: &str,
) -> Vec<Word> {
    if let Some((_, value)) = call.assignments.iter().rev().find(|(set, _)| set == name) {
        return vec![value.clone()];
    }
    let passed_on = call.passed_on.iter().flat_map(|set| set.iter());
    let mut values: Vec<Word> = set_variables
        .iter()
        .chain(passed_on)
        .filter(|(set, _)| set == name)
        .map(|(_, value)| value.clone())
        .collect();
    values.extend(environment(name).map(Some));
    values
}

/// A call's words for the record. A word bash builds at run time shows as `…`.
pub(crate) fn shown_words(words: &[Word]) -> Vec<String> {
    words
        .iter()
        .map(|word| word.clone().unwrap_or_else(|| "…".to_owned()))
        .collect()
}
