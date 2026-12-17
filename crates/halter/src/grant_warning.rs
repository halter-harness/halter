//! The warning before a session that was granted credentials.

use halter_core::grant::{Grants, SHORTEST_MASKED};
use halter_core::grant_use::GrantUse;

/// The lines of the warning for `grants`, or none when nothing was granted. Each line is a
/// sentence with no `halter:` in front, so the terminal and the full-screen session can each
/// show it their own way.
pub(crate) fn grant_warning(grants: &Grants) -> Vec<String> {
    if grants.is_empty() {
        return Vec::new();
    }
    let named: Vec<String> = grants
        .iter()
        .map(|grant| match grant.used {
            GrantUse::Ask => format!("{} (each call that lists it asks first)", grant.name),
            GrantUse::Free => format!("{} (used with no question, as the policy says)", grant.name),
        })
        .collect();
    let mut lines = vec![
        format!(
            "This session is granted {}. A command gets a credential only when its call lists it.",
            named.join(", ")
        ),
        "Grant a token made for the agent, with the narrowest scope it needs, that you can revoke."
            .to_owned(),
    ];
    let short: Vec<&str> = grants
        .iter()
        .filter(|grant| !grant.is_masked())
        .map(|grant| grant.name.as_str())
        .collect();
    if !short.is_empty() {
        lines.push(format!(
            "The value of {} is shorter than {SHORTEST_MASKED} characters, so it is not masked in \
             output.",
            short.join(", ")
        ));
    }
    lines
}

/// Prints the warning for `grants`, if any, on standard error before the session starts. The
/// flag on the command line was the confirmation, so the session goes on.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the session starts"
)]
pub(crate) fn warn_of_grants(grants: &Grants) {
    for line in grant_warning(grants) {
        eprintln!("halter: {line}");
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsString;

    use super::*;

    fn grants(pairs: &[(&str, &str)], uses: &[(&str, GrantUse)]) -> Grants {
        let names: Vec<String> = pairs.iter().map(|(name, _)| (*name).to_owned()).collect();
        let current: Vec<(OsString, OsString)> = pairs
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect();
        let uses: BTreeMap<String, GrantUse> = uses
            .iter()
            .map(|(name, used)| ((*name).to_owned(), *used))
            .collect();
        Grants::new(&names, current, &uses, &[], &[]).expect("the made-up grants are valid")
    }

    #[test]
    fn no_grant_needs_no_warning() {
        assert_eq!(grant_warning(&Grants::default()), Vec::<String>::new());
    }

    #[test]
    fn the_warning_names_each_grant_with_its_use_and_the_advice() {
        let lines = grant_warning(&grants(
            &[
                ("CI_TOKEN", "made-up-token-0123"),
                ("READ_TOKEN", "made-up-token-4567"),
            ],
            &[("READ_TOKEN", GrantUse::Free)],
        ));
        assert_eq!(
            lines,
            [
                "This session is granted CI_TOKEN (each call that lists it asks first), \
                 READ_TOKEN (used with no question, as the policy says). A command gets a \
                 credential only when its call lists it.",
                "Grant a token made for the agent, with the narrowest scope it needs, that you \
                 can revoke.",
            ]
        );
    }

    #[test]
    fn a_short_value_is_named_as_not_masked() {
        let lines = grant_warning(&grants(&[("PIN", "1234567")], &[]));
        assert_eq!(
            lines.last().map(String::as_str),
            Some("The value of PIN is shorter than 8 characters, so it is not masked in output.")
        );
    }
}
