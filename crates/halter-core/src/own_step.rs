//! A step that Halter would take itself after a yes, as a reviewer is told of it: opening a folder or
//! hosts for the session, a copy out of the project, a push or an install.

use serde::Deserialize;
use serde_json::Value;

use crate::approval::{Finding, Question};
use crate::brew::BrewInput;
use crate::copy_out::CopyInput;
use crate::judgement::{WhatItDoes, at_least};
use crate::push::push_facts::PushFacts;

/// A step of Halter's own that needs an answer. Its names and paths come from the agent or from
/// what a command tried.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum OwnStep {
    /// Let every command of the session reach these hosts, which a command was kept from.
    OpenHosts {
        /// The hosts, each named once.
        hosts: Vec<String>,
    },
    /// Let every command of the session write in this folder, which a command was kept from.
    OpenFolder {
        /// The folder's path.
        folder: String,
    },
    /// Copy one file out of the project.
    CopyOut {
        /// The file in the project.
        from: String,
        /// Where the copy would be.
        to: String,
    },
    /// Push a branch to GitHub.
    Push {
        /// The branch.
        branch: String,
        /// The repository, such as `acme/shop`.
        repository: String,
        /// How many commits GitHub does not have yet.
        commits: u32,
        /// How many commits it would take off the branch there, or none when it only adds to it. 0
        /// when GitHub could not say.
        erases: Option<u32>,
    },
    /// Install one program with Homebrew.
    Install {
        /// The program's name on Homebrew's list.
        formula: String,
    },
}

impl OwnStep {
    /// The step that `question` is about, for a call with `input`, when a reviewer may answer it. None
    /// for a question about a command, and for one that only the user answers.
    #[must_use]
    pub fn behind(question: &Question, input: &Value) -> Option<OwnStep> {
        match question {
            Question::Hosts { hosts } => Some(OwnStep::OpenHosts {
                hosts: hosts.clone(),
            }),
            Question::Folder { folder } => Some(OwnStep::OpenFolder {
                folder: folder.clone(),
            }),
            Question::ToolCall { findings, .. } => match &findings[..] {
                [finding] => OwnStep::of_a_call(finding, input),
                _ => None,
            },
            Question::Command { .. } | Question::Keys { .. } => None,
        }
    }

    /// The step that a call with `input`, stopped for `finding`, asks Halter for.
    fn of_a_call(finding: &Finding, input: &Value) -> Option<OwnStep> {
        match finding {
            Finding::CopiesOut { .. } => {
                let CopyInput { from, to } = CopyInput::read(input).ok()?;
                Some(OwnStep::CopyOut { from, to })
            }
            Finding::Installs { .. } => {
                let BrewInput { formula } = BrewInput::read(input).ok()?;
                Some(OwnStep::Install { formula })
            }
            Finding::Pushes(facts) if !facts.only_the_user_answers() => Some(OwnStep::push(facts)),
            Finding::Pushes(_)
            | Finding::Grant { .. }
            | Finding::AskRule { .. }
            | Finding::Listed { .. }
            | Finding::Unreadable { .. }
            | Finding::RepeatsCutOff { .. }
            | Finding::SharesCutOffGrant { .. }
            | Finding::ToolAsks
            | Finding::ToolAsksAfterOutsideText
            | Finding::GrantAfterOutsideText { .. }
            | Finding::SearchNotChosen
            | Finding::AddressNotGiven
            | Finding::RunsOutside
            | Finding::RepeatsUnanswered { .. } => None,
        }
    }

    fn push(facts: &PushFacts) -> OwnStep {
        OwnStep::Push {
            branch: facts.branch.clone(),
            repository: facts.repository.clone(),
            commits: facts.commits,
            erases: facts.erases.as_ref().map(|erased| erased.commits),
        }
    }

    /// Whether a command asked for it by being kept from something.
    pub(crate) fn comes_from_a_command(&self) -> bool {
        match self {
            OwnStep::OpenHosts { .. } | OwnStep::OpenFolder { .. } => true,
            OwnStep::CopyOut { .. } | OwnStep::Push { .. } | OwnStep::Install { .. } => false,
        }
    }

    /// The step in words, for the reviewer.
    pub(crate) fn in_words(&self) -> String {
        match self {
            OwnStep::OpenHosts { hosts } => format!(
                "open {} to every command for the rest of the session. The sandbox kept this one \
                 from it",
                hosts.join(", ")
            ),
            OwnStep::OpenFolder { folder } => format!(
                "let every command write in the folder {folder} for the rest of the session. The \
                 sandbox kept this one from it"
            ),
            OwnStep::CopyOut { from, to } => {
                format!("copy the project's file {from} to {to}, where no file is yet")
            }
            OwnStep::Push {
                branch,
                repository,
                commits,
                erases,
            } => {
                let new = format!("{commits} new commit{}", plural(*commits));
                let push =
                    format!("push the branch {branch} to {repository} on GitHub, with {new}");
                match erases {
                    None => push,
                    Some(0) => format!(
                        "force-{push}. It takes commits off the branch there, and GitHub could not \
                         say how many"
                    ),
                    Some(erased) => format!(
                        "force-{push}. It takes {erased} commit{} off the branch there",
                        plural(*erased)
                    ),
                }
            }
            OwnStep::Install { formula } => {
                format!("install {formula} from Homebrew's main list on the user's machine")
            }
        }
    }

    /// The least serious thing it can be, whatever a reviewer says of it.
    pub(crate) fn at_least(&self) -> WhatItDoes {
        match self {
            OwnStep::OpenHosts { .. }
            | OwnStep::OpenFolder { .. }
            | OwnStep::CopyOut { .. }
            | OwnStep::Install { .. } => WhatItDoes::OpensAPlace,
            OwnStep::Push { erases: None, .. } => WhatItDoes::CanBePutBack,
            OwnStep::Push {
                erases: Some(_), ..
            } => WhatItDoes::CannotBeUndone,
        }
    }
}

/// The least serious thing that `step`, or a call stopped for `findings`, can be.
pub(crate) fn least_serious(step: Option<&OwnStep>, findings: &[Finding]) -> WhatItDoes {
    step.map_or_else(|| at_least(findings), OwnStep::at_least)
}

fn plural(count: u32) -> &'static str {
    if count == 1 { "" } else { "s" }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::push::push_facts::tests::made_up_push;

    fn push(commits: u32, erases: Option<u32>) -> OwnStep {
        OwnStep::Push {
            branch: "feature-x".to_owned(),
            repository: "example/shop".to_owned(),
            commits,
            erases,
        }
    }

    #[test]
    fn a_push_says_what_it_adds_and_what_it_takes_off() {
        let words = [
            (
                push(1, None),
                "push the branch feature-x to example/shop on GitHub, with 1 new commit",
            ),
            (
                push(3, Some(1)),
                "force-push the branch feature-x to example/shop on GitHub, with 3 new commits. It \
                 takes 1 commit off the branch there",
            ),
            (
                push(3, Some(2)),
                "force-push the branch feature-x to example/shop on GitHub, with 3 new commits. It \
                 takes 2 commits off the branch there",
            ),
            (
                push(3, Some(0)),
                "force-push the branch feature-x to example/shop on GitHub, with 3 new commits. It \
                 takes commits off the branch there, and GitHub could not say how many",
            ),
        ];
        for (step, text) in words {
            assert_eq!(step.in_words(), text);
        }
    }

    #[test]
    fn a_question_that_only_the_user_answers_has_no_step_for_a_reviewer() {
        let about = |findings| Question::ToolCall {
            name: "example".to_owned(),
            server: None,
            findings,
        };
        let copy = Finding::CopiesOut { opens: None };
        let input = json!({"from": "a.txt", "to": "~/a.txt"});
        let step = OwnStep::CopyOut {
            from: "a.txt".to_owned(),
            to: "~/a.txt".to_owned(),
        };
        assert_eq!(
            OwnStep::behind(&about(vec![copy.clone()]), &input),
            Some(step)
        );
        let to_main = PushFacts {
            is_main_branch: true,
            ..made_up_push()
        };
        for findings in [
            vec![Finding::Pushes(Box::new(to_main))],
            vec![Finding::ToolAsks],
            vec![copy, Finding::ToolAsks],
        ] {
            let question = about(findings);
            assert_eq!(OwnStep::behind(&question, &input), None, "{question:?}");
        }
        let key = Question::Keys {
            names: vec!["EX_KEY".to_owned()],
        };
        assert_eq!(OwnStep::behind(&key, &input), None);
    }

    #[test]
    fn a_push_is_a_change_and_a_forced_one_can_not_be_undone() {
        assert_eq!(push(1, None).at_least(), WhatItDoes::CanBePutBack);
        assert_eq!(push(1, Some(0)).at_least(), WhatItDoes::CannotBeUndone);
        let install = OwnStep::Install {
            formula: "ripgrep".to_owned(),
        };
        assert_eq!(install.at_least(), WhatItDoes::OpensAPlace);
        assert_eq!(least_serious(None, &[]), WhatItDoes::OnlyReads);
        assert_eq!(least_serious(Some(&install), &[]), WhatItDoes::OpensAPlace);
    }
}
