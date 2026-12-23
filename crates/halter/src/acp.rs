//! `halter acp`: lets an editor run Halter over the Agent Client Protocol.

use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError};

use halter_acp::{ConnectionError, NewSession, Opening, serve};
use halter_core::clock::SystemClock;
use halter_core::person_at::PersonAt;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::session::open;
use halter_core::skills::SKILLS_FOLDER;
use halter_core::unseen_characters::with_unseen_written_out;
use halter_core::when_asked::WhenAsked;
use tokio::sync::oneshot;

use crate::AcpArgs;
use crate::closed_session::tidy_closed_session;
use crate::editor_questions::questions;
use crate::exit::Outcome;
use crate::halter_home::sessions_dir;
use crate::new_session::{ReadyToStart, ready_to_start};
use crate::notes_setup::granted_values;
use crate::signals::{Request, Signals, exit_at_once};
use crate::skill_commands::{SkillCommand, offered_skills, skill_commands};
use crate::when_asked_choice::allow_warning;

/// Serves the editor on standard input and output until it closes them or a signal comes. By
/// then every prompt has been cancelled and every session closed.
pub(crate) fn acp(args: AcpArgs) -> Outcome {
    match try_acp(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

fn try_acp(args: AcpArgs) -> Result<Outcome, Outcome> {
    let sessions_dir =
        sessions_dir(args.session.session_dir.clone()).map_err(Outcome::CannotRun)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Outcome::CannotRun(format!("cannot start the async runtime: {error}")))?;
    let opened = Arc::new(Mutex::new(Vec::new()));
    let ended = runtime.block_on(serve_editor(Arc::new(args), Arc::clone(&opened)));
    // A read of standard input that nothing ends would hold up a normal shutdown.
    runtime.shutdown_background();
    for session_id in opened.lock().unwrap_or_else(PoisonError::into_inner).iter() {
        tidy_closed_session(&sessions_dir, session_id);
    }
    ended?.map_err(|error| Outcome::CannotRun(error.to_string()))?;
    Ok(Outcome::Shown(
        "the editor's connection is closed".to_owned(),
    ))
}

/// Serves the editor, and adds the id of each session it opens to `opened`. The first signal
/// closes every session, and the second exits at once.
async fn serve_editor(
    args: Arc<AcpArgs>,
    opened: Arc<Mutex<Vec<String>>>,
) -> Result<Result<(), ConnectionError>, Outcome> {
    let mut signals = Signals::listen_with_hang_up().map_err(Outcome::CannotRun)?;
    let (stop, stopped) = oneshot::channel::<()>();
    let mut stop = Some(stop);
    let mut serving = pin!(serve(
        tokio::io::stdin(),
        tokio::io::stdout(),
        env!("CARGO_PKG_VERSION"),
        SystemClock,
        move |opening| new_session(Arc::clone(&args), opening, Arc::clone(&opened)),
        async {
            // An error means the other end was dropped, which happens only as it is told to stop.
            let _ = stopped.await;
        },
    ));
    loop {
        tokio::select! {
            ended = &mut serving => return Ok(ended),
            request = signals.next() => match request {
                Request::Cancel => drop(stop.take()),
                Request::ExitAtOnce => exit_at_once(),
            },
        }
    }
}

/// The most characters of an editor's own name that go into a question's record.
const MOST_NAME_CHARS: usize = 100;

/// Where the person is who uses the editor called `name`. The user says with `person_answers` that
/// it is a person who answers there, since an editor can be set to say yes to everything.
fn person_in_the_editor(name: Option<String>, person_answers: bool) -> PersonAt {
    let name = name.unwrap_or_else(|| "an editor that gave no name".to_owned());
    let name = with_unseen_written_out(&name)
        .chars()
        .take(MOST_NAME_CHARS)
        .collect();
    if person_answers {
        PersonAt::Editor(name)
    } else {
        PersonAt::PerhapsEditor(name)
    }
}

/// What the user has to check where an editor's yes is all that a stopped command needs, or none
/// when a sandbox holds the commands or the user has said that a person answers.
fn question_warning(
    person: &PersonAt,
    when_asked: WhenAsked,
    sandbox: SandboxSetting,
) -> Option<&'static str> {
    let perhaps_nobody = matches!(person, PersonAt::PerhapsEditor(_));
    (perhaps_nobody && when_asked == WhenAsked::Ask && sandbox == SandboxSetting::Outside)
        .then_some(
            "Commands run outside Halter's sandbox here, so your answers are what stops a harmful \
         one. Check that your editor asks you each time and is not set to say yes by itself. \
         Once you have, start Halter with --person-answers.",
        )
}

/// Opens a session as the editor asks, with the user's own profile and policy.
async fn new_session(
    args: Arc<AcpArgs>,
    opening: Opening,
    opened: Arc<Mutex<Vec<String>>>,
) -> Result<NewSession, String> {
    // On a thread of its own, so the sessions that run go on meanwhile.
    let ready = tokio::task::spawn_blocking(move || {
        ready_to_start(
            &args.session,
            &opening.workspace,
            args.when_asked,
            person_in_the_editor(opening.editor, args.person_answers),
        )
    });
    let ReadyToStart {
        setup,
        model,
        reviewer,
        mut notices,
        profile_file: _,
    } = ready
        .await
        .map_err(|error| format!("a bug in Halter: {error}"))?
        .map_err(|outcome| outcome.status_and_last_line().1)?;
    notices.extend(allow_warning(setup.when_asked, setup.sandbox).map(str::to_owned));
    let question_warning = question_warning(&setup.person, setup.when_asked, setup.sandbox);
    notices.extend(question_warning.map(str::to_owned));
    let id = setup.session_id.clone();
    opened
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(id.clone());
    let offered = offered_skills(setup.extensions.as_ref());
    let granted = granted_values(setup.os_sandbox.as_ref());
    let copy = setup.sessions_dir.join(&id).join(SKILLS_FOLDER);
    let questions = questions(&setup.workspace);
    let handle = open(setup, model, reviewer)
        .map_err(|error| Outcome::from(error).status_and_last_line().1)?;
    // The session's folder holds the copy of its skills once it has started.
    let (skills, uncallable) = skill_commands(&offered, &copy, &granted);
    notices.extend(uncallable);
    Ok(NewSession {
        id,
        handle,
        notices,
        skills: skills
            .into_iter()
            .map(SkillCommand::for_an_editor)
            .collect(),
        questions,
    })
}
