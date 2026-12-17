//! The gate's reading of a shell command before it runs: clear, refused by a rule, or a question
//! with what was found.

use serde::Serialize;

use crate::approval::{Finding, UnreadableReason};
use crate::command_walk::{Call, walk_command};
use crate::destructive_list::{LISTED_PROGRAMS, ListedCall, listed_effect};
use crate::policy::{PolicyRule, SourcedRule};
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
    let watched = watched_programs(rules);
    for call in &walk.calls {
        let Some(name) = call.words.first().and_then(Option::as_deref) else {
            continue;
        };
        if let Some(refused) = matching_rule(&call.words, rules, Rule::Refuse) {
            return Verdict::Refused {
                words: refused.words.clone(),
                from: refused.from.clone(),
            };
        }
        let variable =
            |variable: &str| variable_values(call, &walk.set_variables, environment, variable);
        let mut found = Vec::new();
        if let Some(rule) = matching_rule(&call.words, rules, Rule::Ask) {
            found.push(Finding::AskRule {
                words: rule.words.clone(),
                from: rule.from.clone(),
            });
        }
        if watched.contains(&program_name(name)) && call.words[1..].iter().any(Option::is_none) {
            found.push(Finding::Unreadable {
                reason: UnreadableReason::WordNotLiteral,
            });
        }
        if passes_words_on(&call.words, &watched) {
            found.push(Finding::Unreadable {
                reason: UnreadableReason::WordsByAnotherPath,
            });
        }
        let input = match &call.input {
            CallInput::Text(Some(text)) => Some(text.as_str()),
            CallInput::Text(None) | CallInput::Inherited | CallInput::Pipe | CallInput::File => {
                None
            }
        };
        let listed = ListedCall {
            arguments: &call.words[1..],
            input,
            variable: &variable,
        };
        if let Some(effect) = listed_effect(name, &listed) {
            found.push(Finding::Listed {
                effect,
                words: shown_words(&call.words),
            });
        }
        for finding in found {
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

/// The first rule of the kind whose words the call starts with. The program is compared by its
/// name, so `/usr/bin/npm publish` matches `["npm", "publish"]`.
fn matching_rule(words: &[Word], rules: &[SourcedRule], kind: Rule) -> Option<MatchedRule> {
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
        starts_with(words, rule_words).then(|| MatchedRule {
            words: rule_words.clone(),
            from: sourced.from.display().to_string(),
        })
    })
}

fn starts_with(words: &[Word], rule: &[String]) -> bool {
    if rule.is_empty() || words.len() < rule.len() {
        return false;
    }
    rule.iter()
        .zip(words)
        .enumerate()
        .all(|(index, (expected, word))| {
            word.as_deref().is_some_and(|word| {
                let word = if index == 0 && !expected.contains('/') {
                    program_name(word)
                } else {
                    word
                };
                word == expected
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
/// which the gate then can't read.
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
        "find" => words.windows(2).any(|pair| {
            matches!(
                pair[0].as_deref(),
                Some("-exec" | "-execdir" | "-ok" | "-okdir")
            ) && pair[1].as_ref().is_some_and(|word| names_watched(&word))
        }),
        _ => false,
    }
}

/// The values a variable may hold when the call starts: the call's own setting, or every value
/// the command sets it to and the environment's.
fn variable_values(
    call: &Call,
    set_variables: &[(String, Word)],
    environment: &dyn Fn(&str) -> Option<String>,
    name: &str,
) -> Vec<Word> {
    if let Some((_, value)) = call.assignments.iter().rev().find(|(set, _)| set == name) {
        return vec![value.clone()];
    }
    let mut values: Vec<Word> = set_variables
        .iter()
        .filter(|(set, _)| set == name)
        .map(|(_, value)| value.clone())
        .collect();
    values.extend(environment(name).map(Some));
    values
}

/// A call's words for the record. A word bash builds at run time shows as `…`.
fn shown_words(words: &[Word]) -> Vec<String> {
    words
        .iter()
        .map(|word| word.clone().unwrap_or_else(|| "…".to_owned()))
        .collect()
}
