//! Keeps a command from leaving a Git repository in the project that starts a program of the
//! command's when the user runs Git there.
//!
//! The sandbox can close the settings and hooks of the workspace's own repository, since it knows
//! where they are. A command can make another one anywhere, so those are looked at before and after
//! each command, and what the command added that could start a program is taken away again.

pub(crate) mod folders;
pub mod known_folders;
pub(crate) mod leads;
pub mod search_memory;
pub mod serve_watch;
pub(crate) mod settings;
pub mod state;
pub(crate) mod whole_settings;

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::grant::Mask;

/// The halter binary's hidden mode that looks at the repositories, in the session's sandbox.
pub const GIT_WATCH_MODE: &str = "git-watch-entry";

/// The places a look at the repositories goes by.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedPlaces {
    /// Folders to search beside the workspace: the policy's own writable ones. The other writable
    /// ones are searched when something leads there.
    pub also_searched: Vec<PathBuf>,
    /// Every folder a command may write.
    pub writable: Vec<PathBuf>,
    /// The paths in them that no command can write.
    pub closed: Vec<PathBuf>,
}

impl WatchedPlaces {
    /// Whether a command can write at `path`, which goes through no link. The deepest of the folders
    /// around it decides, as Halter's home is closed and the session's folders in it are not.
    pub(crate) fn can_be_written(&self, path: &Path) -> bool {
        let depth_in = |folders: &[PathBuf]| {
            let around = folders.iter().filter(|folder| path.starts_with(folder));
            around.map(|folder| folder.iter().count()).max()
        };
        depth_in(&self.writable) > depth_in(&self.closed)
    }
}

/// Something in a repository that could start a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitFinding {
    /// The repository's folder, as a path inside the workspace when it lies there.
    pub folder: String,
    /// The settings and hooks, such as `core.fsmonitor` and `hooks/pre-commit`.
    pub names: Vec<String>,
}

/// What a command had added to the settings and hooks of repositories.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GitFindings {
    /// What was taken away again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undone: Vec<GitFinding>,
    /// What could not be taken away, so it is still there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<GitFinding>,
    /// Why the repositories could not be looked at after the command, when they couldn't.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub not_looked: Option<String>,
}

/// The most repositories, and the most names of one, that a text lists.
const MOST_LISTED: usize = 5;

/// The most names of one repository that are kept for the record.
const MOST_KEPT: usize = 50;

impl GitFindings {
    /// Whether there is nothing to tell.
    pub fn is_empty(&self) -> bool {
        self.undone.is_empty() && self.left.is_empty() && self.not_looked.is_none()
    }

    /// The same with names that can be shown: the values that `mask` knows are replaced first, since a
    /// command can put a credential in a name, and then each name is made plain.
    #[must_use]
    pub(crate) fn shown(mut self, mask: &Mask) -> GitFindings {
        for finding in self.undone.iter_mut().chain(&mut self.left) {
            finding.folder = plain_name(&mask.text(&finding.folder));
            let more = finding.names.len().saturating_sub(MOST_KEPT);
            if more > 0 {
                finding.names.truncate(MOST_KEPT);
                finding.names.push(format!("{more} more"));
            }
            for name in &mut finding.names {
                *name = plain_name(&mask.text(name));
            }
        }
        self.not_looked = self.not_looked.map(|why| mask.text(&why));
        self
    }

    /// What the model reads after the command's output.
    pub(crate) fn for_the_model(&self) -> String {
        format!("[{}]", self.for_the_user())
    }

    /// What happened and what to do about it, for a person.
    pub fn for_the_user(&self) -> String {
        let mut sentences = Vec::new();
        if !self.undone.is_empty() {
            sentences.push(format!(
                "Halter removed new Git settings or hooks: {}. Git could start a program from them \
                 outside the sandbox. To keep one, set it up again outside Halter while no \
                 command or job runs. A new file is still beside its place, with .halter-removed in its name.",
                listed(&self.undone)
            ));
        }
        if !self.left.is_empty() {
            sentences.push(format!(
                "Halter could not remove new Git settings or hooks: {}. Look at them before Git \
                 runs there outside Halter, since it could start a program from them.",
                listed(&self.left)
            ));
        }
        if let Some(problem) = &self.not_looked {
            sentences.push(format!(
                "Halter could not look afterwards at the Git repositories that commands can change \
                 ({problem}). Look at their settings and hooks before Git runs there outside \
                 Halter."
            ));
        }
        sentences.join(" ")
    }
}

fn listed(findings: &[GitFinding]) -> String {
    let mut parts: Vec<String> = findings
        .iter()
        .take(MOST_LISTED)
        .map(|finding| format!("{} in {}", first_names(&finding.names), finding.folder))
        .collect();
    if findings.len() > MOST_LISTED {
        parts.push(format!(
            "{} more repositories",
            findings.len() - MOST_LISTED
        ));
    }
    parts.join("; ")
}

fn first_names(names: &[String]) -> String {
    let first = names[..names.len().min(MOST_LISTED)].join(", ");
    if names.len() > MOST_LISTED {
        format!("{first} and {} more", names.len() - MOST_LISTED)
    } else {
        first
    }
}

/// `name`, which a command chose, cut to a length, on one line and without what a terminal acts on.
fn plain_name(name: &str) -> String {
    const LONGEST: usize = 100;
    let mut plain: String = name
        .chars()
        .take(LONGEST)
        .map(|character| match character {
            ' '..='~' => character,
            other if other.is_alphanumeric() => other,
            _ => '?',
        })
        .collect();
    if name.chars().count() > LONGEST {
        plain.push_str("...");
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(folder: &str, names: &[&str]) -> GitFinding {
        GitFinding {
            folder: folder.to_owned(),
            names: names.iter().map(|&name| name.to_owned()).collect(),
        }
    }

    #[test]
    fn the_text_says_what_was_removed_why_and_how_to_get_it_back() {
        let findings = GitFindings {
            undone: vec![
                finding("vendor/lib", &["core.fsmonitor", "hooks/pre-commit"]),
                finding("other", &["alias.x"]),
            ],
            ..GitFindings::default()
        };
        assert_eq!(
            findings.for_the_user(),
            "Halter removed new Git settings or hooks: core.fsmonitor, hooks/pre-commit in \
             vendor/lib; alias.x in other. Git could start a program from them outside the sandbox. To keep one, set it up again outside Halter while no command or job runs. A new file is still beside its place, with .halter-removed in its name."
        );
    }

    #[test]
    fn the_text_says_what_is_still_there() {
        let findings = GitFindings {
            left: vec![finding("lib", &["core.pager"])],
            not_looked: Some("it ended".to_owned()),
            ..GitFindings::default()
        };
        let text = findings.for_the_user();
        assert_eq!(findings.for_the_model(), format!("[{text}]"));
        assert!(text.starts_with("Halter could not remove"), "{text}");
        assert!(text.contains("core.pager in lib"), "{text}");
        assert!(text.contains("can change (it ended)"), "{text}");
    }

    #[test]
    fn a_long_list_is_cut_and_counted() {
        let names = ["a", "b", "c", "d", "e", "f", "g"];
        let findings = vec![finding("lib", &names); 6];
        let text = listed(&findings);
        assert!(
            text.starts_with("a, b, c, d, e and 2 more in lib; "),
            "{text}"
        );
        assert!(text.ends_with("; 1 more repositories"), "{text}");
        let whole = listed(&vec![finding("lib", &names[..5]); 5]);
        assert!(!whole.contains("more"), "{whole}");
    }

    #[test]
    fn a_record_keeps_so_many_names_of_a_repository_and_counts_the_rest() {
        let shown = |names: usize| {
            let findings = GitFindings {
                left: vec![finding("lib", &vec!["a"; names])],
                ..GitFindings::default()
            };
            assert!(!findings.is_empty());
            findings.shown(&Mask::default()).left.remove(0).names
        };
        assert_eq!(shown(MOST_KEPT), vec!["a"; MOST_KEPT]);
        let more = shown(MOST_KEPT + 2);
        assert_eq!(more.len(), MOST_KEPT + 1);
        assert_eq!(more.last().map(String::as_str), Some("2 more"));
    }

    #[test]
    fn a_name_stays_short_and_on_its_line() {
        assert_eq!(plain_name("lib]\n[x \u{1b}[1m"), "lib]?[x ?[1m");
        assert_eq!(plain_name("größe/ok-1.x"), "größe/ok-1.x");
        assert_eq!(
            plain_name(&"a".repeat(101)),
            format!("{}...", "a".repeat(100))
        );
        assert_eq!(plain_name(&"a".repeat(100)), "a".repeat(100));
    }
}
