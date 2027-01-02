//! `halter acp`: lets an editor run Halter over the Agent Client Protocol.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::sync::Arc;

use halter_acp::{ConnectionError, EarlierSession, OpenedSession, Opening, ReadsPicture, serve};
use halter_core::clock::SystemClock;
use halter_core::event::Line;
use halter_core::extensions::OfferedSkill;
use halter_core::grant::GrantedValues;
use halter_core::person_at::PersonAt;
use halter_core::picked_file::FilePicker;
use halter_core::resume::reopen;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::session::{OpenSessionHandle, SessionError, open};
use halter_core::session_list::conversations;
use halter_core::skills::SKILLS_FOLDER;
use halter_core::unseen_characters::with_unseen_written_out;
use halter_core::when_asked::WhenAsked;
use tokio::sync::oneshot;

use crate::AcpArgs;
use crate::closed_session::tidy_closed_session;
use crate::earlier_session::{first_line, flag_it_breaks, granted_in_both};
use crate::editor_questions::questions;
use crate::exit::Outcome;
use crate::file_picker::file_picker;
use crate::halter_home::sessions_dir;
use crate::keep_awake::AwakeAtWork;
use crate::new_session::{ReadyToStart, ready_to_start};
use crate::notes_setup::granted_values;
use crate::resume::{AskedOfAResume, ReadyToResume, get_ready, recorded_sandbox};
use crate::sandbox_choice::SandboxChoice;
use crate::signals::{Request, Signals, exit_at_once};
use crate::skill_commands::{SkillCommand, offered_skills, skill_commands};
use crate::when_asked_choice::unasked_warning;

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
    let ended = runtime.block_on(serve_editor(Arc::new(args), sessions_dir));
    // A read of standard input that nothing ends would hold up a normal shutdown.
    runtime.shutdown_background();
    ended?.map_err(|error| Outcome::CannotRun(error.to_string()))?;
    Ok(Outcome::Shown(
        "the editor's connection is closed".to_owned(),
    ))
}

/// Serves the editor, whose user's sessions are in `sessions_dir`. The first signal closes every
/// session, and the second exits at once.
async fn serve_editor(
    args: Arc<AcpArgs>,
    sessions_dir: PathBuf,
) -> Result<Result<(), ConnectionError>, Outcome> {
    let mut signals = Signals::listen_with_hang_up().map_err(Outcome::CannotRun)?;
    let (stop, stopped) = oneshot::channel::<()>();
    let mut stop = Some(stop);
    let mut serving = pin!(serve(
        tokio::io::stdin(),
        tokio::io::stdout(),
        env!("CARGO_PKG_VERSION"),
        SystemClock,
        move |opening| open_session(Arc::clone(&args), opening),
        move |folder| earlier_sessions(sessions_dir.clone(), folder),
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

/// What the user should know of a session that has no sandbox where a new one would.
const NO_SANDBOX: &str = "This session runs its commands without a sandbox, as it began, so they \
                          can do anything you can on this machine.";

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

/// A session with all it needs to start, new or opened again.
struct Ready {
    id: String,
    sessions_dir: PathBuf,
    workspace: PathBuf,
    /// Its record so far, and nothing for a new one.
    earlier: Vec<Line>,
    person: PersonAt,
    when_asked: WhenAsked,
    sandbox: SandboxSetting,
    offered: Vec<OfferedSkill>,
    granted: GrantedValues,
    picker: FilePicker<SystemClock>,
    notices: Vec<String>,
    start: Box<dyn FnOnce() -> Result<OpenSessionHandle, SessionError> + Send>,
}

/// Opens a session as the editor asks, with the user's own profile and policy.
async fn open_session(args: Arc<AcpArgs>, opening: Opening) -> Result<OpenedSession, String> {
    // On a thread of its own, so the sessions that run go on meanwhile.
    let ready = tokio::task::spawn_blocking(move || {
        let person = person_in_the_editor(opening.editor, args.person_answers);
        match opening.again {
            None => ready_new(&args, &opening.workspace, person),
            Some(id) => ready_again(&args, &opening.workspace, id, person),
        }
    });
    let ready = ready
        .await
        .map_err(|error| format!("a bug in Halter: {error}"))?
        .map_err(|outcome| outcome.status_and_last_line().1)?;
    let mut notices = ready.notices;
    notices.extend(unasked_warning(ready.when_asked, ready.sandbox).map(str::to_owned));
    let question_warning = question_warning(&ready.person, ready.when_asked, ready.sandbox);
    notices.extend(question_warning.map(str::to_owned));
    let copy = ready.sessions_dir.join(&ready.id).join(SKILLS_FOLDER);
    let tidy = tidy(ready.sessions_dir.clone(), ready.id.clone());
    let handle = match (ready.start)() {
        Ok(handle) => handle,
        Err(error) => {
            tidy.await;
            return Err(Outcome::from(error).status_and_last_line().1);
        }
    };
    // The session's folder holds the copy of its skills once it has started.
    let (skills, uncallable) = skill_commands(&ready.offered, &copy, &ready.granted);
    notices.extend(uncallable);
    let mut awake = AwakeAtWork::default();
    Ok(OpenedSession {
        folder: ready.sessions_dir.join(&ready.id),
        reads_picture: reads_picture(ready.picker),
        id: ready.id,
        handle,
        earlier: ready.earlier,
        notices,
        skills: skills
            .into_iter()
            .map(SkillCommand::for_an_editor)
            .collect(),
        questions: questions(
            &ready.workspace,
            ready.sandbox,
            ready.when_asked,
            ready.person.is_certain(),
        ),
        tidy,
        hears: Box::new(move |event| awake.hears(event)),
    })
}

/// Gets a new session in `workspace` ready to start.
fn ready_new(args: &AcpArgs, workspace: &Path, person: PersonAt) -> Result<Ready, Outcome> {
    let ReadyToStart {
        setup,
        model,
        reviewer,
        notices,
        profile_file: _,
        credentials: _,
        pages: _,
    } = ready_to_start(&args.session, workspace, args.who_answers.given(), person)?;
    let folder = setup.sessions_dir.join(&setup.session_id);
    Ok(Ready {
        picker: file_picker(setup.os_sandbox.as_ref(), &setup.workspace, &folder)?,
        id: setup.session_id.clone(),
        sessions_dir: setup.sessions_dir.clone(),
        workspace: setup.workspace.clone(),
        earlier: Vec::new(),
        person: setup.person.clone(),
        when_asked: setup.when_asked,
        sandbox: setup.sandbox,
        offered: offered_skills(setup.extensions.as_ref()),
        granted: granted_values(setup.os_sandbox.as_ref()),
        notices,
        start: Box::new(move || open(setup, model, reviewer.ok())),
    })
}

/// Gets the earlier session `id` ready to open again for an editor that has the folder
/// `workspace` open. The session keeps its own model and sandbox.
fn ready_again(
    args: &AcpArgs,
    workspace: &Path,
    id: String,
    person: PersonAt,
) -> Result<Ready, Outcome> {
    let sessions_dir =
        sessions_dir(args.session.session_dir.clone()).map_err(Outcome::CannotRun)?;
    let manifest = first_line(&sessions_dir, &id)?;
    let own = Path::new(&manifest.workspace);
    // Its commands change files in its own folder, whichever one the editor shows.
    if real_path(workspace) != own {
        return Err(Outcome::CannotRun(format!(
            "this session works in {}, and your editor has {} open. Open the session from its \
             own folder",
            own.display(),
            workspace.display()
        )));
    }
    if let Some(broken) = flag_it_breaks(&args.session, &manifest) {
        return Err(Outcome::CannotRun(format!(
            "your editor starts Halter with {broken}. You can open it in a terminal with \
             halter --resume {id}"
        )));
    }
    let granted = granted_in_both(&args.session.grant, &manifest);
    let ready = get_ready(
        &sessions_dir,
        AskedOfAResume {
            session_id: &id,
            granted: &granted,
            additions: &BTreeSet::new(),
            when_asked: args.who_answers.given(),
            person,
            decision: None,
            no_checkpoints: args.session.no_checkpoints,
            caps: &args.session.caps,
            page_browser: None,
        },
    )?;
    let mut notices = ready.start_notices();
    let sandbox = recorded_sandbox(&manifest);
    if sandbox == SandboxSetting::Outside && args.session.sandbox != Some(SandboxChoice::Outside) {
        notices.push(NO_SANDBOX.to_owned());
    }
    let offered = ready.offered_skills();
    let ReadyToResume {
        stopped,
        setup,
        model,
        reviewer,
        no_checkpoints: _,
        flag: _,
        extension_notices: _,
        credentials: _,
        pages: _,
    } = ready;
    let folder = sessions_dir.join(&id);
    Ok(Ready {
        picker: file_picker(setup.os_sandbox.as_ref(), own, &folder)?,
        id,
        sessions_dir,
        workspace: own.to_path_buf(),
        earlier: stopped.lines().to_vec(),
        person: setup.person.clone(),
        when_asked: setup.when_asked,
        sandbox,
        offered,
        granted: granted_values(setup.os_sandbox.as_ref()),
        notices,
        start: Box::new(move || reopen(stopped, setup, model, reviewer.ok())),
    })
}

/// Reads the pictures that come with a prompt with `picker`.
fn reads_picture(picker: FilePicker<SystemClock>) -> ReadsPicture {
    let picker = Arc::new(picker);
    Arc::new(move |name, bytes| {
        let picker = Arc::clone(&picker);
        Box::pin(async move {
            let read = picker.pick_from_memory(&name, bytes).await;
            read.map_err(|why| why.to_string())
        })
    })
}

/// `folder` with its links followed, as a session's record names the one it works in. One that
/// can't be followed is left as it is.
fn real_path(folder: &Path) -> PathBuf {
    folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf())
}

/// Clears away what the session `id` leaves behind once it has ended.
fn tidy(sessions_dir: PathBuf, id: String) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async move {
        let tidied = tokio::task::spawn_blocking(move || tidy_closed_session(&sessions_dir, &id));
        // An error is a panic, whose message is on standard error by now.
        let _ = tidied.await;
    })
}

/// The user's earlier sessions that worked in `folder`, or in any folder when there is none.
async fn earlier_sessions(
    sessions_dir: PathBuf,
    folder: Option<PathBuf>,
) -> Result<Vec<EarlierSession>, String> {
    let read = tokio::task::spawn_blocking(move || {
        conversations(&sessions_dir, folder.as_deref().map(real_path).as_deref())
            .map_err(|error| format!("cannot read {}: {error}", sessions_dir.display()))
    });
    let found = read
        .await
        .map_err(|error| format!("a bug in Halter: {error}"))??;
    let sessions = found.into_iter().map(|found| EarlierSession {
        id: found.session_id,
        workspace: found.workspace,
        prompt: found.prompt,
        last_used: found.last_used,
    });
    Ok(sessions.collect())
}
