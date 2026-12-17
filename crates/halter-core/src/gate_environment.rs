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
    use super::*;

    #[test]
    fn debug_output_names_the_variables_without_their_values() {
        let environment = GateEnvironment::new(BTreeMap::from([(
            "DATABASE_URL".to_owned(),
            "postgres://app:made-up-password@db.example/app".to_owned(),
        )]));
        assert_eq!(format!("{environment:?}"), r#"{"DATABASE_URL"}"#);
    }
}
