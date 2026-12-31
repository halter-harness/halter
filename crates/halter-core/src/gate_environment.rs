//! The values of the variables the gate reads where commands run, held so that no `Debug`
//! output shows them: a database URL often holds a password.

use std::collections::BTreeMap;
use std::fmt;

use crate::gate::ENVIRONMENT_READ;
use crate::sandbox::session_sandbox::SessionSandbox;

/// The value of each variable the gate reads that is set where commands run, by name.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct GateEnvironment(BTreeMap<String, String>);

impl GateEnvironment {
    /// Holds `values`, which should name only variables in `gate::ENVIRONMENT_READ`.
    pub fn new(values: BTreeMap<String, String>) -> GateEnvironment {
        GateEnvironment(values)
    }

    /// The value of `name`, or none when it is not set.
    pub(crate) fn get(&self, name: &str) -> Option<String> {
        self.0.get(name).cloned()
    }

    /// The values commands in `sandbox` get, which hold only the variables it passes on.
    pub(crate) fn in_sandbox(sandbox: &SessionSandbox) -> GateEnvironment {
        GateEnvironment(
            ENVIRONMENT_READ
                .iter()
                .filter_map(|&name| Some((name.to_owned(), sandbox.passed_value(name)?)))
                .collect(),
        )
    }
}

impl fmt::Debug for GateEnvironment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_set().entries(self.0.keys()).finish()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::policy::Policy;
    use crate::sandbox::file_rules::{SessionPaths, WorkspaceAccess};
    use crate::sandbox::session_sandbox::SandboxProgram;
    use crate::session::gate_environment;

    /// A sandbox whose policy passes `PGHOST` on, made where Halter's own environment sets
    /// `PGHOST` and `DATABASE_URL`.
    fn sandbox_passing_pghost() -> SessionSandbox {
        let paths = SessionPaths {
            workspace: PathBuf::from("/no-such-root/work"),
            temp: PathBuf::from("/no-such-root/home/.halter/temp/s1"),
            cache: PathBuf::from("/no-such-root/home/.halter/cache/work"),
            home: PathBuf::from("/no-such-root/home"),
            halter_home: PathBuf::from("/no-such-root/home/.halter"),
            sessions: PathBuf::from("/no-such-root/home/.halter/sessions"),
            outputs: PathBuf::from("/no-such-root/home/.halter/sessions/s1/outputs"),
            skills: None,
            profile: PathBuf::from("/no-such-root/home/.halter/profile.toml"),
            apple_folders: None,
        };
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let policy = Policy {
            pass: vec!["PGHOST".to_owned()],
            ..Policy::default()
        };
        let current = [
            ("PGHOST".into(), "db.example".into()),
            (
                "DATABASE_URL".into(),
                "postgres://elsewhere.example/app".into(),
            ),
        ];
        SessionSandbox::new(
            program,
            &paths,
            &policy,
            &[],
            current,
            WorkspaceAccess::Writable,
        )
        .unwrap()
    }

    #[test]
    fn a_sandbox_gives_the_gate_only_the_variables_it_passes_on() {
        assert_eq!(
            GateEnvironment::in_sandbox(&sandbox_passing_pghost()),
            GateEnvironment::new(BTreeMap::from([(
                "PGHOST".to_owned(),
                "db.example".to_owned()
            )]))
        );
    }

    #[test]
    fn the_gate_reads_halters_environment_only_with_no_sandbox() {
        let given = GateEnvironment::new(BTreeMap::from([(
            "DATABASE_URL".to_owned(),
            "postgres://elsewhere.example/app".to_owned(),
        )]));
        assert_eq!(gate_environment(given.clone(), None), given);
        let sandbox = sandbox_passing_pghost();
        assert_eq!(
            gate_environment(given, Some(&sandbox)),
            GateEnvironment::in_sandbox(&sandbox)
        );
    }

    #[test]
    fn debug_output_names_the_variables_without_their_values() {
        let environment = GateEnvironment::new(BTreeMap::from([(
            "DATABASE_URL".to_owned(),
            "postgres://app:made-up-password@db.example/app".to_owned(),
        )]));
        assert_eq!(format!("{environment:?}"), r#"{"DATABASE_URL"}"#);
    }
}
