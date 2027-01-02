//! `halter report`: prints the report on a session as Markdown.

use std::io::{self, Write};
use std::path::Path;

use halter_core::changed_profile::key_variables;
use halter_core::clock::SystemClock;
use halter_core::event::{Entry, Line};
use halter_core::grant::GrantedValues;
use halter_core::manifest::Manifest;
use halter_core::record::{lock_session, read_lines};
use halter_core::rewind::session_changes::{SessionChanges, names_a_snapshot, recorded_changes};
use halter_core::rewind::untouched_text;

use crate::ReportArgs;
use crate::checkpoint_setup::checkpoint_setup;
use crate::credentials::Credentials;
use crate::exit::Outcome;
use crate::granted_keys::GrantedKeys;
use crate::halter_home::sessions_dir;
use crate::os_sandbox::{has_session_temp, remove_session_temp};
use crate::own_runtime::wait_here;
use crate::report_markdown::report_markdown;
use crate::report_text::report_text;
use crate::resume::prepare;

/// Prints the report on a session, which may still be running, to standard output.
pub(crate) fn report(args: ReportArgs) -> Outcome {
    match try_report(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

fn try_report(args: ReportArgs) -> Result<Outcome, Outcome> {
    let sessions_dir = sessions_dir(args.session_dir).map_err(Outcome::CannotRun)?;
    let id = &args.session_id;
    let lines = read_lines(&sessions_dir, id)?;
    let Some(Entry::SessionStarted(manifest)) = lines.first().map(|line| &line.entry) else {
        return Err(Outcome::RecordFailed(
            "line 0 is not the run manifest".to_owned(),
        ));
    };
    let changes = changes(&sessions_dir, manifest, &lines);
    let text = report_text(&lines, changes.as_ref().map_err(String::clone))
        .masked(&credentials(manifest, &lines));
    let mut out = io::stdout().lock();
    out.write_all(report_markdown(&text).as_bytes())
        .and_then(|()| out.flush())
        .map_err(|error| Outcome::CannotRun(format!("cannot write to standard output: {error}")))?;
    Ok(Outcome::Shown(format!("the report on session {id}")))
}

/// What the snapshots say the session changed, or why they don't, in words that go on after
/// "because". A session that runs is not asked, since its sandbox is its own.
fn changes(
    sessions_dir: &Path,
    manifest: &Manifest,
    lines: &[Line],
) -> Result<SessionChanges, String> {
    if !names_a_snapshot(lines) {
        return Err("the session took no checkpoints".to_owned());
    }
    let id = &manifest.session_id;
    let lock = lock_session(sessions_dir, id).map_err(|error| error.to_string())?;
    let had_temp = has_session_temp(id);
    let read = || {
        let credentials = Credentials::of_this_user();
        let (policy, sandbox) = prepare(
            manifest,
            lines,
            sessions_dir,
            &GrantedKeys::default(),
            &credentials,
        )
        .map_err(|outcome| outcome.status_and_last_line().1)?;
        // The policy is today's, and the session took its checkpoints all the same.
        if !policy.checkpoints.enabled {
            let why = "checkpoints are off in your policy file, so the session's were not read";
            return Err(why.to_owned());
        }
        let workspace = Path::new(&manifest.workspace);
        let (checkpoints, warning) = checkpoint_setup(false, &policy, workspace, sandbox.as_ref());
        if let Some(warning) = warning {
            return Err(warning);
        }
        let sandbox = sandbox.as_ref();
        let clock = SystemClock;
        wait_here(recorded_changes(
            manifest,
            lines,
            sessions_dir,
            &checkpoints,
            sandbox,
            &clock,
        ))?
        .map_err(|reason| untouched_text(&reason))
    };
    let changes = read();
    drop(lock);
    // What a session that was cut off left there may still be of use to it.
    if !had_temp {
        remove_session_temp(sessions_dir, id);
    }
    changes
}

/// The credentials that the session had to do with, as far as they are known here: those its commands
/// were granted, and the keys of its models.
fn credentials(manifest: &Manifest, lines: &[Line]) -> GrantedValues {
    let mut names = key_variables(lines);
    if let Some(boundary) = &manifest.boundary {
        names.extend(boundary.environment.granted.iter().cloned());
        names.extend(boundary.environment.held_back.iter().cloned());
    }
    let environment = Credentials::of_this_user().environment(&names);
    GrantedValues::new(&names, &environment)
}
