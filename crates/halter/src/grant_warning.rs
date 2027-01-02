//! The warnings before a session that was granted credentials.

use halter_core::grant::{Given, Grant, Grants, SHORTEST_MASKED};
use halter_core::grant_use::GrantUse;
use halter_core::manifest::Manifest;

use crate::text_log::shown;

/// The lines of the warning for `grants`, or none when nothing was granted. Each line is a
/// sentence with no `halter:` in front, so the terminal and the full-screen session can each
/// show it their own way.
pub(crate) fn grant_warning(grants: &Grants) -> Vec<String> {
    if grants.is_empty() {
        return Vec::new();
    }
    let uses: Vec<String> = grants
        .iter()
        .map(|grant| match grant.used {
            GrantUse::Ask => format!("{} (each call that lists it asks first)", grant.name),
            GrantUse::Free => format!(
                "{} (used with no question until the session reads text from the web or an MCP \
                 server)",
                grant.name
            ),
        })
        .collect();
    let mut lines = vec![
        format!(
            "This session is granted {}. A command gets a credential only when its call lists it.",
            uses.join(", ")
        ),
        "Grant a token made for the agent, with the narrowest scope it needs, that you can revoke."
            .to_owned(),
    ];
    let (handed_over, stood_in_for): (Vec<&Grant>, Vec<&Grant>) = grants
        .iter()
        .partition(|grant| grant.given == Given::Itself);
    let listed = |grants: &[&Grant]| {
        let names: Vec<&str> = grants.iter().map(|grant| grant.name.as_str()).collect();
        names.join(", ")
    };
    if !stood_in_for.is_empty() {
        lines.push(format!(
            "A command gets a stand-in for {}, and Halter puts the key itself into its requests to \
             the key's servers.",
            listed(&stood_in_for)
        ));
    }
    if !handed_over.is_empty() {
        lines.push(format!(
            "A command gets {} itself, so every program it starts can read it and send it on.",
            listed(&handed_over)
        ));
    }
    if let Some(first) = grants.unread_certificates().first() {
        lines.push(format!(
            "Halter could not read all the certificates of this machine, so a command that gets a \
             stand-in may not trust a server that it trusts elsewhere: {first}"
        ));
    }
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

/// A sentence for each credential the session of `manifest` was granted when it started that this
/// process can't look for: it is not among `grants`, and it is not set here or too short.
pub(crate) fn unhidden_warning(manifest: &Manifest, grants: &Grants) -> Vec<String> {
    let at_start = manifest.boundary.iter();
    at_start
        .flat_map(|boundary| &boundary.environment.granted)
        .filter(|name| !grants.names().contains(name))
        .filter(|name| std::env::var_os(name).is_none_or(|value| value.len() < SHORTEST_MASKED))
        .map(|name| {
            format!(
                "{} was granted to this session at its start and here is not set or too short to \
                 look for, so its value is not masked where an earlier command left it.",
                shown(name)
            )
        })
        .collect()
}

/// Prints [`unhidden_warning`] on standard error, if there is any.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal beside what the command prints"
)]
pub(crate) fn warn_of_unhidden(manifest: &Manifest, grants: &Grants) {
    for line in unhidden_warning(manifest, grants) {
        eprintln!("halter: warning: {line}");
    }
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
                 READ_TOKEN (used with no question until the session reads text from the web or \
                 an MCP server). A command gets a \
                 credential only when its call lists it.",
                "Grant a token made for the agent, with the narrowest scope it needs, that you \
                 can revoke.",
                "A command gets CI_TOKEN, READ_TOKEN itself, so every program it starts can read \
                 it and send it on.",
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
