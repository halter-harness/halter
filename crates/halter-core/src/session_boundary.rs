//! Works out the boundary a session's commands run under, for line 0 and for a resume.

use std::ffi::OsString;
use std::path::Path;

use crate::boundary::{Boundary, BoundaryRule, EnvironmentNames, PolicyFile, Rule};
use crate::policy::{Policy, PolicyRule, SourcedRule};
use crate::sandbox_setting::SandboxSetting;
use crate::tool::output_file::OUTPUTS_VARIABLE;
use crate::tool::shell::{BASH_STARTUP_VARIABLE, GIT_PROMPT_VARIABLE};

/// The boundary for `sandbox` and `policy`, when Halter's own environment holds the variables
/// named in `environment` and the session takes those in `hidden_env` out of every command's.
///
/// In the `outside` setting Halter adds no limit of its own, so no folder is listed as writable,
/// protected or hidden, and a command starts with Halter's environment less the held-back names.
pub(crate) fn session_boundary(
    sandbox: SandboxSetting,
    policy: &Policy,
    hidden_env: &[String],
    environment: impl IntoIterator<Item = OsString>,
) -> Boundary {
    Boundary {
        sandbox,
        sandbox_tool: None,
        writable: Vec::new(),
        protected: Vec::new(),
        hidden: Vec::new(),
        allowed_hosts: policy.allowed_hosts.clone(),
        loopback: policy.loopback,
        rules: policy.rules.iter().map(boundary_rule).collect(),
        policy_files: policy
            .sources
            .iter()
            .map(|source| PolicyFile {
                path: path_text(&source.path),
                sha256: source.sha256.clone(),
            })
            .collect(),
        environment: environment_names(hidden_env, environment),
    }
}

/// The names commands start with and the names held back, each sorted with no repeats.
fn environment_names(
    hidden_env: &[String],
    environment: impl IntoIterator<Item = OsString>,
) -> EnvironmentNames {
    let mut passed = vec![GIT_PROMPT_VARIABLE.to_owned(), OUTPUTS_VARIABLE.to_owned()];
    let mut held_back = Vec::new();
    for name in environment {
        let name = name.to_string_lossy().into_owned();
        if name == BASH_STARTUP_VARIABLE || hidden_env.contains(&name) {
            held_back.push(name);
        } else {
            passed.push(name);
        }
    }
    passed.sort();
    passed.dedup();
    held_back.sort();
    held_back.dedup();
    EnvironmentNames {
        passed,
        held_back,
        granted: Vec::new(),
    }
}

fn boundary_rule(sourced: &SourcedRule) -> BoundaryRule {
    let rule = match &sourced.rule {
        PolicyRule::Frozen(path) => Rule::Frozen {
            path: path_text(path),
        },
        PolicyRule::RefusedHost(host) => Rule::RefusedHost { host: host.clone() },
        PolicyRule::Refuse(words) => Rule::Refuse {
            words: words.clone(),
        },
        PolicyRule::Ask(words) => Rule::Ask {
            words: words.clone(),
        },
    };
    BoundaryRule {
        rule,
        from: path_text(&sourced.from),
    }
}

/// A path as the record writes it. A policy file's path that is not UTF-8 is written with
/// replacement characters, since the record only describes the file and never opens it again.
fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_key_and_the_bash_start_up_file_are_held_back_and_the_rest_passed_in_order() {
        let environment = names(&["PATH", "EXAMPLE_API_KEY", "BASH_ENV", "HOME", "PATH"]);

        let found = environment_names(&["EXAMPLE_API_KEY".to_owned()], environment);

        assert_eq!(
            found,
            EnvironmentNames {
                passed: ["GIT_TERMINAL_PROMPT", "HALTER_OUTPUTS", "HOME", "PATH"]
                    .map(str::to_owned)
                    .to_vec(),
                held_back: ["BASH_ENV", "EXAMPLE_API_KEY"].map(str::to_owned).to_vec(),
                granted: Vec::new(),
            }
        );
    }

    #[test]
    fn a_hidden_name_that_is_not_set_is_not_listed_as_held_back() {
        let found = environment_names(&["EXAMPLE_API_KEY".to_owned()], names(&["PATH"]));

        assert!(found.held_back.is_empty());
    }

    #[test]
    fn halters_own_variables_are_listed_once_when_its_environment_holds_them_too() {
        let found = environment_names(&[], names(&["HALTER_OUTPUTS"]));

        assert_eq!(found.passed, ["GIT_TERMINAL_PROMPT", "HALTER_OUTPUTS"]);
    }
}
