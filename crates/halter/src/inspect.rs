//! `halter inspect`: has a model try the work of a finished session against what its user asked for.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use halter_core::changed_profile::{key_variables, profile_now};
use halter_core::clock::{Clock, SystemClock};
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{Entry, Line};
use halter_core::helper::{Helper, SharedModel};
use halter_core::inspector::{ToInspect, inspector, recorded_work};
use halter_core::manifest::Manifest;
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::profile::Profile;
use halter_core::receipt::FilesUntouched;
use halter_core::record::{SessionLock, lock_session, read_file, read_lines};
use halter_core::resume::is_inspection;
use halter_core::rewind::untouched_text;
use halter_core::sandbox::file_rules::WorkspaceAccess;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::session::{SessionSetup, inspect as start_inspection};
use halter_core::session_checkpoints::CheckpointSetup;
use halter_core::session_list::sessions_of;
use halter_core::when_asked::WhenAsked;
use uuid::Uuid;

use crate::adapter::{Adapter, ForSession};
use crate::checkpoint_setup::{checkpoint_setup, warn_of_no_checkpoints};
use crate::credentials::Credentials;
use crate::drive::run_session;
use crate::environment_names::environment_names;
use crate::exit::Outcome;
use crate::gate_environment::gate_environment;
use crate::granted_keys::GrantedKeys;
use crate::halter_home::{profile_path, sessions_dir};
use crate::model_catalog::Wanted;
use crate::only_local::check_is_local;
use crate::os_sandbox::{
    SandboxPlaces, checked_sandbox, clear_left_stand_ins, hiding_the_grants_of, remove_session_temp,
};
use crate::own_runtime::wait_here;
use crate::policy_file::check_policy;
use crate::price_list;
use crate::resume::check_workspace_is_in_its_place;
use crate::reviewer_choice::hidden_keys;
use crate::run::{profile, utc_day};
use crate::sandbox_choice::{sandbox_setting, warn_of_unapplied_settings};
use crate::session_hooks::{hooks_for_a_session, with_hooks};
use crate::text_log::shown;
use crate::when_asked_choice::{WhenAskedChoice, WhoAnswers, when_asked_setting};
use crate::{InspectArgs, ToldArgs, build_info};

/// Inspects the work once, in a session of its own, and says how that ended. The faults it shows are
/// in the output and in that session's record.
pub(crate) fn inspect(args: InspectArgs) -> Outcome {
    match try_inspect(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

/// The setting that decides what the inspector may do, although nobody is asked.
fn who_would_answer(flag: Option<WhenAskedChoice>, policy: &Policy) -> Result<WhenAsked, Outcome> {
    when_asked_setting(flag.map(WhoAnswers::WhenAsked), policy, &PersonAt::Nowhere)
}

fn try_inspect(args: InspectArgs) -> Result<Outcome, Outcome> {
    let sessions_dir = sessions_dir(args.session_dir).map_err(Outcome::CannotRun)?;
    let finished = finished_work(args.session, &args.told, &args.workspace, &sessions_dir)?;
    let workspace = finished.workspace.clone();
    let manifest = manifest_of(&finished.lines)?;
    clear_left_stand_ins(&workspace);
    let policy = check_policy(&workspace)?;
    let sandbox = sandbox_setting(args.sandbox, &policy)?;
    let now = SystemClock.now();
    let named = args.profile.as_ref().or(policy.inspector.as_ref());
    let (profile, profile_defaults) = match named {
        Some(file) => profile(
            file,
            None,
            args.base_url,
            &utc_day(now),
            Wanted::in_a_session(sandbox),
            |provider| price_list::newest_in_home(provider, now),
        )?,
        None => (finished.profile()?, None),
    };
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
    let when_asked = who_would_answer(args.when_asked, &policy)?;
    let profile_file = profile_path(named.cloned()).map_err(Outcome::CannotRun)?;
    let credentials = Credentials::of_this_user();
    let places = SandboxPlaces {
        workspace: &workspace,
        sessions_dir: &sessions_dir,
        session_id: &session_id,
        profile: &profile_file,
        workspace_access: WorkspaceAccess::Writable,
        may_have_skills: false,
        may_have_pages: false,
        credentials: &credentials,
    };
    // The keys of the session's models stay the user's, whichever model inspects.
    let mut keys = key_variables(&finished.lines);
    keys.extend(profile.model.api_key_env.clone());
    let hidden_env = hidden_keys(keys, &policy);
    let no_keys = GrantedKeys::default();
    let os_sandbox = checked_sandbox(sandbox, &places, &policy, &hidden_env, &no_keys)?
        .map(|sandbox| hiding_the_grants_of(manifest, sandbox, &policy, &credentials));
    let hooks = hooks_for_a_session(&policy, os_sandbox.as_ref())?;
    let (checkpoints, no_checkpoints) = checkpoint_setup(
        args.no_checkpoints,
        &policy,
        &workspace,
        os_sandbox.as_ref(),
    );
    warn_of_no_checkpoints(no_checkpoints);
    let work = finished.work(
        &sessions_dir,
        &checkpoints,
        &session_id,
        os_sandbox.as_ref(),
    )?;
    let setup = SessionSetup {
        refuses_unreadable: false,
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
    say_what_is_tried(&manifest.session_id);
    let start = || start_inspection(setup, inspector, work, &hidden_env);
    let outcome = run_session(start, args.output, Vec::new());
    remove_session_temp(&folder, &session_id);
    Ok(outcome)
}

/// Finished work to inspect.
struct Finished {
    /// The whole record of the session that did it.
    lines: Vec<Line>,
    /// The folder it lies in, with its links followed.
    workspace: PathBuf,
    changes: Changes,
}

/// What tells what the session changed.
enum Changes {
    /// Its project's checkpoints. The lock keeps the session closed while its work is inspected.
    Recorded { _lock: SessionLock },
    /// A diff, and the files that were there before it.
    Told {
        diff: String,
        files_before: BTreeSet<String>,
    },
}

/// The work that the arguments name: that of the files in `told`, of the session `session`, or of the
/// last one in `workspace`.
fn finished_work(
    session: Option<String>,
    told: &ToldArgs,
    workspace: &Path,
    sessions_dir: &Path,
) -> Result<Finished, Outcome> {
    let real_workspace = || {
        workspace
            .canonicalize()
            .unwrap_or_else(|_| workspace.to_owned())
    };
    if let (Some(record), Some(changes), Some(files_before)) =
        (&session, &told.changes, &told.files_before)
    {
        let lines =
            read_file(Path::new(record)).map_err(|error| Outcome::CannotRun(error.to_string()))?;
        return Ok(Finished {
            lines,
            workspace: real_workspace(),
            changes: Changes::Told {
                diff: read(changes).map_err(Outcome::CannotRun)?,
                files_before: listed_files(files_before).map_err(Outcome::CannotRun)?,
            },
        });
    }
    let id = match session {
        Some(id) => id,
        None => last_session(sessions_dir, &real_workspace())?,
    };
    // Locked first, so that no line comes after those that are read.
    let lock = lock_session(sessions_dir, &id)?;
    let lines = read_lines(sessions_dir, &id)?;
    if is_inspection(&lines) {
        return Err(Outcome::CannotRun(format!(
            "session {id} is an inspection itself; name the session whose work to try"
        )));
    }
    let workspace = PathBuf::from(&manifest_of(&lines)?.workspace);
    check_workspace_is_in_its_place(&workspace)?;
    Ok(Finished {
        workspace,
        lines,
        changes: Changes::Recorded { _lock: lock },
    })
}

/// The id of the session in `workspace` that was used last, of those whose record can be read.
fn last_session(sessions_dir: &Path, workspace: &Path) -> Result<String, Outcome> {
    let found = sessions_of(sessions_dir, workspace).map_err(|error| {
        Outcome::CannotRun(format!("cannot read {}: {error}", sessions_dir.display()))
    })?;
    if found.unreadable > 0 {
        warn_of_unreadable_sessions(found.unreadable, workspace);
    }
    let last = found.sessions.into_iter().next().ok_or_else(|| {
        let workspace = workspace.display();
        Outcome::CannotRun(format!("no session to try is in {workspace}"))
    })?;
    Ok(last.session_id)
}

/// What the first of `lines` says that a session began with.
fn manifest_of(lines: &[Line]) -> Result<&Manifest, Outcome> {
    match lines.first().map(|line| &line.entry) {
        Some(Entry::SessionStarted(manifest)) => Ok(manifest),
        _ => Err(Outcome::RecordFailed(
            "line 0 is not the run manifest".to_owned(),
        )),
    }
}

impl Finished {
    /// The profile that the session went by last.
    fn profile(&self) -> Result<Profile, Outcome> {
        manifest_of(&self.lines)?;
        let profile = profile_now(&self.lines).cloned();
        profile.ok_or_else(|| Outcome::RecordFailed("it names no profile".to_owned()))
    }

    /// What an inspector is told of the work. Checkpoints are read with `checkpoints`, for which a
    /// snapshot is taken in the name of the session `for_session`.
    fn work(
        &self,
        sessions_dir: &Path,
        checkpoints: &CheckpointSetup,
        for_session: &str,
        sandbox: Option<&SessionSandbox>,
    ) -> Result<ToInspect, Outcome> {
        let work = match &self.changes {
            Changes::Told { diff, files_before } => {
                ToInspect::of_session(&self.lines, diff, files_before.clone())
            }
            Changes::Recorded { .. } => {
                let reading = recorded_work(
                    (manifest_of(&self.lines)?, &self.lines),
                    sessions_dir,
                    checkpoints,
                    for_session,
                    sandbox,
                    &SystemClock,
                );
                let recorded = wait_here(reading).map_err(Outcome::CannotRun)?;
                let recorded = recorded.map_err(|why| {
                    Outcome::CannotRun(format!(
                        "nothing was inspected, since Halter needs a checkpoint to put back what the \
                         inspector changes: {}",
                        untouched_text(&why)
                    ))
                })?;
                if let Some(why) = &recorded.no_diff {
                    warn_of_no_diff(why);
                }
                recorded.work
            }
        };
        if work.messages.is_empty() {
            let problem = "the session holds no message of a user, so there is nothing to try";
            return Err(Outcome::CannotRun(problem.to_owned()));
        }
        Ok(work)
    }
}

#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the inspection starts"
)]
fn warn_of_unreadable_sessions(count: usize, workspace: &Path) {
    eprintln!(
        "halter: warning: sessions in {} that this Halter can't read, and one of them may be the last: \
         {count}. Name a session to be sure which one is tried.",
        shown(&workspace.display().to_string())
    );
}

#[expect(
    clippy::print_stderr,
    reason = "standard output holds the session's events, so a sentence for the user goes here"
)]
fn say_what_is_tried(session_id: &str) {
    eprintln!(
        "halter: trying the work of session {}. It can take several minutes, and nothing shows \
         until it is done.",
        shown(session_id)
    );
}

#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the inspection starts"
)]
fn warn_of_no_diff(why: &FilesUntouched) {
    eprintln!(
        "halter: warning: there is no diff of the session's changes, because {}. The inspector gets \
         the names of the files that the edit tool changed.",
        shown(&untouched_text(why))
    );
}

/// The files that the list at `path` names, one on a line.
fn listed_files(path: &Path) -> Result<BTreeSet<String>, String> {
    let files = read(path)?;
    let files = files.lines().map(|line| {
        path_in_the_folder(line).ok_or_else(|| {
            let list = path.display();
            format!("{list} holds {line:?}, which is no path inside the folder")
        })
    });
    files.collect()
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
