//! Works out the boundary a session's commands run under, for line 0 and for a resume.

use std::path::Path;

use crate::boundary::{Boundary, BoundaryRule, EnvironmentNames, PolicyFile, Rule};
use crate::credential_files::CredentialFiles;
use crate::policy::{Policy, PolicyRule, SourcedRule};
use crate::sandbox_setting::SandboxSetting;
use crate::tool::output_file::OUTPUTS_VARIABLE;
use crate::tool::shell::{BASH_STARTUP_VARIABLE, GIT_PROMPT_VARIABLE};
use crate::when_asked::WhenAsked;

/// The boundary for `sandbox`, `when_asked` and `policy`, when Halter's own environment holds the variables
/// named in `environment` and the session takes those in `hidden_env` out of every command's.
///
/// In the `outside` setting Halter adds no sandbox and no proxy, so the boundary lists no folder,
/// host, frozen path or refused host. It still lists the refuse and ask rules, since the gate reads
/// every command in both settings, and a command starts with Halter's environment less the
/// held-back names.
pub(crate) fn session_boundary(
    sandbox: SandboxSetting,
    when_asked: WhenAsked,
    policy: &Policy,
    hidden_env: &[String],
    environment: &[String],
) -> Boundary {
    let (allowed_hosts, loopback, rules) = match sandbox {
        SandboxSetting::Os => (
            policy.reachable_hosts(),
            policy.loopback,
            policy.rules.iter().map(boundary_rule).collect(),
        ),
        SandboxSetting::Outside => (
            Vec::new(),
            false,
            policy
                .rules
                .iter()
                .filter(|sourced| gate_rule(&sourced.rule))
                .map(boundary_rule)
                .collect(),
        ),
    };
    Boundary {
        sandbox,
        when_asked: Some(when_asked),
        read_only: false,
        sandbox_tool: None,
        writable: Vec::new(),
        protected: Vec::new(),
        hidden: Vec::new(),
        allowed_hosts,
        loopback,
        rules,
        policy_files: policy
            .sources
            .iter()
            .map(|source| PolicyFile {
                path: path_text(&source.path),
                sha256: source.sha256.clone(),
            })
            .collect(),
        environment: environment_names(hidden_env, environment),
        credential_files: CredentialFiles::default(),
        reviewer: None,
    }
}

/// The names commands start with and the names held back, each sorted with no repeats.
fn environment_names(hidden_env: &[String], environment: &[String]) -> EnvironmentNames {
    let mut passed = vec![GIT_PROMPT_VARIABLE.to_owned(), OUTPUTS_VARIABLE.to_owned()];
    let mut held_back = Vec::new();
    for name in environment {
        if name == BASH_STARTUP_VARIABLE || hidden_env.contains(name) {
            held_back.push(name.clone());
        } else {
            passed.push(name.clone());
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
        handed_over: Vec::new(),
    }
}

/// Whether the gate applies `rule`, which it does in both settings. The other rules need the
/// sandbox or the proxy.
fn gate_rule(rule: &PolicyRule) -> bool {
    match rule {
        PolicyRule::Refuse(_) | PolicyRule::Ask(_) => true,
        PolicyRule::Frozen(_) | PolicyRule::RefusedHost(_) => false,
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

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|&name| name.to_owned()).collect()
    }

    #[test]
    fn the_key_and_the_bash_start_up_file_are_held_back_and_the_rest_passed_in_order() {
        let environment = names(&["PATH", "EXAMPLE_API_KEY", "BASH_ENV", "HOME", "PATH"]);

        let found = environment_names(&["EXAMPLE_API_KEY".to_owned()], &environment);

        assert_eq!(
            found,
            EnvironmentNames {
                passed: ["GIT_TERMINAL_PROMPT", "HALTER_OUTPUTS", "HOME", "PATH"]
                    .map(str::to_owned)
                    .to_vec(),
                held_back: ["BASH_ENV", "EXAMPLE_API_KEY"].map(str::to_owned).to_vec(),
                granted: Vec::new(),
                handed_over: Vec::new(),
            }
        );
    }

    fn policy_with_everything() -> Policy {
        Policy {
            allowed_hosts: vec!["pypi.org".to_owned()],
            public_hosts: vec!["docs.example".to_owned()],
            loopback: true,
            rules: vec![
                SourcedRule {
                    rule: PolicyRule::Refuse(vec!["terraform".to_owned(), "destroy".to_owned()]),
                    from: "/home/example/.halter/policy.toml".into(),
                },
                SourcedRule {
                    rule: PolicyRule::Ask(vec!["kubectl".to_owned(), "apply".to_owned()]),
                    from: "/home/example/.halter/policy.toml".into(),
                },
                SourcedRule {
                    rule: PolicyRule::Frozen("deploy".into()),
                    from: "/home/example/.halter/policy.toml".into(),
                },
                SourcedRule {
                    rule: PolicyRule::RefusedHost("uploads.example".to_owned()),
                    from: "/home/example/.halter/policy.toml".into(),
                },
            ],
            ..Policy::default()
        }
    }

    fn rule(rule: Rule) -> BoundaryRule {
        BoundaryRule {
            rule,
            from: "/home/example/.halter/policy.toml".to_owned(),
        }
    }

    fn words(list: &[&str]) -> Vec<String> {
        names(list)
    }

    #[test]
    fn the_os_sandbox_records_the_policys_hosts_ports_and_rules() {
        let boundary = session_boundary(
            SandboxSetting::Os,
            WhenAsked::Ask,
            &policy_with_everything(),
            &[],
            &[],
        );

        assert_eq!(boundary.allowed_hosts, ["pypi.org", "docs.example"]);
        assert!(boundary.loopback);
        assert_eq!(
            boundary.rules,
            [
                rule(Rule::Refuse {
                    words: words(&["terraform", "destroy"])
                }),
                rule(Rule::Ask {
                    words: words(&["kubectl", "apply"])
                }),
                rule(Rule::Frozen {
                    path: "deploy".to_owned()
                }),
                rule(Rule::RefusedHost {
                    host: "uploads.example".to_owned()
                }),
            ]
        );
    }

    #[test]
    fn the_outside_sandbox_records_only_the_rules_the_gate_applies() {
        let boundary = session_boundary(
            SandboxSetting::Outside,
            WhenAsked::Ask,
            &policy_with_everything(),
            &[],
            &[],
        );

        assert_eq!(boundary.allowed_hosts, Vec::<String>::new());
        assert!(!boundary.loopback);
        assert_eq!(
            boundary.rules,
            [
                rule(Rule::Refuse {
                    words: words(&["terraform", "destroy"])
                }),
                rule(Rule::Ask {
                    words: words(&["kubectl", "apply"])
                }),
            ]
        );
    }

    #[test]
    fn a_hidden_name_that_is_not_set_is_not_listed_as_held_back() {
        let found = environment_names(&["EXAMPLE_API_KEY".to_owned()], &names(&["PATH"]));

        assert_eq!(found.held_back, Vec::<String>::new());
    }

    #[test]
    fn halters_own_variables_are_listed_once_when_its_environment_holds_them_too() {
        let found = environment_names(&[], &names(&["HALTER_OUTPUTS"]));

        assert_eq!(found.passed, ["GIT_TERMINAL_PROMPT", "HALTER_OUTPUTS"]);
    }
}
