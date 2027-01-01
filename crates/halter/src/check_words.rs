//! What a person reads when Halter refuses a check.

use halter_core::check_command::{CheckFault, check_fault};

/// Why `command` can't be the check, and what can, or none when it can be. It goes on a sentence that
/// has named the command.
pub(crate) fn why_refused(command: &str) -> Option<String> {
    Some(match check_fault(command)? {
        CheckFault::NeverFails { last, instead } => {
            let advice = match instead {
                Some(instead) => format!("Give `{instead}` instead"),
                None => "Give a command that fails when the work is wrong".to_owned(),
            };
            format!("it can never fail, since `{last}` exits with 0 whatever happens. {advice}")
        }
        CheckFault::HidesAFailure { reader } => format!(
            "its pipe into `{reader}` hides whether the program before it failed. Give the check \
             without that pipe"
        ),
    })
}
