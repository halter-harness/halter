//! What holds an earlier session that is opened again to the flags Halter was started with.

use std::path::Path;

use halter_core::event::Entry;
use halter_core::manifest::Manifest;
use halter_core::record::read_lines;
use halter_core::sandbox_setting::SandboxSetting;

use crate::NewSessionArgs;
use crate::exit::Outcome;
use crate::resume::recorded_sandbox;
use crate::sandbox_choice::SandboxChoice;

/// What the first line of the session's record says it began with.
pub(crate) fn first_line(sessions_folder: &Path, session_id: &str) -> Result<Manifest, Outcome> {
    let mut lines = read_lines(sessions_folder, session_id).map_err(Outcome::from)?;
    match lines.drain(..).next().map(|line| line.entry) {
        Some(Entry::SessionStarted(manifest)) => Ok(*manifest),
        _ => Err(Outcome::RecordFailed(
            "its record doesn't begin with the start of a session".to_owned(),
        )),
    }
}

/// The flag that Halter was started with to hold its sessions back and that this one would not
/// keep to, with what the session does instead.
pub(crate) fn flag_it_breaks(flags: &NewSessionArgs, manifest: &Manifest) -> Option<&'static str> {
    if flags.read_only && !is_read_only(manifest) {
        return Some("--read-only, and that session can change files");
    }
    let unboxed = recorded_sandbox(manifest) == SandboxSetting::Outside;
    (flags.sandbox == Some(SandboxChoice::Os) && unboxed)
        .then_some("--sandbox os, and that session runs its commands without one")
}

/// Whether the session's commands can only read the project.
pub(crate) fn is_read_only(manifest: &Manifest) -> bool {
    let boundary = manifest.boundary.as_ref();
    boundary.is_some_and(|boundary| boundary.read_only)
}

/// The credentials of `granted` that the session began with, which are all it may have.
pub(crate) fn granted_in_both(granted: &[String], manifest: &Manifest) -> Vec<String> {
    let at_start = manifest
        .boundary
        .as_ref()
        .map_or(&[][..], |boundary| &boundary.environment.granted);
    let both = granted.iter().filter(|name| at_start.contains(name));
    both.cloned().collect()
}

#[cfg(test)]
mod tests {
    use halter_core::event::Line;

    use super::*;

    /// What a record's first line says of a session in the `os` sandbox, which was given the
    /// credentials `A` and `B`.
    fn boxed_session() -> Manifest {
        let record = include_str!("../../halter-core/tests/fixtures/rewound_record.jsonl");
        let first = record.lines().next().expect("the fixture has lines");
        let line: Line = serde_json::from_str(first).expect("the fixture's lines are record lines");
        let Entry::SessionStarted(mut manifest) = line.entry else {
            panic!("the first line starts the session");
        };
        manifest.boundary = serde_json::from_value(serde_json::json!({
            "sandbox": "os",
            "writable": [],
            "protected": [],
            "hidden": [],
            "allowed_hosts": [],
            "loopback": false,
            "rules": [],
            "policy_files": [],
            "environment": {"passed": [], "held_back": [], "granted": ["A", "B"]}
        }))
        .expect("the boundary is one a record can hold");
        *manifest
    }

    #[test]
    fn an_earlier_session_is_held_to_the_flags_that_hold_sessions_back() {
        use clap::{Args as _, FromArgMatches as _};

        let flags = |flag: &str| {
            let command = NewSessionArgs::augment_args(clap::Command::new("halter"));
            let given = command.get_matches_from(format!("halter {flag}").split_whitespace());
            NewSessionArgs::from_arg_matches(&given).unwrap()
        };
        let boxed = boxed_session();
        let mut read_only = boxed_session();
        read_only.boundary.as_mut().unwrap().read_only = true;
        let mut unboxed = boxed_session();
        unboxed.boundary.as_mut().unwrap().sandbox = SandboxSetting::Outside;
        for (flag, kept, broken) in [
            ("--read-only", &read_only, &boxed),
            ("--sandbox os", &boxed, &unboxed),
        ] {
            assert_eq!(flag_it_breaks(&flags(flag), kept), None);
            let said = flag_it_breaks(&flags(flag), broken).unwrap();
            assert!(said.starts_with(flag), "{said}");
        }
        for flag in ["", "--sandbox outside"] {
            assert_eq!(flag_it_breaks(&flags(flag), &unboxed), None);
        }
    }

    #[test]
    fn a_session_opened_again_gets_only_the_credentials_it_began_with() {
        let names = |names: &[&str]| {
            names
                .iter()
                .map(|&name| name.to_owned())
                .collect::<Vec<_>>()
        };
        let mut manifest = boxed_session();
        let granted = granted_in_both(&names(&["B", "C"]), &manifest);
        assert_eq!(granted, names(&["B"]));

        manifest.boundary = None;
        assert_eq!(granted_in_both(&names(&["A"]), &manifest), names(&[]));
    }
}
