//! What a person reads when Halter refuses a check.

use halter_core::check_command::{CannotFail, cannot_fail};

/// Why `command` can't be the check, and what can, or none when it can be. It goes on a sentence that
/// has named the command.
pub(crate) fn why_refused(command: &str) -> Option<String> {
    let CannotFail { last, instead } = cannot_fail(command)?;
    let advice = match instead {
        Some(instead) => format!("Give `{instead}` instead"),
        None => "Give a command that fails when the work is wrong".to_owned(),
    };
    Some(format!(
        "it can never fail, since `{last}` exits with 0 whatever happens. {advice}"
    ))
}
