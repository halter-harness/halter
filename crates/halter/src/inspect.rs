//! `halter inspect`, a hidden command for measuring the inspector: tries finished work that lies in
//! a folder, as the recorded session that made it left it.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path};

use halter_core::clock::{Clock, SystemClock};
use halter_core::credential_files::CredentialFiles;
use halter_core::helper::{Helper, SharedModel};
use halter_core::inspector::{ToInspect, inspector};
use halter_core::person_at::PersonAt;
use halter_core::record::read_file;
use halter_core::sandbox::file_rules::WorkspaceAccess;
use halter_core::session::{SessionSetup, inspect as start_inspection};
use uuid::Uuid;

use crate::adapter::{Adapter, ForSession};
use crate::checkpoint_setup::{checkpoint_setup, warn_of_no_checkpoints};
use crate::credentials::Credentials;
use crate::drive::run_session;
use crate::environment_names::environment_names;
use crate::exit::Outcome;
use crate::gate_environment::gate_environment;
use crate::halter_home::sessions_dir;
use crate::model_catalog::Wanted;
use crate::only_local::check_is_local;
use crate::os_sandbox::{
    SandboxPlaces, checked_sandbox, clear_left_stand_ins, remove_session_temp,
};
use crate::policy_file::check_policy;
use crate::price_list;
use crate::reviewer_choice::hidden_keys;
use crate::run::{profile, utc_day};
use crate::sandbox_choice::{sandbox_setting, warn_of_unapplied_settings};
use crate::session_hooks::{hooks_for_a_session, with_hooks};
use crate::when_asked_choice::when_asked_setting;
use crate::{InspectArgs, WorkArgs, build_info};

/// Inspects the work once, in a session of its own, and says how that ended. The record has what
/// the inspector found.
pub(crate) fn inspect(args: InspectArgs) -> Outcome {
    match try_inspect(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

fn try_inspect(args: InspectArgs) -> Result<Outcome, Outcome> {
    let work = work(&args.work).map_err(Outcome::CannotRun)?;
    clear_left_stand_ins(&args.workspace);
    let policy = check_policy(&args.workspace)?;
    let sandbox = sandbox_setting(args.sandbox, &policy)?;
    let now = SystemClock.now();
    let (profile, profile_defaults) = profile(
        &args.profile,
        None,
        args.base_url,
        &utc_day(now),
        Wanted::in_a_session(sandbox),
        |provider| price_list::newest_in_home(provider, now),
    )?;
    check_is_local(policy.only_local, &profile.model)?;
    let session_id = Uuid::now_v7().to_string();
    let session = ForSession::of(&session_id, sandbox);
    let model = Adapter::new(&profile.model, &session).map_err(Outcome::CannotRun)?;
    let inspector = inspector(profile.clone(), SharedModel::new(model));
    let inspector = Helper {
        instructions: match &args.instructions {
            Some(file) => read(file).map_err(Outcome::CannotRun)?,
            None => inspector.instructions,
        },
        max_turns: args.caps.max_turns.unwrap_or(inspector.max_turns),
        ..inspector
    };
    warn_of_unapplied_settings(sandbox, &policy);
    let when_asked = when_asked_setting(args.when_asked, &policy, &PersonAt::Nowhere)?;
    let sessions_dir = sessions_dir(args.session_dir).map_err(Outcome::CannotRun)?;
    let workspace = args.workspace.canonicalize().unwrap_or(args.workspace);
    let credentials = Credentials::of_this_user();
    let places = SandboxPlaces {
        workspace: &workspace,
        sessions_dir: &sessions_dir,
        session_id: &session_id,
        profile: &args.profile,
        workspace_access: WorkspaceAccess::Writable,
        may_have_skills: false,
        credentials: &credentials,
    };
    let hidden_env = hidden_keys(profile.model.api_key_env.iter().cloned().collect(), &policy);
    let os_sandbox = checked_sandbox(sandbox, &places, &policy, &hidden_env, &[])?;
    let hooks = hooks_for_a_session(&policy, os_sandbox.as_ref())?;
    let (checkpoints, no_checkpoints) = checkpoint_setup(
        args.no_checkpoints,
        &policy,
        &workspace,
        os_sandbox.as_ref(),
    );
    warn_of_no_checkpoints(no_checkpoints);
    let setup = SessionSetup {
        limits: args
            .caps
            .limits(&profile.model, &policy, &PersonAt::Nowhere),
        profile,
        workspace,
        sessions_dir,
        halter: build_info(),
        session_id: session_id.clone(),
        clock: SystemClock,
        profile_defaults,
        sandbox,
        when_asked,
        policy,
        environment_names: environment_names(),
        gate_environment: gate_environment(),
        os_sandbox,
        credential_files: CredentialFiles::default(),
        checkpoints,
        extensions: with_hooks(None, &hooks),
        added_tools: Vec::new(),
        hooks,
        person: PersonAt::Nowhere,
        job_tool: false,
        check: None,
    };
    let folder = setup.sessions_dir.clone();
    let start = || start_inspection(setup, inspector, work, &hidden_env);
    let outcome = run_session(start, args.output, Vec::new());
    remove_session_temp(&folder, &session_id);
    Ok(outcome)
}

/// The work that the files in `args` tell of, or why it can't be read.
fn work(args: &WorkArgs) -> Result<ToInspect, String> {
    let lines = read_file(&args.record).map_err(|error| error.to_string())?;
    let files_before = read(&args.files_before)?;
    let files_before = files_before
        .lines()
        .map(|line| {
            path_in_the_folder(line).ok_or_else(|| {
                let list = args.files_before.display();
                format!("{list} holds {line:?}, which is no path inside the folder")
            })
        })
        .collect::<Result<BTreeSet<String>, String>>()?;
    let work = ToInspect::of_session(&lines, &read(&args.changes)?, files_before);
    if work.messages.is_empty() {
        let record = args.record.display();
        return Err(format!("{record} holds no message of a user"));
    }
    Ok(work)
}

/// The path on a `line` of a list as an inspector's own paths are written, or none for one that leads
/// out of the folder.
fn path_in_the_folder(line: &str) -> Option<String> {
    let path = line.strip_prefix("./").unwrap_or(line);
    let is_inside = Path::new(path)
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    (is_inside && !path.is_empty()).then(|| path.to_owned())
}

fn read(file: &Path) -> Result<String, String> {
    let bytes =
        fs::read(file).map_err(|error| format!("cannot read {}: {error}", file.display()))?;
    // A diff can hold text in any encoding, and one odd letter must not end a measurement.
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_a_list_is_a_path_only_when_it_stays_in_the_folder() {
        for (line, path) in [
            ("src/a b.py", Some("src/a b.py")),
            ("./src/a.py", Some("src/a.py")),
            ("/work/src/a.py", None),
            ("../a.py", None),
            ("", None),
        ] {
            assert_eq!(path_in_the_folder(line).as_deref(), path, "{line:?}");
        }
    }
}
