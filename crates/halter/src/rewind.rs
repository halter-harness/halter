//! `halter rewind`: takes a stopped session back to an earlier line of its record, or says what
//! that would do.

use std::io::{self, Write};
use std::path::Path;

use halter_core::clock::SystemClock;
use halter_core::event::{Entry, Line};
use halter_core::grant::Grants;
use halter_core::limits::Limits;
use halter_core::manifest::Manifest;
use halter_core::person_at::PersonAt;
use halter_core::receipt::{Receipt, RewindKind};
use halter_core::record::{lock_session, read_lines};
use halter_core::resume::{ResumeSetup, StoppedSession, preview_rewind, rewind as rewind_session};
use halter_core::rewind::{RewindRefused, RewindTo};
use halter_core::rewind_plan::Include;
use halter_core::rewind_targets::{RewindTarget, TargetPlace, rewind_targets};
use halter_core::when_asked::WhenAsked;

use crate::checkpoint_setup::{checkpoint_setup, warn_of_no_checkpoints};
use crate::credentials::Credentials;
use crate::environment_names::environment_names;
use crate::exit::Outcome;
use crate::gate_environment::gate_environment;
use crate::grant_warning::warn_of_unhidden;
use crate::granted_keys::GrantedKeys;
use crate::halter_home::sessions_dir;
use crate::os_sandbox::{make_session_temp, remove_session_temp};
use crate::own_runtime::wait_here;
use crate::receipt_text::{preview_text, receipt_text};
use crate::resume::{prepare, prepare_before_opening};
use crate::text_log::shown;
use crate::{RewindArgs, build_info};

/// How many characters of a prompt the list shows.
const PROMPT_CHARS: usize = 60;

/// Rewinds a session, prints what a rewind would do, or lists where it can go back to.
pub(crate) fn rewind(args: &RewindArgs) -> Outcome {
    match try_rewind(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

fn try_rewind(args: &RewindArgs) -> Result<Outcome, Outcome> {
    let sessions_dir = sessions_dir(args.session_dir.clone()).map_err(Outcome::CannotRun)?;
    let id = &args.session_id;
    let lines = read_lines(&sessions_dir, id)?;
    let targets = rewind_targets(&lines)?;
    let Some(target) = args.to else {
        let text: String = targets.iter().map(target_line).collect();
        print(&text)?;
        let count = targets.len();
        let noun = if count == 1 { "line" } else { "lines" };
        return Ok(Outcome::Shown(format!(
            "session {id} can go back to {count} {noun}"
        )));
    };
    let Some(place) = targets.iter().find(|place| place.seq == target) else {
        return Err(RewindRefused::NotATarget(target).into());
    };
    let to = RewindTo {
        target,
        kind: kind(args),
        include: Include {
            interrupted: args.what.also.include_interrupted,
            job_changes: args.what.also.with_job_changes,
        },
    };
    let title = format!("{}, {}\n", place_words(&place.place), kind_words(to.kind));
    if let Some(Entry::SessionStarted(manifest)) = lines.first().map(|line| &line.entry) {
        warn_of_unhidden(manifest, &Grants::default());
    }
    if args.preview {
        preview(&sessions_dir, id, &lines, to).and_then(|text| {
            print(&format!("rewind to {title}{text}"))?;
            Ok(Outcome::Shown("nothing was changed".to_owned()))
        })
    } else {
        do_rewind(&sessions_dir, id, to).and_then(|text| {
            print(&format!("rewound to {title}{text}"))?;
            Ok(Outcome::Shown(format!("session {id} is rewound")))
        })
    }
}

/// What the rewind `to` would do. The session's lock is held meanwhile, since the sandbox and
/// its temporary folder are the session's.
fn preview(sessions_dir: &Path, id: &str, lines: &[Line], to: RewindTo) -> Result<String, Outcome> {
    let lock = lock_session(sessions_dir, id)?;
    let Some(Entry::SessionStarted(manifest)) = lines.first().map(|line| &line.entry) else {
        return Err(Outcome::RecordFailed(
            "line 0 is not the run manifest".to_owned(),
        ));
    };
    let (policy, sandbox) = prepare(
        manifest,
        lines,
        sessions_dir,
        &GrantedKeys::default(),
        &Credentials::of_this_user(),
    )?;
    let workspace = Path::new(&manifest.workspace);
    let (checkpoints, warning) = checkpoint_setup(false, &policy, workspace, sandbox.as_ref());
    warn_of_no_checkpoints(warning);
    let previewed = wait_here(preview_rewind(
        lines,
        sessions_dir,
        &checkpoints,
        sandbox.as_ref(),
        to,
        &SystemClock,
    ));
    drop(lock);
    remove_session_temp(sessions_dir, id);
    let receipt = previewed.map_err(Outcome::CannotRun)???;
    Ok(preview_text(&receipt))
}

/// Does the rewind `to` and returns its receipt.
fn do_rewind(sessions_dir: &Path, id: &str, to: RewindTo) -> Result<String, Outcome> {
    let credentials = Credentials::of_this_user();
    let prepared = prepare_before_opening(
        sessions_dir,
        id,
        &GrantedKeys::default(),
        |manifest, lines, dir, granted| prepare(manifest, lines, dir, granted, &credentials),
    )?;
    let stopped = StoppedSession::open(sessions_dir, id)?;
    let (policy, os_sandbox) = match prepared {
        Some(prepared) => prepared,
        None => prepare(
            stopped.manifest(),
            stopped.lines(),
            sessions_dir,
            &GrantedKeys::default(),
            &credentials,
        )?,
    };
    // As with a resume, another Halter can have removed the folder before the record was locked.
    if os_sandbox.is_some() {
        make_session_temp(id)?;
    }
    let workspace = Path::new(&stopped.manifest().workspace);
    let (checkpoints, warning) = checkpoint_setup(false, &policy, workspace, os_sandbox.as_ref());
    warn_of_no_checkpoints(warning);
    let setup = ResumeSetup {
        refuses_unreadable: false,
        // No turn runs.
        limits: Limits {
            max_turns: 0,
            max_seconds: 0,
            max_cost_usd: None,
            wait_for_model_minutes: 0,
        },
        halter: build_info(),
        clock: SystemClock,
        when_asked: who_answered(stopped.manifest()),
        policy,
        environment_names: environment_names(),
        gate_environment: gate_environment(),
        os_sandbox,
        checkpoints,
        skills: None,
        person: PersonAt::Nowhere,
        decision: None,
        check: None,
        added_tools: Vec::new(),
        hooks: Vec::new(),
    };
    let rewound = wait_here(rewind_session(stopped, setup, to));
    remove_session_temp(sessions_dir, id);
    let line = rewound.map_err(Outcome::CannotRun)???;
    match line.entry {
        Entry::Rewound {
            receipt,
            workspace_after,
            ..
        } => {
            if cannot_be_undone(&receipt, workspace_after.as_deref()) {
                warn_of_no_undo();
            }
            Ok(receipt_text(&receipt))
        }
        _ => Err(Outcome::Bug("a rewind ended in another line".to_owned())),
    }
}

/// Whether a rewind that left this `receipt` changed files and has no snapshot from which they
/// could be taken back again.
pub(crate) fn cannot_be_undone(receipt: &Receipt, workspace_after: Option<&str>) -> bool {
    !receipt.restored.is_empty() && workspace_after.is_none()
}

#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal beside the receipt"
)]
fn warn_of_no_undo() {
    eprintln!(
        "halter: warning: no checkpoint could be taken after the rewind, so what it did to the \
         files can't be undone"
    );
}

/// Who answered the gate's questions when the session began. Nothing is asked during a rewind,
/// so no reviewer is set up for one.
fn who_answered(manifest: &Manifest) -> WhenAsked {
    let boundary = manifest.boundary.as_ref();
    match boundary.and_then(|boundary| boundary.when_asked) {
        Some(WhenAsked::Review) | None => WhenAsked::Wait,
        Some(at_start) => at_start,
    }
}

fn kind(args: &RewindArgs) -> RewindKind {
    if args.what.conversation {
        RewindKind::Conversation
    } else if args.what.files {
        RewindKind::Files
    } else {
        RewindKind::FilesAndConversation
    }
}

fn kind_words(kind: RewindKind) -> &'static str {
    match kind {
        RewindKind::FilesAndConversation => "files and conversation",
        RewindKind::Conversation => "conversation only",
        RewindKind::Files => "files only",
    }
}

fn place_words(place: &TargetPlace) -> String {
    match place {
        TargetPlace::BeforePrompt { prompt, .. } => format!("before prompt {prompt}"),
        TargetPlace::BeforeRewind {
            after_prompt: Some(prompt),
            ..
        } => format!("after prompt {prompt}"),
        TargetPlace::BeforeRewind {
            after_prompt: None, ..
        } => "before the first prompt".to_owned(),
    }
}

/// One target on one line, its line number first.
fn target_line(target: &RewindTarget) -> String {
    let place = place_words(&target.place);
    let (time, what) = match &target.place {
        TargetPlace::BeforePrompt { text, sent, .. } => {
            let first_line = text.lines().next().unwrap_or_default();
            let start: String = first_line.chars().take(PROMPT_CHARS).collect();
            (sent, shown(&start))
        }
        TargetPlace::BeforeRewind { kind, rewound, .. } => (
            rewound,
            format!("undoes the rewind of {}", kind_words(*kind)),
        ),
    };
    let time = time.strftime("%Y-%m-%d %H:%M UTC");
    format!("{:>6}  {place:<24}  {time}  {what}\n", target.seq)
}

impl From<RewindRefused> for Outcome {
    fn from(why: RewindRefused) -> Outcome {
        let hint = match &why {
            RewindRefused::NotATarget(_) => "; --list prints those it can go back to",
            RewindRefused::Files(_) => "; --conversation takes back the conversation alone",
            RewindRefused::OlderRecord => "",
        };
        Outcome::CannotRun(format!("{}{hint}", shown(&why.to_string())))
    }
}

fn print(text: &str) -> Result<(), Outcome> {
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|error| Outcome::CannotRun(format!("cannot write to standard output: {error}")))
}

#[cfg(test)]
mod tests {
    use halter_core::receipt::{RestoreAction, RestoredPath};

    use super::*;

    #[test]
    fn only_a_rewind_that_changed_files_and_has_no_snapshot_after_cannot_be_undone() {
        let nothing = Receipt::default();
        let one_file = Receipt {
            restored: vec![RestoredPath {
                beside_jobs: Vec::new(),
                path: "a".to_owned(),
                action: RestoreAction::Removed,
            }],
            ..Receipt::default()
        };
        assert!(cannot_be_undone(&one_file, None));
        assert!(!cannot_be_undone(&one_file, Some("a snapshot")));
        assert!(!cannot_be_undone(&nothing, None));
    }
}
