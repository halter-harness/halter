//! `halter acp`: lets an editor run Halter over the Agent Client Protocol.

use std::path::PathBuf;
use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError};

use halter_acp::{ConnectionError, NewSession, serve};
use halter_core::clock::SystemClock;
use halter_core::session::open;
use tokio::sync::oneshot;

use crate::AcpArgs;
use crate::closed_session::tidy_closed_session;
use crate::exit::Outcome;
use crate::halter_home::sessions_dir;
use crate::new_session::{ReadyToStart, ready_to_start};
use crate::sandbox_choice::unapplied_warning;
use crate::signals::{Request, Signals, exit_at_once};
use crate::when_asked_choice::{Answering, allow_warning};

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
        move |workspace| new_session(Arc::clone(&args), workspace, Arc::clone(&opened)),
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

/// Opens a session in `workspace`, with the user's own profile and policy.
async fn new_session(
    args: Arc<AcpArgs>,
    workspace: PathBuf,
    opened: Arc<Mutex<Vec<String>>>,
) -> Result<NewSession, String> {
    // On a thread of its own, so the sessions that run go on meanwhile.
    let ready = tokio::task::spawn_blocking(move || {
        ready_to_start(
            &args.session,
            &workspace,
            args.when_asked,
            Answering::InAnEditor,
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
    notices.extend(unapplied_warning(setup.sandbox, &setup.policy));
    notices.extend(allow_warning(setup.when_asked, setup.sandbox).map(str::to_owned));
    let id = setup.session_id.clone();
    opened
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(id.clone());
    let handle = open(setup, model, reviewer)
        .map_err(|error| Outcome::from(error).status_and_last_line().1)?;
    Ok(NewSession {
        id,
        handle,
        notices,
    })
}
