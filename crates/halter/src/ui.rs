//! The terminal UI: `halter` with no command opens a session that stays open on a full screen,
//! takes prompts one after another, and gives the terminal back as it found it.

mod ansi_text;
mod background;
mod clipboard;
mod code_colours;
mod driver;
mod edit_diff;
mod editor;
mod exit_print;
mod foreground;
mod gate_question;
mod git_branch;
mod glyphs;
mod item_lines;
mod key_list;
mod key_names;
mod layout;
mod outline_lines;
mod pager;
mod reply_text;
#[cfg(test)]
mod sample;
mod screen;
mod selection;
mod settings;
mod short_id;
mod slash_command;
mod state;
mod status_page;
mod step_lines;
mod terminal;
mod theme;

use std::io::{IsTerminal, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use halter_core::clock::{Clock, SystemClock};
use halter_core::session::{Command, Event, OpenSessionHandle, SessionSetup, open as open_session};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::adapter::Adapter;
use crate::environment_names::environment_names;
use crate::exit::{CANCELLED, Outcome};
use crate::gate_environment::gate_environment;
use crate::halter_home::{profile_path, sessions_dir, ui_settings_path};
use crate::os_sandbox::{SandboxPlaces, checked_sandbox, remove_session_temp, workspace_access};
use crate::policy_file::check_policy;
use crate::price_list;
use crate::run::{profile, utc_day};
use halter_core::credential_files::{MOST_ENTRIES_SEARCHED, find as find_credential_files};

use crate::credential_warning::credential_warning;
use crate::grant_warning::grant_warning;
use crate::reviewer_choice::{fallback, hidden_keys, reviewer, same_model_warning};
use crate::sandbox_choice::{sandbox_setting, warn_of_unapplied_settings};
use crate::signals::{Request, STOPPED_AT_ONCE, Signals};
use crate::ui::background::Shade;
use crate::ui::clipboard::Clipboard;
use crate::ui::glyphs::Glyphs;
use crate::ui::screen::Facts;
use crate::ui::state::{Action, State};
use crate::ui::terminal::Mouse;
use crate::ui::theme::ColourSupport;
use crate::when_asked_choice::{Answering, warn_of_allow, when_asked_setting};
use crate::{OpenArgs, build_info};

/// How long to wait for each piece of the terminal's answer about its background. A terminal
/// answers in a few milliseconds, and over ssh in a round trip. One that answers later still has
/// its answer read as typed keys.
const BACKGROUND_WAIT: Duration = Duration::from_secs(1);

/// Opens a session on the full screen and runs it until the user quits or a signal ends it.
pub(crate) fn open(args: OpenArgs) -> Outcome {
    match try_open(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

fn try_open(args: OpenArgs) -> Result<Outcome, Outcome> {
    check_terminal(
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
        std::env::var_os("TERM")
            .as_deref()
            .and_then(|term| term.to_str()),
    )?;
    let profile_file = profile_path(args.profile).map_err(Outcome::CannotRun)?;
    let now = SystemClock.now();
    let (profile, profile_defaults) = profile(
        &profile_file,
        args.model,
        args.base_url,
        &utc_day(now),
        |provider| price_list::newest_in_home(provider, now),
    )?;
    let model = Adapter::new(&profile.model).map_err(Outcome::CannotRun)?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let workspace = args.workspace.canonicalize().unwrap_or(args.workspace);
    let policy = check_policy(&workspace)?;
    let sandbox = sandbox_setting(args.sandbox, &policy)?;
    warn_of_unapplied_settings(sandbox, &policy);
    let when_asked = when_asked_setting(args.when_asked, &policy, Answering::AtTheTerminal)?;
    warn_of_allow(when_asked, sandbox);
    let reviewer = reviewer(
        when_asked,
        &policy,
        fallback(args.when_asked, Answering::AtTheTerminal),
        &utc_day(now),
        |provider| price_list::newest_in_home(provider, now),
    )?;
    // A version 7 id starts with the time, so session folders list in the order they began.
    let session_id = Uuid::now_v7().to_string();
    let session_dir = args.session_dir;
    let sessions_folder = sessions_dir(session_dir.clone()).map_err(Outcome::CannotRun)?;
    let places = SandboxPlaces {
        workspace: &workspace,
        sessions_dir: &sessions_folder,
        session_id: &session_id,
        profile: &profile_file,
        workspace_access: workspace_access(args.read_only),
    };
    let hidden_env = hidden_keys(profile.model.api_key_env.as_ref(), &policy);
    let os_sandbox = checked_sandbox(sandbox, &places, &policy, &hidden_env, &args.grant)?;
    let credential_files = find_credential_files(&workspace, MOST_ENTRIES_SEARCHED);
    // Printed before the screen is taken over, a warning would be hidden at once, so the
    // session shows it as its first notice.
    let mut start_notices =
        credential_warning(&credential_files, &workspace, &policy.hidden, sandbox);
    start_notices
        .extend(same_model_warning(reviewer.as_ref(), &profile.model.id).map(str::to_owned));
    if let Some(sandbox) = &os_sandbox {
        start_notices.extend(grant_warning(sandbox.grants()));
    }
    let mouse = mouse(args.no_mouse);
    let facts = Facts {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        model: profile.model.id.clone(),
        profile: with_home_as_tilde(&profile_file, home.as_deref()),
        folder: with_home_as_tilde(&workspace, home.as_deref()),
        workspace: workspace.clone(),
        branch: git_branch::branch(&workspace),
        session_id: session_id.clone(),
        meter_command: meter_command(&session_id, session_dir.as_deref()),
        window_known: profile.model.window_tokens.is_some(),
        prices_known: profile.price_usd_per_million_tokens.is_some(),
    };
    let setup = SessionSetup {
        profile,
        workspace,
        limits: args.caps.limits(),
        sessions_dir: sessions_folder,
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
        credential_files,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Outcome::CannotRun(format!("cannot start the async runtime: {error}")))?;
    let resume_command = resume_command(&session_id, session_dir.as_deref());
    let temp_of = session_id.clone();
    let print = move |state: &State| print_conversation(state, &session_id, &resume_command);
    let outcome = runtime.block_on(async move {
        let signals = Signals::listen_with_hang_up().map_err(Outcome::CannotRun)?;
        let handle = open_session(setup, model, reviewer).map_err(Outcome::from)?;
        Ok::<_, Outcome>(run_both(handle, signals, facts, start_notices, mouse, print).await)
    });
    runtime.shutdown_background();
    remove_session_temp(&temp_of);
    let outcome = outcome?;
    leave_on_any_signal(&outcome);
    Ok(outcome)
}

/// Prints the conversation into the normal terminal, with the session's totals and the command
/// that carries it on, once the screen has closed.
fn print_conversation(state: &State, session_id: &str, resume_command: &str) {
    if !state.has_prompts() {
        return;
    }
    let width = ratatui::crossterm::terminal::size()
        .map_or(PRINT_WIDTH, |(columns, _)| usize::from(columns));
    let session = exit_print::Session {
        id: session_id,
        resume_command,
    };
    let print = exit_print::exit_print(state, &session, SystemClock.now(), width, &state.colours());
    let mut out = std::io::stdout().lock();
    // A terminal that has gone since the screen closed cannot show the conversation, and the
    // record still holds all of it.
    let _ = out.write_all(print.as_bytes()).and_then(|()| out.flush());
}

/// Makes any signal from here on end Halter with `outcome`, from a thread of its own, since
/// Halter's last line can still wait on a terminal that has stopped reading after the async
/// runtime, which heard the signals until now, has gone.
fn leave_on_any_signal(outcome: &Outcome) {
    let (status, line) = outcome.status_and_last_line();
    let (ready, listening) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
        else {
            return;
        };
        runtime.block_on(async move {
            let Ok(mut signals) = Signals::listen_with_hang_up() else {
                return;
            };
            // The send fails only once the caller stopped waiting, which it never does.
            let _ = ready.send(());
            signals.next().await;
            terminal::give_back_at_once(&line);
            std::process::exit(status.into());
        });
    });
    // Waiting until the signals are heard leaves no moment where one is lost. A thread that
    // could not listen drops its sender, and then there is nothing to wait for.
    let _ = listening.recv();
}

/// Ends Halter with `outcome` after stopping a pager or an editor, without waiting on the
/// terminal, which may have stopped reading.
fn leave_without_waiting(
    outcome: &Outcome,
    open_program: &foreground::OpenProgram,
    editor_file: &Path,
) -> ! {
    stop_open_program(open_program, editor_file);
    let (status, line) = outcome.status_and_last_line();
    terminal::give_back_at_once(&line);
    std::process::exit(status.into());
}

/// Leaves at once on a second signal: stops a pager or an editor that has the terminal, puts
/// the terminal back without waiting on it, and exits with the status of a cancel.
fn exit_at_once_from_the_screen(open_program: &foreground::OpenProgram, editor_file: &Path) -> ! {
    stop_open_program(open_program, editor_file);
    terminal::give_back_at_once(STOPPED_AT_ONCE);
    std::process::exit(CANCELLED.into());
}

/// Stops a pager or an editor that has the terminal, takes the terminal back from it and
/// removes the editor's file, for a way out that does not wait for the screen's thread.
fn stop_open_program(open_program: &foreground::OpenProgram, editor_file: &Path) {
    open_program.stop();
    // A terminal handed to the pager or the editor is not this process's to put back until it
    // is taken again, and one that was never handed cannot be taken.
    let _ = foreground::take_the_terminal_back(std::io::stdin().as_fd());
    // An editor open on the user's text is gone now, and so is the screen's thread that would
    // remove its file. Most often there is no file.
    let _ = std::fs::remove_file(editor_file);
}

/// The command that gives the session its next prompt, with the sessions folder when it was
/// not the default one.
fn resume_command(session_id: &str, session_dir: Option<&Path>) -> String {
    with_session_dir(format!("halter resume {session_id} \"...\""), session_dir)
}

/// The command that prints the session's meter, with the sessions folder when it was not the
/// default one.
fn meter_command(session_id: &str, session_dir: Option<&Path>) -> String {
    with_session_dir(format!("halter meter {session_id}"), session_dir)
}

/// The command with `--session-dir` and the folder added, when there is one.
fn with_session_dir(mut command: String, session_dir: Option<&Path>) -> String {
    if let Some(folder) = session_dir {
        command.push_str(" --session-dir ");
        command.push_str(&shell_word(&folder.display().to_string()));
    }
    command
}

/// A word as a shell reads it back: as it is when it holds only plain characters, and else in
/// single quotes.
fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "/._-+=:,@%".contains(character));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// The width the conversation is printed at when the terminal does not say its own.
const PRINT_WIDTH: usize = 100;

/// Refuses to open the screen without a terminal on both standard input and output, or on a
/// terminal that cannot draw one.
fn check_terminal(both_terminals: bool, term: Option<&str>) -> Result<(), Outcome> {
    if both_terminals && term != Some("dumb") {
        return Ok(());
    }
    Err(Outcome::CannotRun(
        "halter needs a terminal that can draw a full screen; for scripts, use halter run"
            .to_owned(),
    ))
}

/// A path with the home folder at its start written as `~`, as a person writes it.
fn with_home_as_tilde(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The command in the first of `variables` that is set to more than blanks, or `default`.
fn user_command(variables: &[&str], default: &str) -> String {
    variables
        .iter()
        .filter_map(|variable| std::env::var(variable).ok())
        .find(|command| !command.trim().is_empty())
        .unwrap_or_else(|| default.to_owned())
}

/// Waits off the async thread for the screen's thread to end, sets `known` to Halter's outcome,
/// then gives the terminal back and hands what the screen showed last to `print` when the
/// session and the screen both closed cleanly. Giving back and printing wait on a terminal that
/// may have stopped reading, so a signal can still be heard meanwhile, and `known` says how to
/// end then.
fn close_screen(
    screen_thread: thread::JoinHandle<std::io::Result<State>>,
    finished: Result<(), Outcome>,
    known: Arc<OnceLock<Outcome>>,
    print: impl FnOnce(&State) + Send + 'static,
) -> tokio::task::JoinHandle<Outcome> {
    tokio::task::spawn_blocking(move || {
        let closed = closed_with(finished, screen_thread.join());
        let outcome = outcome_of(&closed);
        // Set only here, so it is always empty before.
        let _ = known.set(outcome.clone());
        terminal::give_back();
        // A session that failed has no conversation worth carrying on, so nothing is printed.
        if let Ok(state) = &closed {
            print(state);
        }
        outcome
    })
}

/// Who gets the mouse: the terminal when `--no-mouse` was given, the screen otherwise.
fn mouse(no_mouse: bool) -> Mouse {
    if no_mouse {
        Mouse::LeftToTerminal
    } else {
        Mouse::Taken
    }
}

/// Halter's outcome, from what the screen showed last or the failure that ended it.
fn outcome_of(closed: &Result<State, Outcome>) -> Outcome {
    match closed {
        Ok(state) if state.has_prompts() => Outcome::Shown("session closed".to_owned()),
        Ok(_) => Outcome::Shown("session closed with no prompt".to_owned()),
        Err(outcome) => outcome.clone(),
    }
}

/// What the screen needs from this machine to hand the terminal to other programs, keep
/// settings and copy text.
fn handover(
    mouse: Mouse,
    open_program: Arc<foreground::OpenProgram>,
    editor_file: PathBuf,
) -> driver::Handover {
    driver::Handover {
        open_program,
        editor: user_command(&["VISUAL", "EDITOR"], editor::DEFAULT_EDITOR),
        editor_file,
        mouse,
        pager: user_command(&["PAGER"], pager::DEFAULT_PAGER),
        settings_file: ui_settings_path(),
        clipboard: Clipboard::for_this_machine(std::env::consts::OS, |name| {
            std::env::var(name).ok()
        }),
    }
}

/// Runs the screen on a thread of its own and the session on this one, until the session has
/// ended, then gives the terminal back and hands what the screen showed last to `print`.
/// Returns Halter's outcome.
///
/// Each signal closes the session; a second one exits at once. Once the session has closed,
/// every signal ends Halter with its outcome without waiting on the terminal, since giving it
/// back and printing wait on a terminal that may have stopped reading.
async fn run_both(
    mut handle: OpenSessionHandle,
    mut signals: Signals,
    facts: Facts,
    start_notices: Vec<String>,
    mouse: Mouse,
    print: impl FnOnce(&State) + Send + 'static,
) -> Outcome {
    let variable = |name| std::env::var(name).ok();
    let colour_support = ColourSupport::from_environment(
        variable("NO_COLOR").as_deref(),
        variable("COLORTERM").as_deref(),
        variable("TERM").as_deref(),
    );
    let glyphs = Glyphs::from_locale(
        variable("LC_ALL").as_deref(),
        variable("LC_CTYPE").as_deref(),
        variable("LANG").as_deref(),
    );
    // Asked for whatever the theme, so a later /theme auto has the answer. The screen's other
    // settings, the mouse above all, come after, so nothing else is reported meanwhile.
    let background = match colour_support {
        ColourSupport::Full => terminal::ask_background(BACKGROUND_WAIT),
        ColourSupport::Sixteen | ColourSupport::None => Shade::default(),
    };
    let mut screen = match terminal::take_over(mouse) {
        Ok(screen) => screen,
        Err(error) => return Outcome::CannotRun(format!("cannot set up the terminal: {error}")),
    };
    let (events, screen_events) = std_mpsc::channel::<Event>();
    let (screen_actions, mut actions) = mpsc::channel::<Action>(16);
    let keys = key_names::this_machine();
    let open_program = Arc::new(foreground::OpenProgram::default());
    let editor_file = editor_file(&std::env::temp_dir(), &facts.session_id);
    let handover = handover(mouse, Arc::clone(&open_program), editor_file.clone());
    let (settings, settings_problem) = match &handover.settings_file {
        Ok(path) => settings::read(path),
        Err(_) => (settings::Settings::default(), None),
    };
    let screen_thread = thread::spawn(move || {
        let mut state = State::new();
        state.use_settings(settings, settings_problem);
        state.add_notices(start_notices);
        state.colour_support = colour_support;
        state.background = background;
        state.glyphs = glyphs;
        state.clicks = mouse == Mouse::Taken;
        let ran = driver::run_screen(
            &mut screen,
            &mut state,
            &facts,
            &keys,
            &handover,
            &SystemClock,
            &screen_events,
            &screen_actions,
        );
        // Dropping the library's terminal shows the cursor and prints when that fails, and a
        // print to a terminal that has gone panics. `give_back` shows the cursor on every way
        // out, so the drop is skipped. The process ends soon after, which frees the memory.
        std::mem::forget(screen);
        ran.map(|()| state)
    });
    loop {
        tokio::select! {
            event = handle.events.recv() => match event {
                Some(event) => {
                    // The screen may have failed already, and then nobody draws the event.
                    let _ = events.send(event);
                }
                None => break,
            },
            action = actions.recv() => {
                let command = session_command(action);
                // The send fails only once the session has ended, and then its events close.
                let _ = handle.commands.send(command).await;
            }
            request = signals.next() => match request {
                Request::Cancel => {
                    // The screen's thread waits for an open pager or editor, and must see the end.
                    open_program.stop();
                    let _ = handle.commands.send(Command::Close).await;
                }
                Request::ExitAtOnce => exit_at_once_from_the_screen(&open_program, &editor_file),
            },
        }
    }
    drop(events);
    let finished = handle.finish().await.map_err(Outcome::from);
    // Until the screen's thread has ended, the session's outcome is all that is known.
    let session_outcome = match &finished {
        Ok(()) => Outcome::Shown("session closed".to_owned()),
        Err(outcome) => outcome.clone(),
    };
    let known = Arc::new(OnceLock::new());
    tokio::select! {
        closed = close_screen(screen_thread, finished, Arc::clone(&known), print) => {
            closed.unwrap_or_else(|_| Outcome::Bug("the closing thread panicked".to_owned()))
        }
        // The session has closed, so no signal from here changes its outcome: it only asks
        // not to wait on the terminal.
        _ = signals.next() => {
            let outcome = known.get().unwrap_or(&session_outcome);
            leave_without_waiting(outcome, &open_program, &editor_file)
        }
    }
}

/// What the screen showed last, or the outcome of a session or a screen that failed.
fn closed_with(
    finished: Result<(), Outcome>,
    screen: thread::Result<std::io::Result<State>>,
) -> Result<State, Outcome> {
    match (finished, screen) {
        (Err(outcome), _) => Err(outcome),
        (Ok(()), Err(_)) => Err(Outcome::Bug("the screen's thread panicked".to_owned())),
        // A terminal that fails has most often gone, as when its window was closed. The
        // session closed as it does on a hang-up, so this is no failure of the session.
        (Ok(()), Ok(Err(error))) => Err(Outcome::Shown(format!(
            "session closed, since the terminal could no longer be used: {error}"
        ))),
        (Ok(()), Ok(Ok(state))) => Ok(state),
    }
}

/// The file a message is written in with the user's editor, in the temporary folder `temp`.
/// It is made absolute, since the editor starts in another folder than Halter and would
/// otherwise open a different file from a relative `TMPDIR`.
fn editor_file(temp: &Path, session_id: &str) -> PathBuf {
    let file = temp.join(format!("halter-{session_id}.md"));
    // Only an empty path has no absolute form, and this one ends in a file name.
    std::path::absolute(&file).unwrap_or(file)
}

/// What the screen's `action` asks of the session. A screen that has gone ends the session as a
/// quit does.
fn session_command(action: Option<Action>) -> Command {
    match action {
        Some(Action::Send(text)) => Command::Message(text),
        Some(Action::Cancel) => Command::Cancel,
        Some(Action::Decide { call_id, decision }) => Command::Decide { call_id, decision },
        Some(Action::Quit) | None => Command::Close,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_screen_action_asks_the_session_for_its_own_command() {
        use halter_core::approval::Decision;

        for decision in [Decision::Allowed, Decision::Refused] {
            assert_eq!(
                session_command(Some(Action::Decide {
                    call_id: "call_7".to_owned(),
                    decision,
                })),
                Command::Decide {
                    call_id: "call_7".to_owned(),
                    decision,
                }
            );
        }
        assert_eq!(
            session_command(Some(Action::Send("more".to_owned()))),
            Command::Message("more".to_owned())
        );
        assert_eq!(session_command(Some(Action::Cancel)), Command::Cancel);
        assert_eq!(session_command(Some(Action::Quit)), Command::Close);
        assert_eq!(session_command(None), Command::Close);
    }

    #[test]
    fn the_editors_file_is_absolute_from_a_relative_temporary_folder() {
        let file = editor_file(Path::new("tmp"), "s1");
        assert!(file.is_absolute(), "{}", file.display());
        assert!(file.ends_with("tmp/halter-s1.md"));
    }

    #[test]
    fn the_outcome_says_whether_the_session_had_a_prompt_and_keeps_a_failure() {
        assert_eq!(
            outcome_of(&Ok(State::new())),
            Outcome::Shown("session closed with no prompt".to_owned())
        );
        let failed = Outcome::Bug("the screen's thread panicked".to_owned());
        assert_eq!(outcome_of(&Err(failed.clone())), failed);
    }

    #[test]
    fn the_screen_needs_two_terminals_that_can_draw() {
        assert!(check_terminal(true, Some("xterm-256color")).is_ok());
        assert!(check_terminal(true, None).is_ok());
        assert!(check_terminal(false, Some("xterm-256color")).is_err());
        assert!(check_terminal(true, Some("dumb")).is_err());
    }

    #[test]
    fn the_resume_command_names_a_sessions_folder_that_is_not_the_default() {
        assert_eq!(
            resume_command("0193f2a1", None),
            "halter resume 0193f2a1 \"...\""
        );
        assert_eq!(
            resume_command("0193f2a1", Some(Path::new("/tmp/my sessions"))),
            "halter resume 0193f2a1 \"...\" --session-dir '/tmp/my sessions'"
        );
        assert_eq!(
            resume_command("0193f2a1", Some(Path::new("runs/it's"))),
            r#"halter resume 0193f2a1 "..." --session-dir 'runs/it'\''s'"#
        );
        assert_eq!(
            resume_command("0193f2a1", Some(Path::new("runs-2.d/x"))),
            "halter resume 0193f2a1 \"...\" --session-dir runs-2.d/x"
        );
    }

    #[test]
    fn the_meter_command_names_a_sessions_folder_that_is_not_the_default() {
        assert_eq!(meter_command("0193f2a1", None), "halter meter 0193f2a1");
        assert_eq!(
            meter_command("0193f2a1", Some(Path::new("/tmp/my sessions"))),
            "halter meter 0193f2a1 --session-dir '/tmp/my sessions'"
        );
    }

    #[test]
    fn a_path_under_home_starts_with_a_tilde() {
        let home = Path::new("/home/example");
        assert_eq!(
            with_home_as_tilde(Path::new("/home/example/code/dates"), Some(home)),
            "~/code/dates"
        );
        assert_eq!(with_home_as_tilde(home, Some(home)), "~");
        assert_eq!(
            with_home_as_tilde(Path::new("/srv/dates"), Some(home)),
            "/srv/dates"
        );
        assert_eq!(
            with_home_as_tilde(Path::new("/srv/dates"), None),
            "/srv/dates"
        );
    }
}
