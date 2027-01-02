//! The terminal UI: `halter` with no command opens a session that stays open on a full screen,
//! takes prompts one after another, and gives the terminal back as it found it.

mod ansi_text;
mod background;
mod branch_watch;
mod cache_time;
mod changes_page;
pub(crate) mod checkpoint_words;
mod clipboard;
mod clipboard_picture;
mod closing_page;
mod code_colours;
mod columns;
mod comment_rows;
pub(crate) mod copy_question;
mod credential_question;
mod cut_off_bar;
mod desktop_opener;
pub(crate) mod download_words;
mod driver;
mod dropped_files;
mod edit_diff;
mod editor;
mod end_block;
mod exit_print;
mod failure_reason;
mod file_answers;
pub(crate) mod file_differences;
mod file_list;
mod first_start;
pub(crate) mod folder_question;
mod foreground;
pub(crate) mod gate_question;
mod git_branch;
mod glyphs;
mod helpers_page;
mod inline_text;
mod inspection_page;
pub(crate) mod install_question;
pub(crate) mod item_lines;
mod item_shape;
mod items;
mod job_output;
mod job_words;
mod jobs_page;
mod key_hints;
mod key_list;
mod key_names;
mod key_question;
mod layout;
mod listed_helpers;
mod listed_jobs;
mod long_pastes;
mod mode_switch;
mod model_facts;
pub(crate) mod model_page;
mod model_wait;
mod named_files;
mod named_rows;
pub(crate) mod note_words;
mod notes_page;
mod outside_source;
pub(crate) mod page_browser;
mod page_copy;
mod page_server;
mod pager;
mod pages_page;
mod part_answers;
mod part_title;
mod picture_viewer;
pub(crate) mod push_question;
mod read_rows;
mod reply_table;
mod reply_text;
mod report_page;
mod rewind_menu;
mod rewind_page;
mod rewind_receipt;
mod run_parts;
#[cfg(test)]
pub(crate) mod sample;
mod screen;
#[cfg(test)]
mod screen_fixture;
mod selection;
mod session_picker;
mod settings;
pub(crate) mod settings_page;
mod short_id;
pub(crate) mod slash_command;
mod small_file;
mod state;
mod status_page;
mod step_display_example;
mod step_files;
pub(crate) mod step_lines;
mod step_row;
mod terminal;
pub(crate) mod theme;
mod to_open;
mod tool_question;
mod web_question;
mod wrapped_runs;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{IsTerminal, Write};
use std::mem::ManuallyDrop;
use std::ops::ControlFlow;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::thread;
use std::time::Duration;

use halter_core::added_tool::AddedTool;
use halter_core::advisor::ASK_ADVISOR;
use halter_core::approval::Decision;
use halter_core::changed_profile::ChangedProfile;
use halter_core::clock::{Clock, SystemClock};
use halter_core::credential_files::{self, MOST_ENTRIES_SEARCHED};
use halter_core::event::{Line, SessionChange};
use halter_core::extensions::OfferedSkill;
use halter_core::grant::GrantedValues;
use halter_core::helper::{Helper, SharedModel};
use halter_core::hook::Hook;
use halter_core::manifest::Manifest;
use halter_core::model_list::{ModelList, UsedModel};
use halter_core::person_at::PersonAt;
use halter_core::policy::{Policy, USER_POLICY_FILE};
use halter_core::profile::{ModelSettings, Profile};
use halter_core::proxy::public_hosts::PublicHosts;
use halter_core::record::{in_use, read_lines};
use halter_core::resume::reopen;
use halter_core::reviewer::Reviewer;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::saved_model::{Saved, save_model};
use halter_core::session::{
    Command, OpenSessionHandle, SessionError, open as open_session, switched_since_opened,
};
use halter_core::session_checkpoints::CheckpointSetup;
use halter_core::session_list::{SessionList, last_prompt, sessions_of};
use halter_core::session_skills::SessionSkill;
use halter_core::skills::SKILLS_FOLDER;
use halter_core::tool_word::ToolWord;
use halter_core::when_asked::WhenAsked;
use jiff::Timestamp;
use tokio::runtime::{Handle, Runtime};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::OpenArgs;
use crate::adapter::{Adapter, ForSession};
use crate::additions::{self, Addition, now_here};
use crate::closed_session::tidy_closed_session;
use crate::credentials::Credentials;
use crate::earlier_session::{first_line, flag_it_breaks, granted_in_both, is_read_only};
use crate::exit::{CANCELLED, Outcome};
use crate::github_grant::finish_renewals;
use crate::halter_home::{
    ProfilePlace, halter_home, home_folder, profile_path, sessions_dir, ui_settings_path,
};
use crate::held_prompts::HeldPrompts;
use crate::hub_work::HubWork;
use crate::inspector_setup::inspector_of;
use crate::keep_awake::AwakeAtWork;
use crate::kept_model::keep_for_new_sessions;
use crate::listed_hooks::session_hooks;
use crate::model_change::{OpensWith, check_change, make_change, words_on_the_same_model};
use crate::model_choices::{Picked, PickedFor};
use crate::models_here::models_here;
use crate::new_session::{ReadyToStart, absolute_workspace, ready_to_start};
use crate::notes_setup::granted_values;
use crate::os_sandbox::clear_left_stand_ins;
use crate::policy_file::check_policy;
use crate::policy_settings::PolicySettings;
use crate::project_notes::ProjectNotes;
use crate::resume::{AskedOfAResume, ReadyToResume, get_ready, recorded_sandbox};
use crate::reviewer_choice::reviewer_warnings;
use crate::sandbox_choice::sandbox_setting;
use crate::show_setup::Pages;
use crate::signals::{Request, STOPPED_AT_ONCE, Signals};
use crate::skill_commands::{SkillCommand, offered_skills, skill_commands};
use crate::skills_here::SkillsHere;
use crate::stored_keys::stored_keys;
use crate::ui::background::Shade;
use crate::ui::branch_watch::BranchWatch;
use crate::ui::clipboard::Clipboard;
use crate::ui::credential_question::{Answered, CredentialQuestion};
use crate::ui::driver::News;
use crate::ui::file_answers::{FileAnswers, FileWork, MessageFiles};
use crate::ui::first_start::{FirstStart, Machine};
use crate::ui::glyphs::Glyphs;
use crate::ui::mode_switch::ReadyReviewer;
use crate::ui::model_facts::ModelFacts;
use crate::ui::page_browser::PageBrowser;
use crate::ui::screen::Facts;
use crate::ui::session_picker::{LeavesTo, Picker};
use crate::ui::settings::StepTitles;
use crate::ui::settings_page::{InForce, WaitForModel};
use crate::ui::state::{Action, Activity, InspectorModel, State};
use crate::ui::terminal::Mouse;
use crate::ui::theme::ColourSupport;
use crate::when_asked_choice::{WhoAnswers, unasked_warning, warn_of_unasked};

/// How long to wait for each piece of the terminal's answer about its background. A terminal
/// answers in a few milliseconds, and over ssh in a round trip. One that answers later still has
/// its answer read as typed keys.
const BACKGROUND_WAIT: Duration = Duration::from_secs(1);

/// What it says when its commands can do more than those of the session before it.
const NO_LONGER_READ_ONLY: &str = "The session before this one was read-only. This one can change \
                                   files.";

/// What it says when the sandbox of the session before it is not around its commands.
const NO_LONGER_IN_THE_SANDBOX: &str = "The session before this one ran its commands in a sandbox. \
                                        This one has none, so they can do anything you can on \
                                        this machine.";

/// Opens a session on the full screen and runs it until the user quits or a signal ends it.
pub(crate) fn open(args: OpenArgs) -> Outcome {
    match try_open(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

fn try_open(mut args: OpenArgs) -> Result<Outcome, Outcome> {
    check_terminal(
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
        std::env::var_os("TERM")
            .as_deref()
            .and_then(|term| term.to_str()),
    )?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Outcome::CannotRun(format!("cannot start the async runtime: {error}")))?;
    let resume = args.resume.take();
    let again = |session_id: &str| {
        ready_again(
            &args,
            session_id,
            &args.session.grant,
            &BTreeSet::new(),
            None,
        )
    };
    let (opening, taken) = match resume {
        None => {
            let first = match pick_first_model(&args, &runtime)? {
                FirstModel::IsSet => None,
                FirstModel::Picked(taken) => Some(*taken),
                FirstModel::Missing => return Ok(Outcome::Shown(NOTHING_OPENED.to_owned())),
            };
            let mut taken = ask_about_credentials(&args, &runtime, first)?;
            let ready = || ready_new(&args, &args.workspace);
            let signals = taken.as_mut().map(|taken| &mut taken.signals);
            let opening = get_ready_on(&runtime, signals, ready)?;
            (opening, taken)
        }
        Some(Some(session_id)) => (get_ready_on(&runtime, None, || again(&session_id))?, None),
        Some(None) => match pick_session(&args, &runtime)? {
            (Some(session_id), mut taken) => {
                let ready = || again(&session_id);
                let opening = get_ready_on(&runtime, Some(&mut taken.signals), ready)?;
                (opening, Some(taken))
            }
            (None, _) => return Ok(Outcome::Shown(NOTHING_OPENED.to_owned())),
        },
    };
    let in_force = &opening.shown.facts.in_force;
    warn_of_unasked(in_force.when_asked, in_force.sandbox);
    show(opening, taken, args, runtime)
}

/// A session ready to start, with what the screen says about it.
struct Opening {
    /// Starts the session. It is called inside the async runtime.
    start: Box<dyn FnOnce() -> Result<OpenSessionHandle, SessionError> + Send>,
    shown: Shown,
    begins: Begins,
    /// The skills that commands can read, which the user can call: line 0's, without those that
    /// were taken away since.
    offered: Vec<OfferedSkill>,
    /// The credentials the session is granted.
    granted: GrantedValues,
    /// Finds and reads the files that a message names.
    files: FileAnswers,
}

impl Opening {
    /// Starts the session, or says why it can't start and leaves nothing of it behind.
    fn start(self) -> Result<Started, Outcome> {
        let Opening {
            start,
            mut shown,
            mut begins,
            offered,
            granted,
            files,
        } = self;
        let skills_copy = sessions_dir(shown.session_dir.clone())
            .map_err(Outcome::CannotRun)?
            .join(&shown.facts.session_id)
            .join(SKILLS_FOLDER);
        match start() {
            Ok(handle) => {
                // The session's folder holds the copy of its skills once it has started.
                let (skills, uncallable) = skill_commands(&offered, &skills_copy, &granted);
                begins.start_notices.extend(uncallable);
                begins
                    .start_notices
                    .retain(|warning| !shown.warned.contains(warning));
                shown.warned.extend_from_slice(&begins.start_notices);
                if matches!(begins.before, Before::Nothing) {
                    shown.began_with.clone_from(&begins.in_place_of);
                }
                Ok(Started {
                    handle,
                    shown,
                    begins,
                    skills,
                    files,
                })
            }
            Err(error) => {
                shown.tidy();
                Err(error.into())
            }
        }
    }

    /// Leaves the session without showing it, and no folder of it behind.
    async fn give_up(self) {
        match &self.begins.before {
            Before::Nothing => {
                // This holds what the session runs in.
                drop(self.start);
                self.shown.tidy();
            }
            // Only a session that starts records the torn last line that was cut off. It also ends a
            // rewind that was cut off, and runs nothing of the prompt's.
            Before::Earlier(_) | Before::Same(_) => {
                if let Ok(started) = self.start() {
                    started.close().await;
                }
            }
        }
    }
}

/// A session that has started, which the screen shows next.
struct Started {
    handle: OpenSessionHandle,
    shown: Shown,
    begins: Begins,
    /// The skills the user can call.
    skills: Vec<SkillCommand>,
    /// Finds and reads the files that a message names.
    files: FileAnswers,
}

impl Started {
    /// Closes the session before the screen has shown it.
    async fn close(mut self) {
        // The send fails only once the session has ended, which is what it asks for.
        let _ = self.handle.commands.send(Command::Close).await;
        while self.handle.events.recv().await.is_some() {}
        // No prompt has run in it, so there is nothing a failure could have lost.
        let _ = self.handle.finish().await;
        self.shown.tidy();
    }
}

/// What the screen says about a session for as long as it is open, and what closing it needs.
struct Shown {
    /// What the header and the start table say.
    facts: Facts,
    /// The sessions folder, when it is not the default one.
    session_dir: Option<PathBuf>,
    /// Whether the session can only read the project.
    read_only: bool,
    /// The warnings it was shown with, which are not given again when it is given more.
    warned: Vec<String>,
    /// What a new session said first, which it says again when it opens again before a prompt.
    began_with: Vec<String>,
    /// The model it goes by.
    model: ModelSettings,
    /// What inspects its work when the user asks, or why nothing can.
    inspector: Result<Helper, String>,
    /// The client that can write titles for the parts of the work, or none when its model can't.
    title_model: Option<SharedModel>,
    /// What opens its pages, when it can show some. It goes on when the session is opened again, so
    /// the pages in the browser do too.
    page_browser: Option<Arc<PageBrowser>>,
}

impl Shown {
    /// The session's model as used at `now`.
    fn used_model(&self, now: Timestamp) -> UsedModel {
        let model = self.model.clone();
        UsedModel {
            id: model.id,
            provider: model.provider,
            base_url: model.base_url,
            api_key_env: model.api_key_env,
            file_sha256: model.file_sha256,
            effort: model.effort,
            last_used: now,
        }
    }

    /// Watches the branch of the session's workspace for a switch.
    fn branch_watch(&self) -> BranchWatch<SystemClock> {
        let facts = &self.facts;
        BranchWatch::new(&facts.workspace, facts.branch.clone(), SystemClock)
    }

    fn limits(&self) -> Limits {
        Limits {
            read_only: self.read_only,
            sandbox: self.facts.in_force.sandbox,
        }
    }
}

/// What holds a session's commands back.
#[derive(Clone, Copy)]
struct Limits {
    /// Whether they can only read the project.
    read_only: bool,
    /// What is around them.
    sandbox: SandboxSetting,
}

impl Limits {
    /// A sentence for each of these limits that `now` doesn't have.
    fn lifted_in(self, now: Limits) -> impl Iterator<Item = &'static str> {
        let writes = self.read_only && !now.read_only;
        let unboxed = self.sandbox == SandboxSetting::Os && now.sandbox == SandboxSetting::Outside;
        [
            writes.then_some(NO_LONGER_READ_ONLY),
            unboxed.then_some(NO_LONGER_IN_THE_SANDBOX),
        ]
        .into_iter()
        .flatten()
    }
}

/// What a session holds as the screen begins to show it.
enum Before {
    /// Nothing, since it is new.
    Nothing,
    /// The record so far of an earlier session.
    Earlier(Vec<Line>),
    /// The record so far of the session that the screen showed until now.
    Same(Vec<Line>),
}

/// What the screen takes over as it begins to show a session.
struct Begins {
    /// What to know about it beside the session it takes the place of, a sentence or two each.
    in_place_of: Vec<String>,
    /// Warnings found before the session started, which the screen shows first.
    start_notices: Vec<String>,
    /// Why it takes no prompt yet.
    held: Option<HeldPrompts>,
    /// What there is to show of it already.
    before: Before,
    /// The user's notes about the project, or why there is nowhere to keep them.
    notes: Result<ProjectNotes, String>,
    /// The pages of the project, or none when it can show none.
    pages: Option<Pages>,
    /// Its public hosts, or none when it runs without Halter's sandbox.
    public_hosts: Option<PublicHosts>,
    /// Its place for skills, or none when it has none.
    skills: Option<SkillsHere>,
    /// The hooks it was given.
    hooks: Vec<Hook>,
    /// The credentials that its servers and its search get.
    credentials: Credentials,
}

impl Shown {
    /// Tidies up after the session, which has closed.
    fn tidy(&self) {
        if let Ok(folder) = sessions_dir(self.session_dir.clone()) {
            tidy_closed_session(&folder, &self.facts.session_id);
        }
    }
}

/// What a screen before the session's found out and took hold of, which the session's screen
/// goes on with.
struct Taken {
    /// The signals, listened to since before that screen, so none goes unheard between the two.
    signals: Signals,
    /// What the terminal can show.
    looks: Looks,
    /// The download that the user began there, and what else runs of such work.
    hub: HubWork,
}

/// What the terminal can show, and its background.
#[derive(Debug, Clone, Copy)]
struct Looks {
    colour_support: ColourSupport,
    glyphs: Glyphs,
    background: Shade,
}

impl Looks {
    /// Reads what the environment says of the terminal and asks the terminal for its
    /// background, which leaves raw mode on for the screen to be taken over at once.
    fn ask() -> Looks {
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
        // Asked for whatever the theme, so a later /theme auto has the answer. The screen's
        // other settings, the mouse above all, come after, so nothing else is reported
        // meanwhile.
        let background = match colour_support {
            ColourSupport::Full => terminal::ask_background(BACKGROUND_WAIT),
            ColourSupport::Sixteen | ColourSupport::None => Shade::default(),
        };
        Looks {
            colour_support,
            glyphs,
            background,
        }
    }
}

/// Lets the user pick one of the workspace's sessions on a full-screen list, and gives the
/// terminal back. Returns the session's id, or none when they left without picking one or a
/// signal closed the list. Fails when there is no session to pick.
fn pick_session(args: &OpenArgs, runtime: &Runtime) -> Result<(Option<String>, Taken), Outcome> {
    let workspace = absolute_workspace(&args.workspace);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let folder = with_home_as_tilde(&workspace, home.as_deref());
    let sessions_folder =
        sessions_dir(args.session.session_dir.clone()).map_err(Outcome::CannotRun)?;
    let list = sessions_of(&sessions_folder, &workspace).map_err(|error| {
        Outcome::CannotRun(format!(
            "cannot list the sessions in {}: {error}",
            sessions_folder.display()
        ))
    })?;
    if list.sessions.is_empty() {
        return Err(Outcome::CannotRun(no_sessions(&folder, &list)));
    }
    let mut list = Picker::new(list, folder, LeavesTo::TheShell);
    before_the_session(runtime, None, move |screen, look, stopping| {
        // A lock that can't be tried is no reason to refuse here: opening the session says
        // what is wrong with it.
        let in_use = |session_id: &str| in_use(&sessions_folder, session_id).unwrap_or(false);
        list.run(screen, look, &SystemClock, in_use, &stopping.stop)
    })
}

/// What a new session has its model from.
enum FirstModel {
    /// Its profile file, or a flag.
    IsSet,
    /// The profile file that was made for the model the user picked.
    Picked(Box<Taken>),
    /// Nothing, since the user picked none.
    Missing,
}

/// Lets the user pick the first model when they have no profile file yet, and makes the file for
/// it. A flag that names a file or a model is theirs to put right, so it leads to no question.
fn pick_first_model(args: &OpenArgs, runtime: &Runtime) -> Result<FirstModel, Outcome> {
    let place = ProfilePlace::of(&args.session).map_err(Outcome::CannotRun)?;
    let Some(file) = place.saves_to().filter(|file| is_missing(file)) else {
        return Ok(FirstModel::IsSet);
    };
    let file = file.to_owned();
    let workspace = absolute_workspace(&args.workspace);
    let policy = check_policy(&workspace)?;
    let only_local = policy.only_local;
    let setting = sandbox_setting(args.session.sandbox, &policy)?;
    let folder = with_home_as_tilde(&workspace, home_folder().as_deref());
    let has_cost_cap = args.session.caps.max_cost_usd.is_some();
    let handle = runtime.handle().clone();
    let (picked, taken) = before_the_session(runtime, None, move |screen, look, stopping| {
        let machine = Machine {
            find: || {
                let now = SystemClock.now();
                models_here(&handle, &[], setting, Some(&place), only_local, now)
            },
            store: stored_keys(setting),
            setting,
            has_cost_cap,
            runtime: &handle,
        };
        let found = (machine.find)();
        let mut start = FirstStart::new(folder, found);
        let picked = start.run(screen, look, &SystemClock, &machine, &stopping.stop)?;
        Ok(picked.map(|picked| (picked, start.into_downloads())))
    })?;
    let Some((picked, hub)) = picked else {
        return Ok(FirstModel::Missing);
    };
    runtime.block_on(save_first_model(*picked, &file))?;
    Ok(FirstModel::Picked(Box::new(Taken { hub, ..taken })))
}

/// Whether there is no `file`. One that can't be looked at is there for a session to complain of.
fn is_missing(file: &Path) -> bool {
    matches!(file.try_exists(), Ok(false))
}

/// Makes the model of `picked` the one of new sessions, in the profile `file`.
pub(crate) async fn save_first_model(picked: Picked, file: &Path) -> Result<(), Outcome> {
    let not_saved = |why: String| Outcome::CannotRun(format!("the model was not saved: {why}"));
    if let Some(server) = picked.agreed {
        let home = halter_home().map_err(Outcome::CannotRun)?;
        let added = ModelList::add_server(&home, server, &SystemClock).await;
        added.map_err(|why| not_saved(why.to_string()))?;
    }
    let saved = save_model(file, &picked.profile, picked.window_tokens, &SystemClock).await;
    saved.map(drop).map_err(|why| not_saved(why.to_string()))
}

/// Asks what commands may read of the files with credentials in the workspace, where the user has
/// not answered for one, and saves the answer in their policy file. Goes on with what a screen before
/// it had `taken` hold of, and returns what the next one goes on with. Fails when the user left.
fn ask_about_credentials(
    args: &OpenArgs,
    runtime: &Runtime,
    taken: Option<Taken>,
) -> Result<Option<Taken>, Outcome> {
    let workspace = absolute_workspace(&args.workspace);
    if !could_start(args, &workspace) {
        return Ok(taken);
    }
    // One that is left looks like a file of the project's, and it goes as the session starts.
    clear_left_stand_ins(&workspace);
    let policy = check_policy(&workspace)?;
    let found = credential_files::find(&workspace, MOST_ENTRIES_SEARCHED);
    let question = PolicySettings::new(&workspace, SandboxSetting::Os).and_then(|settings| {
        CredentialQuestion::new(found, workspace, settings, args.session.sandbox, policy)
    });
    let Some(mut question) = question else {
        return Ok(taken);
    };
    let editor = user_command(&["VISUAL", "EDITOR"], editor::DEFAULT_EDITOR);
    let (go_on, taken) = before_the_session(runtime, taken, move |screen, look, stopping| {
        let edit = |screen: &mut terminal::Screen, file: &Path| {
            let open_program = &stopping.open_program;
            driver::open_in_editor(screen, &editor, file, None, open_program, NO_MOUSE)
        };
        let answered = question.run(screen, look, &SystemClock, edit, &stopping.stop)?;
        Ok(match answered {
            Answered::GoOn => Some(()),
            Answered::Quit => None,
        })
    })?;
    go_on
        .map(|()| Some(taken))
        .ok_or_else(|| Outcome::Shown(NOTHING_OPENED.to_owned()))
}

/// Whether nothing plain keeps a session from starting in `workspace`: its profile is there, and
/// neither Halter's own home nor the policy file is in it, by a link either. Otherwise the session
/// says why, and an answer would come for nothing or be written into the project.
fn could_start(args: &OpenArgs, workspace: &Path) -> bool {
    let is_outside = |path: &Path| !absolute_workspace(path).starts_with(workspace);
    // A profile can come through a pipe, as in `--profile <(...)`.
    let has_profile = profile_path(args.session.profile.clone())
        .is_ok_and(|profile| profile.exists() && !profile.is_dir());
    has_profile
        && halter_home()
            .is_ok_and(|home| is_outside(&home) && is_outside(&home.join(USER_POLICY_FILE)))
}

/// Gets the first opening `ready`, with a line on the terminal that says so meanwhile, since the
/// sandbox's checks can take seconds on a busy machine. After a screen that left `signals` listened
/// to, one that comes meanwhile ends Halter at once, as it does where nothing listens yet.
fn get_ready_on(
    runtime: &Runtime,
    signals: Option<&mut Signals>,
    ready: impl FnOnce() -> Result<Opening, Outcome> + Send,
) -> Result<Opening, Outcome> {
    let ready = || {
        terminal::say_getting_ready();
        let opening = ready();
        terminal::wipe_getting_ready();
        opening
    };
    let Some(signals) = signals else {
        return ready();
    };
    thread::scope(|scope| {
        let (done, is_done) = tokio::sync::oneshot::channel();
        scope.spawn(move || {
            // Halter is ending when nobody waits for it.
            let _ = done.send(ready());
        });
        runtime.block_on(async {
            tokio::select! {
                opening = is_done => opening.unwrap_or_else(|_| {
                    Err(Outcome::Bug("the thread that gets a session ready panicked".to_owned()))
                }),
                _ = signals.next() => leave_with_nothing_open(NOTHING_OPENED),
            }
        })
    })
}

/// What Halter says when it is left before a session opened.
const NOTHING_OPENED: &str = "no session opened";

/// Who gets the mouse on a screen before a session, which has nothing to scroll or click.
const NO_MOUSE: Mouse = Mouse::LeftToTerminal;

/// Lets another thread end a screen that comes before a session.
#[derive(Default)]
struct Stopping {
    /// Set once the screen should close.
    stop: AtomicBool,
    /// The editor that is open over the screen.
    open_program: foreground::OpenProgram,
}

/// Shows a full screen of its own before a session has one, and gives the terminal back. It goes on
/// with what a screen before it had `taken` hold of. Returns what `show` does, or none when a signal
/// came meanwhile. `show` returns soon after its `Stopping` says to stop. A second signal ends
/// Halter at once.
fn before_the_session<Picked: Send + 'static>(
    runtime: &Runtime,
    taken: Option<Taken>,
    show: impl FnOnce(
        &mut terminal::Screen,
        &session_picker::Look,
        &Stopping,
    ) -> std::io::Result<Option<Picked>>
    + Send
    + 'static,
) -> Result<(Option<Picked>, Taken), Outcome> {
    let (settings, _) = match ui_settings_path() {
        Ok(path) => settings::read(&path),
        Err(_) => (settings::Settings::default(), None),
    };
    runtime.block_on(async move {
        let Taken {
            mut signals,
            looks,
            hub,
        } = match taken {
            Some(taken) => taken,
            None => Taken {
                signals: Signals::listen_with_hang_up().map_err(Outcome::CannotRun)?,
                looks: Looks::ask(),
                hub: HubWork::new(),
            },
        };
        let mut screen = take_the_screen(NO_MOUSE)?;
        let stopping = Arc::new(Stopping::default());
        let stopped = Arc::clone(&stopping);
        let mut showing = tokio::task::spawn_blocking(move || {
            let look = session_picker::Look {
                theme: looks
                    .colour_support
                    .colours(settings.theme.unwrap_or_default(), looks.background),
                glyphs: looks.glyphs,
                keys: key_names::this_machine(),
                time_zone: jiff::tz::TimeZone::system(),
            };
            let shown = show(&mut screen, &look, &stopped);
            // Skipped as for the session's screen: dropping it prints when the terminal has
            // gone, and `give_back` shows the cursor.
            std::mem::forget(screen);
            terminal::give_back();
            shown
        });
        let shown = loop {
            tokio::select! {
                shown = &mut showing => break shown,
                request = signals.next() => match request {
                    Request::Cancel => {
                        stopping.stop.store(true, Ordering::Relaxed);
                        stopping.open_program.stop();
                    }
                    // The screen can wait for ever on a terminal that has stopped reading.
                    Request::ExitAtOnce => {
                        stop_program(&stopping.open_program);
                        terminal::give_back_at_once(NOTHING_OPENED);
                        finish_renewals();
                        std::process::exit(CANCELLED.into());
                    }
                },
            }
        };
        match shown {
            Ok(Ok(shown)) => {
                let picked = unless_stopped(shown, &stopping.stop);
                let taken = Taken {
                    signals,
                    looks,
                    hub,
                };
                Ok((picked, taken))
            }
            Ok(Err(error)) => Err(Outcome::Shown(format!(
                "no session opened, since the terminal could no longer be used: {error}"
            ))),
            Err(_) => Err(Outcome::Bug(
                "the thread of the screen before the session panicked".to_owned(),
            )),
        }
    })
}

/// What was picked, or none when a signal came as the user picked it.
fn unless_stopped<Picked>(picked: Option<Picked>, stop: &AtomicBool) -> Option<Picked> {
    picked.filter(|_| !stop.load(Ordering::Relaxed))
}

/// Why there is no session to pick in `folder`.
fn no_sessions(folder: &str, list: &SessionList) -> String {
    match list.unreadable {
        0 => format!("there is no earlier session in {folder}; halter starts one"),
        1 => format!("the one earlier session in {folder} can't be read by this Halter"),
        more => {
            format!("none of the {more} earlier sessions in {folder} can be read by this Halter")
        }
    }
}

/// Takes the terminal over for a screen, or says why it can't.
fn take_the_screen(mouse: Mouse) -> Result<terminal::Screen, Outcome> {
    terminal::take_over(mouse)
        .map_err(|error| Outcome::CannotRun(format!("cannot set up the terminal: {error}")))
}

/// Gets the earlier session `session_id` ready to open again, with its record so far. Its
/// commands may use the credentials named in `granted`, each of which it began with.
/// It is given `additions`, which it runs without so far. `page_browser` is the one it had until now,
/// when this Halter has just closed it.
fn ready_again(
    args: &OpenArgs,
    session_id: &str,
    granted: &[String],
    additions: &BTreeSet<Addition>,
    page_browser: Option<Arc<PageBrowser>>,
) -> Result<Opening, Outcome> {
    let sessions_folder =
        sessions_dir(args.session.session_dir.clone()).map_err(Outcome::CannotRun)?;
    let ready = get_ready(
        &sessions_folder,
        AskedOfAResume {
            session_id,
            granted,
            additions,
            when_asked: args.who_answers.given(),
            person: PersonAt::Terminal,
            decision: None,
            no_checkpoints: args.session.no_checkpoints,
            caps: &args.session.caps,
            page_browser,
        },
    )?;
    let start_notices = ready.start_notices();
    let offered = ready.offered_skills();
    let in_force = in_force_again(args, &ready, &offered);
    let ReadyToResume {
        stopped,
        setup,
        model,
        reviewer,
        credentials,
        pages,
        ..
    } = ready;
    let manifest = stopped.manifest();
    let workspace = Path::new(&manifest.workspace);
    let folder = sessions_folder.join(session_id);
    let facts = facts(
        &manifest.profile,
        "The session's own.".to_owned(),
        workspace,
        session_id,
        args.session.session_dir.as_deref(),
        in_force,
    );
    let granted = granted_values(setup.os_sandbox.as_ref());
    let notes = ProjectNotes::new(workspace, granted.clone());
    let public_hosts = setup.os_sandbox.as_ref().map(SessionSandbox::public_hosts);
    let hooks = setup.hooks.clone();
    let skills = SkillsHere::of_session(setup.os_sandbox.as_ref(), workspace, &folder);
    let files = FileAnswers::new(
        setup.os_sandbox.as_ref(),
        workspace,
        &folder,
        &setup.checkpoints,
        pages.as_ref(),
    )?;
    let session = ForSession::of(session_id, recorded_sandbox(manifest));
    let inspector = inspector_of(&setup.policy, &manifest.profile, &model, &session);
    let earlier = stopped.lines().to_vec();
    let settings = manifest.profile.model.clone();
    let held = HeldPrompts::of(&settings, model.missing(), setup.policy.only_local);
    let title_model = model.for_titles(&manifest.profile);
    let read_only = is_read_only(manifest);
    Ok(Opening {
        start: Box::new(move || reopen(stopped, setup, model, reviewer.ok())),
        shown: Shown {
            facts,
            session_dir: args.session.session_dir.clone(),
            read_only,
            warned: Vec::new(),
            began_with: Vec::new(),
            model: settings,
            inspector,
            title_model,
            page_browser: pages.as_ref().map(|pages| pages.browser.clone()),
        },
        begins: Begins {
            in_place_of: Vec::new(),
            start_notices,
            held,
            before: Before::Earlier(earlier),
            notes,
            pages,
            public_hosts,
            skills,
            hooks,
            credentials,
        },
        offered,
        granted,
        files,
    })
}

/// What the screen says about a session of `profile` in `workspace`. `model_from` says where the
/// choice of the model came from.
fn facts(
    profile: &Profile,
    model_from: String,
    workspace: &Path,
    session_id: &str,
    session_dir: Option<&Path>,
    in_force: InForce,
) -> Facts {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    Facts {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        model: ModelFacts::of(profile),
        model_from,
        folder: with_home_as_tilde(workspace, home.as_deref()),
        workspace: workspace.to_path_buf(),
        branch: git_branch::branch(workspace),
        session_id: session_id.to_owned(),
        meter_command: meter_command(session_id, session_dir),
        in_force,
        time_zone: jiff::tz::TimeZone::system(),
    }
}

/// The settings that the session goes by which is `ready` to open again, with the skills `offered`.
fn in_force_again(args: &OpenArgs, ready: &ReadyToResume, offered: &[OfferedSkill]) -> InForce {
    let (manifest, setup) = (ready.stopped.manifest(), &ready.setup);
    let mut in_force = in_force(
        args,
        Path::new(&manifest.workspace),
        recorded_sandbox(manifest),
        &setup.checkpoints,
        &setup.policy,
        setup.when_asked,
        &setup.added_tools,
    );
    in_force.hooks = session_hooks(&setup.hooks);
    in_force.reviewer_to_ask = reviewer_to_ask(&ready.reviewer, &manifest.profile);
    in_force.missing = ready.model.missing().cloned();
    in_force.skills = skills_given(manifest, offered);
    let first = manifest.extensions.iter().flat_map(|first| &first.servers);
    in_force.first_servers = first.map(|server| server.name.clone()).collect();
    let told_of = manifest.tools.iter().map(|tool| tool.name.clone());
    in_force.told_of = told_of.collect();
    in_force
}

/// The settings a session goes by that is set up with these, for a Halter started with `args`.
fn in_force(
    args: &OpenArgs,
    workspace: &Path,
    sandbox: SandboxSetting,
    checkpoints: &CheckpointSetup,
    policy: &Policy,
    when_asked: WhenAsked,
    tools: &[AddedTool],
) -> InForce {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    InForce {
        project: with_home_as_tilde(workspace, home.as_deref()),
        host_rule: None,
        policy_hosts: policy.allowed_hosts.clone(),
        session_hosts: Vec::new(),
        servers: servers_of(tools),
        first_servers: servers_of(tools),
        servers_off: BTreeSet::new(),
        approved_anew: BTreeSet::new(),
        has_outside_text: false,
        told_of: tools.iter().map(|tool| tool.spec.name.clone()).collect(),
        joining: BTreeSet::new(),
        outdated: BTreeSet::new(),
        uncached_once: None,
        skills: Vec::new(),
        may_get_skills: false,
        hooks: Vec::new(),
        tools: words_on(tools),
        sandbox,
        when_asked,
        when_asked_flag: args.who_answers.given().map(WhoAnswers::flag),
        reviewer_to_ask: Err(String::new()),
        missing: None,
        checkpoints_off: match checkpoints {
            CheckpointSetup::On(_) => None,
            CheckpointSetup::Off(reason) => Some(reason.clone()),
        },
        keep_days: policy.checkpoints.keep_days,
        wait_for_model: WaitForModel {
            minutes: args
                .session
                .caps
                .wait_for_model(policy, &PersonAt::Terminal),
            is_a_flag: args.session.caps.wait_for_model_minutes.is_some(),
        },
        only_local: policy.only_local,
        key_providers: Vec::new(),
        key_problem: None,
    }
}

/// The user's word on each of `tools`.
fn words_on(tools: &[AddedTool]) -> BTreeMap<String, ToolWord> {
    tools
        .iter()
        .map(|tool| (tool.spec.name.clone(), tool.word))
        .collect()
}

/// The MCP servers that `tools` belong to.
fn servers_of(tools: &[AddedTool]) -> Vec<String> {
    let servers: BTreeSet<&str> = tools
        .iter()
        .filter_map(|tool| Some(tool.server.as_ref()?.name.as_str()))
        .collect();
    servers.into_iter().map(str::to_owned).collect()
}

/// The skills that the session of `manifest` was given, of which `offered` can still be used.
fn skills_given(manifest: &Manifest, offered: &[OfferedSkill]) -> Vec<SessionSkill> {
    let given = manifest.extensions.iter().flat_map(|now| &now.skills);
    given
        .map(|skill| SessionSkill {
            is_on: offered.contains(skill),
            skill: skill.clone(),
        })
        .collect()
}

/// Who answers once a session that the user switched to `who` has opened again, where it had the reviewer
/// in `before` and has the one in `now`, and what they should know of it. Without a reviewer it is the
/// user, whatever the flags say, since a flag may let every command run.
fn who_goes_on_answering(
    who: WhenAsked,
    before: &Result<ReadyReviewer, String>,
    now: &Result<ReadyReviewer, String>,
) -> (WhenAsked, Vec<String>) {
    match now {
        Err(why) if who == WhenAsked::Review => (
            WhenAsked::Ask,
            vec![format!("Ask mode. You answer every question, since {why}.")],
        ),
        Err(_) => (who, Vec::new()),
        // Also in ask mode, since a switch back to allow mode says nothing more.
        Ok(now) => {
            let said = before.as_ref().map_or(&[][..], |before| &before.warnings);
            let new = now
                .warnings
                .iter()
                .filter(|warning| !said.contains(warning));
            (who, new.cloned().collect())
        }
    }
}

/// The `reviewer` that a session of `profile` can ask, or why it has none.
fn reviewer_to_ask(
    reviewer: &Result<Reviewer<Adapter>, String>,
    profile: &Profile,
) -> Result<ReadyReviewer, String> {
    let reviewer = reviewer.as_ref().map_err(String::clone)?;
    Ok(ReadyReviewer {
        model: reviewer.profile.model.clone(),
        warnings: reviewer_warnings(Some(reviewer), &profile.model.id),
    })
}

/// Gets a new session in `workspace` ready to start.
fn ready_new(args: &OpenArgs, workspace: &Path) -> Result<Opening, Outcome> {
    let ReadyToStart {
        setup,
        model,
        reviewer,
        notices,
        profile_file,
        credentials,
        pages,
    } = ready_to_start(
        &args.session,
        workspace,
        args.who_answers.given(),
        PersonAt::Terminal,
    )?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let session_dir = args.session.session_dir.clone();
    let offered = offered_skills(setup.extensions.as_ref());
    let facts = facts(
        &setup.profile,
        format!(
            "Set in {}.",
            with_home_as_tilde(&profile_file, home.as_deref())
        ),
        &setup.workspace,
        &setup.session_id,
        session_dir.as_deref(),
        InForce {
            skills: offered
                .iter()
                .cloned()
                .map(|skill| SessionSkill { skill, is_on: true })
                .collect(),
            hooks: session_hooks(&setup.hooks),
            reviewer_to_ask: reviewer_to_ask(&reviewer, &setup.profile),
            missing: model.missing().cloned(),
            ..in_force(
                args,
                &setup.workspace,
                setup.sandbox,
                &setup.checkpoints,
                &setup.policy,
                setup.when_asked,
                &setup.added_tools,
            )
        },
    );
    let granted = granted_values(setup.os_sandbox.as_ref());
    let notes = ProjectNotes::new(&setup.workspace, granted.clone());
    let skills = SkillsHere::of_session(
        setup.os_sandbox.as_ref(),
        &setup.workspace,
        &setup.sessions_dir.join(&setup.session_id),
    );
    let public_hosts = setup.os_sandbox.as_ref().map(SessionSandbox::public_hosts);
    let hooks = setup.hooks.clone();
    let settings = setup.profile.model.clone();
    let files = FileAnswers::new(
        setup.os_sandbox.as_ref(),
        &setup.workspace,
        &setup.sessions_dir.join(&setup.session_id),
        &setup.checkpoints,
        pages.as_ref(),
    )?;
    let session = ForSession::of(&setup.session_id, setup.sandbox);
    let inspector = inspector_of(&setup.policy, &setup.profile, &model, &session);
    let held = HeldPrompts::of(&settings, model.missing(), setup.policy.only_local);
    let title_model = model.for_titles(&setup.profile);
    Ok(Opening {
        start: Box::new(move || open_session(setup, model, reviewer.ok())),
        shown: Shown {
            facts,
            session_dir,
            read_only: args.session.read_only,
            warned: Vec::new(),
            began_with: Vec::new(),
            model: settings,
            inspector,
            title_model,
            page_browser: pages.as_ref().map(|pages| pages.browser.clone()),
        },
        begins: Begins {
            in_place_of: Vec::new(),
            // Printed before the screen is taken over, they would be hidden at once, so the
            // session shows them as its first notices.
            start_notices: notices,
            held,
            before: Before::Nothing,
            notes,
            pages,
            public_hosts,
            skills,
            hooks,
            credentials,
        },
        offered,
        granted,
        files,
    })
}

/// Gets the earlier session `session_id` ready to take the place of the one the screen shows. It
/// keeps its own model, sandbox and project. It runs off the async thread, since it can take
/// seconds.
fn earlier_in_place_of(
    shown: &Shown,
    args: &Arc<OpenArgs>,
    session_id: String,
) -> JoinHandle<Result<Ready, Outcome>> {
    let args = Arc::clone(args);
    let limits = shown.limits();
    tokio::task::spawn_blocking(move || {
        let sessions_folder =
            sessions_dir(args.session.session_dir.clone()).map_err(Outcome::CannotRun)?;
        let manifest = first_line(&sessions_folder, &session_id)?;
        if let Some(broken) = flag_it_breaks(&args.session, &manifest) {
            let command = open_command(&session_id, args.session.session_dir.as_deref());
            return Err(Outcome::CannotRun(format!(
                "Halter was started with {broken}. To open it all the same, quit and run  \
                 {command}"
            )));
        }
        let granted = granted_in_both(&args.session.grant, &manifest);
        let mut opening = ready_again(&args, &session_id, &granted, &BTreeSet::new(), None)?;
        let mut notices: Vec<_> = freer_than(limits, &opening.shown)
            .map(str::to_owned)
            .collect();
        notices.append(&mut opening.begins.start_notices);
        opening.begins.start_notices = notices;
        Ok(Ready::Another(Box::new(opening)))
    })
}

/// Checks that the session on the screen can be given `additions`, while it stays open. It runs off
/// the async thread, since it can take seconds.
fn more_for(
    shown: &Shown,
    args: &Arc<OpenArgs>,
    additions: BTreeSet<Addition>,
) -> JoinHandle<Result<Ready, Outcome>> {
    let args = Arc::clone(args);
    let session_id = shown.facts.session_id.clone();
    tokio::task::spawn_blocking(move || {
        let sessions_folder =
            sessions_dir(args.session.session_dir.clone()).map_err(Outcome::CannotRun)?;
        let manifest = first_line(&sessions_folder, &session_id)?;
        let granted = granted_in_both(&args.session.grant, &manifest);
        let flag = args.who_answers.given();
        additions::check(&additions, &sessions_folder, &session_id, &granted, flag)?;
        Ok(Ready::Same(Anew::WithMore(additions)))
    })
}

/// Checks that the session on the screen could be opened again and gets its model's key by now,
/// while it stays open. It runs off the async thread, since it can take seconds.
fn its_key_for(shown: &Shown, args: &Arc<OpenArgs>) -> JoinHandle<Result<Ready, Outcome>> {
    let args = Arc::clone(args);
    let session_id = shown.facts.session_id.clone();
    let model = shown.model.clone();
    let setting = shown.facts.in_force.sandbox;
    tokio::task::spawn_blocking(move || {
        let session = ForSession::of(&session_id, setting);
        Adapter::new(&model, &session).map_err(Outcome::CannotRun)?;
        let sessions_folder =
            sessions_dir(args.session.session_dir.clone()).map_err(Outcome::CannotRun)?;
        let manifest = first_line(&sessions_folder, &session_id)?;
        let granted = granted_in_both(&args.session.grant, &manifest);
        let (nothing, flag) = (BTreeSet::new(), args.who_answers.given());
        additions::check(&nothing, &sessions_folder, &session_id, &granted, flag)?;
        Ok(Ready::Same(Anew::WithItsKey))
    })
}

/// Checks that the session on the screen can change to the model of `to`, while it stays open. It
/// runs off the async thread, since it can take seconds.
fn another_model_for(
    shown: &Shown,
    args: &Arc<OpenArgs>,
    picked: Picked,
) -> JoinHandle<Result<Ready, Outcome>> {
    let args = Arc::clone(args);
    let session_id = shown.facts.session_id.clone();
    tokio::task::spawn_blocking(move || {
        let sessions_folder =
            sessions_dir(args.session.session_dir.clone()).map_err(Outcome::CannotRun)?;
        let manifest = first_line(&sessions_folder, &session_id)?;
        let opens_with = OpensWith {
            granted: &granted_in_both(&args.session.grant, &manifest),
            when_asked: args.who_answers.given(),
            has_cost_cap: args.session.caps.max_cost_usd.is_some(),
        };
        let to = &picked.profile;
        let change = check_change(to, &sessions_folder, &session_id, &opens_with)?;
        if let Some(server) = picked.agreed {
            let home = halter_home().map_err(Outcome::CannotRun)?;
            Handle::current()
                .block_on(ModelList::add_server(&home, server, &SystemClock))
                .map_err(|why| {
                    Outcome::CannotRun(format!("your yes could not be saved, since {why}"))
                })?;
        }
        let other = OtherModel {
            change,
            counts: picked.counts,
            model_from: "Chosen with /model.".to_owned(),
            says: Vec::new(),
        };
        Ok(Ready::Same(Anew::OnAnotherModel(Box::new(other))))
    })
}

/// Keeps the model of `other` for new sessions in the profile `file`, where it `counts` there too.
/// A failure is said once the session is on its model.
fn keep_model(other: &mut OtherModel, file: &Path, counts: PickedFor) {
    let result = match counts {
        PickedFor::ThisSession => return,
        PickedFor::NewSessionsToo => keep_for_new_sessions(&Handle::current(), &other.change, file),
    };
    match result {
        Ok(Saved::Changed | Saved::AsItWas) => {
            let home = home_folder();
            let file = with_home_as_tilde(file, home.as_deref());
            other.model_from = format!("Set in {file}.");
        }
        Err(why) => other.says.push(why),
    }
}

/// The command that opens the session on the screen from a shell, with the sessions folder when
/// it was not the default one.
fn open_command(session_id: &str, session_dir: Option<&Path>) -> String {
    with_session_dir(format!("halter --resume {session_id}"), session_dir)
}

/// Gets a new session ready to take the place of the one the screen shows, in the same project
/// and with the flags Halter was started with. The user's files are read again. It runs off the
/// async thread, since it can take seconds.
fn new_in_place_of(shown: &Shown, args: &Arc<OpenArgs>) -> JoinHandle<Result<Ready, Outcome>> {
    let args = Arc::clone(args);
    let workspace = shown.facts.workspace.clone();
    let limits = shown.limits();
    let before = shown.facts.session_id.clone();
    tokio::task::spawn_blocking(move || {
        let mut opening = ready_new(&args, &workspace)?;
        let session_dir = args.session.session_dir.as_deref();
        let mut said = vec![new_session_after(&before, session_dir)];
        said.extend(freer_than(limits, &opening.shown).map(str::to_owned));
        opening.begins.in_place_of = said;
        Ok(Ready::Another(Box::new(opening)))
    })
}

/// What a session that took the place of the one with this id says first. `/resume` lists only
/// sessions whose conversation has a prompt, so any other is named with its command.
fn new_session_after(session_id: &str, session_dir: Option<&Path>) -> String {
    let is_listed = sessions_dir(session_dir.map(Path::to_owned)).is_ok_and(|sessions| {
        read_lines(&sessions, session_id).is_ok_and(|lines| last_prompt(&lines).is_some())
    });
    if is_listed {
        new_session("/resume")
    } else {
        new_session(&open_command(session_id, session_dir))
    }
}

/// That a session is new, and that `way_back` opens the one before it.
fn new_session(way_back: &str) -> String {
    format!("This is a new session. The one before it is saved, and {way_back} opens it again.")
}

/// What the user should know of the session `now`: which of the limits `before` it no longer
/// has, and what its own setting for approvals gives up.
fn freer_than(before: Limits, now: &Shown) -> impl Iterator<Item = &'static str> {
    let in_force = &now.facts.in_force;
    before
        .lifted_in(now.limits())
        .chain(unasked_warning(in_force.when_asked, in_force.sandbox))
}

/// Starts the session and shows it, and then each new one the user asks for, until they leave.
/// `taken` is what a screen before this one took hold of, when there was one.
fn show(
    opening: Opening,
    taken: Option<Taken>,
    args: OpenArgs,
    runtime: Runtime,
) -> Result<Outcome, Outcome> {
    let mouse = mouse(args.no_mouse);
    let args = Arc::new(args);
    let outcome = runtime.block_on(async move {
        let (mut signals, looks, hub) = match taken {
            Some(taken) => (taken.signals, Some(taken.looks), taken.hub),
            None => (
                Signals::listen_with_hang_up().map_err(Outcome::CannotRun)?,
                None,
                HubWork::new(),
            ),
        };
        let mut session = opening.start()?;
        let looks = looks.unwrap_or_else(Looks::ask);
        let mut drawn = match take_the_screen(mouse) {
            Ok(screen) => Drawn {
                screen: ManuallyDrop::new(screen),
                state: first_state(looks, mouse, hub),
            },
            Err(outcome) => {
                session.close().await;
                return Err(outcome);
            }
        };
        loop {
            match Box::pin(run_both(session, drawn, &mut signals, &args, mouse)).await {
                Ended::Left(outcome) => return Ok(outcome),
                Ended::Replaced { next, left } => {
                    session = *next;
                    drawn = left.for_the_next_session();
                }
                Ended::ToOpenAgain(closed) => {
                    let opened = tokio::select! {
                        opened = open_again(*closed, &args) => opened,
                        _ = signals.next() => leave_with_nothing_open("session closed"),
                    };
                    (session, drawn) = match opened {
                        Ok(opened) => opened,
                        Err(outcome) => return Ok(outcome),
                    };
                }
            }
        }
    });
    runtime.shutdown_background();
    let outcome = outcome?;
    leave_on_any_signal(&outcome);
    Ok(outcome)
}

/// What changes in a session that is closed and opened again.
enum Anew {
    /// It is given these.
    WithMore(BTreeSet<Addition>),
    /// It reads its model's key again.
    WithItsKey,
    /// It goes on with another model, or with its own at another effort.
    OnAnotherModel(Box<OtherModel>),
}

/// The model that a session goes on with.
struct OtherModel {
    change: ChangedProfile,
    counts: PickedFor,
    /// Where the choice came from, as in `Set in ~/.halter/profile.toml.`
    model_from: String,
    /// What the user is told once the session is open again.
    says: Vec<String>,
}

/// A session that has closed to be opened again, with the screen it was shown on.
struct ToOpenAgain {
    shown: Shown,
    left: Drawn,
    anew: Anew,
}

/// Opens the session that `closed` again, with what the user changed in it. Where that fails the
/// terminal is given back, with the conversation printed on it, and the session can be opened again
/// from the shell.
async fn open_again(
    closed: ToOpenAgain,
    args: &Arc<OpenArgs>,
) -> Result<(Started, Drawn), Outcome> {
    let ToOpenAgain { shown, left, anew } = closed;
    match started_again(&shown, args, anew).await {
        Ok(started) => Ok((started, left.for_the_next_session())),
        Err(outcome) => {
            give_back_and_print(Ok(left.state), shown).await?;
            Err(outcome)
        }
    }
}

/// Starts the session that was `shown` again, `anew`. What the user switched in it alone
/// holds on.
async fn started_again(
    shown: &Shown,
    args: &Arc<OpenArgs>,
    anew: Anew,
) -> Result<Started, Outcome> {
    let args = Arc::clone(args);
    let limits = shown.limits();
    let session_id = shown.facts.session_id.clone();
    let model_from = shown.facts.model_from.clone();
    let before = shown.model.clone();
    let page_browser = shown.page_browser.clone();
    let turns_the_advisor_on =
        matches!(&anew, Anew::WithMore(additions) if additions.contains(&Addition::Advisor));
    let ready = tokio::task::spawn_blocking(move || {
        let sessions_folder =
            sessions_dir(args.session.session_dir.clone()).map_err(Outcome::CannotRun)?;
        let manifest = first_line(&sessions_folder, &session_id)?;
        let granted = granted_in_both(&args.session.grant, &manifest);
        let mut changed_model = None;
        let (additions, mut model_from, mut says) = match anew {
            Anew::WithMore(additions) => (additions, model_from, Vec::new()),
            Anew::WithItsKey => {
                let says = vec!["This session can go on now.".to_owned()];
                (BTreeSet::new(), model_from, says)
            }
            Anew::OnAnotherModel(other) => {
                make_change(&other.change, &sessions_folder, &session_id)?;
                changed_model = Some(other);
                (BTreeSet::new(), model_from, Vec::new())
            }
        };
        let mut opening = ready_again(&args, &session_id, &granted, &additions, page_browser)?;
        if let Some(mut other) = changed_model {
            let place = ProfilePlace::of(&args.session);
            if opening.begins.held.is_none() {
                if let Some(file) = place.as_ref().ok().and_then(ProfilePlace::saves_to) {
                    let counts = other.counts;
                    keep_model(&mut other, file, counts);
                }
                says.extend(words_on_the_same_model(&other.change, &before));
            } else if other.counts == PickedFor::NewSessionsToo {
                says.push("New sessions keep their model because this session cannot use the chosen one yet.".to_owned());
            }
            model_from = other.model_from;
            says.extend(other.says);
        }
        let freer = limits.lifted_in(opening.shown.limits()).map(str::to_owned);
        let given = now_here(&additions, &opening.shown.facts.in_force);
        opening.begins.in_place_of = given.into_iter().chain(says).chain(freer).collect();
        opening.shown.facts.model_from = model_from;
        Ok::<_, Outcome>(opening)
    });
    let panicked = |_| Outcome::Bug("opening the session again panicked".to_owned());
    let mut opening = ready.await.map_err(panicked)??;
    let lines = match opening.begins.before {
        Before::Nothing => Vec::new(),
        Before::Earlier(lines) | Before::Same(lines) => lines,
    };
    // A word on a tool that the session has no more would make the settings page show the tool.
    let mut switched = switched_since_opened(&lines);
    let tools = &opening.shown.facts.in_force.tools;
    switched.tools.retain(|name, _| tools.contains_key(name));
    // One that the user turned off before they picked another advisor was about the old one.
    if turns_the_advisor_on {
        switched.tools.remove(ASK_ADVISOR);
    }
    if let Some(who) = switched.when_asked {
        let before = &shown.facts.in_force.reviewer_to_ask;
        let now = &opening.shown.facts.in_force.reviewer_to_ask;
        let (who, said) = who_goes_on_answering(who, before, now);
        switched.when_asked = Some(who);
        opening.begins.in_place_of.extend(said);
    }
    opening.shown.began_with.clone_from(&shown.began_with);
    if last_prompt(&lines).is_some() {
        opening.shown.warned.clone_from(&shown.warned);
    } else {
        // The screen that showed them is gone, and nobody has gone on from there yet.
        let new = std::mem::replace(&mut opening.begins.in_place_of, shown.began_with.clone());
        opening.begins.in_place_of.extend(new);
    }
    opening.begins.before = Before::Same(lines);
    let started = opening.start()?;
    if switched != SessionChange::default() {
        // The send fails only once the session has ended, and then its events close.
        let _ = started
            .handle
            .commands
            .send(Command::Change(switched))
            .await;
    }
    Ok(started)
}

/// Ends Halter with the line `said` on a signal that comes while no session is open.
fn leave_with_nothing_open(said: &str) -> ! {
    let (status, line) = Outcome::Shown(said.to_owned()).status_and_last_line();
    terminal::give_back_at_once(&line);
    finish_renewals();
    std::process::exit(status.into());
}

/// Prints the conversation into the normal terminal, with the session's totals and the command
/// that carries it on, once the screen has closed.
fn print_conversation(state: &State, shown: &Shown) {
    if !state.has_conversation() {
        return;
    }
    let session_id = &shown.facts.session_id;
    let resume_command = carry_on_command(state.activity, session_id, shown.session_dir.as_deref());
    let width = ratatui::crossterm::terminal::size()
        .map_or(PRINT_WIDTH, |(columns, _)| usize::from(columns));
    let session = exit_print::Session {
        id: session_id,
        resume_command: &resume_command,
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
            finish_renewals();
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
    finish_renewals();
    std::process::exit(status.into());
}

/// Leaves at once on a second signal: stops a pager or an editor that has the terminal, puts
/// the terminal back without waiting on it, and exits with the status of a cancel.
fn exit_at_once_from_the_screen(open_program: &foreground::OpenProgram, editor_file: &Path) -> ! {
    stop_open_program(open_program, editor_file);
    terminal::give_back_at_once(STOPPED_AT_ONCE);
    finish_renewals();
    std::process::exit(CANCELLED.into());
}

/// Stops a pager or an editor that has the terminal, takes the terminal back from it and
/// removes the editor's file, for a way out that does not wait for the screen's thread.
fn stop_open_program(open_program: &foreground::OpenProgram, editor_file: &Path) {
    stop_program(open_program);
    // An editor open on the user's text is gone now, and so is the screen's thread that would
    // remove its file. Most often there is no file.
    let _ = std::fs::remove_file(editor_file);
}

/// Stops a program that has the terminal and takes the terminal back from it.
fn stop_program(open_program: &foreground::OpenProgram) {
    open_program.stop();
    // A terminal handed to the pager or the editor is not this process's to put back until it
    // is taken again, and one that was never handed cannot be taken.
    let _ = foreground::take_the_terminal_back(std::io::stdin().as_fd());
}

/// The command that carries the session on, with the sessions folder when it was not the default
/// one: one that gives it its next prompt, or, while a prompt is still cut off, one that opens
/// it on the screen again.
fn carry_on_command(activity: Activity, session_id: &str, session_dir: Option<&Path>) -> String {
    let command = match activity {
        Activity::CutOff => format!("halter --resume {session_id}"),
        Activity::Idle | Activity::Working | Activity::Waiting(..) => {
            format!("halter resume {session_id} \"...\"")
        }
    };
    with_session_dir(command, session_dir)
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
pub(crate) fn with_home_as_tilde(path: &Path, home: Option<&Path>) -> String {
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
        Ok(state) if state.has_conversation() => Outcome::Shown("session closed".to_owned()),
        Ok(_) => Outcome::Shown("session closed with no prompt".to_owned()),
        Err(outcome) => outcome.clone(),
    }
}

/// The terminal and what the screen on it shows, which one session leaves to the next.
struct Drawn {
    /// Dropping the library's terminal shows the cursor and prints when that fails, and a print
    /// to a terminal that has gone panics. `give_back` shows the cursor on every way out, so it
    /// is never dropped. The process ends soon after, which frees the memory.
    screen: ManuallyDrop<terminal::Screen>,
    state: State,
}

impl Drawn {
    /// The same screen, for the next session to be shown on.
    fn for_the_next_session(self) -> Drawn {
        Drawn {
            screen: self.screen,
            state: self.state.for_the_next_session(),
        }
    }
}

/// The state the first session begins with: the user's look, on this terminal.
fn first_state(looks: Looks, mouse: Mouse, hub: HubWork) -> State {
    let (settings, problem) = match ui_settings_path() {
        Ok(path) => settings::read(&path),
        Err(_) => (settings::Settings::default(), None),
    };
    let mut state = State::new();
    state.use_settings(settings, problem);
    state.colour_support = looks.colour_support;
    state.background = looks.background;
    state.glyphs = looks.glyphs;
    state.clicks = mouse == Mouse::Taken;
    state.hub = hub;
    state
}

/// How a session on the screen ended.
enum Ended {
    /// The user left, or the session or the terminal failed. The terminal is given back.
    Left(Outcome),
    /// The user asked for another session, which has started. The screen is still up.
    Replaced {
        /// The session to show next.
        next: Box<Started>,
        /// The screen as the session before it left it.
        left: Box<Drawn>,
    },
    /// The session is to be opened again with what the user changed. The screen is still up.
    ToOpenAgain(Box<ToOpenAgain>),
}

/// What is ready to take the place of the session on the screen.
enum Ready {
    /// Another session.
    Another(Box<Opening>),
    /// The same one with this change, once it has closed.
    Same(Anew),
}

/// What is shown once the session on the screen has closed.
enum Next {
    /// Another session, which has started.
    Another(Box<Started>),
    /// The same one with this change.
    Same(Anew),
}

impl Ready {
    /// Starts the session where it is another one. The same one can't start before it has closed.
    fn start(self) -> Result<Next, Outcome> {
        match self {
            Ready::Another(opening) => Ok(Next::Another(Box::new(opening.start()?))),
            Ready::Same(anew) => Ok(Next::Same(anew)),
        }
    }
}

/// The screen's thread, with what the session's side uses to talk to it.
struct OnScreen {
    thread: thread::JoinHandle<std::io::Result<Drawn>>,
    /// What the screen hears. It ends once this is dropped.
    news: std_mpsc::Sender<News>,
    /// What the keys ask for.
    actions: mpsc::Receiver<Action>,
    /// The pager or the editor while it is open.
    open_program: Arc<foreground::OpenProgram>,
    /// Closes the list of earlier sessions once it is set.
    stop_picking: Arc<AtomicBool>,
    /// Where the text being written is kept while the editor has it.
    editor_file: PathBuf,
}

/// Shows a session that has just started on a thread of its own.
fn show_session(
    shown: &Shown,
    begins: Begins,
    skills: Vec<SkillCommand>,
    mut drawn: Drawn,
    args: &OpenArgs,
    mouse: Mouse,
) -> OnScreen {
    let mut facts = shown.facts.clone();
    let (news, heard) = std_mpsc::channel::<News>();
    let (asked, actions) = mpsc::channel::<Action>(16);
    let keys = key_names::this_machine();
    let open_program = Arc::new(foreground::OpenProgram::default());
    let editor_file = editor_file(&std::env::temp_dir(), &facts.session_id);
    let stop_picking = Arc::new(AtomicBool::new(false));
    let handover = driver::Handover {
        mouse,
        pager: user_command(&["PAGER"], pager::DEFAULT_PAGER),
        editor: user_command(&["VISUAL", "EDITOR"], editor::DEFAULT_EDITOR),
        editor_file: editor_file.clone(),
        open_program: Arc::clone(&open_program),
        settings_file: ui_settings_path(),
        clipboard: Clipboard::for_this_machine(std::env::consts::OS, |name| {
            std::env::var(name).ok()
        }),
        notes: begins.notes,
        pages: begins.pages,
        runtime: Handle::current(),
        profile: ProfilePlace::of(&args.session),
        policy: PolicySettings::new(&facts.workspace, facts.in_force.sandbox),
        public_hosts: begins.public_hosts,
        skills: begins.skills,
        hooks: begins.hooks,
        credentials: RefCell::new(begins.credentials),
        granted: args.session.grant.clone(),
        has_cost_cap: args.session.caps.max_cost_usd.is_some(),
        sessions: sessions_dir(shown.session_dir.clone()),
        stop_picking: Arc::clone(&stop_picking),
    };
    if let Some(pages) = &handover.pages {
        pages.browser.opens_by_itself(drawn.state.open_pages);
        if facts.in_force.when_asked == WhenAsked::Bypass {
            pages.browser.waits_from_now_on();
        }
    }
    drawn.state.skills = skills;
    let inspector = shown.inspector.as_ref();
    drawn.state.inspector = inspector
        .map(|inspector| InspectorModel::of(&inspector.profile.model, &shown.model))
        .map_err(Clone::clone);
    match &begins.before {
        Before::Nothing => {}
        Before::Earlier(lines) => drawn.state.show_earlier(lines),
        Before::Same(lines) => drawn.state.show_again(lines),
    }
    if drawn.state.has_conversation() {
        drawn.state.add_notices(begins.in_place_of);
    } else {
        // The start screen shows no notices.
        drawn.state.start_says = begins.in_place_of;
    }
    drawn.state.add_notices(begins.start_notices);
    drawn.state.hold_prompts(begins.held);
    let thread = thread::spawn(move || {
        driver::run_screen(
            &mut drawn.screen,
            &mut drawn.state,
            &mut facts,
            &keys,
            &handover,
            &SystemClock,
            &heard,
            &asked,
        )
        .map(|()| drawn)
    });
    OnScreen {
        thread,
        news,
        actions,
        open_program,
        stop_picking,
        editor_file,
    }
}

/// Runs the screen on a thread of its own and the session on this one, until the session has
/// ended. Then either the session that takes its place comes back with the screen, or the
/// terminal is given back and the conversation printed.
///
/// A new session is got ready and started before this one closes, so one that can't start leaves
/// the user where they were.
///
/// Each signal closes the session; a second one exits at once. Once the session has closed,
/// every signal ends Halter with its outcome without waiting on the terminal, since giving it
/// back and printing wait on a terminal that may have stopped reading.
async fn run_both(
    session: Started,
    mut drawn: Drawn,
    signals: &mut Signals,
    args: &Arc<OpenArgs>,
    mouse: Mouse,
) -> Ended {
    let Started {
        mut handle,
        shown,
        begins,
        skills,
        files,
    } = session;
    drawn.state.has_viewer = files.has_viewer();
    ask_for_titles(&handle, drawn.state.step_titles, &shown).await;
    let mut files = MessageFiles::new(files);
    let mut branch = shown.branch_watch();
    let OnScreen {
        thread,
        news,
        mut actions,
        open_program,
        stop_picking,
        editor_file,
    } = show_session(&shown, begins, skills, drawn, args, mouse);
    let mut getting_ready = None;
    let mut next = None;
    let mut leaving = false;
    let mut used = false;
    // Told here and not by the screen, which hears nothing while a pager or an editor is open.
    let mut awake = AwakeAtWork::default();
    loop {
        tokio::select! {
            event = handle.events.recv() => match event {
                Some(event) => {
                    awake.hears(&event);
                    tell(&news, News::Session(Box::new(event)));
                }
                None => break,
            },
            done = files.next() => match done {
                FileWork::Told(told) => tell(&news, told),
                // The send fails only once the session has ended, as below.
                FileWork::Kept(message) => {
                    let _ = handle.commands.send(Command::MessageWithFiles(*message)).await;
                }
            },
            switched = branch.switched() => tell(&news, News::BranchSwitched(switched)),
            // What the user asks for after a message waits until its files are saved.
            mut action = actions.recv(), if !files.is_keeping() => {
                note_first_use(&mut used, action.as_ref(), &shown, args).await;
                if files.starts(&mut action, &handle.files) {
                    continue;
                }
                if !leaving && let Some(task) = in_place_of(&shown, args, action.as_ref()) {
                    getting_ready = Some(task);
                    continue;
                }
                leaving |= leaves(action.as_ref());
                // The send fails only once the session has ended, and then its events close.
                for command in asked_of_the_session(action, &shown) {
                    let _ = handle.commands.send(command).await;
                }
            }
            ready = got_ready(&mut getting_ready), if !leaving => match ready.and_then(Ready::start) {
                Ok(started) => {
                    next = Some(started);
                    let _ = handle.commands.send(Command::Close).await;
                }
                Err(outcome) => tell_not_replaced(&news, &outcome),
            },
            request = signals.next() => match request {
                Request::Cancel => {
                    leaving = true;
                    free_the_screen(&news, &stop_picking, &open_program);
                    let _ = handle.commands.send(Command::Close).await;
                }
                Request::ExitAtOnce => exit_at_once_from_the_screen(&open_program, &editor_file),
            },
        }
    }
    drop((news, awake));
    let finished = handle.finish().await.map_err(Outcome::from);
    // Until the screen's thread has ended, the session's outcome is all that is known.
    let closed_well = || Outcome::Shown("session closed".to_owned());
    let session_outcome = finished.as_ref().err().cloned().unwrap_or_else(closed_well);
    // The session has closed, so no signal from here changes its outcome: it only asks not to
    // wait on the terminal.
    let screen = tokio::select! {
        screen = tokio::task::spawn_blocking(move || thread.join()) => screen,
        _ = signals.next() => {
            close_unseen(next).await;
            leave_without_waiting(&session_outcome, &open_program, &editor_file)
        }
    };
    let closed = screen
        .map_err(|_| Outcome::Bug("the closing thread panicked".to_owned()))
        .and_then(|screen| closed_with(finished, screen));
    leaving |= quits_still(&mut actions);
    let (closed, shown) = match Box::pin(carried_on(closed, next, leaving, shown)).await {
        ControlFlow::Break(ended) => return ended,
        ControlFlow::Continue(nothing_more) => nothing_more,
    };
    let outcome = outcome_of(&closed);
    tokio::select! {
        printed = leave(closed, shown, getting_ready) => {
            Ended::Left(printed.map_or_else(|bug| bug, |()| outcome))
        }
        _ = signals.next() => leave_without_waiting(&outcome, &open_program, &editor_file),
    }
}

/// Keeps the model of the session `shown` as the last one used, for the list of `/model`, when
/// `action` sends the first message to it. From then on it is `used`. A session that `--profile`
/// gave its model leaves no trace there.
async fn note_first_use(used: &mut bool, action: Option<&Action>, shown: &Shown, args: &OpenArgs) {
    let sends = matches!(action, Some(Action::Send(_) | Action::SendWithFiles(..)));
    if *used || !sends {
        return;
    }
    *used = true;
    if args.session.profile.is_some() {
        return;
    }
    if let Ok(home) = halter_home() {
        let model = shown.used_model(SystemClock.now());
        // Only the order of the list depends on it, and the page says when the file is damaged.
        let _ = ModelList::note_use(&home, model, &SystemClock).await;
    }
}

/// What goes on once a session has `closed`, when there is a `next` one and the user is not `leaving`.
/// Otherwise its screen and what was `shown` of it come back, to be given up.
async fn carried_on(
    closed: Result<Drawn, Outcome>,
    next: Option<Next>,
    leaving: bool,
    shown: Shown,
) -> ControlFlow<Ended, (Result<State, Outcome>, Shown)> {
    match (closed, next) {
        (Ok(left), Some(Next::Another(next))) if !leaving => {
            shown.tidy();
            ControlFlow::Break(Ended::Replaced {
                next,
                left: Box::new(left),
            })
        }
        (Ok(left), Some(Next::Same(anew))) if !leaving => {
            let again = ToOpenAgain { shown, left, anew };
            ControlFlow::Break(Ended::ToOpenAgain(Box::new(again)))
        }
        (closed, next) => {
            close_unseen(next).await;
            ControlFlow::Continue((closed.map(|left| left.state), shown))
        }
    }
}

/// Starts to get ready what `action` asks for in place of the session `shown`, when it asks for
/// that.
fn in_place_of(
    shown: &Shown,
    args: &Arc<OpenArgs>,
    action: Option<&Action>,
) -> Option<JoinHandle<Result<Ready, Outcome>>> {
    match action {
        Some(Action::NewSession) => Some(new_in_place_of(shown, args)),
        Some(Action::OpenSession(id)) => Some(earlier_in_place_of(shown, args, id.clone())),
        Some(Action::GiveMore(additions)) => Some(more_for(shown, args, additions.clone())),
        Some(Action::UseNewKey) => Some(its_key_for(shown, args)),
        Some(Action::ChangeModel(to)) => Some(another_model_for(shown, args, (**to).clone())),
        Some(
            Action::Send(_)
            | Action::SendWithFiles(..)
            | Action::ReadFile(_)
            | Action::ListFiles(_)
            | Action::FindDropped { .. }
            | Action::TakePicture { .. }
            | Action::Open(_)
            | Action::ReadPart(_)
            | Action::ReadStep(_)
            | Action::ReadList(_)
            | Action::CarryOn
            | Action::Cancel
            | Action::Decide { .. }
            | Action::CopyAndOpen { .. }
            | Action::PreviewRewind(_)
            | Action::ReadDifferences(_)
            | Action::ReadChanges
            | Action::Change(_)
            | Action::Rewind(_)
            | Action::StopJob(_)
            | Action::Compact(_)
            | Action::WriteNotesFor(_)
            | Action::TitleParts(_)
            | Action::Inspect
            | Action::Quit,
        )
        | None => None,
    }
}

/// Closes the session that was to be shown `next`, when there is one.
async fn close_unseen(next: Option<Next>) {
    if let Some(Next::Another(next)) = next {
        next.close().await;
    }
}

/// Gives the terminal back and prints the conversation, and then waits for what was still being got
/// ready, so that no folder of it stays behind.
async fn leave(
    closed: Result<State, Outcome>,
    shown: Shown,
    getting_ready: Option<JoinHandle<Result<Ready, Outcome>>>,
) -> Result<(), Outcome> {
    let printed = give_back_and_print(closed, shown).await;
    if let Some(task) = getting_ready
        && let Ok(Ok(Ready::Another(opening))) = task.await
    {
        // On the heap, so the future that holds it stays small.
        Box::pin(opening.give_up()).await;
    }
    printed
}

/// Gives the terminal back off the async thread and prints the conversation the screen `closed`
/// on, since both wait on a terminal that may have stopped reading.
async fn give_back_and_print(closed: Result<State, Outcome>, shown: Shown) -> Result<(), Outcome> {
    let printing = tokio::task::spawn_blocking(move || {
        terminal::give_back();
        // A session that failed has no conversation worth carrying on, so nothing is printed.
        if let Ok(state) = &closed {
            print_conversation(state, &shown);
        }
        shown.tidy();
    });
    let printed = printing.await;
    printed.map_err(|_| Outcome::Bug("the closing thread panicked".to_owned()))
}

/// Tells the screen that the session ends, and closes what keeps its thread from seeing that: an open
/// pager or editor, or a pick from the list of sessions.
fn free_the_screen(
    news: &std_mpsc::Sender<News>,
    stop_picking: &AtomicBool,
    open_program: &foreground::OpenProgram,
) {
    tell(news, News::SessionEnds);
    stop_picking.store(true, Ordering::Relaxed);
    open_program.stop();
}

/// Whether a quit pressed as the session closed is still in the channel.
fn quits_still(actions: &mut mpsc::Receiver<Action>) -> bool {
    let mut quits = false;
    while let Ok(action) = actions.try_recv() {
        quits |= leaves(Some(&action));
    }
    quits
}

/// Tells the screen `what`. It may have failed already, and then nobody draws it.
fn tell(news: &std_mpsc::Sender<News>, what: News) {
    let _ = news.send(what);
}

/// Tells the screen why nothing takes the session's place. A screen that has failed tells nobody.
fn tell_not_replaced(news: &std_mpsc::Sender<News>, outcome: &Outcome) {
    let (_, why) = outcome.status_and_last_line();
    tell(news, News::NotReplaced(why));
}

/// Waits for the session that is being got ready, or for ever when none is.
async fn got_ready(
    getting_ready: &mut Option<JoinHandle<Result<Ready, Outcome>>>,
) -> Result<Ready, Outcome> {
    let Some(task) = getting_ready else {
        return std::future::pending().await;
    };
    let ready = task.await;
    *getting_ready = None;
    ready.unwrap_or_else(|_| {
        Err(Outcome::Bug(
            "getting the new session ready panicked".to_owned(),
        ))
    })
}

/// Whether the screen's `action` leaves Halter. A screen that has gone does.
fn leaves(action: Option<&Action>) -> bool {
    matches!(action, None | Some(Action::Quit))
}

/// What the screen showed last, or the outcome of a session or a screen that failed.
fn closed_with(
    finished: Result<(), Outcome>,
    screen: thread::Result<std::io::Result<Drawn>>,
) -> Result<Drawn, Outcome> {
    match (finished, screen) {
        (Err(outcome), _) => Err(outcome),
        (Ok(()), Err(_)) => Err(Outcome::Bug("the screen's thread panicked".to_owned())),
        // A terminal that fails has most often gone, as when its window was closed. The
        // session closed as it does on a hang-up, so this is no failure of the session.
        (Ok(()), Ok(Err(error))) => Err(Outcome::Shown(format!(
            "session closed, since the terminal could no longer be used: {error}"
        ))),
        (Ok(()), Ok(Ok(drawn))) => Ok(drawn),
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

/// What the screen's `action` asks of the session that is `shown`, in order. It is nothing for what
/// is done here.
fn asked_of_the_session(action: Option<Action>, shown: &Shown) -> Vec<Command> {
    match action {
        Some(Action::TitleParts(titles)) => vec![titles_from(titles, shown)],
        // The screen says why there is no inspector, and asks for none then.
        Some(Action::Inspect) => {
            let inspector = shown.inspector.iter().cloned();
            inspector
                .map(|inspector| Command::Inspect(Box::new(inspector)))
                .collect()
        }
        Some(Action::CopyAndOpen { call_id, folder }) => copy_and_open(call_id, folder).into(),
        action => session_command(action).into_iter().collect(),
    }
}

/// The yes to the copy of `call_id`, after the word that commands may write in `folder`. That one
/// comes first, so that the record has it when the call goes on.
fn copy_and_open(call_id: String, folder: String) -> [Command; 2] {
    let change = SessionChange {
        opened_folder: Some(folder),
        ..SessionChange::default()
    };
    let decision = Decision::Allowed;
    [
        Command::Change(change),
        Command::Decide { call_id, decision },
    ]
}

/// Has the titles in the session that begins written as `titles` says.
async fn ask_for_titles(handle: &OpenSessionHandle, titles: StepTitles, shown: &Shown) {
    // The send fails only once the session has ended, and then its events close.
    let _ = handle.commands.send(titles_from(titles, shown)).await;
}

/// What has the titles in the session that is `shown` written as `titles` says.
fn titles_from(titles: StepTitles, shown: &Shown) -> Command {
    Command::TitleParts(match titles {
        StepTitles::Descriptive => shown.title_model.clone(),
        StepTitles::FileNames => None,
    })
}

/// What `action` asks of the session, or none for what is done here, which concerns the files of a
/// message, and for what [`asked_of_the_session`] knows more of. A screen that has gone ends the
/// session as a quit does.
fn session_command(action: Option<Action>) -> Option<Command> {
    let Some(action) = action else {
        return Some(Command::Close);
    };
    Some(match action {
        Action::Send(text) => Command::Message(text),
        Action::CarryOn => Command::CarryOn,
        Action::Cancel => Command::Cancel,
        Action::Decide { call_id, decision } => Command::Decide { call_id, decision },
        Action::PreviewRewind(to) => Command::PreviewRewind(to),
        Action::ReadDifferences(to) => Command::ReadDifferences(to),
        Action::ReadChanges => Command::ReadChanges,
        Action::Change(change) => Command::Change(change),
        Action::Rewind(to) => Command::Rewind(to),
        Action::StopJob(job) => Command::StopJob(job),
        Action::Compact(keep) => Command::Compact { keep },
        Action::WriteNotesFor(change) => Command::WriteNotesFor(change),
        // A session that takes this one's place closes it.
        Action::NewSession
        | Action::OpenSession(_)
        | Action::GiveMore(_)
        | Action::UseNewKey
        | Action::ChangeModel(_)
        | Action::Quit => Command::Close,
        Action::Inspect
        | Action::TitleParts(_)
        | Action::CopyAndOpen { .. }
        | Action::SendWithFiles(..)
        | Action::ReadFile(_)
        | Action::ListFiles(_)
        | Action::FindDropped { .. }
        | Action::TakePicture { .. }
        | Action::Open(_)
        | Action::ReadPart(_)
        | Action::ReadStep(_)
        | Action::ReadList(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quit_that_came_as_the_session_closed_counts_whatever_came_around_it() {
        for (pressed, quits) in [
            (vec![], false),
            (vec![Action::CarryOn, Action::Cancel], false),
            (vec![Action::CarryOn, Action::Quit, Action::Cancel], true),
        ] {
            let (keys, mut actions) = mpsc::channel(4);
            for action in pressed {
                keys.try_send(action).unwrap();
            }
            assert_eq!(quits_still(&mut actions), quits);
        }
    }

    #[test]
    fn a_session_opened_again_tells_what_is_new_about_its_reviewer_or_that_it_is_gone() {
        let ready = |warnings: &[&str]| {
            Ok(ReadyReviewer {
                model: crate::model_choices::new_profile().model,
                warnings: warnings.iter().map(|&said| said.to_owned()).collect(),
            })
        };
        let gone = || Err("its profile is gone".to_owned());
        for (was, before, now, who, said) in [
            (
                WhenAsked::Review,
                ready(&["files"]),
                ready(&["same", "files"]),
                WhenAsked::Review,
                vec!["same"],
            ),
            (
                WhenAsked::Ask,
                ready(&["files"]),
                ready(&["same", "files"]),
                WhenAsked::Ask,
                vec!["same"],
            ),
            (
                WhenAsked::Review,
                gone(),
                ready(&["files"]),
                WhenAsked::Review,
                vec!["files"],
            ),
            (
                WhenAsked::Review,
                ready(&[]),
                gone(),
                WhenAsked::Ask,
                vec!["Ask mode. You answer every question, since its profile is gone."],
            ),
            (WhenAsked::Ask, ready(&[]), gone(), WhenAsked::Ask, vec![]),
        ] {
            let said: Vec<String> = said.into_iter().map(str::to_owned).collect();
            assert_eq!(who_goes_on_answering(was, &before, &now), (who, said));
        }
    }

    #[test]
    fn a_folder_is_open_in_the_record_before_the_copy_is_allowed() {
        let [change, yes] = copy_and_open("call_7".to_owned(), "/home/user/Desktop".to_owned());
        let opened = Some("/home/user/Desktop".to_owned());
        assert!(matches!(change, Command::Change(change) if change.opened_folder == opened));
        let (call_id, decision) = ("call_7".to_owned(), Decision::Allowed);
        assert_eq!(yes, Command::Decide { call_id, decision });
    }

    #[test]
    fn each_screen_action_asks_the_session_for_its_own_command() {
        use halter_core::receipt::RewindKind;
        use halter_core::rewind::RewindTo;
        use halter_core::rewind_plan::Include;

        for decision in [Decision::Allowed, Decision::Refused] {
            assert_eq!(
                session_command(Some(Action::Decide {
                    call_id: "call_7".to_owned(),
                    decision,
                })),
                Some(Command::Decide {
                    call_id: "call_7".to_owned(),
                    decision,
                })
            );
        }
        assert_eq!(
            session_command(Some(Action::Send("more".to_owned()))),
            Some(Command::Message("more".to_owned()))
        );
        let to = RewindTo {
            target: 8,
            kind: RewindKind::Files,
            include: Include {
                interrupted: true,
                job_changes: false,
            },
        };
        let change = SessionChange {
            hosts_taken_back: vec!["files.example".to_owned()],
            ..SessionChange::default()
        };
        for (action, command) in [
            (Action::PreviewRewind(to), Command::PreviewRewind(to)),
            (Action::ReadDifferences(to), Command::ReadDifferences(to)),
            (Action::ReadChanges, Command::ReadChanges),
            (Action::Rewind(to), Command::Rewind(to)),
            (Action::StopJob(2), Command::StopJob(2)),
            (Action::Change(change.clone()), Command::Change(change)),
            (
                Action::Compact(Some("the parser".to_owned())),
                Command::Compact {
                    keep: Some("the parser".to_owned()),
                },
            ),
        ] {
            assert_eq!(session_command(Some(action)), Some(command));
        }
        assert_eq!(
            session_command(Some(Action::CarryOn)),
            Some(Command::CarryOn)
        );
        assert_eq!(session_command(Some(Action::Cancel)), Some(Command::Cancel));
        assert_eq!(session_command(Some(Action::Quit)), Some(Command::Close));
        assert_eq!(
            session_command(Some(Action::NewSession)),
            Some(Command::Close)
        );
        assert_eq!(session_command(None), Some(Command::Close));
    }

    #[test]
    fn a_quit_and_a_screen_that_has_gone_leave_halter() {
        assert!(leaves(Some(&Action::Quit)));
        assert!(leaves(None));
        assert!(!leaves(Some(&Action::Cancel)));
    }

    #[test]
    fn a_session_says_which_limits_of_the_one_before_it_are_gone() {
        use SandboxSetting::{Os, Outside};

        let limits = |read_only, sandbox| Limits { read_only, sandbox };
        for (before, now, said) in [
            (limits(true, Os), limits(true, Os), vec![]),
            (limits(false, Outside), limits(true, Os), vec![]),
            (
                limits(true, Os),
                limits(false, Os),
                vec![NO_LONGER_READ_ONLY],
            ),
            (
                limits(false, Os),
                limits(false, Outside),
                vec![NO_LONGER_IN_THE_SANDBOX],
            ),
        ] {
            assert_eq!(before.lifted_in(now).collect::<Vec<_>>(), said);
        }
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
            carry_on_command(Activity::Idle, "0193f2a1", None),
            "halter resume 0193f2a1 \"...\""
        );
        assert_eq!(
            carry_on_command(
                Activity::Idle,
                "0193f2a1",
                Some(Path::new("/tmp/my sessions"))
            ),
            "halter resume 0193f2a1 \"...\" --session-dir '/tmp/my sessions'"
        );
        assert_eq!(
            carry_on_command(Activity::Idle, "0193f2a1", Some(Path::new("runs/it's"))),
            r#"halter resume 0193f2a1 "..." --session-dir 'runs/it'\''s'"#
        );
        assert_eq!(
            carry_on_command(Activity::Idle, "0193f2a1", Some(Path::new("runs-2.d/x"))),
            "halter resume 0193f2a1 \"...\" --session-dir runs-2.d/x"
        );
    }

    #[test]
    fn a_prompt_still_cut_off_is_carried_on_from_the_screen() {
        assert_eq!(
            carry_on_command(Activity::CutOff, "0193f2a1", Some(Path::new("runs"))),
            "halter --resume 0193f2a1 --session-dir runs"
        );
    }

    #[test]
    fn a_signal_that_comes_as_a_session_is_picked_opens_nothing() {
        let picked = || Some("0193f2a1".to_owned());
        assert_eq!(unless_stopped(picked(), &AtomicBool::new(true)), None);
        assert_eq!(unless_stopped(picked(), &AtomicBool::new(false)), picked());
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
