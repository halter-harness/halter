//! The values the gate reads from Halter's environment to tell where a command reaches.

use std::collections::BTreeMap;

use halter_core::gate::ENVIRONMENT_READ;

/// The value of each variable the gate reads that is set in this process's environment and
/// holds UTF-8. A value that is not UTF-8 is left out, so the gate reads the variable as unset.
pub(crate) fn gate_environment() -> BTreeMap<String, String> {
    ENVIRONMENT_READ
        .iter()
        .filter_map(|&name| Some((name.to_owned(), std::env::var(name).ok()?)))
        .collect()
}
