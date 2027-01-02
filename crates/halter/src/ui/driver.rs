//! The UI's own thread: takes the session's events and the keys pressed, passes on what the keys
//! ask for, and redraws when something changed.

mod github_connect;
mod page_work;

use crate::adapter::{Adapter, ForSession};
use crate::granted_keys::GrantedKeys;
use crate::stored_keys::stored_keys;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::ExitStatus;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use halter_core::advisor::ASK_ADVISOR;
use halter_core::changed_profile::{ChangedProfile, profile_now, profiles_so_far};
use halter_core::checkpoints::CheckpointFailure;
use halter_core::clock::Clock;
use halter_core::event::SessionChange;
use halter_core::explorer::EXPLORE;
use halter_core::extensions::OfferedSkill;
use halter_core::helper_run::read_helper_lines;
use halter_core::hook::Hook;
use halter_core::key_address::KeyAddress;
use halter_core::key_store::KeyOwner;
use halter_core::key_store::KeyStore;
use halter_core::notes::NoteAnswer;
use halter_core::notes::PROPOSE_NOTE;
use halter_core::policy::{
    AdvisorSettings, ChangeOutcome, OnlyLocal, Policy, PolicyChange, PolicyError, offered_tool_name,
};
use halter_core::profile::Prices;
use halter_core::profile::{ModelSettings, Profile};
use halter_core::proxy::public_hosts::PublicHosts;
use halter_core::record::in_use;
use halter_core::request_estimate::conversation_tokens;
use halter_core::rewind::checkbox_file::CheckboxFile;
use halter_core::rewind::differences::FileDifferences;
use halter_core::rewind::part_changes::PartChanges;
use halter_core::saved_model::Saved;
use halter_core::session::Event;
use halter_core::session_list::sessions_of;
use halter_core::skills::Skill;
use halter_core::tool::output_file::OUTPUTS_FOLDER;
use halter_core::tool_word::ToolWord;
use halter_models::KNOWN_PROVIDERS;
use jiff::Timestamp;
use nix::errno::Errno;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use ratatui::crossterm::event::{self, Event as TerminalEvent, KeyCode, KeyEvent, KeyModifiers};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate,
};
use tokio::runtime::Handle;
use tokio::sync::mpsc::Sender;

use crate::additions::Addition;
use crate::advisor_setup::{Advised, save_advisor};
use crate::credentials::Credentials;
use crate::github_app::GitHubApp;
use crate::halter_home::ProfilePlace;
use crate::halter_home::{advisor_path, home_folder};
use crate::held_prompts::HeldPrompts;
use crate::hook_scripts;
use crate::hub_work::DownloadAsk;
use crate::kept_model::keep_for_new_sessions;
use crate::key_test::KeyTest;
use crate::key_test::owner_of;
use crate::listed_hooks::{in_the_session, listed_hooks, set_with};
use crate::listed_servers::listed_servers;
use crate::listed_skills::listed_skills;
use crate::model_choices::{ModelChoices, Picked};
use crate::models_here::models_here;
use crate::own_runtime::wait_here;
use crate::policy_profiles::{PolicyProfile, advisor_model, policy_profiles, profile_at};
use crate::policy_settings::{PolicySettings, keep_answer};
use crate::project_notes::ProjectNotes;
use crate::server_config::ServerConfig;
use crate::server_review::{ReadServer, Started};
use crate::server_setup::{Added, Found, NewServer, ProgramFolders, find};
use crate::session_hooks::pinned_key;
use crate::show_setup::Pages;
use crate::skill_page::skill_page;
use crate::skills_here::SkillsHere;
use crate::ui::ansi_text::ansi_text;
use crate::ui::clipboard::Clipboard;
use crate::ui::file_differences::difference_lines;
use crate::ui::file_list::ListedFile;
use crate::ui::foreground::OpenProgram;
use crate::ui::gate_question::scripts_text;
use crate::ui::item_lines::{ItemLook, dollars, token_count};
use crate::ui::item_lines::{cost_of, plain};
use crate::ui::items::Items;
use crate::ui::key_names::{self, KeyNames};
use crate::ui::layout::{Layout, Spacing, View};
use crate::ui::mode_switch::{switch_mode, who_answers_now};
use crate::ui::model_facts::price_of_a_cache_miss;
use crate::ui::model_page::{BesideTheAdvisor, ModelPage};
use crate::ui::named_files::Answer;
use crate::ui::page_server::SentComments;
use crate::ui::run_parts::{FilesOfPart, FilesOfStep, ListOfPrompt};
use crate::ui::screen::{Facts, draw};
use crate::ui::session_picker::{self, LeavesTo, Picker};
use crate::ui::settings::Setting;
use crate::ui::settings_page::api_keys::{KeyUse, KeyUser};
use crate::ui::settings_page::{
    BrokenFile, CHANGED_MEANWHILE, InForce, NEW_ONES_RUN_IT, PolicyFile, Reviewed, SettingsPage,
    ToReview, advisor_named, hook_stays_off, hook_switched_here, new_sessions_only,
    own_tool_switched_here, saved, search_switched_here, server_switched_here, set_here,
    skill_not_shown, skill_not_switched, skill_switched_here, taken_back, words_for_a_tool,
    words_for_the_search,
};
use crate::ui::state::{
    Action, Activity, Focus, ModelsAsk, NotesAsk, ScreenAction, SettingsAsk, State, Taken,
};
use crate::ui::step_files::StepFiles;
use crate::ui::terminal::{self, Mouse, Screen};
use crate::ui::{editor, pager, settings, with_home_as_tilde};
use crate::web_search_setup::search_problem;

/// What the screen hands the terminal to while it is away, and the file it keeps the user's
/// look in.
pub(crate) struct Handover {
    /// Who gets the mouse when the screen takes the terminal back.
    pub(crate) mouse: Mouse,
    /// The shell command that shows the conversation a page at a time.
    pub(crate) pager: String,
    /// The shell command that opens a file in the user's editor.
    pub(crate) editor: String,
    /// Where the text being written is kept while the editor has it.
    pub(crate) editor_file: PathBuf,
    /// The pager or the editor while it is open, so the session's side can end it.
    pub(crate) open_program: Arc<OpenProgram>,
    /// Where the look the user chose is kept, or why there is nowhere to keep it.
    pub(crate) settings_file: Result<PathBuf, String>,
    /// Where copies go.
    pub(crate) clipboard: Clipboard,
    /// The user's notes about the project, or why there is nowhere to keep them.
    pub(crate) notes: Result<ProjectNotes, String>,
    /// The pages of the project, or none when the session can show none.
    pub(crate) pages: Option<Pages>,
    /// What the screen's thread waits on for answers from this machine's model servers.
    pub(crate) runtime: Handle,
    /// Where a new session has its profile from, or why there is no such place.
    pub(crate) profile: Result<ProfilePlace, String>,
    /// The user's policy file, or none when Halter has no home folder.
    pub(crate) policy: Option<PolicySettings>,
    /// The open session's public hosts, or none when it runs without Halter's sandbox.
    pub(crate) public_hosts: Option<PublicHosts>,
    /// The place that the open session has for skills, or none when it can get no more.
    pub(crate) skills: Option<SkillsHere>,
    /// The hooks that the open session was given.
    pub(crate) hooks: Vec<Hook>,
    /// The credentials as the page knows them: the open session's, until the user stores another one
    /// on the page. The session goes on with its own.
    pub(crate) credentials: RefCell<Credentials>,
    /// The names of the credentials that the command line grants the session's commands.
    pub(crate) granted: GrantedKeys,
    /// Whether the session has a cost cap, which needs prices.
    pub(crate) has_cost_cap: bool,
    /// The folder the sessions are in, or why there is none.
    pub(crate) sessions: Result<PathBuf, String>,
    /// Set by the session's side to close the list of earlier sessions.
    pub(crate) stop_picking: Arc<AtomicBool>,
}

/// What the screen hears while it runs.
#[derive(Debug)]
pub(crate) enum News {
    /// An event of the session it shows. Boxed, since it is far larger than a reason.
    Session(Box<Event>),
    /// The session the user asked for could not take this one's place, for this reason.
    NotReplaced(String),
    /// What is typed like this after an `@` was read.
    FileRead {
        /// What is typed.
        typed: String,
        /// What came of it.
        answer: Answer,
    },
    /// The files that can follow an `@` were found.
    FilesListed {
        /// The folder they are in as it is typed, or none for the project.
        folder: Option<String>,
        /// The files.
        files: Vec<ListedFile>,
    },
    /// The paths that were pasted lead to the files with these names, or not all of them to files.
    DroppedFound {
        /// The number of the arrival that asked for them.
        arrival: u64,
        /// The names, if they are all there.
        names: Option<Vec<String>>,
    },
    /// What was on the clipboard was taken, or there was no picture.
    PictureTaken {
        /// The number of the arrival that asked for it.
        arrival: u64,
        /// What it was, or what the user is told.
        taken: Result<Taken, String>,
    },
    /// A picture was opened in the user's viewer, or the user is told this.
    Opened(Result<(), String>),
    /// Which files a part of the work changed was read.
    PartRead {
        /// The part.
        of: FilesOfPart,
        /// What it changed, or none when nobody can tell.
        read: Result<Option<PartChanges>, CheckpointFailure>,
    },
    /// Which files a command changed was read.
    StepRead {
        /// Its step.
        of: FilesOfStep,
        /// What it changed, or none when nobody can tell or that is no file.
        read: Result<Option<StepFiles>, CheckpointFailure>,
    },
    /// The file with the checkboxes of a prompt was read.
    ListRead {
        /// The prompt.
        of: ListOfPrompt,
        /// What became of them, or none when nobody can tell or there are none.
        read: Result<Option<CheckboxFile>, CheckpointFailure>,
    },
    /// The session was asked to end from outside the screen, as by a signal.
    SessionEnds,
    /// The user sent comments from a page in their browser.
    Comments(SentComments),
    /// The project is on this branch now, or on none.
    BranchSwitched(Option<String>),
}

/// The shortest time between two frames, so the screen redraws at most 30 times a second.
pub(crate) const FRAME: Duration = Duration::from_millis(33);

/// How often the counter of a model call that has sent nothing back moves on.
const TICK: Duration = Duration::from_secs(1);

/// The terminal's bell. Most terminals show it as a badge or a notification on a window that is
/// out of sight.
const BELL: &[u8] = b"\x07";

/// Runs the screen until the session has ended, which is when `events` closes, and leaves in
/// `state` what the screen showed last.
///
/// Keys go to the state, and what they ask of the session goes to `actions`. The branch in
/// `facts` follows the news of it. The screen never waits on the session, and the session never
/// waits on the screen. Returns the error of a terminal that failed, as one that was closed does.
#[expect(
    clippy::too_many_arguments,
    reason = "the screen's own thread gets everything it uses here, once"
)]
pub(crate) fn run_screen(
    screen: &mut Screen,
    state: &mut State,
    facts: &mut Facts,
    keys: &KeyNames,
    handover: &Handover,
    clock: &(impl Clock + Clone + 'static),
    events: &Receiver<News>,
    actions: &Sender<Action>,
) -> io::Result<()> {
    let mut changed = true;
    let mut last_frame = None;
    loop {
        loop {
            match events.try_recv() {
                Ok(news) => {
                    match news {
                        News::Session(event) => state.take_event(*event),
                        News::NotReplaced(why) => state.not_replaced(&why),
                        News::FileRead { typed, answer } => state.file_read(&typed, answer),
                        News::FilesListed { folder, files } => {
                            state.files_listed(folder.as_deref(), files);
                        }
                        News::DroppedFound { arrival, names } => {
                            state.dropped_found(arrival, names);
                        }
                        News::PictureTaken { arrival, taken } => {
                            state.picture_taken(arrival, taken);
                        }
                        News::Opened(Ok(())) => {}
                        News::Opened(Err(why)) => state.not_opened(why),
                        News::PartRead { of, read } => state.part_read(&of, &read),
                        News::StepRead { of, read } => state.step_read(&of, read),
                        News::ListRead { of, read } => state.list_read(&of, read),
                        News::Comments(sent) => {
                            if state.is_held() {
                                // A local model's server may have started since.
                                look_at_its_model(&in_force_now(state, facts, handover), state);
                            }
                            take_comments(state, sent, actions);
                        }
                        News::SessionEnds => state.session_ends(),
                        News::BranchSwitched(branch) => facts.branch = branch,
                    }
                    changed = true;
                    do_screen_action(screen, state, facts, handover, clock, actions)?;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        state.note_sleep(clock.now(), clock.awake());
        changed |= state.time_passed(clock.now());
        changed |= state.cache_time_changed(&facts.model, clock.now());
        if let Some(action) = state.due() {
            changed = true;
            // As for a key, below.
            let _ = actions.blocking_send(action);
        }
        changed |= take_tested_key(state, facts, handover, clock.now());
        changed |= look_at_jobs(state, facts, &handover.sessions, clock.now());
        changed |= take_hub_news(state, facts, handover, clock.now());
        let now = clock.now();
        let since_frame = last_frame.map_or(Duration::MAX, |then| since(then, now));
        let ticking = state.counting() && since_frame >= TICK;
        if (changed || ticking) && since_frame >= FRAME {
            execute!(screen.backend_mut(), BeginSynchronizedUpdate)?;
            screen.draw(|frame| draw(frame, state, facts, keys, now))?;
            execute!(screen.backend_mut(), EndSynchronizedUpdate)?;
            changed = false;
            last_frame = Some(now);
        }
        wait_for_the_terminal(io::stdin().as_fd(), FRAME)?;
        // Keys that came are read, and so is a change of the window's size, which comes as a
        // signal and not as input.
        while input_came()? {
            changed = true;
            match event::read()? {
                TerminalEvent::Key(key) => {
                    if let Some(action) = state.take_key_at(key, clock.now()) {
                        // The send fails only once the session has ended, and then `events`
                        // closes too.
                        let _ = actions.blocking_send(action);
                    }
                    do_screen_action(screen, state, facts, handover, clock, actions)?;
                }
                TerminalEvent::Paste(text) => state.take_paste(&text),
                TerminalEvent::Mouse(mouse) => {
                    state.take_mouse(mouse, clock.now());
                    do_screen_action(screen, state, facts, handover, clock, actions)?;
                }
                TerminalEvent::Resize(..) => {}
                TerminalEvent::FocusGained => state.focus = Focus::In,
                TerminalEvent::FocusLost => state.focus = Focus::Out,
            }
        }
    }
}

/// Has the page of background jobs, when it is shown, read what they have printed by `now`. Returns
/// whether the screen changed.
fn look_at_jobs(
    state: &mut State,
    facts: &Facts,
    sessions: &Result<PathBuf, String>,
    now: Timestamp,
) -> bool {
    let Ok(sessions) = sessions else {
        return false;
    };
    let outputs = sessions.join(&facts.session_id).join(OUTPUTS_FOLDER);
    state.look_at_jobs(&outputs, now)
}

/// Does what the last key asked of the screen itself, if anything.
fn do_screen_action(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    clock: &(impl Clock + Clone + 'static),
    actions: &Sender<Action>,
) -> io::Result<()> {
    let Some(action) = state.screen_action.take() else {
        return Ok(());
    };
    match action {
        ScreenAction::Pager => {
            let width = usize::from(screen.size()?.width);
            let text = whole_conversation(state, &state.items, state.activity, clock.now(), width);
            show_in_pager(screen, state, handover, &text)?;
        }
        ScreenAction::ReadHelper(helper) => {
            let width = usize::from(screen.size()?.width);
            match helper_text(state, facts, &handover.sessions, helper, clock.now(), width) {
                Ok(text) => {
                    show_in_pager(screen, state, handover, &text)?;
                }
                Err(why) => {
                    state.note = Some(format!("Halter can't show what the helper did: {why}."));
                }
            }
        }
        ScreenAction::ReadScripts(files) => {
            let text = scripts_text(&facts.workspace, &files);
            show_in_pager(screen, state, handover, &text)?;
        }
        ScreenAction::ReadText(text) => {
            let text = state.glyphs.text(plain(&text));
            show_in_pager(screen, state, handover, &text)?;
        }
        ScreenAction::Differences { place, differences } => {
            show_differences(screen, state, handover, &place, &differences)?;
        }
        ScreenAction::Copy(text) => {
            state.take_copied(handover.clipboard.copy(&text, screen.backend_mut())?);
        }
        ScreenAction::CopyMeterCommand => {
            let command = &facts.meter_command;
            state.take_copied(handover.clipboard.copy(command, screen.backend_mut())?);
        }
        ScreenAction::Redraw => redraw_everything(screen)?,
        ScreenAction::Editor(text) => match edited(screen, handover, &text)? {
            Ok(edited) => state.take_edited(&edited),
            Err(why) => state.note = Some(format!("Your prompt was not changed: {why}.")),
        },
        ScreenAction::Remember(setting) => {
            if let (Setting::OpenPages(open), Some(pages)) = (setting, &handover.pages) {
                pages.browser.opens_by_itself(open);
            }
            let kept = handover
                .settings_file
                .as_ref()
                .map_err(|unset| format!("{unset}, so the setting lasts this session only"))
                .and_then(|path| settings::remember(path, setting));
            if let Err(problem) = kept {
                state.note = Some(problem);
            }
        }
        ScreenAction::Notes(ask) => match &handover.notes {
            Ok(notes) => do_with_notes(screen, state, handover, notes, clock.now(), ask)?,
            Err(why) => match ask {
                NotesAsk::Remember(text) => {
                    let why = format!("The note was not kept: {why}.");
                    state.not_kept(text.as_str(), &why);
                }
                NotesAsk::Show | NotesAsk::Answer(..) | NotesAsk::Edit(_) => {
                    state.note = Some(format!("Halter can't keep notes here: {why}."));
                }
            },
        },
        ScreenAction::Pages(ask) => {
            page_work::do_with_pages(screen, state, facts, handover, ask)?;
        }
        ScreenAction::Models(ask) => {
            let asked = do_with_models(screen, state, facts, handover, clock.now(), ask)?;
            ask_the_session(actions, asked);
        }
        ScreenAction::KeepAnswer(choice) => {
            state.notice(keep_answer(handover.policy.as_ref(), &choice, clock));
        }
        ScreenAction::Settings(ask) => {
            settings_action(screen, state, facts, handover, clock, actions, ask)?;
        }
        ScreenAction::SwitchMode => {
            let in_force = in_force_now(state, facts, handover);
            ask_the_session(actions, switch_mode(state, &in_force));
        }
        ScreenAction::Sessions => {
            if let Some(session_id) = pick_session(screen, state, facts, handover, clock)? {
                ask_the_session(actions, state.open_session(session_id));
            }
        }
        ScreenAction::Bell => {
            let out = screen.backend_mut();
            out.write_all(BELL)?;
            out.flush()?;
        }
    }
    Ok(())
}

fn settings_action(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    clock: &(impl Clock + Clone + 'static),
    actions: &Sender<Action>,
    ask: SettingsAsk,
) -> io::Result<()> {
    match &handover.policy {
        Some(policy) => {
            let named_keys = matches!(ask, SettingsAsk::NamedKeys);
            if let SettingsAsk::ApiKey(ask) = ask {
                do_with_api_keys(state, facts, handover, ask);
            } else {
                let changed = do_with_settings(screen, state, facts, handover, policy, clock, ask)?;
                ask_the_session(actions, changed);
            }
            if named_keys && let Some(page) = state.settings_page() {
                page.show_api_keys();
            }
        }
        None => {
            state.note = Some(
                "Halter has no settings to show: neither HALTER_HOME nor HOME is set.".to_owned(),
            );
        }
    }
    Ok(())
}

/// The conversation in `items` as the user's pager gets it, for a window `width` columns wide. The
/// pager is for reading all of it, so it is in the full view.
fn whole_conversation(
    state: &State,
    items: &Items,
    activity: Activity,
    now: Timestamp,
    width: usize,
) -> String {
    let theme = state.colours();
    let everything = ItemLook {
        width,
        layout: Layout {
            view: View::Full,
            spacing: Spacing::Roomy,
            picture_hint: None,
            page_key: None,
        },
        theme,
    };
    let lines = items.whole_lines(activity, now, &everything);
    state.glyphs.text(ansi_text(&lines, &theme))
}

/// The conversation of the session's helper number `helper`, read from its own record, or why it
/// can't be read.
fn helper_text(
    state: &State,
    facts: &Facts,
    sessions: &Result<PathBuf, String>,
    helper: u32,
    now: Timestamp,
    width: usize,
) -> Result<String, String> {
    let sessions = sessions.as_ref().map_err(Clone::clone)?;
    let lines = read_helper_lines(sessions, &facts.session_id, helper);
    let mut own = State::new();
    own.show_earlier(&lines.map_err(|why| why.to_string())?);
    let activity = if state.helper_runs(helper) {
        Activity::Working
    } else {
        own.activity
    };
    Ok(whole_conversation(state, &own.items, activity, now, width))
}

/// Asks `action` of the session, if there is one to ask.
fn ask_the_session(actions: &Sender<Action>, action: Option<Action>) {
    if let Some(action) = action {
        // The send fails only once the session has ended, as in `run_screen`.
        let _ = actions.blocking_send(action);
    }
}

/// Does what a key asked of the models that Halter can work with, and returns what the session is
/// asked for it, if anything.
fn do_with_models(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    now: Timestamp,
    ask: ModelsAsk,
) -> io::Result<Option<Action>> {
    match ask {
        ModelsAsk::Show(name) => find_models(state, facts, handover, now, name.as_deref()),
        ModelsAsk::ShowForTheAdvisor => find_models_for_the_advisor(state, facts, handover, now),
        ModelsAsk::Keep => state.note = Some(kept_for_new_sessions(state, handover)),
        ModelsAsk::Edit => {
            if let Ok(place) = &handover.profile {
                let failed = opened(screen, handover, place.path(), None)?;
                find_models(state, facts, handover, now, None);
                if failed.is_some() {
                    state.note = failed;
                }
            }
        }
        ModelsAsk::AddAccount(provider) => add_model_key(state, facts, handover, provider),
        ModelsAsk::TestKey(of, key) => {
            state.key_test = Some(KeyTest::start(&handover.runtime, of, key));
        }
        ModelsAsk::Hub(ask) => {
            let setting = facts.in_force.sandbox;
            state.hub.ask(&handover.runtime, setting, ask);
        }
        ModelsAsk::Download(ask) => {
            let begins = ask != DownloadAsk::Stop;
            let setting = facts.in_force.sandbox;
            match state.hub.download(&handover.runtime, setting, ask) {
                Ok(()) if begins => state.download_began(),
                Ok(()) => {
                    state.set_loading(None);
                    look_at_downloads_again(state);
                }
                Err(why) => state.tell_of_the_download(why),
            }
        }
        ModelsAsk::LookAgain => {
            let in_force = in_force_now(state, facts, handover);
            if model_came(&in_force, state) {
                state.takes_new_key();
                return Ok(None);
            }
            let why = why_this_one_waits(in_force.only_local, &in_force, state);
            return Ok(state.looked_again(why));
        }
    }
    Ok(None)
}

fn add_model_key(state: &mut State, facts: &Facts, handover: &Handover, provider: &str) {
    let Some(settings) = &handover.policy else {
        state.note = Some("Halter has no settings or key store here.".to_owned());
        return;
    };
    let mut in_force = in_force_now(state, facts, handover);
    in_force.take_key_inventory(key_providers_for_settings(
        state,
        handover,
        in_force.sandbox,
    ));
    let file = page_file(settings.read(), settings, facts, handover, &in_force);
    if !state.show_model_key_form(SettingsPage::new(file, in_force), provider) {
        state.note =
            Some("Halter cannot open the add-key form with the current settings.".to_owned());
    }
}

/// What a page is told when the session has too much to take in, or has just ended.
const BUSY: &str = "Halter is busy. Try again.";

/// Sends on the comments that came from a page, and tells the page whether they are on their way.
fn take_comments(state: &mut State, sent: SentComments, actions: &Sender<Action>) {
    let SentComments { comments, taken } = sent;
    let place = match state.keeps_comments_out() {
        Some(why) => Err(why),
        None => actions.try_reserve().map_err(|_| BUSY.to_owned()),
    };
    let place = match place {
        Ok(place) => place,
        Err(why) => {
            // The page can be closed by now.
            let _ = taken.send(Err(why));
            return;
        }
    };
    // A page that was told that nobody answered still has them, and the user can send them again.
    if taken.send(Ok(())).is_ok() {
        place.send(state.comments_came(&comments));
    }
}

/// Stores the key that its provider has answered about, when it takes it, and shows that
/// provider's models. When something else came onto the screen meanwhile, a note says what became
/// of the key. Returns whether the screen changed.
fn take_tested_key(state: &mut State, facts: &Facts, handover: &Handover, now: Timestamp) -> bool {
    let Some(test) = state.key_test.take_if(|test| test.is_done()) else {
        return false;
    };
    if let Some(account) = test.account().map(str::to_owned) {
        let provider = test.provider().name;
        let setting = facts.in_force.sandbox;
        if !state
            .settings_page()
            .is_some_and(|page| page.waits_for_key(provider, &account))
        {
            return true;
        }
        let saved = stored_keys(setting)
            .ok_or_else(|| "Halter has no place to save a key in this session.".to_owned())
            .and_then(|store| test.finish(&handover.runtime, &store));
        state.settings_changed |= saved.is_ok();
        if saved.is_ok() && state.return_to_key_picker(Some(&account)) {
            state.note = Some(format!(
                "Saved {account}. This session's key did not change."
            ));
            return true;
        }
        let providers = key_providers_for_settings(state, handover, setting);
        if let Some(page) = state.settings_page() {
            page.key_add_result(provider, &account, saved, providers);
        }
        return true;
    }
    let provider = test.provider();
    let saved = stored_keys(facts.in_force.sandbox)
        .ok_or_else(|| "Halter has no place to save a key in this session.".to_owned())
        .and_then(|store| test.finish(&handover.runtime, &store));
    if let Some(said) = state.take_key_answer(provider, saved) {
        find_models_again(state, facts, handover, now);
        state.show_provider(provider.name);
        state.note.get_or_insert(said);
    }
    true
}

/// Takes in what Hugging Face answered and how far the download is. Returns whether the screen
/// changed.
fn take_hub_news(state: &mut State, facts: &Facts, handover: &Handover, now: Timestamp) -> bool {
    let answer = state.hub.answer(&handover.runtime);
    let mut changed = answer.is_some();
    if let Some(answer) = answer {
        state.take_hub_answer(answer);
    }
    let loading = state.hub.loading(now);
    changed |= state.set_loading(loading);
    let Some(ended) = state.hub.ended(&handover.runtime) else {
        return changed;
    };
    state.set_loading(None);
    look_at_downloads_again(state);
    if let Some(came) = state.download_ended(ended) {
        let place = state.models_page().map(|page| page.place());
        find_models_again(state, facts, handover, now);
        if let Some((page, place)) = state.models_page().zip(place) {
            page.go_back_to(&place);
        }
        state.note.get_or_insert(came.in_short());
    }
    true
}

/// Shows on the page of models, when it is shown, which downloads there are now.
fn look_at_downloads_again(state: &mut State) {
    if let Some(page) = state.models_page()
        && let Some(before) = page.downloads()
        && let Some(now) = before.looked_at_again()
    {
        page.set_downloads(now);
    }
}

/// Makes the page of models that is open anew, for the session's model or the advisor's.
fn find_models_again(state: &mut State, facts: &Facts, handover: &Handover, now: Timestamp) {
    let is_for_the_advisor = state
        .models_page()
        .is_some_and(|page| page.is_for_the_advisor());
    if is_for_the_advisor {
        find_models_for_the_advisor(state, facts, handover, now);
    } else {
        find_models(state, facts, handover, now, None);
    }
}

/// Who allows only local models by `one` or by `other`.
fn where_either_asks(one: OnlyLocal, other: OnlyLocal) -> OnlyLocal {
    OnlyLocal {
        by_user: one.by_user || other.by_user,
        by_project: one.by_project || other.by_project,
    }
}

/// Finds the models that can advise, and shows them.
fn find_models_for_the_advisor(
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    now: Timestamp,
) {
    let in_force = in_force_now(state, facts, handover);
    let policy = handover.policy.as_ref().map(PolicySettings::read);
    let policy = policy.and_then(Result::ok);
    // The advisor is for new sessions too, which go by the policy file as it is now.
    let of_new_ones = policy.as_ref().map(|policy| policy.only_local);
    let only_local = where_either_asks(in_force.only_local, of_new_ones.unwrap_or_default());
    // A flag that sets the session's model says nothing of the advisor, whose profile is a file of
    // its own.
    let profile = ProfilePlace::without_flags().ok();
    let (choices, problem) = models_here(
        &handover.runtime,
        state.lines(),
        in_force.sandbox,
        profile.as_ref(),
        only_local,
        now,
    );
    let advisor = policy.as_ref().and_then(advisor_model).and_then(Result::ok);
    let beside = BesideTheAdvisor {
        session: profile_now(state.lines()).map(|now| now.model.clone()),
        advisor,
    };
    state.show_models_for_the_advisor(ModelPage::for_the_advisor(choices, beside));
    if problem.is_some() {
        state.note = problem;
    }
}

/// Finds the models that the session can change to, and shows them or takes the one that `name`
/// stands for.
fn find_models(
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    now: Timestamp,
    name: Option<&str>,
) {
    if state.lines().is_empty() {
        // Its first line is not here yet, so it asks again, and nothing is looked at twice.
        state.show_models(ModelChoices::default(), name);
        return;
    }
    let in_force = in_force_now(state, facts, handover);
    look_at_its_model(&in_force, state);
    let (choices, problem) = models_here(
        &handover.runtime,
        state.lines(),
        in_force.sandbox,
        handover.profile.as_ref().ok(),
        in_force.only_local,
        now,
    );
    state.show_models(choices, name);
    if problem.is_some() {
        state.note = problem;
    }
}

/// Makes the model that the session uses the one new sessions start with, and says what came of it.
fn kept_for_new_sessions(state: &State, handover: &Handover) -> String {
    let Some((now, filled)) = profiles_so_far(state.lines()).last() else {
        return "The session has not started yet.".to_owned();
    };
    let id = plain(&now.model.id);
    let change = ChangedProfile::new(now.clone(), filled.cloned());
    let kept = match &handover.profile {
        Ok(place) => keep_for_new_sessions(&handover.runtime, &change, place.path()),
        Err(unset) => Err(format!("New sessions keep their model: {unset}.")),
    };
    match kept {
        Ok(Saved::Changed) => format!("New sessions use {id} too now."),
        Ok(Saved::AsItWas) => format!("This session uses {id} already, and so do new ones."),
        Err(why) => why,
    }
}

/// Shows the project's earlier sessions over the open one until the user picks one or goes back,
/// and returns the id of the one they picked. Says in a note why there is none to pick.
fn pick_session(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    clock: &impl Clock,
) -> io::Result<Option<String>> {
    let sessions = handover.sessions.as_ref().map_err(Clone::clone);
    let listed = sessions.and_then(|sessions| {
        sessions_of(sessions, &facts.workspace)
            .map(|list| (sessions, list))
            .map_err(|error| error.to_string())
    });
    let (sessions, mut list) = match listed {
        Ok(listed) => listed,
        Err(why) => {
            state.note = Some(format!("Halter can't list the earlier sessions: {why}."));
            return Ok(None);
        }
    };
    list.sessions
        .retain(|session| session.session_id != facts.session_id);
    if list.sessions.is_empty() {
        state.note = Some(match list.unreadable {
            0 => "This project has no earlier session.".to_owned(),
            _ => "This version of Halter can't read the project's earlier sessions.".to_owned(),
        });
        return Ok(None);
    }
    let look = session_picker::Look {
        theme: state.colours(),
        glyphs: state.glyphs,
        keys: key_names::this_machine(),
        time_zone: facts.time_zone.clone(),
    };
    // A lock that can't be tried is no reason to refuse here: opening the session says what is
    // wrong with it.
    let in_use = |session_id: &str| in_use(sessions, session_id).unwrap_or(false);
    Picker::new(list, facts.folder.clone(), LeavesTo::TheSession).run(
        screen,
        &look,
        clock,
        in_use,
        &handover.stop_picking,
    )
}

/// Does what a key asked of the user's `notes`, and says in a note what came of it.
fn do_with_notes(
    screen: &mut Screen,
    state: &mut State,
    handover: &Handover,
    notes: &ProjectNotes,
    now: Timestamp,
    ask: NotesAsk,
) -> io::Result<()> {
    let done = match ask {
        NotesAsk::Show => Ok(None),
        NotesAsk::Remember(text) => {
            match notes.remember(&text, now) {
                Ok(()) => {
                    state.note = Some("The note is kept. /notes shows them all.".to_owned());
                }
                Err(why) => state.not_kept(text.as_str(), &why),
            }
            return Ok(());
        }
        NotesAsk::Answer(note, answer) => notes.answer(&note, answer, now).map(|()| {
            Some(match answer {
                NoteAnswer::Keep => "The note is kept.",
                NoteAnswer::Drop => "The note is discarded.",
                NoteAnswer::Delete => "The note is deleted.",
            })
        }),
        NotesAsk::Edit(note) => {
            let text = match edited(screen, handover, note.text.as_str())? {
                Ok(text) => text,
                Err(why) => {
                    state.note = Some(format!("The note was not changed: {why}."));
                    return Ok(());
                }
            };
            match notes.reword(&note, &text, now) {
                Ok(true) => Ok(Some("The note is kept as you wrote it.")),
                Ok(false) => Ok(Some("The note was not changed.")),
                Err(why) => {
                    state.not_kept(&text, &why);
                    return Ok(());
                }
            }
        }
    };
    state.note = match done {
        Ok(said) => said.map(str::to_owned),
        Err(why) => Some(why),
    };
    match notes.list() {
        Ok(listed) => state.show_notes(listed),
        Err(why) => state.note = Some(format!("Halter can't show your notes: {why}.")),
    }
    Ok(())
}

/// Does what a key asked on the settings page, and shows there what came of it. Returns what the
/// session is to write to its record.
fn do_with_settings(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    settings: &PolicySettings,
    clock: &(impl Clock + Clone + 'static),
    ask: SettingsAsk,
) -> io::Result<Option<Action>> {
    let (ask, approved) = once_approved(state, facts, handover, settings, clock, ask);
    let mut in_force = in_force_now(state, facts, handover);
    let (ask, mut said) = unless_the_hook_cannot_start(ask, &handover.hooks);
    let mut changed = None;
    let mut policy = None;
    let mut next = None;
    let mut github = None;
    match ask {
        // A yes has become what is left to do after it.
        SettingsAsk::Show
        | SettingsAsk::Approve(_)
        | SettingsAsk::ApproveServer(_)
        | SettingsAsk::NamedKeys
        | SettingsAsk::ApiKey(_) => {}
        ask @ (SettingsAsk::Review(_)
        | SettingsAsk::ReadServer(_)
        | SettingsAsk::StartServer(..)
        | SettingsAsk::FindServer(_)
        | SettingsAsk::AddServer(..)) => {
            match step_of_a_review(screen, state, facts, handover, settings, clock, ask)? {
                Ok(step) => next = step,
                Err(why) => said = Some(why),
            }
        }
        ask @ (SettingsAsk::ShowSkill(_)
        | SettingsAsk::ShowScript(_)
        | SettingsAsk::ShowInFull(_)) => {
            said = show_from_the_page(screen, state, handover, ask)?;
        }
        SettingsAsk::Change(shown, change) => {
            // The one that the session began with answers again whenever it is opened anew.
            let began_with = facts.in_force.answering_reviewer();
            let reviewer = in_force.answering_reviewer().or(began_with);
            let answer = settings.change_here(&shown, &change, reviewer, clock);
            (said, changed, policy) =
                after_a_change(&change, answer, state, facts, handover).into_parts();
            in_force = in_force_now(state, facts, handover);
        }
        SettingsAsk::TakeBack(host) => {
            if let Some(hosts) = &handover.public_hosts {
                hosts.take_back(&host);
                in_force = in_force_now(state, facts, handover);
                said = Some(taken_back(&host, &in_force));
                changed = Some(told_of_a_host_taken_back(host));
            }
        }
        SettingsAsk::SwitchServer(name, on) => {
            changed = switch_server_here(&name, on, state, &in_force).into_action();
            in_force = in_force_now(state, facts, handover);
            said = Some(server_switched_here(&name, on, &in_force));
        }
        SettingsAsk::SwitchSkill(name, on) => {
            let switched = switch_skill_here(&name, on, state, &in_force, handover.skills.as_ref());
            said = Some(said_of_a_skill(&name, on, &switched, &in_force));
            changed = switched.into_action();
            in_force = in_force_now(state, facts, handover);
        }
        SettingsAsk::SwitchHook(settings_sha256, on) => {
            if let Some(set) = set_with(&in_force.hooks, &settings_sha256) {
                said = Some(hook_switched_here(&set.command, on));
                changed = Some(state.switch_hook(set, on));
                in_force = in_force_now(state, facts, handover);
            }
        }
        SettingsAsk::SetToolHere(name, word) => {
            changed = Some(state.give_words([(name.clone(), word)].into()));
            in_force = in_force_now(state, facts, handover);
            said = Some(set_here(&name, word));
        }
        SettingsAsk::SwitchSearch(on) => {
            changed = switch_search_here(on, state, &in_force).into_action();
            in_force = in_force_now(state, facts, handover);
            said = Some(search_switched_here(on, &in_force));
        }
        SettingsAsk::SwitchHere(change) => {
            changed = switch_here(&change, state, &in_force, None).into_action();
            in_force = in_force_now(state, facts, handover);
            said = own_tool_switched_here(&change, &in_force);
        }
        SettingsAsk::NameAdvisor(picked) => {
            (said, changed, policy) =
                name_the_advisor(&picked, state, facts, handover, settings, clock).into_parts();
            in_force = in_force_now(state, facts, handover);
        }
        SettingsAsk::GitHub(ask) => {
            let done = github_connect::take(screen, state, facts, handover, settings, clock, ask)?;
            in_force = in_force_now(state, facts, handover);
            (said, changed, github) = (done.said, done.action, done.next);
        }
        SettingsAsk::OpenFile(line) => {
            said = opened(screen, handover, &settings.file, line)?;
            state.settings_changed = true;
        }
    }
    if let Some(approved) = approved {
        said = Some(approved.said_with(said.as_deref()));
    }
    redraw_policy(state, facts, handover, settings, in_force, policy, said);
    finish_policy_page(state, github, next);
    Ok(changed)
}

/// What the page says once the skill `name` was `switched` in the open session alone.
fn said_of_a_skill(name: &str, on: bool, switched: &SwitchedHere, in_force: &InForce) -> String {
    match switched {
        SwitchedHere::Failed(why) => why.clone(),
        SwitchedHere::Not => new_sessions_only(in_force),
        SwitchedHere::Told(_) | SwitchedHere::AtTheNextPrompt => skill_switched_here(name, on),
    }
}

fn finish_policy_page(
    state: &mut State,
    github: Option<crate::ui::settings_page::GitHubStep>,
    next: Option<Step>,
) {
    if let (Some(step), Some(page)) = (github, state.settings_page()) {
        page.show_github(step);
    }
    if let (Some(step), Some(page)) = (next, state.settings_page()) {
        step.show_on(page);
    }
}

fn redraw_policy(
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    settings: &PolicySettings,
    mut in_force: InForce,
    policy: Option<Policy>,
    said: Option<String>,
) {
    in_force.take_key_inventory(key_providers_for_settings(
        state,
        handover,
        settings.sandbox,
    ));
    let policy = policy.map_or_else(|| settings.read(), Ok);
    let file = page_file(policy, settings, facts, handover, &in_force);
    state.show_settings(file, in_force, said);
}

fn start_account_check(
    state: &mut State,
    handover: &Handover,
    in_force: &InForce,
    provider_name: &str,
    account_name: String,
    key: crate::pasted_key::PastedKey,
) {
    let sandbox = in_force.sandbox;
    let inventory = key_providers_for_settings(state, handover, sandbox);
    let result = if in_force.only_local.is_on() {
        Err("Local only is on, so Halter did not ask the provider or save the key.".to_owned())
    } else {
        inventory.as_ref().map_err(Clone::clone).and_then(|_| {
            KNOWN_PROVIDERS
                .iter()
                .find(|provider| provider.name == provider_name)
                .ok_or_else(|| "Halter cannot check keys for this address.".to_owned())
        })
    };
    match result {
        Ok(provider) => {
            state.key_test = Some(KeyTest::start_named(
                &handover.runtime,
                provider,
                account_name,
                key,
            ));
        }
        Err(why) => {
            if let Some(page) = state.settings_page() {
                page.key_add_result(provider_name, &account_name, Err(why), inventory);
            }
        }
    }
}

fn do_with_api_keys(
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    ask: crate::ui::settings_page::api_keys::Ask,
) {
    use crate::ui::settings_page::api_keys::Ask;
    let in_force = in_force_now(state, facts, handover);
    let sandbox = in_force.sandbox;
    let said = match ask {
        Ask::Remove { address, name } => {
            let done =
                store_to_manage(state, handover, sandbox, &address, &name).and_then(|store| {
                    store
                        .remove_key(&address, &name)
                        .map_err(|why| why.to_string())
                });
            state.settings_changed |= done.is_ok();
            Some(done.map_or_else(
                |why| format!("Cannot remove {name}: {why}"),
                |()| format!("Removed {name}."),
            ))
        }
        Ask::Add {
            provider_name,
            account_name,
            key,
        } => {
            start_account_check(
                state,
                handover,
                &in_force,
                &provider_name,
                account_name,
                key,
            );
            return;
        }
        Ask::Rename {
            address,
            old_name,
            new_name,
        } => {
            let done =
                store_to_manage(state, handover, sandbox, &address, &old_name).and_then(|store| {
                    store
                        .rename_key(&address, &old_name, &new_name)
                        .map_err(|why| why.to_string())
                });
            state.settings_changed |= done.is_ok();
            if done.is_ok()
                && let Some(page) = state.settings_page()
            {
                page.finish_key_rename();
            }
            Some(done.map_or_else(
                |why| format!("Cannot rename {old_name}: {why}"),
                |()| format!("Renamed {old_name} to {new_name}."),
            ))
        }
    };
    let inventory = key_providers_for_settings(state, handover, sandbox);
    if let Some(page) = state.settings_page() {
        page.refresh_key_accounts(inventory, said);
    }
}

fn told_of_a_host_taken_back(host: String) -> Action {
    Action::Change(SessionChange {
        hosts_taken_back: vec![host],
        ..SessionChange::default()
    })
}

/// Shows in the user's pager what `ask` asks to see, or returns a sentence on why it can't be shown.
fn show_from_the_page(
    screen: &mut Screen,
    state: &mut State,
    handover: &Handover,
    ask: SettingsAsk,
) -> io::Result<Option<String>> {
    let text = match ask {
        SettingsAsk::ShowSkill(found) => match Skill::read(&found) {
            Ok(skill) => skill_page(&skill, usize::from(screen.size()?.width)),
            Err(why) => return Ok(Some(skill_not_shown(&found.name, &why.to_string()))),
        },
        SettingsAsk::ShowScript(command) => hook_scripts::scripts_text(&command),
        SettingsAsk::ShowInFull(text) => text,
        _ => return Ok(None),
    };
    let ended = show_in_pager(screen, state, handover, &state.glyphs.text(text))?;
    let was_shown = ended.is_some_and(|status| status.success());
    if let Some(page) = state.settings_page().filter(|_| was_shown) {
        page.was_read();
    }
    Ok(None)
}

/// What a review shows next.
enum Step {
    /// The question whether the user approves what their pager has just shown.
    Question(Reviewed),
    /// What a server is.
    First(ReadServer),
    /// What came of starting it.
    Second(Started),
    /// What came of looking for the server of this config, which is being added.
    Found(Box<ServerConfig>, Found),
    /// The question whether keys of this server, which is being added, take the place of others.
    Replace(Box<NewServer>, Vec<String>),
}

impl Step {
    fn show_on(self, page: &mut SettingsPage) {
        match self {
            Step::Question(reviewed) => page.ask_about(reviewed),
            Step::First(server) => page.show_server(server),
            Step::Second(started) => page.show_started(started),
            Step::Found(config, found) => page.show_found(*config, found),
            Step::Replace(server, names) => page.ask_to_replace(*server, names),
        }
    }
}

/// Does what `ask` is for in a review, and returns what comes next, or none when the user stopped
/// it or their pager could not start. The inner failure is a sentence on what is in the way.
fn step_of_a_review(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    settings: &PolicySettings,
    clock: &impl Clock,
    ask: SettingsAsk,
) -> io::Result<Result<Option<Step>, String>> {
    let width = usize::from(screen.size()?.width);
    Ok(match ask {
        SettingsAsk::Review(it) => {
            shown_whole(screen, state, facts, handover, it)?.map(|shown| shown.map(Step::Question))
        }
        SettingsAsk::ReadServer(name) => ReadServer::read(
            &name,
            &facts.workspace,
            &handover.credentials.borrow(),
            width,
        )
        .map(|server| Some(Step::First(server))),
        SettingsAsk::StartServer(server, with_credentials) => {
            let stopped = format!("{} was stopped. Nothing was approved.", server.name);
            match started(
                screen,
                state,
                facts,
                handover,
                clock,
                *server,
                with_credentials,
            )? {
                Some(started) => started
                    .and_then(|started| with_its_tools(started, state, settings, clock))
                    .map(|started| Some(Step::Second(started))),
                None => Err(stopped),
            }
        }
        SettingsAsk::FindServer(config) => {
            let credentials = handover.credentials.borrow().clone();
            let found = find(
                &config,
                &facts.workspace,
                settings.sandbox,
                &ProgramFolders::of_this_user(),
                &credentials,
            );
            match found {
                Ok(Found::Server(server)) if !server.lacks_something() => added(
                    server,
                    &BTreeSet::new(),
                    state,
                    handover,
                    settings,
                    clock,
                    width,
                )
                .map(Some),
                found => found.map(|found| Some(Step::Found(config, found))),
            }
        }
        SettingsAsk::AddServer(server, replace) => {
            added(*server, &replace, state, handover, settings, clock, width).map(Some)
        }
        _ => Ok(None),
    })
}

/// Adds `server` to the policy file, with the keys of `replace` in the place of other ones, and
/// returns the first step of its review in a window of `width` columns, or the question about one
/// more such key. Fails with a sentence on what is in the way.
fn added(
    server: NewServer,
    replace: &BTreeSet<String>,
    state: &mut State,
    handover: &Handover,
    settings: &PolicySettings,
    clock: &impl Clock,
    width: usize,
) -> Result<Step, String> {
    // A session whose commands could read the store has none.
    let store = stored_keys(settings.sandbox);
    let added = server.add(settings, store.as_ref(), replace, clock);
    if !server.keys.is_empty() {
        // The page reads the store again, which holds the server's keys now.
        handover.credentials.replace(Credentials::of_this_user());
    }
    match added? {
        Added::OtherKeyStored(name) => {
            let names = replace.iter().cloned().chain([name]).collect();
            Ok(Step::Replace(Box::new(server), names))
        }
        Added::Yes => {
            state.settings_changed = true;
            let name = &server.name;
            ReadServer::read(
                name,
                &settings.workspace,
                &handover.credentials.borrow(),
                width,
            )
            .map(|mut read| {
                read.notes.splice(..0, server.notes.iter().cloned());
                Step::First(read)
            })
            .map_err(|why| format!("{name} is in policy.toml now. {why}"))
        }
    }
}

/// What came of starting a server, once the policy file has its tools, each new one off, where it
/// named none but those that Halter wrote there in this review. Fails with a sentence when they
/// can't be written there.
fn with_its_tools(
    started: Started,
    state: &mut State,
    settings: &PolicySettings,
    clock: &impl Clock,
) -> Result<Started, String> {
    let Started::Offers(mut server) = started else {
        return Ok(started);
    };
    if !server.names_no_other || server.named == server.read.listed {
        return Ok(Started::Offers(server));
    }
    let name = server.read.name.clone();
    let not_listed =
        |why: String| format!("Halter can't list the tools of {name} in policy.toml: {why}.");
    let changed = || format!("policy.toml was changed while {name} started. Review {name} again.");
    let shown = settings
        .read()
        .map_err(|error| not_listed(error.to_string()))?;
    let words = shown.extensions.servers.get(&name).map(|it| &it.tools);
    let words = words
        .filter(|words| words.keys().eq(&server.read.listed))
        .ok_or_else(changed)?;
    let is_off = |tool: &&String| words.get(*tool).is_none_or(|word| *word == ToolWord::Off);
    let change = PolicyChange::ToolsOff {
        server: name.clone(),
        tools: server.named.iter().filter(is_off).cloned().collect(),
    };
    match settings
        .change(&shown, &change, clock)
        .map_err(not_listed)?
    {
        ChangeOutcome::Written(_) => {
            state.settings_changed = true;
            server.read.listed.clone_from(&server.named);
            Ok(Started::Offers(server))
        }
        ChangeOutcome::NotWritten(_) => Err(changed()),
    }
}

/// Starts the server for its review while the page says so, with its credentials or without. When
/// the user presses Esc, it ends the server and returns none. The inner failure says why the server
/// can't be approved.
fn started(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    clock: &impl Clock,
    server: ReadServer,
    with_credentials: bool,
) -> io::Result<Option<Result<Started, String>>> {
    let width = usize::from(screen.size()?.width);
    if let Some(page) = state.settings_page() {
        page.show_starting(&server.name);
    }
    let keys = key_names::this_machine();
    let mut show = |state: &mut State| {
        let drawn = screen.draw(|frame| draw(frame, state, facts, &keys, clock.now()));
        drawn.map(|_| ())
    };
    show(state)?;
    let credentials = handover.credentials.borrow().clone();
    let starts = async {
        let mut started = pin!(server.start(&credentials, with_credentials, width));
        while !handover.stop_picking.load(Ordering::Relaxed) {
            tokio::select! {
                started = &mut started => return Ok(Some(started)),
                () = clock.sleep(FRAME) => match heard_meanwhile(state)? {
                    Heard::Nothing | Heard::CopyCode | Heard::CopyLink => {}
                    Heard::Something => show(state)?,
                    Heard::Stop => return Ok(None),
                },
            }
        }
        Ok(None)
    };
    wait_here(starts).map_err(io::Error::other)?
}

/// What came from the terminal while the page waits.
enum Heard {
    Nothing,
    /// Something that the screen may show.
    Something,
    CopyCode,
    CopyLink,
    /// A key that stops what the page waits for.
    Stop,
}

/// Takes in what came from the terminal since the last look. Keys that stop nothing are dropped,
/// since there is nothing they could act on. Fails once the terminal has hung up.
fn heard_meanwhile(state: &mut State) -> io::Result<Heard> {
    wait_for_the_terminal(io::stdin().as_fd(), Duration::ZERO)?;
    let mut heard = Heard::Nothing;
    while input_came()? {
        match event::read()? {
            TerminalEvent::Key(key) if stops_the_wait(key) => return Ok(Heard::Stop),
            TerminalEvent::Key(key) if key.modifiers.is_empty() => match key.code {
                KeyCode::Char('c') => heard = Heard::CopyCode,
                KeyCode::Char('l') => heard = Heard::CopyLink,
                _ => {}
            },
            TerminalEvent::FocusGained => state.focus = Focus::In,
            TerminalEvent::FocusLost => state.focus = Focus::Out,
            TerminalEvent::Resize(..) => heard = Heard::Something,
            TerminalEvent::Key(_) | TerminalEvent::Paste(_) | TerminalEvent::Mouse(_) => {}
        }
    }
    Ok(heard)
}

fn stops_the_wait(key: KeyEvent) -> bool {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    key.code == KeyCode::Esc || (control && key.code == KeyCode::Char('c'))
}

/// What the page says when a pager that was to show something for a review ended with a failure.
const PAGER_FAILED: &str = "Your pager ended with an error, so it may not have shown you \
    everything. Nothing was approved. Check what PAGER is set to.";

/// Shows all of `it` in the user's pager and returns it as it was shown, or none when the pager
/// could not start. The inner failure says why it can't be shown.
fn shown_whole(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    it: ToReview,
) -> io::Result<Result<Option<Reviewed>, String>> {
    let width = usize::from(screen.size()?.width);
    let (reviewed, page) = match it.read(&facts.workspace, width) {
        Ok(read) => read,
        Err(why) => return Ok(Err(why)),
    };
    let ended = show_in_pager(screen, state, handover, &state.glyphs.text(page))?;
    Ok(match ended {
        Some(status) if !status.success() => Err(PAGER_FAILED.to_owned()),
        Some(_) => Ok(Some(reviewed)),
        None => Ok(None),
    })
}

/// What came of the user's yes to what a review showed them.
enum Approval {
    /// The yes to what has this name is kept, with what there is to say where nothing is left to do.
    Kept(String, &'static str),
    /// It is not, as this sentence says.
    NotKept(String),
}

impl Approval {
    /// What the page says of it, with what it `said` of turning it on.
    fn said_with(self, said: Option<&str>) -> String {
        match self {
            Approval::Kept(name, then) => {
                format!("{name} is approved. {}", said.unwrap_or(then))
            }
            Approval::NotKept(why) => why,
        }
    }
}

/// `ask`, or where it is a yes to what a review showed, what is left to do once that is kept: to
/// turn it on in the policy file or, where the file has it on, in the open session.
fn once_approved(
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    settings: &PolicySettings,
    clock: &impl Clock,
    ask: SettingsAsk,
) -> (SettingsAsk, Option<Approval>) {
    let (name, kept) = match &ask {
        SettingsAsk::Approve(reviewed) => {
            (reviewed.name(), reviewed.approve(&facts.workspace, clock))
        }
        SettingsAsk::ApproveServer(yes) => {
            let name = yes.server.read.name.clone();
            (
                name,
                yes.server
                    .approve(&yes.tools, &handover.credentials.borrow(), clock),
            )
        }
        _ => return (ask, None),
    };
    if let Err(why) = kept {
        let why = format!("Your yes to {name} was not kept: {why}.");
        return (SettingsAsk::Show, Some(Approval::NotKept(why)));
    }
    if let SettingsAsk::ApproveServer(_) = &ask {
        state.server_approved(&name);
    }
    let in_force = in_force_now(state, facts, handover);
    let (left, then) = match settings.read() {
        Ok(policy) => (turn_on(&ask, policy, &in_force), new_ones_have_it(&ask)),
        // The page says what is wrong with the file.
        Err(_) => (SettingsAsk::Show, NOT_TURNED_ON),
    };
    (left, Some(Approval::Kept(name, then)))
}

/// What the page says once something is approved and the policy file can't be read.
const NOT_TURNED_ON: &str = "Halter can't read policy.toml now, so it could not turn it on.";

/// What the page says once something is approved that the policy file has on and the open session
/// does without.
fn new_ones_have_it(yes: &SettingsAsk) -> &'static str {
    match yes {
        SettingsAsk::ApproveServer(_) => "New sessions get its tools, such as the one /new starts.",
        _ => NEW_ONES_RUN_IT,
    }
}

/// What turns on what the user approved with this yes, as `policy` has it and where the open session
/// goes by `in_force`.
fn turn_on(yes: &SettingsAsk, policy: Policy, in_force: &InForce) -> SettingsAsk {
    let on = true;
    let extensions = &policy.extensions;
    let change = match yes {
        SettingsAsk::Approve(Reviewed::Skill(skill)) => {
            let name = skill.found.name.clone();
            if !extensions.skills_off.contains(&name) {
                return SettingsAsk::SwitchSkill(name, on);
            }
            PolicyChange::Skill { name, on }
        }
        SettingsAsk::Approve(Reviewed::Hook { hook, .. }) => {
            let hook = hook.settings.pinned();
            let mut hooks = extensions.hooks.iter();
            if hooks.any(|other| other.enabled && other.pinned() == hook) {
                return SettingsAsk::Show;
            }
            PolicyChange::Hook { hook, on }
        }
        SettingsAsk::ApproveServer(yes) => {
            let name = yes.server.read.name.clone();
            if extensions.project_servers.contains(&name) {
                // A session keeps the version of the server that it was set up with.
                let server = Addition::Server(name.clone());
                return if in_force.can_get(&server) && !in_force.has(&server) {
                    SettingsAsk::SwitchServer(name, on)
                } else {
                    SettingsAsk::Show
                };
            }
            PolicyChange::Server { name, on }
        }
        _ => return SettingsAsk::Show,
    };
    SettingsAsk::Change(Box::new(policy), change)
}

/// What became of a change to the policy file.
struct Outcome {
    /// What the page says of it.
    said: String,
    /// What the session is to write to its record.
    told: Option<Action>,
    /// The policy that the file holds now, unless it can't be read.
    policy: Option<Policy>,
}

impl Outcome {
    fn into_parts(self) -> (Option<String>, Option<Action>, Option<Policy>) {
        (Some(self.said), self.told, self.policy)
    }
}

/// Switches in the open session too what `change` changed in the policy file, by the `answer` of the
/// file. Where nothing could be written, that is what has to hold without the file.
fn after_a_change(
    change: &PolicyChange,
    answer: Result<ChangeOutcome, String>,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
) -> Outcome {
    let in_force = in_force_now(state, facts, handover);
    let skills = handover.skills.as_ref();
    match answer {
        Ok(ChangeOutcome::Written(new)) => {
            state.settings_changed = true;
            let hosts = hosts_written(change, &new, state, facts, handover);
            let switched = switch_here(change, state, &in_force, skills);
            let said = match &switched {
                SwitchedHere::Failed(why) => {
                    format!("Saved to policy.toml for new sessions. {why}")
                }
                SwitchedHere::Told(_) | SwitchedHere::AtTheNextPrompt | SwitchedHere::Not => {
                    saved(change, &new, &in_force_now(state, facts, handover))
                }
            };
            Outcome {
                said,
                told: switched.into_action().or(hosts),
                policy: Some(new),
            }
        }
        Ok(ChangeOutcome::NotWritten(new)) => Outcome {
            said: CHANGED_MEANWHILE.to_owned(),
            told: None,
            policy: Some(new),
        },
        Err(why) => {
            let nothing_saved = format!("Nothing was saved: {why}.");
            let held = holds_unsaved(change).map(|on_or_off| {
                let switched = switch_here(change, state, &in_force, skills);
                (on_or_off, switched)
            });
            let said = match &held {
                Some((on_or_off, SwitchedHere::Told(_) | SwitchedHere::AtTheNextPrompt)) => {
                    format!("{on_or_off} in this session only. {nothing_saved}")
                }
                Some((_, SwitchedHere::Failed(why))) => format!("{nothing_saved} {why}"),
                Some((_, SwitchedHere::Not)) | None => nothing_saved,
            };
            Outcome {
                said,
                told: held.and_then(|(_, switched)| switched.into_action()),
                policy: None,
            }
        }
    }
}

/// Makes the model that was `picked` the advisor's: saves it in the advisor's own profile file, names
/// that file in the policy file and has the open session ask it.
///
/// The profile is saved first, so that a stop in between never leaves the policy file with the name of
/// a file that isn't there.
fn name_the_advisor(
    picked: &Picked,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
    settings: &PolicySettings,
    clock: &impl Clock,
) -> Outcome {
    let not_done = |said, policy| Outcome {
        said,
        told: None,
        policy,
    };
    let saved = settings.read().map_err(|why| why.to_string());
    let saved = saved.and_then(|shown| {
        let profile = advisor_path()?;
        let runtime = &handover.runtime;
        let advised = Advised {
            setting: settings.sandbox,
            granted: &handover.granted.names(),
            has_cost_cap: handover.has_cost_cap,
        };
        save_advisor(picked, &profile, &shown, &advised, runtime, clock)?;
        Ok((shown, profile))
    });
    let (shown, profile) = match saved {
        Ok(saved) => saved,
        Err(why) => return not_done(format!("Nothing was saved: {why}."), None),
    };
    let file = with_home_as_tilde(&profile, home_folder().as_deref());
    let not_named = |why: &str, policy| {
        let said =
            format!("The model is saved in {file}, but policy.toml doesn't name that file: {why}.");
        not_done(said, policy)
    };
    let named = AdvisorSettings {
        profile,
        enabled: true,
    };
    let answer = if shown.advisor.as_ref() == Some(&named) {
        Ok(ChangeOutcome::Written(shown))
    } else {
        settings.change(&shown, &PolicyChange::NamedAdvisor(named), clock)
    };
    match answer {
        Ok(ChangeOutcome::Written(new)) => {
            state.settings_changed = true;
            let in_force = in_force_now(state, facts, handover);
            let switched = ask_the_new_advisor_here(state, &in_force);
            let in_force = in_force_now(state, facts, handover);
            Outcome {
                said: advisor_named(&picked.profile.model.id, &in_force),
                told: switched.into_action(),
                policy: Some(new),
            }
        }
        Ok(ChangeOutcome::NotWritten(new)) => {
            not_named("it was changed at the same moment", Some(new))
        }
        Err(why) => not_named(&why, None),
    }
}

/// Lets the open session's commands reach the hosts of the `new` policy, when `change` was one to
/// its hosts, and returns what tells the session.
fn hosts_written(
    change: &PolicyChange,
    new: &Policy,
    state: &mut State,
    facts: &Facts,
    handover: &Handover,
) -> Option<Action> {
    let (PolicyChange::Host { host, .. }, Some(hosts)) = (change, &handover.public_hosts) else {
        return None;
    };
    hosts.update(host, &new.public_hosts);
    state.policy_hosts_are(in_force_now(state, facts, handover).policy_hosts);
    Some(Action::Change(SessionChange {
        public_hosts: Some(hosts.as_written()),
        ..SessionChange::default()
    }))
}

/// `ask`, or an ask that changes nothing with why, when it turns on a hook that could not start, as
/// after its script has changed. Turned on, that hook would refuse each call as a guard, and no new
/// session would start. A hook that the open session was not given can't be checked here.
fn unless_the_hook_cannot_start(ask: SettingsAsk, hooks: &[Hook]) -> (SettingsAsk, Option<String>) {
    let turned_on = match &ask {
        SettingsAsk::Change(_, PolicyChange::Hook { hook, on: true }) => Some(pinned_key(hook)),
        SettingsAsk::SwitchHook(settings_sha256, true) => Some(settings_sha256.clone()),
        SettingsAsk::Show
        | SettingsAsk::Change(..)
        | SettingsAsk::TakeBack(_)
        | SettingsAsk::SwitchServer(..)
        | SettingsAsk::SwitchSkill(..)
        | SettingsAsk::ShowSkill(_)
        | SettingsAsk::Review(_)
        | SettingsAsk::Approve(_)
        | SettingsAsk::ReadServer(_)
        | SettingsAsk::StartServer(..)
        | SettingsAsk::FindServer(_)
        | SettingsAsk::AddServer(..)
        | SettingsAsk::GitHub(_)
        | SettingsAsk::ApproveServer(_)
        | SettingsAsk::ShowInFull(_)
        | SettingsAsk::SwitchHook(_, false)
        | SettingsAsk::ShowScript(_)
        | SettingsAsk::SetToolHere(..)
        | SettingsAsk::SwitchSearch(_)
        | SettingsAsk::SwitchHere(_)
        | SettingsAsk::NameAdvisor(_)
        | SettingsAsk::OpenFile(_)
        | SettingsAsk::ApiKey(_)
        | SettingsAsk::NamedKeys => None,
    };
    let hook = turned_on.and_then(|key| hooks.iter().find(|hook| hook.settings_sha256 == key));
    match hook.map(|hook| (hook, hook.runner.check())) {
        Some((hook, Err(why))) => (
            SettingsAsk::Show,
            Some(hook_stays_off(&hook.set.command, &why)),
        ),
        Some((_, Ok(()))) | None => (ask, None),
    }
}

/// What the page shows of the policy file, which holds `policy` or can't be used, while the open
/// session goes by `in_force`.
fn page_file(
    policy: Result<Policy, PolicyError>,
    settings: &PolicySettings,
    facts: &Facts,
    handover: &Handover,
    in_force: &InForce,
) -> PolicyFile {
    let credentials = &*handover.credentials.borrow();
    PolicyFile {
        github_app: GitHubApp::of_this_build(),
        servers: policy.as_ref().map_or_else(
            |_| Vec::new(),
            |policy| listed_servers(policy, &in_force.servers, credentials),
        ),
        skills: policy.as_ref().map_or_else(
            |_| Vec::new(),
            |policy| listed_skills(policy, &facts.workspace, &in_force.skills),
        ),
        hooks: policy.as_ref().map_or_else(
            |_| Vec::new(),
            |policy| listed_hooks(policy, &facts.workspace, &in_force.hooks),
        ),
        advisor: policy.as_ref().ok().and_then(advisor_model),
        search_problem: policy
            .as_ref()
            .ok()
            .and_then(|policy| search_problem(policy, credentials)),
        policy: policy.map_err(|error| {
            BrokenFile::new(
                &error,
                &settings.file,
                editor::takes_a_line(&handover.editor),
            )
        }),
        leads_to: settings.leads_to(),
        keys_go_to: credentials.store().map_or_else(String::new, where_keys_go),
    }
}

/// Where `stored` keeps keys, in words that follow "goes into".
fn where_keys_go(stored: &KeyStore) -> String {
    let place = stored.place_name();
    let path = Path::new(&place);
    if path.is_absolute() {
        let file = with_home_as_tilde(path, home_folder().as_deref());
        format!("{file}, which only you can read")
    } else {
        place
    }
}

/// What a switch did in the open session.
#[derive(Debug, PartialEq)]
enum SwitchedHere {
    /// The session has it as switched once it is told with this.
    Told(Action),
    /// The session gets it with its next prompt, or no longer does.
    AtTheNextPrompt,
    /// Nothing, since the session has no such thing.
    Not,
    /// Nothing, for the reason that this sentence gives the user.
    Failed(String),
}

impl SwitchedHere {
    /// What tells the session, when there is anything to tell.
    fn into_action(self) -> Option<Action> {
        match self {
            SwitchedHere::Told(action) => Some(action),
            SwitchedHere::AtTheNextPrompt | SwitchedHere::Not | SwitchedHere::Failed(_) => None,
        }
    }

    fn told_if(is_here: bool, tell: impl FnOnce() -> Action) -> SwitchedHere {
        if is_here {
            SwitchedHere::Told(tell())
        } else {
            SwitchedHere::Not
        }
    }
}

/// Switches in the open session, which may have a place for `skills`, what `change` switches in the
/// policy file.
fn switch_here(
    change: &PolicyChange,
    state: &mut State,
    in_force: &InForce,
    skills: Option<&SkillsHere>,
) -> SwitchedHere {
    match change {
        PolicyChange::Skill { name, on } => switch_skill_here(name, *on, state, in_force, skills),
        PolicyChange::Server { name, on } => switch_server_here(name, *on, state, in_force),
        PolicyChange::Hook { hook, on } => match in_the_session(&in_force.hooks, hook) {
            Some(hook) => SwitchedHere::Told(state.switch_hook(hook.set.clone(), *on)),
            None => SwitchedHere::Not,
        },
        PolicyChange::Tool { server, tool, word } => {
            let name = offered_tool_name(server, tool);
            let is_here = in_force.tools.contains_key(&name);
            SwitchedHere::told_if(is_here, || state.give_words([(name, *word)].into()))
        }
        PolicyChange::Search(on) => switch_search_here(*on, state, in_force),
        PolicyChange::OnlyLocal(on) => keep_to_local_models(*on, state, in_force),
        PolicyChange::NoteProposals(on) => {
            switch_own_tool_here(PROPOSE_NOTE, Addition::ProposedNotes, *on, state, in_force)
        }
        PolicyChange::Explorers(on) => {
            switch_own_tool_here(EXPLORE, Addition::Explorers, *on, state, in_force)
        }
        PolicyChange::Advisor(on) => switch_the_advisor_here(*on, state, in_force),
        PolicyChange::NamedAdvisor(_) => ask_the_new_advisor_here(state, in_force),
        PolicyChange::WhenAsked(_)
        | PolicyChange::Checkpoints(_)
        | PolicyChange::CheckpointDays(_)
        | PolicyChange::WaitForModel(_)
        | PolicyChange::NewServer { .. }
        | PolicyChange::GitHubConnection(_)
        | PolicyChange::ToolsOff { .. }
        | PolicyChange::Host { .. }
        | PolicyChange::HideFiles { .. }
        | PolicyChange::LeaveReadable { .. } => SwitchedHere::Not,
    }
}

/// Switches the MCP server `name` in the open session, which gets it with its next prompt where it
/// runs without it.
fn switch_server_here(name: &str, on: bool, state: &mut State, in_force: &InForce) -> SwitchedHere {
    let is_here = in_force.servers.iter().any(|server| server == name);
    if is_here {
        return SwitchedHere::Told(state.switch_server(name, on));
    }
    let joins = join(Addition::Server(name.to_owned()), on, state, in_force);
    if on && in_force.servers_off.contains(name) {
        // It was switched off before the session was opened again, and its record still says so.
        return SwitchedHere::Told(state.switch_server(name, true));
    }
    joins
}

/// Switches the skill `name` in the open session, where that has a place for `skills`. The copy that
/// commands read is changed first, so the session's record never names a skill as on that they
/// can't read.
fn switch_skill_here(
    name: &str,
    on: bool,
    state: &mut State,
    in_force: &InForce,
    skills: Option<&SkillsHere>,
) -> SwitchedHere {
    let Some(skills) = skills else {
        return SwitchedHere::Not;
    };
    let failed = |why: String| SwitchedHere::Failed(skill_not_switched(name, on, &why));
    let mut on_now = in_force.skills.iter().filter(|skill| skill.is_on);
    if on {
        let others = on_now.filter(|skill| skill.skill.name != name);
        let others: Vec<&OfferedSkill> = others.map(|skill| &skill.skill).collect();
        return match skills.turn_on(name, &others) {
            Ok(new) => {
                state.add_notices(new.notices);
                SwitchedHere::Told(state.skill_is_on(new.skill, new.command))
            }
            Err(why) => failed(why),
        };
    }
    let Some(here) = on_now.find(|skill| skill.skill.name == name) else {
        return SwitchedHere::Not;
    };
    match skills.turn_off(name) {
        Ok(()) => SwitchedHere::Told(state.skill_is_off(here.skill.clone())),
        Err(why) => failed(why),
    }
}

/// Switches the web search in the open session, which gets it with its next prompt where it runs
/// without it.
fn switch_search_here(on: bool, state: &mut State, in_force: &InForce) -> SwitchedHere {
    if in_force.has_the_search() {
        return SwitchedHere::Told(state.give_words(words_for_the_search(on)));
    }
    join(Addition::WebSearch, on, state, in_force)
}

/// Why the open session takes no prompt while `only_local` holds, or none when it does.
fn why_this_one_waits(
    only_local: OnlyLocal,
    in_force: &InForce,
    state: &State,
) -> Option<HeldPrompts> {
    if let Some(why) = &in_force.missing {
        return Some(why.clone());
    }
    match profile_now(state.lines()) {
        Some(now) => HeldPrompts::of(&now.model, None, only_local),
        // The session's first line comes a moment after its screen does.
        None => only_local.is_on().then(|| HeldPrompts::NotLocal {
            why: "the session is still starting".to_owned(),
        }),
    }
}

/// Looks again at what keeps the session from its model, and has it open again when that has come.
fn look_at_its_model(in_force: &InForce, state: &mut State) {
    if model_came(in_force, state) {
        state.takes_new_key();
    } else {
        // What held it back can have been that its first line was not here yet.
        state.still_held(why_this_one_waits(in_force.only_local, in_force, state));
    }
}

/// Whether the key or the local model that the session had to open without is there by now, as when
/// another Halter saved the key.
fn model_came(in_force: &InForce, state: &State) -> bool {
    in_force.missing.is_some()
        && profile_now(state.lines()).is_some_and(|now| {
            let session = ForSession::of("of the look for its model", in_force.sandbox);
            Adapter::new(&now.model, &session).is_ok()
        })
}

/// Keeps the open session to models that run on this machine, or no longer. Its web search and its
/// advisor, which may be anywhere, go off with it, and on a hosted model it takes no prompt until another is picked.
fn keep_to_local_models(on: bool, state: &mut State, in_force: &InForce) -> SwitchedHere {
    let only_local = OnlyLocal {
        by_user: on,
        ..in_force.only_local
    };
    state.keep_to_local_models(on, why_this_one_waits(only_local, in_force, state));
    if !on {
        return SwitchedHere::Not;
    }
    join(Addition::Advisor, false, state, in_force);
    if !in_force.can_ask_the_advisor() {
        return switch_search_here(false, state, in_force);
    }
    let mut words = words_for_a_tool(ASK_ADVISOR, false);
    if in_force.has_the_search() {
        words.extend(words_for_the_search(false));
    } else {
        join(Addition::WebSearch, false, state, in_force);
    }
    SwitchedHere::Told(state.give_words(words))
}

/// Switches Halter's own `tool` in the open session, which gets it as `addition` with its next
/// prompt where it runs without it.
fn switch_own_tool_here(
    tool: &str,
    addition: Addition,
    on: bool,
    state: &mut State,
    in_force: &InForce,
) -> SwitchedHere {
    if !in_force.has(&addition) {
        return join(addition, on, state, in_force);
    }
    SwitchedHere::Told(state.give_words(words_for_a_tool(tool, on)))
}

/// Switches the advisor in the open session. It asks no more for one that the user has picked another
/// for: turned on again, it is opened again for the new one.
fn switch_the_advisor_here(on: bool, state: &mut State, in_force: &InForce) -> SwitchedHere {
    if in_force.can_ask_the_advisor() {
        if on && state.outdated.contains(&Addition::Advisor) {
            return ask_the_new_advisor_here(state, in_force);
        }
        state.join(Addition::Advisor, false);
    }
    switch_own_tool_here(ASK_ADVISOR, Addition::Advisor, on, state, in_force)
}

/// Has the open session ask the advisor that the policy file names now, from its next prompt on. One
/// that has an advisor is opened again too, since it read that one's profile when it was opened.
/// Until then that one stays on or off as it is: the user may have kept it from their messages.
fn ask_the_new_advisor_here(state: &mut State, in_force: &InForce) -> SwitchedHere {
    if in_force.can_ask_the_advisor() {
        state.outdated.insert(Addition::Advisor);
        state.join(Addition::Advisor, true);
        return SwitchedHere::AtTheNextPrompt;
    }
    join(Addition::Advisor, true, state, in_force)
}

/// Has the open session get `addition` with its next prompt, or no longer.
fn join(addition: Addition, on: bool, state: &mut State, in_force: &InForce) -> SwitchedHere {
    if (!on || in_force.can_get(&addition)) && state.join(addition, on) {
        SwitchedHere::AtTheNextPrompt
    } else {
        SwitchedHere::Not
    }
}

/// What the page calls the state that `change` leaves the open session in, for a change that has to
/// work there also when the policy file can't be written: one that keeps something from the model,
/// or that switches a hook of the user's, which may be a guard.
fn holds_unsaved(change: &PolicyChange) -> Option<&'static str> {
    match change {
        PolicyChange::Server { on, .. }
        | PolicyChange::Skill { on, .. }
        | PolicyChange::Search(on)
        | PolicyChange::NoteProposals(on)
        | PolicyChange::Explorers(on)
        | PolicyChange::Advisor(on) => (!on).then_some("Off"),
        PolicyChange::Tool { word, .. } => (*word == ToolWord::Off).then_some("Off"),
        PolicyChange::Hook { on, .. } => Some(if *on { "On" } else { "Off" }),
        PolicyChange::NamedAdvisor(_)
        | PolicyChange::WhenAsked(_)
        | PolicyChange::OnlyLocal(_)
        | PolicyChange::Checkpoints(_)
        | PolicyChange::CheckpointDays(_)
        | PolicyChange::WaitForModel(_)
        | PolicyChange::NewServer { .. }
        | PolicyChange::GitHubConnection(_)
        | PolicyChange::ToolsOff { .. }
        | PolicyChange::Host { .. }
        | PolicyChange::HideFiles { .. }
        | PolicyChange::LeaveReadable { .. } => None,
    }
}

/// What the open session goes by now, with the hosts that were allowed since it started.
fn in_force_now(state: &State, facts: &Facts, handover: &Handover) -> InForce {
    let mut in_force = facts.in_force.clone();
    in_force.servers_off = state.servers_off();
    in_force.approved_anew.clone_from(state.servers_approved());
    in_force.has_outside_text = state.has_outside_text();
    in_force.only_local.by_user = state.keeps_to_local(in_force.only_local.by_user);
    in_force.joining.clone_from(state.joining());
    in_force.outdated.clone_from(&state.outdated);
    in_force.uncached_once = uncached_once(state, state.model(&facts.model).prices.as_ref());
    for hook in &mut in_force.hooks {
        hook.is_on = state.hook_switched(&hook.set).unwrap_or(hook.is_on);
    }
    in_force.may_get_skills = handover.skills.is_some();
    for (name, switched) in state.skills_switched() {
        in_force.skills.retain(|skill| skill.skill.name != *name);
        in_force.skills.push(switched.clone());
    }
    in_force.when_asked = who_answers_now(state, &in_force);
    in_force.search_was_asked_about(state.search_choice());
    in_force.tools.extend(state.words_given());
    if let Some(hosts) = &handover.public_hosts {
        in_force.policy_hosts.extend(hosts.as_written());
        in_force.host_rule = Some(hosts.rule());
        in_force.session_hosts = hosts.allowed_in_session();
    }
    in_force
}

/// Rechecks that the account isn't in use, even if Settings was open before the choice changed.
/// The store, to remove or rename the key `name` of `address` in. Fails with why not when something
/// uses that key, or may use it by a file that can't be read.
fn store_to_manage(
    state: &State,
    handover: &Handover,
    sandbox: halter_core::sandbox_setting::SandboxSetting,
    address: &halter_core::key_address::KeyAddress,
    name: &str,
) -> Result<KeyStore, String> {
    let store =
        stored_keys(sandbox).ok_or_else(|| "stored API keys are not available here".to_owned())?;
    let policy = handover.policy.as_ref().map(PolicySettings::read);
    let policy = policy
        .transpose()
        .map_err(|why| format!("the policy file may name a profile that uses it, and {why}"))?;
    let helpers = policy.as_ref().map_or_else(Vec::new, policy_profiles);
    let in_use = key_uses(state, &helpers)
        .into_iter()
        .find(|(at, key)| at == address && key.name == name);
    if let Some((_, key)) = in_use {
        return Err(key.by.words());
    }
    new_sessions_profile()
        .map_err(|why| format!("the profile of new sessions may name it, and Halter {why}"))?;
    for helper in &helpers {
        if let Err(why) = &helper.model {
            return Err(format!(
                "the {}'s profile {} may name it, and Halter can't read that file: {why}",
                helper.role,
                helper.path.display()
            ));
        }
    }
    Ok(store)
}

/// The saved keys in use, each with its address: by this session, by new ones and by the models of
/// `helpers`.
fn key_uses(state: &State, helpers: &[PolicyProfile<'_>]) -> Vec<(KeyAddress, KeyUse)> {
    let use_of = |model: &ModelSettings, by: KeyUser| {
        let name = model.key.clone()?;
        Some((crate::stored_keys::address(model)?, KeyUse { name, by }))
    };
    // A profile that can't be read names no key that could be shown as in use.
    let new = new_sessions_profile().ok().flatten();
    let of_sessions =
        models_with_keys(state, new.as_ref()).filter_map(|model| use_of(model, KeyUser::Session));
    let of_helpers = helpers.iter().filter_map(|helper| {
        let by = KeyUser::Helper {
            role: helper.role,
            profile: helper.path.to_owned(),
        };
        use_of(helper.model.as_ref().ok()?, by)
    });
    of_sessions.chain(of_helpers).collect()
}

/// The profile of new sessions, or none where there is no such file. Fails with a sentence when it
/// can't be read.
fn new_sessions_profile() -> Result<Option<Profile>, String> {
    let Ok(path) = crate::halter_home::profile_path(None) else {
        return Ok(None);
    };
    profile_at(&path).map_err(|why| format!("cannot read {}: {why}", path.display()))
}

fn models_with_keys<'a>(
    state: &'a State,
    saved: Option<&'a Profile>,
) -> impl Iterator<Item = &'a halter_core::profile::ModelSettings> {
    profile_now(state.lines())
        .into_iter()
        .chain(saved)
        .map(|profile| &profile.model)
        .chain(state.queued_models())
}

/// The stored API keys as a list of providers and their accounts, for the settings page.
fn key_providers_for_settings(
    state: &State,
    handover: &Handover,
    sandbox: halter_core::sandbox_setting::SandboxSetting,
) -> Result<Vec<crate::ui::settings_page::api_keys::ProviderAccounts>, String> {
    let store = stored_keys(sandbox)
        .ok_or_else(|| "Stored API keys are not available in this session.".to_owned())?;
    let policy = handover.policy.as_ref().map(PolicySettings::read);
    let policy = policy.and_then(Result::ok);
    let helpers = policy.as_ref().map_or_else(Vec::new, policy_profiles);
    let uses = key_uses(state, &helpers);
    let accounts = store.accounts().map_err(|why| why.to_string())?;
    let configured = crate::models_here::configured_providers(&accounts, |name| {
        std::env::var(name).is_ok_and(|key| !key.is_empty())
    });
    let unsaved: Vec<_> = configured
        .filter_map(|(provider, key)| {
            if !matches!(key, crate::model_choices::KeyPlace::Variable(_)) {
                return None;
            }
            let KeyOwner::Address(at) = owner_of(provider)? else {
                return None;
            };
            Some((at, Vec::new()))
        })
        .collect();
    let mut providers: Vec<_> = accounts
        .into_iter()
        .chain(unsaved)
        .map(|(at, accounts)| {
            let catalog = KNOWN_PROVIDERS
                .iter()
                .find(|p| owner_of(p).as_ref() == Some(&KeyOwner::Address(at.clone())));
            let name = catalog.map_or_else(|| at.to_string(), |p| p.name.to_owned());
            let here = uses.iter().filter(|(address, _)| *address == at);
            let in_use = here.map(|(_, used)| used.clone()).collect();
            crate::ui::settings_page::api_keys::ProviderAccounts {
                name,
                catalog,
                in_use,
                address: at,
                accounts,
            }
        })
        .collect();
    providers.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(providers)
}

/// What a model call made now costs more at `prices` that reads the conversation without the cache, when
/// they are known. None before the first reply.
fn uncached_once(state: &State, prices: Option<&Prices>) -> Option<String> {
    let tokens = conversation_tokens(state.lines())?;
    let count = format!("{} tokens", token_count(tokens));
    Some(match prices {
        Some(prices) => {
            let more = cost_of(tokens, price_of_a_cache_miss(prices, tokens, state.now));
            format!("{count}, about {} more", dollars(more))
        }
        None => count,
    })
}

/// Opens `file` in the user's editor, and says why where it could not. The outer error is the
/// terminal's.
fn opened(
    screen: &mut Screen,
    handover: &Handover,
    file: &Path,
    line: Option<usize>,
) -> io::Result<Option<String>> {
    let Handover {
        editor,
        open_program,
        mouse,
        ..
    } = handover;
    open_in_editor(screen, editor, file, line, open_program, *mouse)
}

/// Gives the terminal to `editor` with `file` open at `line`, where the editor can, and takes it
/// back with the mouse as asked once that closes. Says why where the editor could not start.
/// `open_program` lets another thread end it. Fails when the terminal can't be taken back.
pub(crate) fn open_in_editor(
    screen: &mut Screen,
    editor: &str,
    file: &Path,
    line: Option<usize>,
    open_program: &OpenProgram,
    mouse: Mouse,
) -> io::Result<Option<String>> {
    terminal::give_back();
    let opened = editor::open_file(editor, file, line, io::stdin().as_fd(), open_program);
    terminal::take_back(mouse)?;
    redraw_everything(screen)?;
    Ok(opened
        .err()
        .map(|error| format!("Your editor could not start: {error}.")))
}

/// Opens `text` in the user's editor and returns what it left, or why it left nothing. The outer
/// error is the terminal's.
fn edited(
    screen: &mut Screen,
    handover: &Handover,
    text: &str,
) -> io::Result<Result<String, io::Error>> {
    terminal::give_back();
    let edited = editor::edit(
        &handover.editor,
        text,
        &handover.editor_file,
        io::stdin().as_fd(),
        &handover.open_program,
    );
    terminal::take_back(handover.mouse)?;
    redraw_everything(screen)?;
    Ok(edited)
}

/// Shows what a rewind to `place` would change in each file, in the user's pager. Returns what
/// `show_in_pager` does.
fn show_differences(
    screen: &mut Screen,
    state: &mut State,
    handover: &Handover,
    place: &str,
    differences: &FileDifferences,
) -> io::Result<Option<ExitStatus>> {
    let width = usize::from(screen.size()?.width);
    let theme = state.colours();
    let lines = difference_lines(place, differences, width, &theme);
    let text = state.glyphs.text(ansi_text(&lines, &theme));
    show_in_pager(screen, state, handover, &text)
}

/// Hands the terminal to the user's pager showing `text`, and takes it back once the pager
/// closes. Returns how the pager ended, or none when it could not start, which leaves a note.
fn show_in_pager(
    screen: &mut Screen,
    state: &mut State,
    handover: &Handover,
    text: &str,
) -> io::Result<Option<ExitStatus>> {
    terminal::give_back();
    let shown = pager::show(
        &handover.pager,
        text,
        io::stdin().as_fd(),
        &handover.open_program,
    );
    terminal::take_back(handover.mouse)?;
    redraw_everything(screen)?;
    match shown {
        Ok(status) => Ok(Some(status)),
        Err(error) => {
            state.note = Some(format!("The pager could not start: {error}"));
            Ok(None)
        }
    }
}

/// Clears the terminal and makes the next frame draw every cell.
///
/// The library's own clear asks the terminal where its cursor is and waits for the answer on
/// standard input, where it can take the user's keys or time out, so this clears without it.
fn redraw_everything(screen: &mut Screen) -> io::Result<()> {
    execute!(screen.backend_mut(), Clear(ClearType::All))?;
    // Swapping once empties the frame the next one would be compared with.
    screen.swap_buffers();
    Ok(())
}

/// How long the terminal library may look for input. It does not look at all when given no time,
/// and it keeps a core busy for as long as it may look, so this is short.
const LOOK: Duration = Duration::from_micros(100);

/// Whether the terminal has sent something that can be read now, such as a key or the window's new
/// size. On a busy machine it can miss something, which the next look finds. When the terminal has
/// hung up, this fails or finds nothing, and never waits for more. Every page asks here, and not the
/// library, which finds nothing when it is given no time.
pub(crate) fn input_came() -> io::Result<bool> {
    event::poll(LOOK)
}

/// Waits up to `most` for input on the terminal. Fails once the terminal has hung up, as when
/// its window was closed.
pub(crate) fn wait_for_the_terminal(input: BorrowedFd, most: Duration) -> io::Result<()> {
    let mut watched = [PollFd::new(input, PollFlags::POLLIN)];
    let timeout = PollTimeout::try_from(most).unwrap_or(PollTimeout::MAX);
    match poll(&mut watched, timeout) {
        Ok(_) | Err(Errno::EINTR) => {}
        Err(error) => return Err(error.into()),
    }
    let hung_up = PollFlags::POLLHUP | PollFlags::POLLERR | PollFlags::POLLNVAL;
    if watched[0]
        .revents()
        .is_some_and(|events| events.intersects(hung_up))
    {
        return Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "the terminal has hung up",
        ));
    }
    Ok(())
}

/// The time from `then` to `now`, or none when the clock went back.
fn since(then: jiff::Timestamp, now: jiff::Timestamp) -> Duration {
    Duration::try_from(now.duration_since(then)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::thread;

    use halter_core::clock::SystemClock;
    use halter_core::extensions::{HookTime, SetHook};
    use halter_core::model_list::ModelList;
    use halter_core::peak_hours::{Day, PeakHours, TimeOfDay};
    use halter_core::pins::Pin;
    use halter_core::policy::HookSettings;
    use halter_core::sandbox_setting::SandboxSetting;
    use nix::fcntl::{FcntlArg, FdFlag, fcntl};
    use nix::pty::openpty;

    use halter_core::page_comments::{PageComment, PageComments};

    use super::*;
    use crate::hooks::ReadHook;
    use crate::listed_hooks::SessionHook;
    use crate::model_choices::ModelChoices;
    use crate::model_choices::tests::made_up_choices;
    use crate::open_models::DownloadsHere;
    use crate::open_models::tests::{made_up_downloads, made_up_offer};
    use crate::stored_keys::MissingKey;
    use crate::ui::listed_helpers::tests::a_record_with_helpers;
    use crate::ui::sample::changed_to;
    use crate::ui::sample::{
        command_started, job_started, prompt_started, reply, session_started, turn_started,
    };
    use crate::ui::screen::tests::facts;
    use crate::ui::settings_page::tests::in_force;
    use crate::ui::state::Page;
    use crate::ui::theme::DARK;

    fn server(name: &str, on: bool) -> PolicyChange {
        PolicyChange::Server {
            name: name.to_owned(),
            on,
        }
    }

    fn tool(tool: &str, word: ToolWord) -> PolicyChange {
        PolicyChange::Tool {
            server: "github".to_owned(),
            tool: tool.to_owned(),
            word,
        }
    }

    fn skill(on: bool) -> PolicyChange {
        PolicyChange::Skill {
            name: "pdf".to_owned(),
            on,
        }
    }

    /// The switch of a made-up hook with this program.
    fn hook(program: &str, on: bool) -> PolicyChange {
        let hook = [("command".to_owned(), serde_json::json!([program]))].into();
        PolicyChange::Hook { hook, on }
    }

    #[test]
    fn the_page_of_jobs_reads_the_output_from_the_sessions_folder() {
        let facts = facts();
        let folder = std::env::temp_dir().join(format!("halter-look-{}", std::process::id()));
        let sessions = Ok(folder.clone());
        let outputs = folder.join(&facts.session_id).join("outputs");
        std::fs::create_dir_all(&outputs).unwrap();
        std::fs::write(outputs.join("job-1.txt"), "ready\n").unwrap();
        let now = Timestamp::UNIX_EPOCH;
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(job_started(1, "00:01.000", 1, "npm run dev", &[]));
        assert!(!look_at_jobs(&mut state, &facts, &sessions, now));
        for typed in ["/jobs", "\n", "\n"].concat().chars() {
            let code = if typed == '\n' {
                KeyCode::Enter
            } else {
                KeyCode::Char(typed)
            };
            state.take_key_at(KeyEvent::from(code), now);
        }
        assert!(!look_at_jobs(
            &mut state,
            &facts,
            &Err("none".to_owned()),
            now
        ));
        assert!(look_at_jobs(&mut state, &facts, &sessions, now));
        let Some(Page::Jobs(page)) = &mut state.page else {
            panic!("the page of jobs is open");
        };
        let rows = page.lines(now, 80, &DARK).lines;
        let last = rows.last().map(ToString::to_string);
        assert_eq!(last.as_deref().map(str::trim), Some("ready"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_permission_that_the_user_gives_while_a_server_starts_stays() {
        use crate::server_review::tests::{offering, tool};

        let folder = std::env::temp_dir().join(format!("halter-its-tools-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let settings = PolicySettings::at(&folder.join("policy.toml"), &folder, &folder);
        let server = "[mcp.tracker]\nurl = \"https://tracker.example\"\n";
        let mut first = offering(vec![tool("look", 10, "Looks."), tool("send", 10, "Sends.")]);
        first.names_no_other = true;
        let mut again = first.clone();
        again.read.listed = ["look".to_owned()].into();
        for (before, started, after) in [
            (
                "",
                &first,
                Some("\n[mcp.tracker.tools]\nlook = \"off\"\nsend = \"off\"\n"),
            ),
            ("tools = { look = \"read\" }\n", &first, None),
            (
                "tools = { look = \"read\" }\n",
                &again,
                Some("tools = { look = \"read\", send = \"off\" }\n"),
            ),
            ("", &again, None),
            ("tools = { send = \"off\" }\n", &again, None),
        ] {
            let text = format!("{server}{before}");
            std::fs::write(&settings.file, &text).unwrap();
            let mut state = State::new();
            let started = Started::Offers(Box::new(started.clone()));
            let listed = with_its_tools(started, &mut state, &settings, &SystemClock);
            let written = std::fs::read_to_string(&settings.file).unwrap();
            assert_eq!(
                state.settings_changed,
                after.is_some(),
                "{before}{listed:?}"
            );
            match (listed, after) {
                (Ok(Started::Offers(listed)), Some(after)) => {
                    assert_eq!(written, format!("{server}{after}"));
                    assert_eq!(listed.read.listed, listed.named);
                }
                (Err(why), None) => {
                    assert_eq!(written, text);
                    assert!(why.contains("Review tracker again"), "{why}");
                }
                (listed, _) => panic!("{before} leads to {listed:?}"),
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_yes_turns_on_the_hook_it_is_for_and_no_other() {
        let settings = |program: &str, enabled| HookSettings {
            when: HookTime::BeforeCall,
            tools: vec!["shell".to_owned()],
            command: vec![program.to_owned()],
            read: Vec::new(),
            time_limit: Duration::from_secs(5),
            enabled,
        };
        for (guard_is_on, other_is_on) in [(true, true), (true, false), (false, true)] {
            let mut policy = Policy::default();
            let guard = settings("/guard.sh", guard_is_on);
            policy.extensions.hooks = vec![settings("/other.sh", other_is_on), guard.clone()];
            let turns_on = PolicyChange::Hook {
                hook: guard.pinned(),
                on: true,
            };
            let reviewed = Reviewed::Hook {
                hook: Box::new(ReadHook {
                    settings: guard,
                    pin: Pin::default(),
                }),
                is_on: guard_is_on,
            };
            match turn_on(&SettingsAsk::Approve(reviewed), policy, &in_force()) {
                SettingsAsk::Show => assert!(guard_is_on),
                SettingsAsk::Change(_, change) => {
                    assert!(!guard_is_on);
                    assert_eq!(change, turns_on);
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn only_escape_and_control_c_stop_the_wait_for_a_server() {
        let (none, control) = (KeyModifiers::NONE, KeyModifiers::CONTROL);
        for (code, modifiers, stops) in [
            (KeyCode::Esc, none, true),
            (KeyCode::Char('c'), control, true),
            (KeyCode::Char('c'), none, false),
            (KeyCode::Char('x'), control, false),
            (KeyCode::Enter, none, false),
        ] {
            let key = KeyEvent::new(code, modifiers);
            assert_eq!(stops_the_wait(key), stops, "{key:?}");
        }
    }

    #[test]
    fn a_yes_to_a_server_turns_it_on_wherever_it_is_off_and_can_be_on() {
        use crate::server_review::tests::offering;
        use crate::ui::settings_page::ApprovedServer;

        let yes = SettingsAsk::ApproveServer(Box::new(ApprovedServer {
            server: offering(Vec::new()),
            tools: [].into(),
        }));
        let name = || vec!["tracker".to_owned()];
        let policy = |on: Vec<String>| {
            let mut policy = Policy::default();
            policy.extensions.project_servers = on.into_iter().collect();
            policy
        };
        let session = |has: Vec<String>, first: Vec<String>| InForce {
            servers: has,
            first_servers: first,
            approved_anew: name().into_iter().collect(),
            ..in_force()
        };
        let lacks_it = session(Vec::new(), Vec::new());
        let SettingsAsk::Change(_, change) = turn_on(&yes, policy(Vec::new()), &lacks_it) else {
            panic!("the file has it off");
        };
        assert_eq!(change, server("tracker", true));
        let switches = SettingsAsk::SwitchServer("tracker".to_owned(), true);
        assert_eq!(turn_on(&yes, policy(name()), &lacks_it), switches);
        for keeps in [
            session(name(), Vec::new()),
            session(name(), name()),
            session(Vec::new(), name()),
        ] {
            let does = turn_on(&yes, policy(name()), &keeps);
            assert_eq!(does, SettingsAsk::Show);
        }
    }

    #[test]
    fn only_what_the_session_has_is_switched_in_it() {
        let mut session = in_force();
        session.servers = vec!["github".to_owned()];
        session.servers_off = ["docs".to_owned()].into();
        session.tools = [("github__get_issue".to_owned(), ToolWord::Read)].into();
        let PolicyChange::Hook { hook: guard, .. } = hook("/opt/guard.sh", true) else {
            panic!("it switches a hook");
        };
        session.hooks = vec![SessionHook {
            settings_sha256: pinned_key(&guard),
            set: SetHook {
                when: HookTime::BeforeCall,
                tools: vec!["shell".to_owned()],
                command: vec!["/opt/guard.sh".to_owned()],
                pin_sha256: "77aa".to_owned(),
            },
            is_on: false,
        }];
        let mut with_the_search = session.clone();
        with_the_search.tools = words_for_the_search(true);
        let mut with_proposals = session.clone();
        with_proposals.tools = words_for_a_tool(PROPOSE_NOTE, true);
        let mut with_explorers = session.clone();
        with_explorers.tools = words_for_a_tool(EXPLORE, true);
        let mut with_an_advisor = session.clone();
        with_an_advisor.tools = words_for_a_tool(ASK_ADVISOR, true);
        for (change, session, is_switched) in [
            (server("github", false), &session, true),
            (server("docs", true), &session, true),
            (server("docs", false), &session, false),
            (server("wiki", false), &session, false),
            (tool("get_issue", ToolWord::Off), &session, true),
            (tool("create_issue", ToolWord::Off), &session, false),
            (PolicyChange::Search(false), &with_the_search, true),
            (PolicyChange::Search(false), &session, false),
            (PolicyChange::NoteProposals(false), &with_proposals, true),
            (PolicyChange::NoteProposals(false), &session, false),
            (PolicyChange::Explorers(false), &with_explorers, true),
            (PolicyChange::Explorers(false), &session, false),
            (PolicyChange::Advisor(false), &with_an_advisor, true),
            (PolicyChange::Advisor(false), &session, false),
            (hook("/opt/guard.sh", true), &session, true),
            (hook("/opt/other.sh", true), &session, false),
            (skill(false), &session, false),
            (PolicyChange::Checkpoints(false), &session, false),
        ] {
            let switched = switch_here(&change, &mut State::new(), session, None);
            let is_told = matches!(switched, SwitchedHere::Told(_));
            assert_eq!(is_told, is_switched, "{change:?}");
            assert!(is_switched || switched == SwitchedHere::Not, "{change:?}");
        }
    }

    #[test]
    fn what_the_session_lacks_is_switched_on_from_its_next_prompt_and_off_again() {
        let session = in_force();
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        let mut state = State::new();
        for (on, then) in [
            (true, SwitchedHere::AtTheNextPrompt),
            (true, SwitchedHere::Not),
            (false, SwitchedHere::AtTheNextPrompt),
            (false, SwitchedHere::Not),
        ] {
            for change in [
                server("wiki", on),
                PolicyChange::Search(on),
                PolicyChange::NoteProposals(on),
                PolicyChange::Explorers(on),
                PolicyChange::Advisor(on),
            ] {
                let switched = switch_here(&change, &mut state, &session, None);
                assert_eq!(switched, then, "{change:?}");
                let there = switch_here(&change, &mut State::new(), &outside, None);
                assert_eq!(there, SwitchedHere::Not, "{change:?}");
            }
            assert_eq!(state.joining().len(), if on { 5 } else { 0 });
        }
    }

    #[test]
    fn a_skill_that_was_not_switched_in_the_session_says_why() {
        let session = in_force();
        let failed = SwitchedHere::Failed("It is made up.".to_owned());
        let on = SwitchedHere::AtTheNextPrompt;
        let said = |switched| said_of_a_skill("deploy", true, switched, &session);
        assert_eq!(said(&failed), "It is made up.");
        assert_eq!(said(&SwitchedHere::Not), new_sessions_only(&session));
        assert_eq!(said(&on), skill_switched_here("deploy", true));
    }

    #[test]
    fn an_advisor_is_local_where_the_session_or_new_ones_ask_for_that() {
        let nobody = OnlyLocal::default();
        let by_user = OnlyLocal {
            by_user: true,
            ..nobody
        };
        let by_project = OnlyLocal {
            by_project: true,
            ..nobody
        };
        assert_eq!(where_either_asks(nobody, nobody), nobody);
        for asks in [by_user, by_project] {
            assert_eq!(where_either_asks(asks, nobody), asks);
            assert_eq!(where_either_asks(nobody, asks), asks);
        }
    }

    #[test]
    fn a_session_is_opened_again_for_another_advisor_also_when_it_has_one() {
        let named = PolicyChange::NamedAdvisor(AdvisorSettings {
            profile: "/srv/advisor.toml".into(),
            enabled: true,
        });
        let mut state = State::new();
        let switched = switch_here(&named, &mut state, &in_force(), None);
        assert_eq!(switched, SwitchedHere::AtTheNextPrompt);
        assert_eq!(*state.joining(), [Addition::Advisor].into());

        let outside_with_one = InForce {
            sandbox: SandboxSetting::Outside,
            tools: words_for_a_tool(ASK_ADVISOR, false),
            ..in_force()
        };
        let mut state = State::new();
        let switched = switch_here(&named, &mut state, &outside_with_one, None);
        // The one it has gets nothing more meanwhile, also when the user turns the advisor off and
        // on again.
        assert_eq!(switched, SwitchedHere::AtTheNextPrompt);
        assert_eq!(*state.joining(), [Addition::Advisor].into());
        let mut switch = |on| {
            let change = PolicyChange::Advisor(on);
            switch_here(&change, &mut state, &outside_with_one, None)
        };
        assert!(matches!(switch(false), SwitchedHere::Told(_)));
        assert_eq!(switch(true), SwitchedHere::AtTheNextPrompt);
        assert!(matches!(switch(false), SwitchedHere::Told(_)));
        assert!(state.joining().is_empty());

        // Local only keeps the session from the new one too, and from nothing else that it gets.
        let docs = Addition::Server("docs".to_owned());
        state.join(docs.clone(), true);
        state.join(Addition::Advisor, true);
        let only_local = PolicyChange::OnlyLocal(true);
        switch_here(&only_local, &mut state, &outside_with_one, None);
        assert_eq!(*state.joining(), [docs].into());
    }

    #[test]
    fn a_server_that_was_off_when_the_session_was_opened_joins_and_is_recorded_as_on() {
        let mut session = in_force();
        session.servers_off = ["docs".to_owned()].into();
        let mut state = State::new();

        let switched = switch_here(&server("docs", true), &mut state, &session, None);

        assert!(matches!(switched, SwitchedHere::Told(_)), "{switched:?}");
        let docs = Addition::Server("docs".to_owned());
        assert_eq!(*state.joining(), [docs].into());
    }

    #[test]
    fn the_page_of_models_shows_the_downloads_that_there_are_now() {
        let name = format!("halter-downloads-now-{}", std::process::id());
        let home = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&home).unwrap();
        let mut state = State::new();
        state.take_event(session_started());
        look_at_downloads_again(&mut state);
        let choices = ModelChoices {
            downloads: Some(DownloadsHere {
                home: home.clone(),
                ..made_up_downloads()
            }),
            ..made_up_choices()
        };
        state.show_models(choices, None);
        // As if a download had begun after the page was opened.
        let begun = made_up_offer().to_get(&ModelList::default());
        let mut list = ModelList::default();
        list.unfinished.push(begun.clone());
        std::fs::write(home.join("models.toml"), toml::to_string(&list).unwrap()).unwrap();
        look_at_downloads_again(&mut state);
        std::fs::remove_dir_all(&home).unwrap();
        let page = state.models_page().unwrap();
        assert_eq!(page.downloads().unwrap().unfinished, [(begun, 0)]);
    }

    #[test]
    fn a_helpers_step_with_no_end_is_cut_off_only_once_the_helper_is_no_longer_running() {
        let facts = facts();
        let name = format!("halter-a-helper-{}", std::process::id());
        let sessions = std::env::temp_dir().join(name);
        let own = sessions.join(&facts.session_id).join("helpers/4");
        std::fs::create_dir_all(&own).unwrap();
        let events = [
            session_started(),
            prompt_started(1, "00:00.000", "Where are dates parsed?"),
            turn_started(2, "00:00.010"),
            command_started(3, "00:01.000", "call-1", "rg parse"),
        ];
        let mut record = String::new();
        for event in events {
            let Event::Recorded(mut line) = event else {
                panic!("it is a line of the record");
            };
            if let halter_core::event::Entry::SessionStarted(manifest) = &mut line.entry {
                manifest.session_id = "4".to_owned();
            }
            record.push_str(&serde_json::to_string(&line).unwrap());
            record.push('\n');
        }
        std::fs::write(own.join("record.jsonl"), record).unwrap();
        let shown_of = |state: &State, helper| {
            let at = Timestamp::UNIX_EPOCH;
            helper_text(state, &facts, &Ok(sessions.clone()), helper, at, 80)
        };

        // The advisor, number 4, starts with the line after the first 32 and was cut off.
        let session = a_record_with_helpers();
        for (lines, is_cut_off) in [(33, false), (session.len(), true)] {
            let mut state = State::new();
            for line in session.iter().take(lines).cloned() {
                state.take_event(Event::Recorded(line));
            }
            let text = shown_of(&state, 4).unwrap();
            assert!(text.contains("Where are dates parsed?"), "{text}");
            assert!(text.contains("rg parse"), "{text}");
            assert_eq!(text.contains("cut off"), is_cut_off, "{text}");
        }
        let missing = shown_of(&State::new(), 3);
        std::fs::remove_dir_all(&sessions).unwrap();
        assert!(missing.is_err(), "{missing:?}");
    }

    #[test]
    fn a_read_without_the_cache_costs_the_last_request_and_its_reply() {
        let mut state = State::new();
        // At a million dollars per million tokens, the cost is the count.
        let mut prices = Prices {
            input: 1_000_000.0,
            output: 0.0,
            cache_read: 0.0,
            cache_write: 0.0,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        };
        assert_eq!(uncached_once(&state, Some(&prices)), None);
        state.take_event(session_started());
        state.take_event(prompt_started(1, "00:00.000", "hi"));
        state.take_event(turn_started(2, "00:00.010"));
        state.take_event(reply(3, "00:01.000", "Hello.", 0));

        // 120 went to the model and 60 came back, which the next request carries too.
        let count = "180 tokens".to_owned();
        assert_eq!(uncached_once(&state, None), Some(count.clone()));
        let cost = format!("{count}, about $180.0000 more");
        assert_eq!(uncached_once(&state, Some(&prices)), Some(cost));

        prices.peak_hours.push(PeakHours {
            days: vec![Day::Mon],
            from: TimeOfDay::START,
            to: TimeOfDay::END,
            factor: 2.0,
        });
        for (now, cost) in [
            ("2027-01-10T23:59:00Z", "$180.0000"),
            ("2027-01-11T00:00:00Z", "$360.0000"),
        ] {
            state.time_passed(now.parse().unwrap());
            let cost = format!("{count}, about {cost} more");
            assert_eq!(uncached_once(&state, Some(&prices)), Some(cost));
        }
    }

    #[test]
    fn a_change_that_keeps_something_from_the_model_and_a_hooks_switch_hold_without_the_file() {
        for (change, holds) in [
            (server("github", false), Some("Off")),
            (server("github", true), None),
            (tool("get_issue", ToolWord::Off), Some("Off")),
            (tool("get_issue", ToolWord::Ask), None),
            (skill(false), Some("Off")),
            (skill(true), None),
            (PolicyChange::Search(false), Some("Off")),
            (PolicyChange::Search(true), None),
            (PolicyChange::NoteProposals(false), Some("Off")),
            (PolicyChange::NoteProposals(true), None),
            (PolicyChange::Explorers(false), Some("Off")),
            (PolicyChange::Advisor(false), Some("Off")),
            (hook("/opt/guard.sh", false), Some("Off")),
            (hook("/opt/guard.sh", true), Some("On")),
            (PolicyChange::Checkpoints(false), None),
        ] {
            assert_eq!(holds_unsaved(&change), holds, "{change:?}");
        }
    }

    #[test]
    fn a_terminal_whose_window_has_gone_is_reported() {
        let pty = openpty(None, None).expect("the machine has pseudo-terminals");
        drop(pty.master);

        // A program another test starts holds a copy of the closed end until it exits, so the
        // terminal may hang up a moment later. The limit only stops a wait that would never end.
        let waited = wait_for_the_terminal(pty.slave.as_fd(), Duration::from_secs(20));

        assert_eq!(
            waited.map_err(|error| error.kind()),
            Err(io::ErrorKind::BrokenPipe)
        );
    }

    /// Set in the process that the test below starts, whose terminal goes away.
    const LOSES_ITS_TERMINAL: &str = "HALTER_TEST_LOSES_ITS_TERMINAL";

    #[test]
    fn a_look_for_input_ends_when_the_window_has_just_gone() {
        if std::env::var_os(LOSES_ITS_TERMINAL).is_some() {
            input_came().expect("the terminal is still there");
            println!("\nready");
            let gone = wait_for_the_terminal(io::stdin().as_fd(), Duration::from_secs(20));
            assert!(gone.is_err());
            assert!(!matches!(input_came(), Ok(true)));
            return;
        }
        // The library reads this process's own input, so another process gets the terminal.
        let pty = openpty(None, None).expect("the machine has pseudo-terminals");
        fcntl(&pty.master, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
        let test = "ui::driver::tests::a_look_for_input_ends_when_the_window_has_just_gone";
        let mut other = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(LOSES_ITS_TERMINAL, "yes")
            .stdin(Stdio::from(pty.slave))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = BufReader::new(other.stdout.take().unwrap()).lines();
        assert!(said.any(|line| line.unwrap() == "ready"));

        drop(pty.master);

        let (ended, has_ended) = mpsc::channel();
        thread::spawn(move || ended.send(said.map_while(Result::ok).count()));
        let in_time = has_ended.recv_timeout(Duration::from_secs(20)).is_ok();
        if !in_time {
            other.kill().unwrap();
        }
        assert!(other.wait().unwrap().success());
    }

    #[test]
    fn a_terminal_that_is_still_there_is_fine_with_or_without_input() {
        let pty = openpty(None, None).expect("the machine has pseudo-terminals");
        assert!(wait_for_the_terminal(pty.slave.as_fd(), Duration::ZERO).is_ok());

        let mut keyboard = File::from(pty.master);
        keyboard
            .write_all(b"x\n")
            .expect("the terminal takes input");
        assert!(wait_for_the_terminal(pty.slave.as_fd(), Duration::ZERO).is_ok());
    }

    #[test]
    fn a_session_on_a_hosted_model_takes_no_prompt_while_only_local_ones_are_allowed() {
        let press = |state: &mut State, code| {
            state.take_key_at(KeyEvent::from(code), Timestamp::UNIX_EPOCH)
        };
        let mut hosted = crate::model_choices::new_profile();
        hosted.model.id = "example-hosted".to_owned();
        let mut state = State::new();
        state.take_event(session_started());
        state.take_event(crate::ui::sample::changed_to(1, "00:00.000", &hosted));
        let mut session = in_force();
        session.tools = words_for_the_search(true);

        let switched = switch_here(&PolicyChange::OnlyLocal(true), &mut state, &session, None);
        let Some(Action::Change(change)) = switched.into_action() else {
            panic!("the search goes off");
        };
        assert_eq!(change.tools, words_for_the_search(false));
        assert!(state.keeps_to_local(false));
        press(&mut state, KeyCode::Char('a'));
        assert_eq!(press(&mut state, KeyCode::Enter), None);
        let note = "Only local models are allowed, and example-hosted runs elsewhere. /model picks \
                    another.";
        assert_eq!(state.note.as_deref(), Some(note));

        // An advisor can be anywhere, so it goes off too, with the search or alone.
        let advisor_off = words_for_a_tool(ASK_ADVISOR, false);
        session.tools.extend(words_for_a_tool(ASK_ADVISOR, true));
        let mut both_off = words_for_the_search(false);
        both_off.extend(advisor_off.clone());
        for expected in [both_off, advisor_off] {
            let switched = switch_here(&PolicyChange::OnlyLocal(true), &mut state, &session, None);
            let Some(Action::Change(change)) = switched.into_action() else {
                panic!("the advisor goes off");
            };
            assert_eq!(change.tools, expected);
            session.tools = words_for_a_tool(ASK_ADVISOR, true);
        }

        // The project's own file still asks for it.
        session.only_local.by_project = true;
        switch_here(&PolicyChange::OnlyLocal(false), &mut state, &session, None);
        assert!(!state.keeps_to_local(true));
        assert_eq!(press(&mut state, KeyCode::Enter), None);
        session.only_local.by_project = false;
        let nothing = switch_here(&PolicyChange::OnlyLocal(false), &mut state, &session, None);
        assert_eq!(nothing, SwitchedHere::Not);
        let sent = press(&mut state, KeyCode::Enter);
        assert_eq!(sent, Some(Action::Send("a".to_owned())));
    }

    #[test]
    fn a_prompt_that_was_held_back_goes_once_the_model_is_known_to_run_here() {
        let press = |state: &mut State, code| {
            state.take_key_at(KeyEvent::from(code), Timestamp::UNIX_EPOCH)
        };
        let ask = Some(ScreenAction::Models(ModelsAsk::LookAgain));
        let why = |why: &str| {
            Some(HeldPrompts::NotLocal {
                why: why.to_owned(),
            })
        };
        let mut state = State::new();
        state.take_event(session_started());
        state.hold_prompts(why("no server answers on port 8000"));
        let page = Some(ScreenAction::Models(ModelsAsk::Show(None)));
        assert_eq!(state.screen_action.take(), page);
        press(&mut state, KeyCode::Char('a'));

        assert_eq!(press(&mut state, KeyCode::Enter), None);
        assert_eq!(state.screen_action.take(), ask);
        assert_eq!(state.looked_again(why("example runs elsewhere")), None);
        let note =
            "Only local models are allowed, and example runs elsewhere. /model picks another.";
        assert_eq!(state.note.as_deref(), Some(note));
        assert_eq!(state.screen_action.take(), None);

        assert_eq!(press(&mut state, KeyCode::Enter), None);
        assert_eq!(state.screen_action.take(), ask);
        let sent = state.looked_again(None);
        assert_eq!(sent, Some(Action::Send("a".to_owned())));
        assert_eq!(state.note, None);
    }

    #[test]
    fn a_page_hears_that_its_comments_are_taken_before_they_go_to_the_session() {
        let comments = PageComments {
            title: "Report".to_owned(),
            version: 1,
            comments: vec![PageComment {
                quote: None,
                words: "Shorter.".to_owned(),
            }],
        };
        let mut state = State::new();
        state.take_event(session_started());
        let (actions, mut sent) = tokio::sync::mpsc::channel(1);
        let mut take = |state: &mut State, still_waits: bool| {
            let (taken, mut answer) = tokio::sync::oneshot::channel();
            if !still_waits {
                answer.close();
            }
            let comments = comments.clone();
            take_comments(state, SentComments { comments, taken }, &actions);
            (answer.try_recv().ok(), sent.try_recv().ok())
        };
        // The page was told that nobody answered, so the user can send them again.
        assert_eq!(take(&mut state, false), (None, None));
        assert_eq!(state.activity, Activity::Idle);

        let prompt = Action::Send(comments.prompt());
        assert_eq!(take(&mut state, true), (Some(Ok(())), Some(prompt)));
        assert_eq!(state.activity, Activity::Working);

        state.session_ends();
        let (answer, action) = take(&mut state, true);
        assert!(answer.unwrap().unwrap_err().contains("closing"));
        assert_eq!(action, None);
    }

    #[test]
    fn a_look_at_the_model_lets_comments_in_and_leaves_what_the_user_types() {
        let mut state = State::new();
        state.take_event(session_started());
        state.hold_prompts(Some(HeldPrompts::NotLocal {
            why: "no server answers on port 8000".to_owned(),
        }));
        state.screen_action = None;
        state.take_key(KeyEvent::from(KeyCode::Char('a')));
        assert!(state.keeps_comments_out().is_some());
        assert!(state.is_held());

        look_at_its_model(&in_force(), &mut state);
        assert!(!state.is_held());
        assert_eq!(state.keeps_comments_out(), None);
        assert_eq!(state.activity, Activity::Idle);
        let sent = state.take_key(KeyEvent::from(KeyCode::Enter));
        assert_eq!(sent, Some(Action::Send("a".to_owned())));
    }

    #[test]
    fn comments_stay_on_their_page_when_the_session_has_no_room_for_them() {
        let mut state = State::new();
        state.take_event(session_started());
        let (actions, mut sent) = tokio::sync::mpsc::channel(1);
        actions.blocking_send(Action::Cancel).unwrap();
        for ends in [false, true] {
            if ends {
                sent.close();
            }
            let (taken, mut answer) = tokio::sync::oneshot::channel();
            let comments = PageComments {
                title: "Report".to_owned(),
                version: 1,
                comments: Vec::new(),
            };
            take_comments(&mut state, SentComments { comments, taken }, &actions);
            let why = answer.try_recv().unwrap().unwrap_err();
            assert!(why.contains("Try again."), "{why}");
            assert_eq!(state.activity, Activity::Idle);
        }
    }

    #[test]
    fn nothing_is_sent_before_the_session_says_which_model_it_has() {
        let only_local = OnlyLocal {
            by_user: false,
            by_project: true,
        };
        let state = State::new();
        assert!(why_this_one_waits(only_local, &in_force(), &state).is_some());
        assert_eq!(
            why_this_one_waits(OnlyLocal::default(), &in_force(), &state),
            None
        );
    }

    fn missing_key(can_be_added: bool) -> HeldPrompts {
        HeldPrompts::NoKey(MissingKey {
            model: "example-1".to_owned(),
            variable: "MADE_UP".to_owned(),
            why: "the profile's key variable MADE_UP is not set".to_owned(),
            can_be_added,
        })
    }

    #[test]
    fn a_session_without_its_key_takes_no_prompt_and_says_what_helps() {
        let mut session = in_force();
        for (can_be_added, note, page) in [
            (
                true,
                "example-1 has no key. /model adds one or picks another.",
                "Nothing can be sent yet: the profile's key variable MADE_UP is not set. Add a \
                 key or pick another model.",
            ),
            (
                false,
                "example-1 has no key. /model picks another model.",
                "Nothing can be sent yet: the profile's key variable MADE_UP is not set. Pick \
                 another model, or set MADE_UP and start Halter again.",
            ),
        ] {
            session.missing = Some(missing_key(can_be_added));
            // Also before the session's first line is here.
            let held = why_this_one_waits(OnlyLocal::default(), &session, &State::new()).unwrap();
            assert_eq!(held.note(), note);
            assert_eq!(held.on_the_page(), page);
        }
        session.missing = None;
        let mut state = State::new();
        state.take_event(session_started());
        assert_eq!(
            why_this_one_waits(OnlyLocal::default(), &session, &state),
            None
        );
    }

    #[test]
    fn a_key_came_only_to_a_session_that_opened_without_it() {
        let state = |variable: &str| {
            let mut state = State::new();
            state.take_event(session_started());
            let mut profile = made_up_choices().used[0].profile.clone();
            profile.model.api_key_env = Some(variable.to_owned());
            state.take_event(changed_to(1, "00:00.000", &profile));
            state
        };
        let mut session = in_force();
        session.sandbox = SandboxSetting::Outside;
        // Every process of a test has this one.
        assert!(!model_came(&session, &state("PATH")));
        session.missing = Some(missing_key(true));
        assert!(model_came(&session, &state("PATH")));
        assert!(!model_came(&session, &state("HALTER_TEST_KEY_NOBODY_SETS")));
        assert!(!model_came(&session, &State::new()));
    }
}
